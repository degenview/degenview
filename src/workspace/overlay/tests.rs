use super::*;
use crate::model::overlay::OverlayList;
use crate::workspace::test_support::candle;
use degenview_market_core::market::feed::SETTLED_POLL;
use std::sync::Mutex;

const HOUR: i64 = 3_600_000;

/// A provider that records what it is asked and answers from a table; jobs wait until the test
/// runs them, so a test can change the world between a request and its answer.
#[derive(Default)]
struct Fake {
    jobs: Mutex<Vec<Job>>,
    calls: Mutex<Vec<String>>,
    answers: Mutex<HashMap<String, Result<Vec<Kline>, ProviderError>>>,
    pages: Mutex<HashMap<String, Vec<Kline>>>,
}

impl Fake {
    fn answer(&self, symbol: &str, result: Result<Vec<Kline>, ProviderError>) {
        self.answers
            .lock()
            .unwrap()
            .insert(symbol.to_owned(), result);
    }

    fn run_jobs(&self) {
        let jobs: Vec<_> = self.jobs.lock().unwrap().drain(..).collect();
        for job in jobs {
            job();
        }
    }

    fn pending(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl OverlayBackend for Fake {
    fn submit(&self, _: DataSource, _: &str, job: Job) {
        self.jobs.lock().unwrap().push(job);
    }

    fn klines(
        &self,
        market: &degenview_market_core::VenueSymbol,
        _: Timeframe,
        _: u32,
    ) -> Result<LiveCandles, ProviderError> {
        let symbol = market.as_str();
        self.calls.lock().unwrap().push(format!("klines {symbol}"));
        self.answers
            .lock()
            .unwrap()
            .get(symbol)
            .cloned()
            .unwrap_or_else(|| Ok(vec![candle(10 * HOUR, 1.0), candle(11 * HOUR, 2.0)]))
            .map(LiveCandles::from)
    }

    fn page(
        &self,
        market: &degenview_market_core::VenueSymbol,
        _: Timeframe,
        end: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let symbol = market.as_str();
        self.calls
            .lock()
            .unwrap()
            .push(format!("page {symbol} {end}"));
        Ok(self
            .pages
            .lock()
            .unwrap()
            .get(symbol)
            .cloned()
            .unwrap_or_default())
    }
}

fn hub() -> (OverlayHub, Arc<Fake>) {
    let fake = Arc::new(Fake::default());
    (OverlayHub::with_backend(fake.clone()), fake)
}

fn market(symbol: &str) -> InstrumentId {
    InstrumentId::new(DataSource::Binance, symbol)
}

fn overlays(symbols: &[&str]) -> OverlayList {
    let main = market("BTCUSDT");
    let mut list = OverlayList::new();
    for symbol in symbols {
        list.add(&main, market(symbol), None);
    }
    list
}

/// One frame: the hub is told the chart's overlays, then polled. Jobs are not run.
fn frame(hub: &mut OverlayHub, chart: u64, list: &OverlayList, now: Instant) {
    hub.sync_chart(chart, list, Timeframe::HOUR_1, Some(10 * HOUR));
    hub.poll(&egui::Context::default(), now);
}

#[test]
fn one_market_on_two_charts_is_fetched_once() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    frame(&mut hub, 1, &list, now);
    frame(&mut hub, 2, &list, now);
    assert_eq!(hub.series_count(), 1);
    assert_eq!(fake.pending(), 1);
    fake.run_jobs();
    assert_eq!(fake.calls(), ["klines ETHUSDT"]);
}

#[test]
fn a_market_is_dropped_when_its_last_holder_goes_and_a_pending_job_does_nothing() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    frame(&mut hub, 1, &list, now);
    frame(&mut hub, 2, &list, now);
    hub.forget_chart(1);
    assert_eq!(hub.series_count(), 1, "chart 2 still holds it");
    hub.forget_chart(2);
    assert_eq!(hub.series_count(), 0);
    // The request was queued before the overlay was removed: it must not reach the provider.
    fake.run_jobs();
    assert!(fake.calls().is_empty(), "{:?}", fake.calls());
}

#[test]
fn removing_an_overlay_while_its_request_is_in_flight_is_safe() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT", "SOLUSDT"]), now);
    // The user removes ETH before the answers arrive.
    frame(&mut hub, 1, &overlays(&["SOLUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(hub.series_count(), 1);
    assert!(hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).is_none());
    assert_eq!(
        hub.feed(&market("SOLUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .status,
        OverlayStatus::Ready
    );
}

/// An overlay of a source that answers a window of its latest candles keeps the ones the window
/// has left, and starts again when an answer does not join them.
#[test]
fn a_refresh_adds_to_an_overlays_candles_and_a_gap_starts_them_again() {
    let (mut hub, fake) = hub();
    let mut list = OverlayList::new();
    let bitcoin = InstrumentId::new(DataSource::CoinGecko, "bitcoin");
    list.add(&market("BTCUSDT"), bitcoin.clone(), None);
    let mut now = Instant::now();
    let mut refresh = |hours: [i64; 2]| {
        fake.answer(
            &bitcoin.symbol,
            Ok(hours.map(|hour| candle(hour * HOUR, 1.0)).to_vec()),
        );
        frame(&mut hub, 1, &list, now);
        fake.run_jobs();
        hub.poll(&egui::Context::default(), now);
        now += refresh_after(DataSource::CoinGecko, "X", 1, false, None);
        hub.feed(&bitcoin, Timeframe::HOUR_1)
            .unwrap()
            .candles
            .iter()
            .map(|bar| bar.open_time / HOUR)
            .collect::<Vec<_>>()
    };
    assert_eq!(refresh([10, 11]), [10, 11]);
    assert_eq!(refresh([11, 12]), [10, 11, 12]);
    assert_eq!(refresh([20, 21]), [20, 21]);
}

#[test]
fn a_market_that_stays_keeps_its_candles_when_the_chart_changes() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .candles
            .len(),
        2
    );
    // Adding a second overlay re-syncs the chart; ETH must not be refetched from nothing.
    frame(&mut hub, 1, &overlays(&["ETHUSDT", "SOLUSDT"]), now);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .candles
            .len(),
        2
    );
}

#[test]
fn only_a_few_requests_run_at_once_and_the_rest_wait_their_turn() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let symbols: Vec<String> = (0..10).map(|n| format!("S{n}USDT")).collect();
    let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
    let list = overlays(&refs);
    frame(&mut hub, 1, &list, now);
    assert_eq!(fake.pending(), MAX_IN_FLIGHT);
    let queued = symbols
        .iter()
        .filter(|s| {
            hub.feed(&market(s), Timeframe::HOUR_1).unwrap().status == OverlayStatus::Queued
        })
        .count();
    assert_eq!(queued, 10 - MAX_IN_FLIGHT);
    // Answers free the slots; the next frame starts the next ones. Nothing is dropped.
    for _ in 0..5 {
        fake.run_jobs();
        frame(&mut hub, 1, &list, now);
    }
    assert!(
        symbols.iter().all(
            |s| hub.feed(&market(s), Timeframe::HOUR_1).unwrap().status == OverlayStatus::Ready
        )
    );
    assert_eq!(hub.series_count(), 10);
}

#[test]
fn hidden_overlays_are_not_fetched_until_shown() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let mut list = overlays(&["ETHUSDT"]);
    let id = list.as_slice()[0].id;
    list.set_visible(id, false);
    frame(&mut hub, 1, &list, now);
    assert_eq!(fake.pending(), 0);
    assert!(hub.streamed(DataSource::Binance.into()).next().is_none());
    list.set_visible(id, true);
    frame(&mut hub, 1, &list, now);
    assert_eq!(fake.pending(), 1);
    assert_eq!(
        hub.streamed(DataSource::Binance.into()).collect::<Vec<_>>(),
        [(
            Timeframe::HOUR_1,
            VenueSymbol::new(DataSource::Binance, "ETHUSDT")
        )]
    );
}

#[test]
fn one_failing_market_does_not_touch_the_others_and_is_retried_later() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    fake.answer(
        "BADUSDT",
        Err(ProviderError::refused(
            degenview_market_core::DataSource::Binance,
            "no such market",
        )),
    );
    let list = overlays(&["BADUSDT", "ETHUSDT"]);
    frame(&mut hub, 1, &list, now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(
        hub.feed(&market("BADUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .status,
        OverlayStatus::Error("Binance error: no such market".into())
    );
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .status,
        OverlayStatus::Ready
    );

    // Not hammered: nothing before the back-off passes.
    hub.poll(&egui::Context::default(), now + Duration::from_secs(6));
    assert!(fake.calls().iter().filter(|c| c.contains("BAD")).count() == 1);
    // After it, the failing market is asked again.
    fake.answer("BADUSDT", Ok(vec![candle(10 * HOUR, 3.0)]));
    let later = now + RETRY_AFTER + Duration::from_secs(1);
    hub.poll(&egui::Context::default(), later);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), later);
    assert_eq!(
        hub.feed(&market("BADUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .status,
        OverlayStatus::Ready
    );
}

#[test]
fn a_market_the_source_cannot_chart_at_this_timeframe_is_blocked_and_not_asked_again() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    fake.answer(
        "ETHUSDT",
        Err(ProviderError::unsupported(
            DataSource::Binance,
            Timeframe::HOUR_1,
        )),
    );
    frame(&mut hub, 1, &overlays(&["ETHUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .status,
        OverlayStatus::Blocked("Binance has no 1h history".into())
    );

    // Neither the back-off of an error nor the refresh period asks again.
    for wait in [6, 30, 600] {
        hub.poll(&egui::Context::default(), now + Duration::from_secs(wait));
    }
    assert_eq!(fake.pending(), 0);
    assert_eq!(fake.calls(), ["klines ETHUSDT"]);

    // Another timeframe is another question.
    fake.answer("ETHUSDT", Ok(vec![candle(10 * HOUR, 3.0)]));
    let later = now + Duration::from_secs(601);
    hub.sync_chart(
        1,
        &overlays(&["ETHUSDT"]),
        Timeframe::DAY_1,
        Some(10 * HOUR),
    );
    hub.poll(&egui::Context::default(), later);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), later);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::DAY_1)
            .unwrap()
            .status,
        OverlayStatus::Ready
    );
}

#[test]
fn a_compared_stock_is_asked_less_often_while_the_market_is_shut() {
    assert_eq!(
        refresh_after(DataSource::Alpaca, "X", 1, false, None),
        MIN_REFRESH
    );
    assert_eq!(
        refresh_after(DataSource::Alpaca, "X", 1, true, None),
        SETTLED_POLL
    );
}

#[test]
fn refreshing_slows_down_as_more_markets_are_active() {
    assert_eq!(
        refresh_after(DataSource::Binance, "X", 1, false, None),
        Duration::from_secs(5)
    );
    assert_eq!(
        refresh_after(DataSource::Binance, "X", 100, false, None),
        Duration::from_secs(25)
    );
    assert_eq!(
        refresh_after(DataSource::Binance, "X", 1_000, false, None),
        Duration::from_secs(250)
    );
    assert_eq!(
        refresh_after(DataSource::CoinGecko, "X", 1, false, None),
        Duration::from_secs(15)
    );
    assert_eq!(
        refresh_after(DataSource::Kraken, "X", 1, false, None),
        Duration::from_secs(15)
    );
}

#[test]
fn the_sources_an_overlay_asks_less_often_are_the_ones_whose_host_keeps_a_schedule() {
    // The three that were listed by hand before it was read from the venues, and Tiingo, the
    // crypto market caps and Deriv; and Hyperliquid, whose requests are weighed, while no socket delivers.
    let slow = [
        DataSource::Hyperliquid,
        DataSource::Kraken,
        DataSource::CoinGecko,
        DataSource::DexScreener,
        DataSource::Tiingo,
        DataSource::CryptoCap,
        DataSource::Deriv,
    ];
    for source in DataSource::ALL {
        let is_slow = slow.contains(&source);
        assert_eq!(
            refresh_after(source, "X", 1, false, None),
            if is_slow {
                SLOW_MIN_REFRESH
            } else {
                MIN_REFRESH
            },
            "{source:?}"
        );
        assert_eq!(
            retry_after(source, "X"),
            if is_slow {
                SLOW_RETRY_AFTER
            } else {
                RETRY_AFTER
            },
            "{source:?}"
        );
    }
}

#[test]
fn a_market_is_refreshed_only_after_its_interval() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    frame(&mut hub, 1, &list, now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    hub.poll(&egui::Context::default(), now + Duration::from_secs(2));
    assert_eq!(fake.pending(), 0);
    hub.poll(&egui::Context::default(), now + Duration::from_secs(6));
    assert_eq!(fake.pending(), 1);
}

#[test]
fn a_new_timeframe_discards_the_candles_and_a_late_answer_for_the_old_one() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    frame(&mut hub, 1, &list, now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .candles
            .len(),
        2
    );

    // Switch to daily while a refresh is queued for hourly.
    let later = now + Duration::from_secs(10);
    hub.poll(&egui::Context::default(), later);
    assert_eq!(fake.pending(), 1);
    hub.sync_chart(1, &list, Timeframe::DAY_1, Some(10 * HOUR));
    hub.poll(&egui::Context::default(), later);
    let feed = hub.feed(&market("ETHUSDT"), Timeframe::DAY_1).unwrap();
    assert!(feed.candles.is_empty());
    assert_eq!(
        feed.status,
        OverlayStatus::Loading,
        "the daily request was started"
    );
    fake.run_jobs();
    // Only the daily request reached the provider; the stale hourly job did nothing.
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|c| *c == "klines ETHUSDT")
            .count(),
        2
    );
    hub.poll(&egui::Context::default(), later);
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::DAY_1)
            .unwrap()
            .status,
        OverlayStatus::Ready
    );
}

#[test]
fn an_overlay_spelled_any_way_the_source_takes_streams_and_takes_the_bar_by_its_canonical_name() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let main = InstrumentId::new(DataSource::Okx, "ETH-USDT");
    let alias = InstrumentId::new(DataSource::Okx, "btc");
    let mut list = OverlayList::new();
    list.add(&main, alias.clone(), None);
    frame(&mut hub, 1, &list, now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);

    // The feed streams and names the market as OKX does.
    assert_eq!(
        hub.streamed(DataSource::Okx.into()).collect::<Vec<_>>(),
        [(
            Timeframe::HOUR_1,
            VenueSymbol::new(DataSource::Okx, "BTC-USDT")
        )]
    );
    hub.apply_live(
        DataSource::Okx.into(),
        Timeframe::HOUR_1,
        "BTC-USDT",
        &candle(11 * HOUR, 5.0),
        now,
    );
    assert_eq!(
        hub.feed(&alias, Timeframe::HOUR_1)
            .unwrap()
            .candles
            .last()
            .unwrap()
            .close,
        5.0
    );
}

#[test]
fn a_live_candle_updates_every_holder_of_the_symbol_and_nothing_else() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT", "SOLUSDT"]), now);
    frame(&mut hub, 2, &overlays(&["ETHUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    let before = hub.version();
    let sol_before = hub.feed(&market("SOLUSDT"), Timeframe::HOUR_1).unwrap();

    // The forming bar is replaced; a new bar is appended.
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &candle(11 * HOUR, 5.0),
        now,
    );
    let eth = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    assert_eq!(eth.candles.last().unwrap().close, 5.0);
    assert_eq!(eth.candles.len(), 2);
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ethusdt",
        &candle(12 * HOUR, 6.0),
        now,
    );
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .candles
            .len(),
        3
    );
    assert!(hub.version() > before);

    let sol_after = hub.feed(&market("SOLUSDT"), Timeframe::HOUR_1).unwrap();
    assert_eq!(sol_after.revision, sol_before.revision);
    // A bar older than the newest is ignored.
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &candle(5 * HOUR, 9.0),
        now,
    );
    assert_eq!(
        hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
            .unwrap()
            .candles
            .len(),
        3
    );
}

/// A hub holding ETHUSDT's first answer, with a refresh in flight that answers an older forming
/// bar. Returns the time the refresh began.
fn refreshing_hub() -> (OverlayHub, Arc<Fake>, Instant) {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    fake.answer(
        "ETHUSDT",
        Ok(vec![candle(10 * HOUR, 1.0), candle(11 * HOUR, 2.0)]),
    );
    let begun = now + Duration::from_secs(6);
    hub.poll(&egui::Context::default(), begun);
    assert_eq!(fake.pending(), 1, "the refresh is out");
    (hub, fake, begun)
}

fn last_close(hub: &OverlayHub) -> f64 {
    hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1)
        .unwrap()
        .candles
        .last()
        .unwrap()
        .close
}

#[test]
fn a_refresh_does_not_undo_a_live_candle_that_arrived_while_it_was_out() {
    let (mut hub, fake, begun) = refreshing_hub();
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &candle(11 * HOUR, 7.5),
        begun + Duration::from_secs(1),
    );
    fake.run_jobs();
    hub.poll(&egui::Context::default(), begun + Duration::from_secs(2));
    assert_eq!(last_close(&hub), 7.5);
}

#[test]
fn a_refresh_updates_the_forming_bar_once_the_socket_went_quiet() {
    let (mut hub, fake, begun) = refreshing_hub();
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &candle(11 * HOUR, 7.5),
        begun - Duration::from_secs(3),
    );
    fake.run_jobs();
    hub.poll(&egui::Context::default(), begun + Duration::from_secs(2));
    assert_eq!(last_close(&hub), 2.0);
}

#[test]
fn history_is_paged_back_toward_the_charts_own_oldest_candle_and_stops() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    // The chart holds candles from hour 2; the overlay's first is hour 10.
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(2 * HOUR));
    hub.poll(&egui::Context::default(), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(2 * HOUR));
    fake.pages.lock().unwrap().insert(
        "ETHUSDT".into(),
        (2..10).map(|n| candle(n * HOUR, 1.0)).collect(),
    );
    hub.poll(&egui::Context::default(), now);
    assert_eq!(fake.pending(), 1);
    let revision = hub
        .feed(&market("ETHUSDT"), Timeframe::HOUR_1)
        .unwrap()
        .revision;
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    let feed = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    assert_eq!(feed.candles.first().unwrap().open_time, 2 * HOUR);
    assert!(feed.revision > revision);
    assert!(
        fake.calls()
            .contains(&format!("page ETHUSDT {}", 10 * HOUR))
    );
    // It reaches the chart's oldest candle: no more pages are asked for.
    hub.poll(&egui::Context::default(), now);
    assert_eq!(fake.pending(), 0);
}

#[test]
fn a_market_with_no_older_history_stops_asking() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(0));
    hub.poll(&egui::Context::default(), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    hub.poll(&egui::Context::default(), now);
    fake.run_jobs(); // the page: empty, so the provider has nothing older
    hub.poll(&egui::Context::default(), now);
    hub.poll(&egui::Context::default(), now);
    assert_eq!(fake.pending(), 0);
    assert_eq!(
        fake.calls()
            .iter()
            .filter(|c| c.starts_with("page"))
            .count(),
        1
    );
}

#[test]
fn telling_the_hub_the_same_overlays_again_changes_nothing() {
    let (mut hub, _fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT", "SOLUSDT"]);
    frame(&mut hub, 1, &list, now);
    let version = hub.version();
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(10 * HOUR));
    assert_eq!(hub.version(), version);
}

#[test]
fn hundreds_of_markets_are_held_without_a_cap() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let symbols: Vec<String> = (0..300).map(|n| format!("S{n}USDT")).collect();
    let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
    let list = overlays(&refs);
    frame(&mut hub, 1, &list, now);
    assert_eq!(hub.series_count(), 300);
    assert_eq!(fake.pending(), MAX_IN_FLIGHT);
    hub.forget_chart(1);
    assert_eq!(hub.series_count(), 0);
}

#[test]
fn a_live_kline_of_a_finer_length_is_folded_into_each_holders_candles() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT"]), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    // Binance has no three-hour candle: it is built from the hourly klines.
    let three_hours = Timeframe::parse("3h").unwrap();
    hub.sync_chart(1, &overlays(&["ETHUSDT"]), three_hours, Some(10 * HOUR));
    hub.poll(&egui::Context::default(), now);
    fake.answer("ETHUSDT", Ok(vec![candle(10 * HOUR, 1.0)]));
    hub.poll(&egui::Context::default(), now + Duration::from_secs(1));
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now + Duration::from_secs(2));

    // The 12:00 three-hour candle takes the hourly klines at 12:00 and 13:00, counted once each.
    let live = |open: i64, close: f64, volume: f64| Kline {
        volume,
        ..candle(open, close)
    };
    let when = now + Duration::from_secs(3);
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &live(12 * HOUR, 5.0, 1.0),
        when,
    );
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &live(12 * HOUR, 6.0, 2.0),
        when,
    );
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &live(13 * HOUR, 7.0, 4.0),
        when,
    );
    let eth = hub.feed(&market("ETHUSDT"), three_hours).unwrap();
    let forming = eth.candles.last().unwrap();
    assert_eq!(forming.open_time, 12 * HOUR);
    assert_eq!((forming.close, forming.volume), (7.0, 6.0));
}

#[test]
fn charts_on_different_timeframes_hold_their_own_candles_of_a_market() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(10 * HOUR));
    hub.sync_chart(2, &list, Timeframe::DAY_1, Some(10 * HOUR));
    hub.poll(&egui::Context::default(), now);
    assert_eq!(hub.series_count(), 2);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);

    // A one-hour candle of the socket is not a daily chart's.
    hub.apply_live(
        DataSource::Binance.into(),
        Timeframe::HOUR_1,
        "ETHUSDT",
        &candle(12 * HOUR, 6.0),
        now,
    );
    let hourly = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    let daily = hub.feed(&market("ETHUSDT"), Timeframe::DAY_1).unwrap();
    assert_eq!(hourly.candles.last().unwrap().close, 6.0);
    assert_ne!(daily.candles.last().unwrap().close, 6.0);

    // A chart leaving a timeframe drops what only it held.
    hub.sync_chart(2, &list, Timeframe::HOUR_1, Some(10 * HOUR));
    assert_eq!(hub.series_count(), 1);
}

#[test]
fn a_formula_is_asked_as_often_as_its_markets_can_be() {
    let formula = DataSource::Formula;
    let plain = "BINANCE:ETHUSDT/BINANCE:BTCUSDT";
    let two_paced = "KRAKEN:BTC/USD/KRAKEN:ETH/USD";
    assert_eq!(refresh_after(formula, plain, 1, false, None), MIN_REFRESH);
    assert_eq!(retry_after(formula, plain), RETRY_AFTER);
    // One request for each market, so twice the wait of a chart of one of them.
    assert_eq!(
        refresh_after(formula, two_paced, 1, false, None),
        SLOW_MIN_REFRESH * 2
    );
    assert_eq!(retry_after(formula, two_paced), SLOW_RETRY_AFTER);
}

/// A hub whose ETHUSDT overlay holds its first answer and has a page of older candles out.
fn paging_hub() -> (OverlayHub, Arc<Fake>, Instant) {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    let list = overlays(&["ETHUSDT"]);
    hub.sync_chart(1, &list, Timeframe::HOUR_1, Some(2 * HOUR));
    hub.poll(&egui::Context::default(), now);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    fake.pages.lock().unwrap().insert(
        "ETHUSDT".into(),
        (2..10).map(|n| candle(n * HOUR, 1.0)).collect(),
    );
    hub.poll(&egui::Context::default(), now);
    (hub, fake, now)
}

fn hours(hub: &OverlayHub) -> Vec<i64> {
    let feed = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    feed.candles
        .iter()
        .map(|bar| bar.open_time / HOUR)
        .collect()
}

#[test]
fn a_page_asked_on_another_feed_is_not_put_before_the_candles() {
    let (mut hub, fake, now) = paging_hub();
    for series in hub.series.values_mut() {
        series.load.page_is_of_another_feed();
    }
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(hours(&hub), [10, 11]);
}

/// A market that still wants older history is refreshed all the same, not asked for pages that
/// its feed rules out.
#[test]
fn an_overlay_still_paging_is_refreshed_after_the_feed_moved() {
    let (mut hub, fake, now) = paging_hub();
    for series in hub.series.values_mut() {
        series.load.page_is_of_another_feed();
        series.load.hold_another_feed();
    }
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    let later = now + refresh_after(DataSource::Binance, "ETHUSDT", 1, false, None);
    fake.answer("ETHUSDT", Ok(vec![candle(11 * HOUR, 3.0)]));
    hub.poll(&egui::Context::default(), later);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), later);
    assert_eq!(hours(&hub), [11]);
}

#[test]
fn an_overlay_of_another_feed_keeps_nothing_of_the_one_held() {
    let (mut hub, fake, now) = paging_hub();
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(hours(&hub).first(), Some(&2));
    for series in hub.series.values_mut() {
        series.load.hold_another_feed();
    }
    // No page is asked while the candles held are of a feed no longer served.
    hub.poll(&egui::Context::default(), now);
    assert_eq!(fake.pending(), 0);
    let later = now + refresh_after(DataSource::Binance, "ETHUSDT", 1, false, None);
    fake.answer("ETHUSDT", Ok(vec![candle(11 * HOUR, 3.0)]));
    hub.poll(&egui::Context::default(), later);
    fake.run_jobs();
    hub.poll(&egui::Context::default(), later);
    assert_eq!(hours(&hub), [11]);
}

/// Another broker clock makes every bar read from MetaTrader wrong: none of them stays beside the
/// new ones, as on a chart.
#[test]
fn an_overlay_whose_past_was_rewritten_keeps_none_of_it() {
    let (mut hub, fake, now) = paging_hub();
    fake.run_jobs();
    hub.poll(&egui::Context::default(), now);
    assert_eq!(hours(&hub).first(), Some(&2));
    let later = now + refresh_after(DataSource::Binance, "ETHUSDT", 1, false, None);
    fake.answer("ETHUSDT", Ok(vec![candle(11 * HOUR, 3.0)]));
    hub.poll(&egui::Context::default(), later);
    for series in hub.series.values_mut() {
        let (any, restated) = (1, 1);
        series
            .load
            .set_asked_version(crate::service::custom::changes::Version { any, restated });
    }
    fake.run_jobs();
    hub.poll(&egui::Context::default(), later);
    assert_eq!(hours(&hub), [11]);
}

/// The worker that had a compared market's request ends without an answer.
#[test]
fn a_lost_request_is_an_error_asked_again_after_the_back_off() {
    let (mut hub, fake) = hub();
    let now = Instant::now();
    frame(&mut hub, 1, &overlays(&["ETHUSDT"]), now);
    fake.jobs.lock().unwrap().clear();
    hub.poll(&egui::Context::default(), now);
    let feed = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    assert!(matches!(feed.status, OverlayStatus::Error(_)));
    assert_eq!((hub.in_flight(), fake.pending()), (0, 0), "not at once");
    hub.poll(&egui::Context::default(), now + RETRY_AFTER);
    assert_eq!(fake.pending(), 1);
}

#[test]
fn a_lost_page_leaves_the_candles_and_is_asked_again_later() {
    let (mut hub, fake, now) = paging_hub();
    assert_eq!(fake.pending(), 1);
    fake.jobs.lock().unwrap().clear();
    hub.poll(&egui::Context::default(), now);
    let feed = hub.feed(&market("ETHUSDT"), Timeframe::HOUR_1).unwrap();
    assert_eq!(feed.status, OverlayStatus::Ready);
    assert_eq!((hours(&hub), fake.pending()), (vec![10, 11], 0));
    hub.poll(
        &egui::Context::default(),
        now + market::history::RETRY_AFTER,
    );
    assert_eq!(fake.pending(), 1);
}

/// An answer wakes the window its request was made in and the main one. A job nobody waits for any
/// more wakes none.
#[test]
fn an_answer_wakes_the_window_that_asked_and_a_dropped_request_wakes_none() {
    use crate::host::testing::{asked, frame as window_frame, rest, second, two_windows};
    let ctx = two_windows();
    let (hub, fake) = hub();
    let hub = std::cell::RefCell::new(hub);
    let now = Instant::now();
    let ask = |chart: u64, symbol: &str| {
        window_frame(&ctx, second(), true, |ctx| {
            let mut hub = hub.borrow_mut();
            hub.sync_chart(
                chart,
                &overlays(&[symbol]),
                Timeframe::HOUR_1,
                Some(10 * HOUR),
            );
            hub.poll(ctx, now);
        });
        rest(&ctx, true);
    };
    ask(1, "ETHUSDT");
    fake.run_jobs();
    assert_eq!(asked(&ctx), [true, true]);

    rest(&ctx, true);
    ask(2, "SOLUSDT");
    hub.borrow_mut().forget_chart(2);
    assert_eq!(fake.pending(), 1);
    fake.run_jobs();
    assert_eq!(asked(&ctx), [false, false]);
}
