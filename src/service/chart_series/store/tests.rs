use super::*;
use degenview_market::error::ProviderError;
use degenview_market_core::DataSource;
use std::cell::Cell;

const HOUR: i64 = 3_600_000;
/// Far enough past every candle made here that all of them are closed.
const NOW: i64 = 1_000_000 * HOUR;

fn key() -> Key {
    (
        VenueSymbol::new(DataSource::Binance, "BTCUSDT"),
        Timeframe::HOUR_1,
    )
}

fn candle(hour: i64) -> Kline {
    Kline {
        open_time: hour * HOUR,
        close_time: (hour + 1) * HOUR - 1,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 1.0,
    }
}

fn hours(from: i64, to: i64) -> Vec<Kline> {
    (from..to).map(candle).collect()
}

fn opens(candles: &[Kline]) -> Vec<i64> {
    candles.iter().map(|c| c.open_time / HOUR).collect()
}

/// A venue holding the hours `0..newest`: it answers like one, the newest `max` before `end`.
fn venue(newest: i64, calls: &Cell<u32>, end: i64) -> Result<Vec<Kline>, ProviderError> {
    calls.set(calls.get() + 1);
    let top = (end / HOUR).min(newest);
    Ok(hours((top - PAGE as i64).max(0), top))
}

fn ask(
    store: &Mutex<Store>,
    newest: i64,
    end_hour: i64,
    cap: usize,
    calls: &Cell<u32>,
) -> Vec<Kline> {
    let end = end_hour * HOUR;
    serve(store, Some(&key()), Version::default, end, cap, NOW, || {
        venue(newest, calls, end)
    })
    .parts()
    .0
    .unwrap()
}

impl Served {
    /// The answer, and whether the venue was asked for it.
    fn parts(self) -> (Result<Vec<Kline>, ProviderError>, bool) {
        match self {
            Served::Held(candles) => (Ok(candles), false),
            Served::Asked(result) => (result, true),
        }
    }
}

#[test]
fn a_page_asked_twice_is_downloaded_once() {
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    assert_eq!(ask(&store, 5_000, 3_000, 10_000, &calls).len(), PAGE);
    assert_eq!(calls.get(), 1);
    let again = ask(&store, 5_000, 3_000, 10_000, &calls);
    assert_eq!(calls.get(), 1);
    assert_eq!(opens(&again), (2_000..3_000).collect::<Vec<_>>());
}

#[test]
fn older_pages_are_still_kept_when_the_newest_window_has_slid_forward() {
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    let mut store_ref = lock(&store);
    store_ref.record_newest(&key(), Version::default(), hours(4_500, 5_000), NOW);
    drop(store_ref);
    // The chart pages back to hour 3,500 by asking where its oldest candle is.
    ask(&store, 5_000, 4_500, 10_000, &calls);
    ask(&store, 5_000, 3_500, 10_000, &calls);
    assert_eq!(calls.get(), 2);
    // Later the newest window is five bars on; its own start is no longer where the page ended.
    lock(&store).record_newest(&key(), Version::default(), hours(4_505, 5_005), NOW);
    let kept = ask(&store, 5_005, 4_505, 10_000, &calls);
    assert_eq!(calls.get(), 2);
    assert_eq!(kept.last().map(|c| c.open_time / HOUR), Some(4_504));
    assert_eq!(kept.len(), 2_005);
}

#[test]
fn a_newest_window_that_leaves_a_gap_does_not_vouch_for_the_hours_between() {
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    lock(&store).record_newest(&key(), Version::default(), hours(1_000, 1_500), NOW);
    lock(&store).record_newest(&key(), Version::default(), hours(2_000, 2_500), NOW);
    // Hours 1,500..2,000 were never seen: a page ending at 1,900 is a miss.
    let page = ask(&store, 5_000, 1_900, 10_000, &calls);
    assert_eq!(calls.get(), 1);
    assert_eq!(page.len(), PAGE);
    // The second window's own range is a page short, and 1,900..2,000 is still unseen.
    ask(&store, 5_000, 2_400, 10_000, &calls);
    assert_eq!(calls.get(), 2);
    // Now they are all one range.
    ask(&store, 5_000, 1_950, 10_000, &calls);
    assert_eq!(calls.get(), 2);
}

#[test]
fn the_forming_candle_is_never_kept() {
    let mut store = Store::default();
    let now = 2_000 * HOUR + HOUR / 2;
    store.record_newest(&key(), Version::default(), hours(1_000, 2_001), now);
    let range = store.series[&key()].ranges[0];
    assert_eq!((range.lo, range.hi), (1_000 * HOUR, 2_000 * HOUR));
    assert_eq!(store.series[&key()].candles.len(), 1_000);
    assert_eq!(store.held, 1_000);
}

#[test]
fn errors_and_short_pages_do_not_say_where_history_starts() {
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    let failed = serve(
        &store,
        Some(&key()),
        Version::default,
        100 * HOUR,
        10,
        NOW,
        || Err(ProviderError::interrupted(DataSource::Binance)),
    )
    .parts();
    assert!(failed.0.is_err());
    assert!(lock(&store).series.is_empty());
    // A venue that caps its page short of the start is not at the start.
    let short = |calls: &Cell<u32>| {
        serve(
            &store,
            Some(&key()),
            Version::default,
            100 * HOUR,
            10,
            NOW,
            || {
                calls.set(calls.get() + 1);
                Ok(hours(90, 100))
            },
        )
        .parts()
    };
    short(&calls).0.unwrap();
    short(&calls).0.unwrap();
    assert_eq!(calls.get(), 2);
    // An empty answer is the start: it is served, empty, without asking again.
    let empty = |calls: &Cell<u32>, end: i64| {
        serve(
            &store,
            Some(&key()),
            Version::default,
            end * HOUR,
            10,
            NOW,
            || {
                calls.set(calls.get() + 1);
                Ok(Vec::new())
            },
        )
        .parts()
        .0
        .unwrap()
    };
    assert!(empty(&calls, 50).is_empty());
    assert!(empty(&calls, 50).is_empty());
    assert_eq!(calls.get(), 3);
}

#[test]
fn the_start_of_history_serves_what_is_held_even_when_it_is_short() {
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    ask(&store, 300, 300, 10_000, &calls);
    ask(&store, 300, 0, 10_000, &calls);
    let before = calls.get();
    let page = ask(&store, 300, 200, 10_000, &calls);
    assert_eq!(calls.get(), before);
    assert_eq!(opens(&page), (0..200).collect::<Vec<_>>());
}

#[test]
fn markets_that_must_not_be_kept_bypass_the_store() {
    use super::super::store_key;
    // Nor a terminal's history, a line that cannot page, or a formula with a leg that is one.
    for (source, symbol) in [
        (DataSource::Yahoo, "x"),
        (DataSource::Tiingo, "x"),
        (DataSource::Custom, "x"),
        (DataSource::MetaTrader, "x"),
        (DataSource::Polymarket, "x"),
        (DataSource::CoinGecko, "x"),
        (DataSource::Formula, "BINANCE:BTCUSDT/YAHOO:AAPL"),
    ] {
        assert!(
            store_key(&VenueSymbol::new(source, symbol), Timeframe::HOUR_1).is_none(),
            "{source:?}"
        );
    }
    assert!(
        store_key(
            &VenueSymbol::new(DataSource::Formula, "BINANCE:BTCUSDT/BINANCE:ETHUSDT"),
            Timeframe::HOUR_1
        )
        .is_some()
    );
    assert!(
        store_key(
            &VenueSymbol::new(DataSource::Binance, "BTCUSDT"),
            Timeframe::HOUR_1
        )
        .is_some()
    );
    let store: Mutex<Store> = Mutex::default();
    let calls = Cell::new(0);
    for _ in 0..2 {
        serve(
            &store,
            None,
            Version::default,
            3_000 * HOUR,
            10,
            NOW,
            || venue(5_000, &calls, 3_000 * HOUR),
        )
        .parts()
        .0
        .unwrap();
    }
    assert_eq!(calls.get(), 2);
}

#[test]
fn the_series_used_longest_ago_goes_when_too_much_is_held() {
    let mut store = Store::default();
    let version = Version::default();
    let other = |n: i64| {
        (
            VenueSymbol::new(DataSource::Binance, &format!("S{n}")),
            Timeframe::HOUR_1,
        )
    };
    for n in 0..3 {
        store.record_newest(&other(n), version, hours(0, 100_000), NOW);
    }
    assert_eq!(store.series.len(), 3);
    assert!(
        store
            .held_page(&other(0), version, 99_999 * HOUR, 5, NOW)
            .is_some()
    );
    store.record_newest(&other(3), version, hours(0, 100_000), NOW);
    assert!(store.held <= MAX_HELD);
    assert!(!store.series.contains_key(&other(1)), "least recently used");
    assert!(store.series.contains_key(&other(0)));
    assert!(store.series.contains_key(&other(3)));
}

#[test]
fn a_range_is_not_believed_after_its_age_limit() {
    let mut store = Store::default();
    let version = Version::default();
    store.record_newest(&key(), version, hours(0, 2_000), NOW);
    store.record_newest(&key(), version, hours(5_000, 7_000), NOW + MAX_AGE_MS / 2);
    let at = NOW + MAX_AGE_MS - 1;
    assert!(
        store
            .held_page(&key(), version, 1_900 * HOUR, 10, at)
            .is_some()
    );
    let at = NOW + MAX_AGE_MS;
    assert!(
        store
            .held_page(&key(), version, 1_900 * HOUR, 10, at)
            .is_none()
    );
    assert!(
        store
            .held_page(&key(), version, 6_900 * HOUR, 10, at)
            .is_some()
    );
    assert_eq!(
        store.held, 2_000,
        "candles only the old range vouched for are dropped"
    );
}

#[test]
fn a_hit_is_oldest_first_before_the_end_and_within_the_cap() {
    let mut store = Store::default();
    let version = Version::default();
    store.record_newest(&key(), version, hours(0, 5_000), NOW);
    let hit = store
        .held_page(&key(), version, 4_000 * HOUR, 1_500, NOW)
        .unwrap();
    assert_eq!(opens(&hit), (2_500..4_000).collect::<Vec<_>>());
    let all = store
        .held_page(&key(), version, 4_000 * HOUR, usize::MAX, NOW)
        .unwrap();
    assert_eq!(all.len(), 4_000.min(MAX_ANSWER));
    assert!(all.windows(2).all(|w| w[0].open_time < w[1].open_time));
    assert!(all.iter().all(|c| c.open_time < 4_000 * HOUR));
}

#[test]
fn a_change_to_the_users_data_drops_what_was_kept() {
    let mut store = Store::default();
    store.record_newest(&key(), Version::default(), hours(0, 5_000), NOW);
    assert!(
        store
            .held_page(&key(), Version::default(), 4_000 * HOUR, 10, NOW)
            .is_some()
    );
    let changed = Version {
        any: 1,
        restated: 0,
    };
    assert!(
        store
            .held_page(&key(), changed, 4_000 * HOUR, 10, NOW)
            .is_none()
    );
    assert_eq!(store.held, 0);
}

#[test]
fn refreshing_the_newest_candles_replaces_only_the_tail() {
    let mut store = Store::default();
    let version = Version::default();
    store.record_newest(&key(), version, hours(0, 5_000), NOW);
    let mut fresh = hours(4_990, 5_010);
    fresh[0].close = 9.0;
    store.record_newest(&key(), version, fresh, NOW);
    let candles = &store.series[&key()].candles;
    assert_eq!(candles.len(), 5_010);
    assert_eq!(candles[4_990].close, 9.0);
    assert_eq!(store.series[&key()].ranges.len(), 1);
    assert_eq!(store.held, 5_010);
}

#[test]
fn an_answer_of_candles_all_past_the_end_does_not_claim_the_start_of_history() {
    let mut store = Store::default();
    store.record_page(&key(), Version::default(), 100 * HOUR, hours(100, 110), NOW);
    assert!(store.series.is_empty());
    // The venue's own empty answer still does.
    store.record_page(&key(), Version::default(), 100 * HOUR, Vec::new(), NOW);
    assert_eq!(store.series[&key()].ranges[0].lo, i64::MIN);
}

#[test]
fn a_partial_monthly_candle_is_not_kept_until_the_longest_month_is_over() {
    const DAY: i64 = 24 * HOUR;
    let key = (key().0, Timeframe::MONTH_1);
    let month = candle(0);
    let mut store = Store::default();
    // Day 30 of a 31-day month: a 30-day nominal month would call it closed.
    store.record_newest(&key, Version::default(), vec![month.clone()], 30 * DAY);
    assert!(store.series.is_empty());
    store.record_newest(&key, Version::default(), vec![month.clone()], 31 * DAY);
    assert_eq!(store.held, 1);
}

#[test]
fn a_page_ending_in_the_future_keeps_neither_the_forming_candle_nor_a_claim_past_it() {
    let mut store = Store::default();
    let now = 2_000 * HOUR + HOUR / 2;
    store.record_page(
        &key(),
        Version::default(),
        3_000 * HOUR,
        hours(1_000, 2_001),
        now,
    );
    let series = &store.series[&key()];
    assert_eq!(series.candles.len(), 1_000);
    assert_eq!(
        series.candles.last().map(|c| c.open_time),
        Some(1_999 * HOUR)
    );
    let range = series.ranges[0];
    assert!(range.hi <= 2_000 * HOUR, "{}", range.hi);
    assert!(
        store
            .held_page(&key(), Version::default(), 3_000 * HOUR, 10, now)
            .is_none()
    );
}

#[test]
fn an_answer_fetched_while_the_data_changed_is_not_kept_and_the_newer_series_survives() {
    let store: Mutex<Store> = Mutex::default();
    let newer = Version {
        any: 1,
        restated: 0,
    };
    let changed = Cell::new(false);
    let (result, asked) = serve(
        &store,
        Some(&key()),
        || {
            if changed.get() {
                newer
            } else {
                Version::default()
            }
        },
        3_000 * HOUR,
        10,
        NOW,
        || {
            changed.set(true);
            // Another chart already recorded under the new version while this one waited.
            lock(&store).record_newest(&key(), newer, hours(0, 5), NOW);
            Ok(hours(2_000, 3_000))
        },
    )
    .parts();
    assert!(asked && result.is_ok());
    let held = lock(&store);
    assert_eq!(held.series[&key()].version, newer);
    assert_eq!(held.held, 5);
}

#[test]
fn a_past_the_venue_rewrote_is_not_served_beside_the_new_one() {
    let mut store = Store::default();
    let version = Version::default();
    store.record_newest(&key(), version, hours(0, 3_000), NOW);
    // A correction of one print's close or a tick of its open keeps what is held.
    let mut corrected = hours(2_500, 3_001);
    corrected[0].close = 9.0;
    corrected[1].open = 1.001;
    store.record_newest(&key(), version, corrected, NOW);
    assert_eq!(store.held, 3_001);
    // A 2:1 split: the same candles at half the price.
    let mut split = hours(2_500, 3_002);
    for candle in &mut split {
        candle.open /= 2.0;
    }
    store.record_newest(&key(), version, split, NOW);
    assert!(
        store
            .held_page(&key(), version, 2_500 * HOUR, 10, NOW)
            .is_none()
    );
    assert_eq!(store.held, 502);
}

#[test]
fn an_answer_asked_for_before_the_store_was_cleared_is_not_kept() {
    let store: Mutex<Store> = Mutex::default();
    serve(
        &store,
        Some(&key()),
        Version::default,
        3_000 * HOUR,
        10,
        NOW,
        || {
            lock(&store).clear();
            Ok(hours(2_000, 3_000))
        },
    )
    .parts()
    .0
    .unwrap();
    assert_eq!(lock(&store).held, 0);
}

/// A venue of hourly candles with holes in it, asked at a moving clock: its newest candle is still
/// forming, its pages come short at random, and now and then a split rewrites its past.
struct Model {
    seed: u64,
    opens: Vec<i64>,
    now: i64,
    price: f64,
}

impl Model {
    fn roll(&mut self, below: u64) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed % below
    }

    fn new(seed: u64) -> Self {
        let mut model = Self {
            seed,
            opens: Vec::new(),
            now: 6_000 * HOUR + HOUR / 3,
            price: 1.0,
        };
        let mut hour = 0;
        while hour < 40_000 {
            // Mostly neighbours, sometimes a night, rarely an outage longer than a page.
            hour += match model.roll(1_000) {
                0 => 1_500,
                1..=20 => 16,
                _ => 1,
            };
            model.opens.push(hour * HOUR);
        }
        model
    }

    /// What the venue answers for "the newest `max` candles opening before `end`".
    fn answer(&self, end: i64, max: usize) -> Vec<Kline> {
        let to = self.opens.partition_point(|&o| o < end && o <= self.now);
        self.opens[to.saturating_sub(max)..to]
            .iter()
            .map(|&open_time| {
                let forming = open_time + HOUR > self.now;
                Kline {
                    open_time,
                    close_time: open_time + HOUR - 1,
                    open: self.price,
                    high: 2.0 * self.price,
                    low: 0.5 * self.price,
                    close: if forming { 0.0 } else { 1.5 * self.price },
                    volume: 1.0,
                }
            })
            .collect()
    }
}

fn consistent(store: &Store) {
    let mut held = 0;
    for series in store.series.values() {
        held += series.candles.len();
        assert!(
            series
                .candles
                .windows(2)
                .all(|w| w[0].open_time < w[1].open_time)
        );
        assert!(series.ranges.windows(2).all(|w| w[0].hi < w[1].lo));
        assert!(series.candles.iter().all(|c| {
            series
                .ranges
                .iter()
                .any(|r| r.lo <= c.open_time && c.open_time < r.hi)
        }));
    }
    assert_eq!(store.held, held);
}

#[test]
fn whatever_is_served_from_memory_is_what_the_venue_would_answer() {
    let mut hits = 0;
    for seed in 1..=60 {
        let mut venue = Model::new(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let store: Mutex<Store> = Mutex::default();
        let version = Version::default();
        // Where a chart's oldest candle is, as it pages back.
        let mut oldest = venue.now;
        for step in 0..300 {
            match venue.roll(20) {
                // A refresh or a timeframe switch: the newest window.
                0..=5 => {
                    let size = 500 + venue.roll(1_000) as usize;
                    let answer = venue.answer(i64::MAX, size);
                    oldest = answer.first().map_or(venue.now, |c| c.open_time);
                    lock(&store).record_newest(&key(), version, answer, venue.now);
                }
                // Time passes; now and then the computer sleeps past the age limit.
                6 | 7 => venue.now += venue.roll(3 * HOUR as u64) as i64,
                8 => venue.now += MAX_AGE_MS + venue.roll(900 * HOUR as u64) as i64,
                // A split, seen first by the newest window as the app sees it.
                9 if step % 4 == 0 => {
                    venue.price /= 2.0;
                    let answer = venue.answer(i64::MAX, 1_500);
                    let mut store = lock(&store);
                    let overlaps = store.series.get(&key()).is_some_and(|series| {
                        answer.iter().any(|new| {
                            series
                                .candles
                                .binary_search_by_key(&new.open_time, |c| c.open_time)
                                .is_ok()
                        })
                    });
                    // With nothing shared there is nothing to tell by; the age limit ends it.
                    if !overlaps {
                        store.clear();
                    }
                    oldest = answer[0].open_time;
                    store.record_newest(&key(), version, answer, venue.now);
                }
                // A page: before the chart's oldest candle, or anywhere (a replay start).
                roll => {
                    let end = if roll < 16 {
                        oldest
                    } else {
                        venue.roll(venue.now as u64 + 100 * HOUR as u64) as i64
                    };
                    let cap = 1 + venue.roll(12_000) as usize;
                    let size = if venue.roll(4) == 0 {
                        1 + venue.roll(PAGE as u64) as usize
                    } else {
                        PAGE
                    };
                    let (result, asked) = serve(
                        &store,
                        Some(&key()),
                        || version,
                        end,
                        cap,
                        venue.now,
                        || Ok(venue.answer(end, size)),
                    )
                    .parts();
                    let got = result.unwrap();
                    if !asked {
                        hits += 1;
                        let truth = venue.answer(end, got.len());
                        assert_eq!(got, truth, "seed {seed} step {step} end {end}");
                        assert!(got.iter().all(|c| c.close > 0.0), "a forming candle");
                        assert!(got.len() <= cap.min(MAX_ANSWER));
                        // Short only at the start of the history or for a small cap.
                        assert!(
                            got.len() >= PAGE.min(cap)
                                || got.first().map(|c| c.open_time) == venue.opens.first().copied()
                                    && !got.is_empty()
                                || end <= venue.opens[0],
                            "seed {seed} step {step}: {} of cap {cap}",
                            got.len()
                        );
                    }
                    if let Some(first) = got.first() {
                        oldest = first.open_time;
                    }
                }
            }
            consistent(&lock(&store));
        }
    }
    assert!(hits > 1_000, "the store was hardly used: {hits}");
}

#[test]
fn charts_reading_and_clearing_at_once_leave_the_count_right() {
    let store: Mutex<Store> = Mutex::default();
    std::thread::scope(|scope| {
        for worker in 0..8u64 {
            let store = &store;
            scope.spawn(move || {
                let mut venue = Model::new(worker + 7);
                let key = (
                    key().0,
                    [Timeframe::HOUR_1, Timeframe::MINUTE_1][worker as usize % 2],
                );
                for _ in 0..200 {
                    let end = (venue.roll(6_000) as i64) * HOUR;
                    match venue.roll(10) {
                        0 => lock(store).clear(),
                        1 | 2 => {
                            let answer = venue.answer(i64::MAX, 800);
                            lock(store).record_newest(&key, Version::default(), answer, venue.now);
                        }
                        _ => {
                            serve(
                                store,
                                Some(&key),
                                Version::default,
                                end,
                                5_000,
                                venue.now,
                                || Ok(venue.answer(end, PAGE)),
                            )
                            .parts()
                            .0
                            .unwrap();
                        }
                    }
                }
            });
        }
    });
    consistent(&lock(&store));
}
