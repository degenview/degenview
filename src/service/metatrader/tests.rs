use super::*;
use crate::service::cache::disk::DiskCache;
use degenview_market::ports::fakes::{FixedClock, MemoryCache};
use std::cell::RefCell;

const HOUR_S: i64 = 3_600;

/// A terminal the tests fill, and what was asked of it.
#[derive(Default)]
struct Fake {
    running: bool,
    /// Running, but not connected to its broker: it answers from what it holds.
    offline: bool,
    /// The next request for bars is not answered in time.
    busy: bool,
    symbols: Vec<RawSymbol>,
    bars: HashMap<(String, Timeframe), Vec<RawBar>>,
    ticks: HashMap<String, RawTick>,
    connects: usize,
    selected: Vec<String>,
    server: String,
    /// How often the history the clock is told from was read.
    clock_reads: usize,
    /// How often the terminal was asked whether it is connected to its broker.
    online_asked: usize,
    sends: usize,
}

thread_local! {
    static FAKE: RefCell<Fake> = RefCell::default();
    /// The bridge asking, so that every question can check what it holds meanwhile.
    static ASKING: RefCell<std::sync::Weak<Bridge>> = RefCell::default();
}

/// The window reads the state while the terminal is asked, which can take minutes.
fn asked_with_the_state_free() {
    if let Some(bridge) = ASKING.with_borrow(std::sync::Weak::upgrade) {
        assert!(
            bridge.state.try_lock().is_ok(),
            "the state is held while the terminal is asked"
        );
    }
}

fn fake<T>(with: impl FnOnce(&mut Fake) -> T) -> T {
    FAKE.with_borrow_mut(with)
}

struct Wire;

impl Raw for Wire {
    fn check_trade(
        &mut self,
        order: &trading::Order,
    ) -> Result<trading::Preview, trading::Failure> {
        Ok(trading::Preview::new(
            order.clone(),
            "Demo broker".into(),
            123,
            true,
            1.2,
            2,
            0,
        ))
    }

    fn send_trade(
        &mut self,
        _: &trading::Preview,
        still_valid: &dyn Fn() -> bool,
    ) -> Result<trading::Receipt, trading::Failure> {
        assert!(still_valid());
        fake(|fake| fake.sends += 1);
        Err(trading::Failure::Unknown)
    }

    fn server(&mut self) -> Result<String, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.server.clone()))
    }

    fn online(&mut self) -> Result<bool, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| {
            fake.online_asked += 1;
            !fake.offline
        }))
    }

    fn symbols(&mut self) -> Result<Vec<RawSymbol>, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.symbols.clone()))
    }

    fn select(&mut self, name: &str) -> Result<bool, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| {
            fake.selected.push(name.to_owned());
            fake.symbols.iter().any(|symbol| symbol.name == name)
        }))
    }

    fn tick(&mut self, name: &str) -> Result<Option<RawTick>, Fault> {
        asked_with_the_state_free();
        Ok(fake(|fake| fake.ticks.get(name).copied()))
    }

    fn newest(
        &mut self,
        name: &str,
        period: Timeframe,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        if count == CLOCK_BARS {
            fake(|fake| fake.clock_reads += 1);
        }
        self.up_to(name, period, i64::MAX, count)
    }

    fn up_to(
        &mut self,
        name: &str,
        period: Timeframe,
        time: i64,
        count: usize,
    ) -> Result<Vec<RawBar>, Fault> {
        asked_with_the_state_free();
        if fake(|fake| std::mem::take(&mut fake.busy)) {
            return Err(Fault::Busy);
        }
        Ok(fake(|fake| {
            let held = fake
                .bars
                .get(&(name.to_owned(), period))
                .map_or(&[][..], Vec::as_slice);
            // As a terminal does, a time before the first bar answers that bar.
            let end = held.partition_point(|bar| bar.time <= time).max(1);
            held[end.saturating_sub(count)..end.min(held.len())].to_vec()
        }))
    }
}

fn connect(_path: &str) -> Result<Box<dyn Raw>, Fault> {
    fake(|fake| {
        fake.connects += 1;
        if fake.running {
            Ok(Box::new(Wire) as Box<dyn Raw>)
        } else {
            Err(Fault::NotRunning)
        }
    })
}

fn cache() -> Arc<MemoryCache> {
    Arc::new(MemoryCache::new(Arc::new(FixedClock::at(0))))
}

#[test]
fn metatrader_never_replays_an_uncertain_send_and_requires_acknowledgment() {
    use crate::store::{SharedStore, Store};
    use degenview_brokers::{Decimal, Side};
    use trading::{Failure, Order};

    fake(|fake| fake.running = true);
    let bridge = bridge(
        cache(),
        Settings {
            trading: true,
            ..on()
        },
    );
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let order = Order {
        symbol: "EURUSD.a".into(),
        side: Side::Sell,
        lots: Decimal::new(1, 2),
    };
    assert!(bridge.check().online);
    let first = bridge.preview_market_order(order.clone(), &store).unwrap();
    let second = bridge.preview_market_order(order.clone(), &store).unwrap();
    assert!(matches!(
        bridge.submit_reviewed_market_order(first, &store),
        Err(Failure::Unknown)
    ));
    assert!(bridge.check().online);
    assert!(matches!(
        bridge.submit_reviewed_market_order(second, &store),
        Err(Failure::Expired)
    ));
    let Err(Failure::Pending(pending)) = bridge.preview_market_order(order.clone(), &store) else {
        panic!("the uncertain send must block a new order");
    };
    assert_eq!(pending.symbol, "EURUSD.a");
    assert!(!pending.buy);
    assert_eq!(fake(|fake| fake.sends), 1);
    bridge.acknowledge_market_order(&store, &pending).unwrap();
    let reviewed = bridge.preview_market_order(order, &store).unwrap();
    bridge.configure(on());
    assert!(matches!(
        bridge.submit_reviewed_market_order(reviewed, &store),
        Err(Failure::Unavailable)
    ));
    assert_eq!(fake(|fake| fake.sends), 1);
}

fn on() -> Settings {
    Settings {
        enabled: true,
        ..Settings::default()
    }
}

fn bridge(cache: Arc<MemoryCache>, settings: Settings) -> Arc<Bridge> {
    bridge_on(cache, settings, Box::leak(Box::new(DiskCache::disabled())))
}

fn bridge_on(cache: Arc<MemoryCache>, settings: Settings, disk: &'static DiskCache) -> Arc<Bridge> {
    let bridge = Arc::new(Bridge::new(connect, cache, disk));
    ASKING.set(Arc::downgrade(&bridge));
    bridge.configure(settings);
    bridge
}

fn symbol(name: &str, path: &str) -> RawSymbol {
    RawSymbol {
        name: name.to_owned(),
        path: path.to_owned(),
        base: "EUR".to_owned(),
        currency: "USD".to_owned(),
        digits: 5,
        ..RawSymbol::default()
    }
}

fn utc(text: &str) -> i64 {
    text.parse::<jiff::Timestamp>().unwrap().as_second()
}

fn bar(time: i64) -> RawBar {
    RawBar {
        time,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        tick_volume: 10,
        real_volume: 0,
    }
}

/// A year of a currency pair's one-hour bars as a terminal on `clock` holds them.
fn year(clock: ServerClock) -> Vec<RawBar> {
    let new_york = degenview_data_core::zone_rules("America/New_York").unwrap();
    (0..52)
        .flat_map(|week| {
            let sunday = utc("2026-01-04T00:00:00Z") + week * 7 * 24 * HOUR_S;
            let offset = new_york.offset_ms((sunday + 21 * HOUR_S) * 1_000) / 1_000;
            let open = sunday + 17 * HOUR_S - offset;
            (0..5 * 24).map(move |hour| bar(clock.to_server(open + hour * HOUR_S)))
        })
        .collect()
}

/// A terminal with a currency pair, whose market is shut: no ticks at all.
fn running() {
    fake(|fake| {
        *fake = Fake {
            running: true,
            symbols: vec![
                symbol("EURUSD.r", "Forex\\Majors\\EURUSD.r"),
                symbol("US500", "Indices\\US500"),
            ],
            ..Fake::default()
        };
        fake.bars.insert(
            ("EURUSD.r".to_owned(), Timeframe::HOUR_1),
            year(ServerClock::EUROPE),
        );
        // Server noon on a summer day: 09:00 UTC on a European clock.
        fake.bars.insert(
            ("US500".to_owned(), Timeframe::HOUR_1),
            vec![
                bar(utc("2026-07-15T12:00:00Z")),
                bar(utc("2026-07-15T13:00:00Z")),
            ],
        );
    });
}

#[test]
fn with_the_market_shut_the_history_tells_the_clock_and_bars_move_to_utc() {
    running();
    let bridge = bridge(cache(), on());
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    assert_eq!(bars.len(), 2);
    assert_eq!(bars[0].open_time, utc("2026-07-15T09:00:00Z") * 1_000);
    assert_eq!(bars[0].close_time, bars[1].open_time - 1);
    assert_eq!(bars[0].volume, 10.0);
    let status = bridge.status();
    assert_eq!(status.clock, Some(ServerClock::EUROPE));
    assert!(status.checked && status.connected);
    assert_eq!(status.symbols, 2);
}

#[test]
fn a_chosen_clock_stands() {
    running();
    let bridge = bridge(
        cache(),
        Settings {
            clock: Some(ServerClock::UTC),
            ..on()
        },
    );
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    assert_eq!(bars[0].open_time, utc("2026-07-15T12:00:00Z") * 1_000);
}

#[test]
fn older_bars_end_where_the_history_does() {
    running();
    let bridge = bridge(cache(), on());
    let bars = bridge.newest("US500", Timeframe::HOUR_1, 1).unwrap();
    let older = bridge
        .before("US500", Timeframe::HOUR_1, bars[0].open_time, 100)
        .unwrap();
    assert_eq!(older.len(), 1);
    // The terminal answers its first bar again: that is nothing older.
    let none = bridge
        .before("US500", Timeframe::HOUR_1, older[0].open_time, 100)
        .unwrap();
    assert!(none.is_empty());
}

#[test]
fn nothing_is_read_until_it_is_turned_on() {
    running();
    let bridge = bridge(cache(), Settings::default());
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 1),
        Err(Error::Off)
    );
    assert_eq!(bridge.symbols(), Err(Error::Off));
    assert_eq!(fake(|fake| fake.connects), 0);
}

#[test]
fn what_was_learned_serves_with_the_terminal_closed() {
    running();
    let cache = cache();
    bridge(cache.clone(), on()).check();
    fake(|fake| fake.running = false);
    let next = bridge(cache, on());
    assert_eq!(next.symbols().unwrap().len(), 2);
    assert_eq!(next.status().clock, Some(ServerClock::EUROPE));
    assert_eq!(
        next.newest("US500", Timeframe::HOUR_1, 1),
        Err(Error::Closed)
    );
    assert_eq!(next.status().fault, Some(Fault::NotRunning));
}

#[test]
fn a_symbol_the_broker_does_not_list_is_unknown() {
    running();
    let bridge = bridge(cache(), on());
    assert_eq!(
        bridge.newest("NOPE", Timeframe::HOUR_1, 1),
        Err(Error::UnknownSymbol)
    );
}

#[test]
fn a_symbol_is_put_in_market_watch_once() {
    running();
    let bridge = bridge(cache(), on());
    for _ in 0..3 {
        bridge.newest("US500", Timeframe::HOUR_1, 1).unwrap();
    }
    assert!(bridge.watches("US500"));
    let selected = fake(|fake| fake.selected.clone());
    assert_eq!(selected.iter().filter(|name| *name == "US500").count(), 1);
}

#[test]
fn traded_volume_is_shown_where_there_is_some_and_asked_for() {
    running();
    fake(|fake| {
        let bars = fake
            .bars
            .get_mut(&("US500".to_owned(), Timeframe::HOUR_1))
            .unwrap();
        for bar in bars {
            bar.real_volume = 3;
        }
    });
    let traded = bridge(
        cache(),
        Settings {
            real_volume: true,
            ..on()
        },
    );
    assert_eq!(
        traded.newest("US500", Timeframe::HOUR_1, 1).unwrap()[0].volume,
        3.0
    );
    let changes = bridge(cache(), on());
    assert_eq!(
        changes.newest("US500", Timeframe::HOUR_1, 1).unwrap()[0].volume,
        10.0
    );
}

#[test]
fn stray_traded_counts_in_old_history_do_not_turn_a_currency_pair_over() {
    running();
    // A currency pair whose oldest bars carry a traded count and whose recent ones carry none.
    fake(|fake| {
        let bars = fake
            .bars
            .get_mut(&("EURUSD.r".to_owned(), Timeframe::HOUR_1))
            .unwrap();
        for bar in bars.iter_mut().take(1_000) {
            bar.real_volume = 4;
        }
    });
    let bridge = bridge(
        cache(),
        Settings {
            real_volume: true,
            ..on()
        },
    );
    let newest = bridge.newest("EURUSD.r", Timeframe::HOUR_1, 5_000).unwrap();
    assert!(newest.iter().all(|bar| bar.volume == 10.0));
    // The newest few bars after it settled keep it, and so does an older page of the same symbol.
    let latest = bridge.newest("EURUSD.r", Timeframe::HOUR_1, 2).unwrap();
    assert!(latest.iter().all(|bar| bar.volume == 10.0));
    let older = bridge
        .before(
            "EURUSD.r",
            Timeframe::HOUR_1,
            newest[3_000].open_time,
            1_000,
        )
        .unwrap();
    assert!(older.iter().all(|bar| bar.volume == 10.0));
}

#[test]
fn candles_that_stay_empty_are_a_symbol_without_history() {
    running();
    fake(|fake| {
        fake.bars.remove(&("US500".to_owned(), Timeframe::HOUR_1));
    });
    let bridge = bridge(cache(), on());
    // Just asked: the terminal may be about to hand them over.
    assert!(
        bridge
            .newest("US500", Timeframe::HOUR_1, 10)
            .unwrap()
            .is_empty()
    );
    // Empty for long: the broker has none.
    for since in lock(&bridge.state).empty.values_mut() {
        *since = Instant::now() - NO_HISTORY_AFTER * 2;
    }
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10),
        Err(Error::NoHistory)
    );
    // Once it has candles, the wait starts over.
    fake(|fake| {
        fake.bars.insert(
            ("US500".to_owned(), Timeframe::HOUR_1),
            vec![bar(utc("2026-07-15T12:00:00Z"))],
        );
    });
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        1
    );
    assert!(lock(&bridge.state).empty.is_empty());
}

#[test]
fn a_terminal_that_is_busy_is_waited_for_and_not_asked_again_at_once() {
    fake(|fake| {
        fake.running = true;
        fake.symbols = vec![symbol("EURUSD", "Forex\\EURUSD")];
    });
    let bridge = bridge(cache(), on());
    bridge.symbols().unwrap();
    let connects = fake(|fake| fake.connects);
    fake(|fake| fake.busy = true);
    assert_eq!(
        bridge.newest("EURUSD", Timeframe::WEEK_1, 5_000),
        Err(Error::Busy)
    );
    assert_eq!(fake(|fake| fake.connects), connects);
    assert_eq!(bridge.status().fault, Some(Fault::Busy));
    // The next question goes over a new connection.
    assert!(bridge.newest("EURUSD", Timeframe::WEEK_1, 5_000).is_ok());
    assert_eq!(fake(|fake| fake.connects), connects + 1);
}

#[test]
fn neither_a_search_nor_a_setting_waits_behind_a_question_in_flight() {
    fake(|fake| {
        fake.running = true;
        fake.symbols = vec![symbol("EURUSD", "Forex\\EURUSD")];
    });
    let bridge = bridge(cache(), on());
    bridge.symbols().unwrap();
    let connects = fake(|fake| fake.connects);
    {
        // Held as a question in flight holds it: either call deadlocks here if it waits.
        let _asking = lock(&bridge.wire);
        assert_eq!(bridge.symbols().unwrap().len(), 1);
        bridge.configure(Settings::default());
        bridge.configure(on());
    }
    // The connection the settings could not drop is not asked again.
    bridge.symbols().unwrap();
    assert_eq!(fake(|fake| fake.connects), connects + 1);
}

#[test]
fn a_known_clock_is_not_read_again_until_the_broker_is_another() {
    running();
    fake(|fake| fake.server = "One-Demo".to_owned());
    let kept = cache();
    bridge(kept.clone(), on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 1);
    // The next launch, on the same broker.
    bridge(kept.clone(), on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 1);
    fake(|fake| fake.server = "Two-Demo".to_owned());
    bridge(kept, on()).symbols().unwrap();
    assert_eq!(fake(|fake| fake.clock_reads), 2);
}

#[test]
fn kept_candles_are_the_brokers_own_and_only_where_asked_for() {
    running();
    fake(|fake| fake.server = "One-Demo".to_owned());
    let folder = std::env::temp_dir().join(format!("degenview-mt5-shelf-{}", std::process::id()));
    let disk: &'static DiskCache = Box::leak(Box::new(DiskCache::at(&folder)));
    let settings = |keep_candles| Settings {
        keep_candles,
        ..on()
    };
    let kept = cache();
    let candles = vec![Kline {
        open_time: 1_000,
        close_time: 1_999,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 10.0,
    }];

    let off = bridge_on(kept.clone(), settings(false), disk);
    off.symbols().unwrap();
    off.keep_candles("EURUSD", Timeframe::HOUR_1, &candles);
    assert_eq!(off.kept_candles("EURUSD", Timeframe::HOUR_1), None);

    let on_one = bridge_on(kept.clone(), settings(true), disk);
    on_one.symbols().unwrap();
    on_one.keep_candles("EURUSD", Timeframe::HOUR_1, &candles);
    // The next launch, with the terminal closed.
    fake(|fake| fake.running = false);
    let later = bridge_on(kept.clone(), settings(true), disk);
    assert_eq!(
        later.kept_candles("EURUSD", Timeframe::HOUR_1),
        Some(candles)
    );
    assert_eq!(later.kept_candles("EURUSD", Timeframe::DAY_1), None);
    // Another broker's prices for the same name are not these.
    fake(|fake| {
        fake.running = true;
        fake.server = "Two-Demo".to_owned();
    });
    let other = bridge_on(kept, settings(true), disk);
    other.symbols().unwrap();
    assert_eq!(other.kept_candles("EURUSD", Timeframe::HOUR_1), None);
    let _ = std::fs::remove_dir_all(folder);
}

#[test]
fn a_chart_with_no_candles_is_shown_its_newest_few_before_the_rest() {
    running();
    let bridge = bridge(cache(), on());
    let market = VenueSymbol::new(DataSource::MetaTrader, "EURUSD");
    let asked = RefCell::new(Vec::new());
    let open = |bridge: &Bridge, holds_none| {
        let (_, opening) = bridge
            .chart_candles(&market, Timeframe::HOUR_1, 5_000, holds_none, |count| {
                asked.borrow_mut().push(count);
                Ok(LiveCandles::default())
            })
            .unwrap();
        opening
    };
    assert_eq!(open(&bridge, true), Some(Opening::Newest));
    assert_eq!(open(&bridge, false), None);
    bridge.configure(Settings {
        newest_first: false,
        ..on()
    });
    assert_eq!(open(&bridge, true), None);
    assert_eq!(asked.into_inner(), [FIRST_LOOK, 5_000, 5_000]);
}

#[test]
fn a_terminal_cut_off_from_its_broker_is_not_read_as_a_market_that_stopped() {
    running();
    let bridge = bridge(cache(), on());
    let older = || {
        bridge.before(
            "US500",
            Timeframe::HOUR_1,
            utc("2026-07-15T10:00:00Z") * 1_000,
            10,
        )
    };
    bridge.tick("US500").unwrap();
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        2
    );
    fake(|fake| fake.offline = true);
    // Connected a moment ago is taken as still so; the next look after the hold finds it cut off.
    past_the_online_hold(&bridge);
    // What the market does now is not in it; what it held of the past is.
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10),
        Err(Error::Closed)
    );
    assert_eq!(bridge.tick("US500"), Err(Error::Closed));
    assert_eq!(bridge.status().fault, Some(Fault::Offline));
    assert!(!bridge.status().online);
    assert_eq!(older().unwrap().len(), 1);
    // Signed in again: it reads as before, without anything to clear by hand.
    fake(|fake| fake.offline = false);
    assert_eq!(
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap().len(),
        2
    );
    assert_eq!(bridge.status().fault, None);
    assert!(bridge.status().online);
}

/// Moves the last look at the connection back, as if `ONLINE_HOLDS` had passed.
fn past_the_online_hold(bridge: &Bridge) {
    let mut state = lock(&bridge.state);
    state.online_at = state
        .online_at
        .map(|at| at.checked_sub(ONLINE_HOLDS).unwrap_or(at));
}

#[test]
fn a_connection_found_good_is_not_asked_about_again_for_a_few_seconds() {
    running();
    let bridge = bridge(cache(), on());
    bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
    let asked = fake(|fake| fake.online_asked);
    for _ in 0..5 {
        bridge.newest("US500", Timeframe::HOUR_1, 10).unwrap();
        bridge.tick("US500").unwrap();
    }
    assert_eq!(fake(|fake| fake.online_asked), asked);
    past_the_online_hold(&bridge);
    bridge.tick("US500").unwrap();
    assert_eq!(fake(|fake| fake.online_asked), asked + 1);
    // Cut off, it is asked every time, so that signing in again shows at once.
    fake(|fake| fake.offline = true);
    past_the_online_hold(&bridge);
    assert_eq!(bridge.tick("US500"), Err(Error::Closed));
    fake(|fake| fake.offline = false);
    assert!(bridge.tick("US500").is_ok());
}
