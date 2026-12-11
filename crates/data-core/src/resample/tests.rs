use super::*;
use crate::code::SymbolCode;
use crate::definition::{Availability, SessionCalendar};
use crate::store::MemoryStore;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn definition(kind: DataKind) -> SymbolDefinition {
    let mut definition = SymbolDefinition::new(SymbolCode::parse("S").unwrap(), "test", kind);
    if kind == DataKind::Values {
        definition.fields = vec![field("score"), field("count")];
    }
    if kind == DataKind::Candles {
        definition.resolution = Some(Timeframe::HOUR_1);
    }
    definition
}

fn field(name: &str) -> FieldName {
    FieldName::parse(name).unwrap()
}

fn tick(at: i64, price: f64) -> Observation {
    Observation::at(at, Values::Tick { price })
}

fn score(period: i64, published: i64, value: f64) -> Observation {
    Observation {
        available_ms: published,
        ..Observation::at(period, Values::Fields(vec![(field("score"), value)]))
    }
}

fn ohlc(bar: &Kline) -> [f64; 5] {
    [bar.open, bar.high, bar.low, bar.close, bar.volume]
}

fn store_of(definition: &SymbolDefinition, observations: &[Observation]) -> MemoryStore {
    let store = MemoryStore::new();
    store.write(&definition.code, observations).unwrap();
    store
}

fn query(definition: &SymbolDefinition, timeframe: Timeframe) -> CandleQuery<'_> {
    CandleQuery {
        definition,
        field: None,
        timeframe,
        until_ms: None,
        from_ms: None,
        count: 500,
    }
}

#[test]
fn points_make_bars_of_their_own_values_and_gaps_stay_gaps() {
    let definition = definition(DataKind::Ticks);
    let ticks = [
        tick(0, 5.0),
        tick(10_000, 9.0),
        tick(20_000, 4.0),
        tick(30_000, 6.0),
        tick(5 * MINUTE, 7.0),
    ];
    let bars = resample(&ticks, &definition, None, Timeframe::MINUTE_1);
    assert_eq!(bars.len(), 2);
    assert_eq!(ohlc(&bars[0]), [5.0, 9.0, 4.0, 6.0, 0.0]);
    assert_eq!((bars[0].open_time, bars[0].close_time), (0, MINUTE - 1));
    assert_eq!(bars[1].open_time, 5 * MINUTE);
}

#[test]
fn traded_sizes_are_the_volume() {
    let definition = definition(DataKind::Trades);
    let trade = |at, price, size| Observation::at(at, Values::Trade { price, size });
    let trades = [trade(0, 1.0, Some(2.0)), trade(1, 2.0, None)];
    let bars = resample(&trades, &definition, None, Timeframe::MINUTE_1);
    assert_eq!(ohlc(&bars[0]), [1.0, 2.0, 1.0, 2.0, 2.0]);
}

#[test]
fn candles_join_into_longer_ones_and_never_split() {
    let definition = definition(DataKind::Candles);
    assert!(serves(&definition, Timeframe::HOUR_1));
    assert!(serves(&definition, Timeframe::HOUR_4));
    assert!(serves(&definition, Timeframe::DAY_1));
    assert!(serves(&definition, Timeframe::WEEK_1));
    assert!(!serves(&definition, Timeframe::MINUTE_30));
    let bar = |at, open: f64, close: f64| {
        Observation::at(
            at,
            Values::Bar {
                open,
                high: open.max(close) + 1.0,
                low: open.min(close) - 1.0,
                close,
                volume: Some(10.0),
            },
        )
    };
    let hours = [
        bar(0, 1.0, 2.0),
        bar(HOUR, 2.0, 5.0),
        bar(4 * HOUR, 5.0, 3.0),
    ];
    let bars = resample(&hours, &definition, None, Timeframe::HOUR_4);
    assert_eq!(ohlc(&bars[0]), [1.0, 6.0, 0.0, 5.0, 20.0]);
    assert_eq!(ohlc(&bars[1]), [5.0, 6.0, 2.0, 3.0, 10.0]);
    let store = store_of(&definition, &hours);
    assert_eq!(
        candles(&store, query(&definition, Timeframe::MINUTE_5)),
        Err(ReadError::Timeframe)
    );
}

#[test]
fn each_field_of_a_series_is_its_own() {
    let definition = definition(DataKind::Values);
    let both = Observation::at(
        0,
        Values::Fields(vec![(field("score"), 0.5), (field("count"), 12.0)]),
    );
    let one = score(MINUTE, MINUTE, 0.9);
    let read = [both, one];
    let default = resample(&read, &definition, None, Timeframe::MINUTE_1);
    assert_eq!(
        default.iter().map(|bar| bar.close).collect::<Vec<_>>(),
        [0.5, 0.9]
    );
    // The second observation says nothing of the count: it makes no bar of it.
    let count = resample(
        &read,
        &definition,
        Some(&field("count")),
        Timeframe::MINUTE_1,
    );
    assert_eq!(count.len(), 1);
    assert_eq!(count[0].close, 12.0);
    let store = store_of(&definition, &read);
    assert_eq!(
        latest_value(&store, &definition, Some(&field("count")), None),
        Ok(Some((0, 12.0)))
    );
}

#[test]
fn a_quote_series_reads_its_sides_only_where_it_has_them() {
    let definition = definition(DataKind::Quotes);
    let quote = |at, bid, ask| {
        Observation::at(
            at,
            Values::Quote {
                bid,
                ask,
                bid_size: None,
                ask_size: None,
            },
        )
    };
    let read = [
        quote(0, Some(99.0), Some(101.0)),
        quote(MINUTE, Some(98.0), None),
    ];
    let closes = |name: Option<&str>| {
        let name = name.map(field);
        resample(&read, &definition, name.as_ref(), Timeframe::MINUTE_1)
            .iter()
            .map(|bar| bar.close)
            .collect::<Vec<_>>()
    };
    assert_eq!(closes(None), [100.0]);
    assert_eq!(closes(Some("bid")), [99.0, 98.0]);
    assert_eq!(closes(Some("ask")), [101.0]);
    assert_eq!(closes(Some("spread")), [2.0]);
}

#[test]
fn a_figure_appears_when_published_and_not_before() {
    let mut definition = definition(DataKind::Values);
    definition.availability = Availability::Published;
    // January's figure comes out on day 40, February's on day 70, January's revision on day 80.
    let store = store_of(
        &definition,
        &[
            score(0, 40 * DAY, 100.0),
            score(31 * DAY, 70 * DAY, 200.0),
            score(0, 80 * DAY, 150.0),
        ],
    );
    let read = |until_ms| {
        let query = CandleQuery {
            until_ms,
            ..query(&definition, Timeframe::DAY_1)
        };
        candles(&store, query)
            .unwrap()
            .iter()
            .map(|bar| (bar.open_time / DAY, bar.close))
            .collect::<Vec<_>>()
    };
    assert_eq!(read(Some(40 * DAY)), []);
    assert_eq!(read(Some(41 * DAY)), [(40, 100.0)]);
    assert_eq!(read(None), [(40, 100.0), (70, 200.0)]);
    assert_eq!(
        latest_value(&store, &definition, None, Some(50 * DAY)),
        Ok(Some((40 * DAY, 100.0)))
    );
}

#[test]
fn a_page_holds_only_whole_bars_however_many_points_make_one() {
    let definition = definition(DataKind::Ticks);
    // Three hours of one tick a second: more per bar than the first read holds for 2 bars.
    let ticks: Vec<_> = (0..3 * 3_600)
        .map(|second| tick(second * 1_000, second as f64))
        .collect();
    let store = store_of(&definition, &ticks);
    let query = CandleQuery {
        count: 2,
        ..query(&definition, Timeframe::HOUR_1)
    };
    let bars = candles(&store, query).unwrap();
    assert_eq!(bars.len(), 2);
    assert_eq!(ohlc(&bars[0]), [3_600.0, 7_199.0, 3_600.0, 7_199.0, 0.0]);
    assert_eq!(bars[1].open, 7_200.0);
}

#[test]
fn history_before_1970_is_history() {
    let definition = definition(DataKind::Ticks);
    let store = store_of(&definition, &[tick(-3 * DAY, 1.0), tick(2 * DAY, 2.0)]);
    let bars = candles(&store, query(&definition, Timeframe::DAY_1)).unwrap();
    assert_eq!(
        bars.iter().map(|bar| bar.open_time).collect::<Vec<_>>(),
        [-3 * DAY, 2 * DAY]
    );
}

#[test]
fn a_span_holds_the_candles_that_open_in_it() {
    let definition = definition(DataKind::Ticks);
    let ticks: Vec<_> = (0..10).map(|minute| tick(minute * MINUTE, 1.0)).collect();
    let store = store_of(&definition, &ticks);
    let query = CandleQuery {
        from_ms: Some(3 * MINUTE),
        until_ms: Some(6 * MINUTE),
        ..query(&definition, Timeframe::MINUTE_1)
    };
    let opens: Vec<_> = candles(&store, query)
        .unwrap()
        .iter()
        .map(|bar| bar.open_time / MINUTE)
        .collect();
    assert_eq!(opens, [3, 4, 5]);
}

/// A store that counts the observations it hands out.
#[derive(Default)]
struct Counted {
    held: MemoryStore,
    shown: std::sync::atomic::AtomicUsize,
}

impl Counted {
    fn shown(&self) -> usize {
        self.shown.swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    fn count(&self, more: usize) {
        self.shown
            .fetch_add(more, std::sync::atomic::Ordering::Relaxed);
    }
}

impl ObservationStore for Counted {
    fn write(
        &self,
        code: &SymbolCode,
        batch: &[Observation],
    ) -> Result<crate::WriteOutcome, StoreError> {
        self.held.write(code, batch)
    }

    fn read(&self, code: &SymbolCode, range: Range) -> Result<Vec<Observation>, StoreError> {
        let found = self.held.read(code, range)?;
        self.count(found.len());
        Ok(found)
    }

    fn scan(
        &self,
        code: &SymbolCode,
        from_ms: Option<i64>,
        until_ms: Option<i64>,
        see: &mut dyn FnMut(Scanned),
    ) -> Result<(), StoreError> {
        self.held.scan(code, from_ms, until_ms, &mut |seen| {
            self.count(1);
            see(seen);
        })
    }

    fn replace(
        &self,
        code: &SymbolCode,
        from_ms: i64,
        until_ms: i64,
        batch: &[Observation],
    ) -> Result<crate::WriteOutcome, StoreError> {
        self.held.replace(code, from_ms, until_ms, batch)
    }

    fn delete(&self, code: &SymbolCode, from_ms: i64, until_ms: i64) -> Result<usize, StoreError> {
        self.held.delete(code, from_ms, until_ms)
    }

    fn clear(&self, code: &SymbolCode) -> Result<(), StoreError> {
        self.held.clear(code)
    }

    fn checkpoint(&self, code: &SymbolCode) -> Result<Option<i64>, StoreError> {
        self.held.checkpoint(code)
    }

    fn set_checkpoint(&self, code: &SymbolCode, event_ms: i64) -> Result<(), StoreError> {
        self.held.set_checkpoint(code, event_ms)
    }

    fn coverage(&self, code: &SymbolCode) -> Result<Option<crate::Coverage>, StoreError> {
        self.held.coverage(code)
    }

    fn revision(&self, code: &SymbolCode) -> Result<u64, StoreError> {
        self.held.revision(code)
    }

    fn changed_since(
        &self,
        code: &SymbolCode,
        revision: u64,
    ) -> Result<Option<crate::Change>, StoreError> {
        self.held.changed_since(code, revision)
    }
}

/// Ten ticks a minute for a thousand minutes.
fn busy(definition: &SymbolDefinition) -> Counted {
    let ticks: Vec<Observation> = (0..10_000)
        .map(|n| tick(n * 6_000, (n % 997) as f64))
        .collect();
    let store = Counted::default();
    store.write(&definition.code, &ticks).unwrap();
    store
}

#[test]
fn a_read_takes_only_what_the_bars_asked_for_are_made_of() {
    let definition = definition(DataKind::Ticks);
    let store = busy(&definition);
    let wanted = CandleQuery {
        count: 5,
        ..query(&definition, Timeframe::MINUTE_1)
    };
    assert_eq!(candles(&store, wanted).unwrap().len(), 5);
    // The fifty ticks of those bars, and the five looked up to find where they start.
    assert_eq!(store.shown(), 55);
}

#[test]
fn a_series_that_grows_is_not_read_again() {
    let definition = definition(DataKind::Ticks);
    let store = busy(&definition);
    let cache = CandleCache::new();
    let hours = query(&definition, Timeframe::HOUR_1);
    cache.candles(&store, hours).unwrap();
    store.shown();
    cache.candles(&store, hours).unwrap();
    assert_eq!(store.shown(), 0);

    store
        .write(&definition.code, &[tick(10_000 * 6_000, 5000.0)])
        .unwrap();
    let kept = cache.candles(&store, hours).unwrap();
    assert_eq!(store.shown(), 1);
    assert_eq!(kept, candles(&store, hours).unwrap());
    assert_eq!(kept.last().unwrap().high, 5000.0);
}

#[test]
fn the_cache_answers_as_a_fresh_read_does_whatever_changes() {
    let mut published_late = definition(DataKind::Ticks);
    published_late.availability = Availability::Lag { ms: HOUR };
    let quotes = definition(DataKind::Quotes);
    for definition in [definition(DataKind::Ticks), published_late, quotes] {
        let lag = match definition.availability {
            Availability::Lag { ms } => ms,
            _ => 0,
        };
        let observation = |event: i64, price: f64| Observation {
            available_ms: event + lag,
            ..match definition.kind {
                // Every other quote has no ask, and so no mid.
                DataKind::Quotes => Observation::at(
                    event,
                    Values::Quote {
                        bid: Some(price),
                        ask: ((event / MINUTE) % 2 == 0).then_some(price + 1.0),
                        bid_size: None,
                        ask_size: None,
                    },
                ),
                _ => tick(event, price),
            }
        };
        let store = MemoryStore::new();
        let cache = CandleCache::new();
        let code = &definition.code;
        // A fixed pseudo-random walk over appends, late arrivals, corrections and removals.
        let mut seed = 7_u64;
        let mut next = |below: i64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 33) % below as u64) as i64
        };
        let mut head = 0;
        for step in 0..400 {
            match next(10) {
                0 => {
                    let from = next(head + 1);
                    store.delete(code, from, from + next(2 * HOUR)).unwrap();
                }
                1 => {
                    store
                        .write(code, &[observation(next(head + 1), next(100) as f64)])
                        .unwrap();
                }
                _ => {
                    let batch: Vec<Observation> = (0..next(5))
                        .map(|_| {
                            head += next(7 * MINUTE);
                            observation(head, next(100) as f64)
                        })
                        .collect();
                    store.write(code, &batch).unwrap();
                }
            }
            for (timeframe, count) in [(Timeframe::MINUTE_1, 9), (Timeframe::HOUR_1, 3)] {
                // Now, which is past the newest; and a cursor in the past.
                let now = head + lag + 1;
                for until in [now, now / 2] {
                    let wanted = CandleQuery {
                        count: count + (step % 3),
                        until_ms: Some(until),
                        ..query(&definition, timeframe)
                    };
                    let all = store.read(code, Range::default()).unwrap();
                    let before: Vec<Observation> =
                        all.into_iter().filter(|o| o.available_ms < until).collect();
                    let before = if lag > 0 {
                        history::as_known(before)
                    } else {
                        before
                    };
                    let mut expected = resample(&before, &definition, None, timeframe);
                    expected.drain(..expected.len().saturating_sub(wanted.count));
                    assert_eq!(candles(&store, wanted).unwrap(), expected, "step {step}");
                    assert_eq!(
                        cache.candles(&store, wanted).unwrap(),
                        expected,
                        "step {step}"
                    );
                }
            }
        }
    }
}

#[test]
fn what_comes_after_the_close_is_in_no_intraday_candle() {
    let mut definition = definition(DataKind::Ticks);
    definition.calendar = SessionCalendar::UsEquities;
    // 2026-03-03, New York at UTC-5: 15:45, then 16:05.
    let day = 1_772_496_000_000;
    let at = |hour: i64, minute: i64| day + (hour + 5) * HOUR + minute * MINUTE;
    let ticks = [tick(at(15, 45), 1.0), tick(at(16, 5), 9.0)];
    let bars = resample(&ticks, &definition, None, Timeframe::HOUR_1);
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].open_time, at(15, 30));
    assert_eq!(ohlc(&bars[0]), [1.0, 1.0, 1.0, 1.0, 0.0]);

    // Asked for as the newest candles, it reaches back past what holds none.
    let store = store_of(&definition, &ticks);
    let mut newest = query(&definition, Timeframe::HOUR_1);
    newest.count = 1;
    assert_eq!(candles(&store, newest).unwrap(), bars);
}

/// Candles are strictly in order of their open on every calendar, whatever time of day or week
/// the observations have.
#[test]
fn no_calendar_makes_two_candles_of_one_open() {
    // 2026-03-02 00:00 UTC, three weeks holding New York's change of clocks.
    let from = 1_772_409_600_000;
    let ticks: Vec<_> = (0..21 * 24 * 60 / 5)
        .map(|n| tick(from + n * 5 * MINUTE, 1.0))
        .collect();
    let calendars = [
        SessionCalendar::UsEquities,
        SessionCalendar::Forex,
        SessionCalendar::Futures,
        SessionCalendar::Continuous,
    ];
    let timeframes = [
        Timeframe::MINUTE_5,
        Timeframe::MINUTE_15,
        Timeframe::HOUR_1,
        Timeframe::HOUR_4,
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
    ];
    for calendar in calendars {
        let mut definition = definition(DataKind::Ticks);
        definition.calendar = calendar;
        for timeframe in timeframes {
            let bars = resample(&ticks, &definition, None, timeframe);
            let twice = bars
                .windows(2)
                .find(|pair| pair[1].open_time <= pair[0].open_time);
            assert!(twice.is_none(), "{calendar:?} {timeframe:?}: {twice:?}");
        }
    }
}
