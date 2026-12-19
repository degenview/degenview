//! Robinhood candles. `historicals/{pair}/?interval=…&span=…&bounds=24_7` answers
//! `{"data_points":[{"begins_at","open_price","close_price","high_price","low_price",
//! "interpolated",…}]}`, oldest first, prices as strings and volume always 0.
//!
//! Three things differ from an exchange's candle endpoint (measured 2026-12-18):
//!
//! * A request takes no count or cursor. It takes a span the app offers (`day`, `week`…), which
//!   reaches back a fixed short time, or `span=all` with `start` and `end`, which answers any
//!   window of at most 500 candles. History is paged with the second. What is kept differs by
//!   length: a month of minutes, a year of 5-minute, 30-minute and hour candles, and days back to
//!   2018.
//! * Rows marked `interpolated` are filler (a flat price where it has nothing, also in the
//!   future), not candles.
//! * **A named span answers only finished candles.** The forming one is folded from the rows of
//!   a finer interval, taken from that interval's short span.

use super::{BASE_URL, Robinhood, code};
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::{Request, Retry};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::calendar::{iso8601, parse_iso8601};
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::{FoldPlan, next_bucket_start_ms};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// A page is a window of time, at most 500 candles long. One request reaches `max_candles` of
/// them, older ones are asked for as a chart scrolls back.
const PAGING: Paging = Paging {
    page: 500,
    max_candles: 20_000,
    pause: Duration::from_millis(100),
    history_start: HistoryStart::RollingWindow,
};

/// What the statuses of a candle request mean: it names its market.
const STATUSES: Statuses = &[(403, ErrorKind::Blocked), (404, ErrorKind::UnknownSymbol)];

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// 2018-01-01, the year Robinhood began to trade crypto: it has no day before.
const FIRST_DAY_MS: i64 = 1_514_764_800_000;

/// The first day of each market whose older windows have all been read, by Robinhood's name of
/// it. A chart of weeks or months asks for more days than a young market has, on every refresh:
/// without this each one would walk back to 2018 again.
#[derive(Default)]
pub(super) struct FirstDays(Mutex<HashMap<String, i64>>);

/// The finer rows the newest candles are folded from.
#[derive(Clone, Copy)]
struct Tail {
    interval: &'static str,
    span: &'static str,
    length: Timeframe,
    /// How far back its window reaches.
    covers_ms: i64,
    /// How many candles of the base it always holds whole, the forming one included, so that a
    /// request for no more needs no history.
    holds: usize,
}

/// How one of Robinhood's candle lengths is read.
struct Windows {
    interval: &'static str,
    /// How far back its candles are kept; `None` where they reach the start of the market.
    kept_ms: Option<i64>,
    tail: Tail,
}

/// Minutes over the last hour: enough for the forming candle of anything up to an hour, at a
/// twentieth of the size of a day of them.
fn minutes_of_an_hour(holds: usize) -> Tail {
    Tail {
        interval: "minute",
        span: "hour",
        length: Timeframe::MINUTE_1,
        covers_ms: HOUR_MS,
        holds,
    }
}

impl Windows {
    fn of(base: Timeframe) -> Option<Self> {
        let year = Some(360 * DAY_MS);
        Some(match (base.unit(), base.count()) {
            (TimeUnit::Minute, 1) => Self {
                interval: "minute",
                kept_ms: Some(30 * DAY_MS),
                tail: Tail {
                    interval: "15second",
                    span: "hour",
                    length: Timeframe::new(15, TimeUnit::Second).ok()?,
                    covers_ms: HOUR_MS,
                    holds: 59,
                },
            },
            (TimeUnit::Minute, 5) => Self {
                interval: "5minute",
                kept_ms: year,
                tail: minutes_of_an_hour(11),
            },
            (TimeUnit::Minute, 30) => Self {
                interval: "30minute",
                kept_ms: year,
                tail: minutes_of_an_hour(1),
            },
            (TimeUnit::Hour, 1) => Self {
                interval: "hour",
                kept_ms: year,
                tail: minutes_of_an_hour(0),
            },
            // A day's minutes hold today and part of yesterday: no request is served by them alone.
            (TimeUnit::Day, 1) => Self {
                interval: "day",
                kept_ms: None,
                tail: Tail {
                    interval: "minute",
                    span: "day",
                    length: Timeframe::MINUTE_1,
                    covers_ms: DAY_MS,
                    holds: 0,
                },
            },
            _ => return None,
        })
    }
}

impl CandleSource for Robinhood {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl Robinhood {
    /// Every candle of length `length` that `span` holds, oldest first.
    fn window(
        &self,
        code: &str,
        interval: &str,
        span: &str,
        length: Timeframe,
    ) -> Result<Vec<Kline>, ProviderError> {
        let url =
            format!("{BASE_URL}/historicals/{code}/?interval={interval}&span={span}&bounds=24_7");
        let request = Request::get(&url)
            .statuses(STATUSES)
            .retry(Retry::Transient);
        parse(&self.http.fetch(DataSource::Robinhood, &request)?, length)
    }
}

impl Robinhood {
    /// The finished candles of length `length` that open in `[start_ms, end_ms)`, at most a page.
    fn between(
        &self,
        code: &str,
        interval: &str,
        length: Timeframe,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let span = format!("all&start={}&end={}", iso8601(start_ms), iso8601(end_ms));
        self.window(code, interval, &span, length)
    }
}

impl KlineEndpoint for Robinhood {
    const SOURCE: DataSource = DataSource::Robinhood;
    const PAGING: Paging = PAGING;

    /// Candles are kept for a known stretch of time, so rows that begin well inside it began with
    /// the market. A twentieth of it is left for a stretch that runs a little short.
    fn begins_market(&self, base: Timeframe, first_ms: i64) -> bool {
        Windows::of(base).is_some_and(|windows| {
            windows
                .kept_ms
                .is_none_or(|kept| first_ms > self.clock.now_ms() - kept + kept / 20)
        })
    }

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let windows = Windows::of(base)
            .ok_or_else(|| ProviderError::unsupported(DataSource::Robinhood, base))?;
        let code = code(id)?;
        let tail = windows.tail;
        let now = self.clock.now_ms();
        let reaches = before.is_none_or(|before| before > now - tail.covers_ms);
        let fresh = if reaches {
            let rows = self.window(&code, tail.interval, tail.span, tail.length)?;
            let mut folded = FoldPlan::new(base, &[tail.length])
                .ok_or_else(|| ProviderError::unsupported(DataSource::Robinhood, base))?
                .fold(rows, false);
            // A candle that opened before the window did is a fragment of one.
            folded.retain(|candle| candle.open_time >= now - tail.covers_ms);
            folded
        } else {
            Vec::new()
        };
        let newest = before.is_none_or(|before| before > now);
        let mut candles = if newest && limit <= tail.holds {
            fresh
        } else {
            // The finished candles before the cursor: a window of exactly as many as are wanted.
            let step = next_bucket_start_ms(base, 0);
            let end = before.map_or(now, |before| before.min(now));
            let end = end - end.rem_euclid(step);
            let count = limit.min(PAGING.page);
            let mut start = end - i64::try_from(count).unwrap_or(1) * step;
            let mut history = self.between(&code, windows.interval, base, start, end)?;
            // An empty stretch of days is not the start of a coin's history: one Robinhood took
            // off its list for longer than a window holds, and listed again, has its older days
            // behind the hole. They are few, so a page short of them walks back to the first.
            let first_day = lock(&self.first_days.0).get(&code).copied();
            let floor = first_day.unwrap_or(FIRST_DAY_MS);
            while windows.kept_ms.is_none() && history.len() + fresh.len() < limit && start > floor
            {
                std::thread::sleep(PAGING.pause);
                let end = start;
                start = end - i64::try_from(PAGING.page).unwrap_or(1) * step;
                let mut older = self.between(&code, windows.interval, base, start, end)?;
                older.append(&mut history);
                history = older;
            }
            if windows.kept_ms.is_none()
                && start <= FIRST_DAY_MS
                && let Some(first) = history.first().or(fresh.first())
            {
                lock(&self.first_days.0).insert(code.clone(), first.open_time);
            }
            if let Some(first) = fresh.first() {
                history.retain(|candle| candle.open_time < first.open_time);
            }
            history.extend(fresh);
            history
        };
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

/// Candles of length `length`, oldest first. Volume is not stated (every row says 0).
fn parse(body: &str, length: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::Robinhood, what);
    let value: Value =
        serde_json::from_str(body).map_err(|_| malformed("expected candles as JSON"))?;
    let mut candles = value
        .get("data_points")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected data points"))?
        .iter()
        .filter(|row| row.get("interpolated").and_then(Value::as_bool) != Some(true))
        .map(|row| {
            let text = |key: &str| row.get(key).and_then(Value::as_str);
            let price = |key: &str| {
                text(key)
                    .and_then(|price| price.parse::<f64>().ok())
                    .ok_or_else(|| malformed("invalid price"))
            };
            let open_time = text("begins_at")
                .and_then(parse_iso8601)
                .ok_or_else(|| malformed("invalid time"))?;
            Ok(Kline {
                open_time,
                close_time: next_bucket_start_ms(length, open_time) - 1,
                open: price("open_price")?,
                high: price("high_price")?,
                low: price("low_price")?,
                close: price("close_price")?,
                volume: 0.0,
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candles::plan;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::TAIL_LIMIT;
    use degenview_market_core::VenueSymbol;

    const MINUTE: i64 = 60_000;

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Robinhood, text)
    }

    /// An answer of rows `step` apart starting at `first_ms`, each with its own open price.
    fn rows(first_ms: i64, step: i64, opens: &[f64]) -> String {
        let points: Vec<String> = opens
            .iter()
            .enumerate()
            .map(|(at, open)| {
                let at_ms = first_ms + at as i64 * step;
                let seconds = at_ms.div_euclid(1_000);
                let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
                let (year, month, day) = degenview_market_core::calendar::civil_from_days(days);
                let time = format!(
                    "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
                    rest / 3_600,
                    rest / 60 % 60,
                    rest % 60
                );
                format!(
                    r#"{{"begins_at":"{time}","open_price":"{open}","close_price":"{}",
                        "high_price":"{}","low_price":"{}","volume":0}}"#,
                    open + 1.0,
                    open + 2.0,
                    open - 1.0
                )
            })
            .collect();
        format!(r#"{{"data_points":[{}]}}"#, points.join(","))
    }

    fn url(interval: &str, span: &str) -> String {
        format!("{BASE_URL}/historicals/BTCUSD/?interval={interval}&span={span}&bounds=24_7")
    }

    #[test]
    fn every_native_has_its_windows_and_nothing_else_does() {
        for native in DataSource::Robinhood.natives() {
            assert!(Windows::of(*native).is_some(), "{native:?}");
        }
        for other in ["1s", "10m", "1h30m", "4h", "1W", "1M"] {
            let Ok(timeframe) = Timeframe::parse(other) else {
                continue;
            };
            assert!(Windows::of(timeframe).is_none(), "{other}");
        }
    }

    #[test]
    fn a_refresh_is_one_request_for_the_newest_rows() {
        let rig = Rig::new();
        let now = Rig::NOON;
        // Fifteen-second rows from four minutes ago; the forming minute has two of its four.
        let opens: Vec<f64> = (0..18).map(f64::from).map(|n| 100.0 + n).collect();
        rig.http
            .on("interval=15second", &rows(now - 4 * MINUTE, 15_000, &opens));
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC-USD"),
                Timeframe::MINUTE_1,
                TAIL_LIMIT as usize,
            ))
            .expect("candles");
        assert_eq!(rig.http.urls(), [url("15second", "hour")]);
        assert_eq!(
            candles.iter().map(|c| c.open_time).collect::<Vec<_>>(),
            [now - 3 * MINUTE, now - 2 * MINUTE, now - MINUTE, now],
            "the oldest minute may be cut off by the window, so it is dropped"
        );
        let last = candles.last().unwrap();
        assert_eq!(
            (last.open, last.high, last.low, last.close, last.volume),
            (116.0, 119.0, 115.0, 118.0, 0.0)
        );
    }

    #[test]
    fn the_forming_day_is_folded_from_minutes_after_the_finished_days() {
        let rig = Rig::new();
        let today = Rig::NOON - Rig::NOON.rem_euclid(DAY_MS);
        rig.http.on(
            "interval=day",
            &rows(today - 3 * DAY_MS, DAY_MS, &[10.0, 20.0, 30.0]),
        );
        // Minutes from late yesterday, which is cut off, into today.
        rig.http.on(
            "interval=minute",
            &rows(today - MINUTE, MINUTE, &[39.0, 40.0, 41.0]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(&symbol("btc"), Timeframe::DAY_1, 3))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            [
                url("minute", "day"),
                between("day", today - 3 * DAY_MS, today)
            ]
        );
        assert_eq!(
            candles.iter().map(|c| c.open_time).collect::<Vec<_>>(),
            [today - 2 * DAY_MS, today - DAY_MS, today]
        );
        assert_eq!((candles[2].open, candles[2].close), (40.0, 42.0));
    }

    /// The request for the candles that open in `[start, end)`.
    fn between(interval: &str, start: i64, end: i64) -> String {
        url(
            interval,
            &format!("all&start={}&end={}", iso8601(start), iso8601(end)),
        )
    }

    #[test]
    fn older_candles_are_asked_for_by_their_window() {
        let rig = Rig::new();
        let end = Rig::NOON - 30 * DAY_MS;
        rig.http.on(
            "interval=hour",
            &rows(end - 3 * HOUR_MS, HOUR_MS, &[1.0, 2.0, 3.0, 4.0]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC-USD"),
                Timeframe::HOUR_1,
                0,
                end,
                600,
            ))
            .expect("candles");
        // Before the minutes' window, so they are not asked for. A page is 500 candles at most,
        // and rows that start long after the window does end the history.
        assert_eq!(rig.http.urls(), [between("hour", end - 500 * HOUR_MS, end)]);
        assert_eq!(
            candles.len(),
            3,
            "what is at or after the cursor is not older"
        );
    }

    #[test]
    fn a_long_history_is_paged_back_window_by_window() {
        let rig = Rig::new();
        let end = Rig::NOON - 60 * DAY_MS;
        let older = end - 500 * HOUR_MS;
        rig.http.on(
            &format!("end={}", iso8601(end)),
            &rows(older, HOUR_MS, &[7.0; 500]),
        );
        rig.http.on(
            &format!("end={}", iso8601(older)),
            &rows(older - 100 * HOUR_MS, HOUR_MS, &[5.0; 100]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC-USD"),
                Timeframe::HOUR_1,
                0,
                end,
                600,
            ))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            [
                between("hour", older, end),
                between("hour", older - 100 * HOUR_MS, older)
            ]
        );
        assert_eq!(candles.len(), 600);
    }

    /// Every further window of days, back to the first, holds nothing.
    fn empty_days(rig: &Rig) {
        for _ in 0..10 {
            rig.http.on("interval=day", r#"{"data_points":[]}"#);
        }
    }

    #[test]
    fn days_behind_a_hole_longer_than_a_window_are_reached() {
        let rig = Rig::new();
        let today = Rig::NOON - Rig::NOON.rem_euclid(DAY_MS);
        let window = |back: i64| today - back * 500 * DAY_MS;
        // Listed again lately, gone for a whole window, traded before that.
        rig.http.on(
            &format!("end={}", iso8601(window(0))),
            &rows(today - 2 * DAY_MS, DAY_MS, &[30.0, 31.0]),
        );
        rig.http.on(
            &format!("end={}", iso8601(window(2))),
            &rows(window(2) - 2 * DAY_MS, DAY_MS, &[10.0, 11.0]),
        );
        empty_days(&rig);
        rig.http.on(
            "interval=minute",
            &rows(today - MINUTE, MINUTE, &[39.0, 40.0]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(
                &symbol("SOL-USD"),
                Timeframe::DAY_1,
                500,
            ))
            .expect("candles");
        assert_eq!(
            candles.iter().map(|c| c.open).collect::<Vec<_>>(),
            [10.0, 11.0, 30.0, 31.0, 40.0]
        );
    }

    #[test]
    fn a_young_market_is_walked_to_its_beginning_once() {
        let rig = Rig::new();
        let today = Rig::NOON - Rig::NOON.rem_euclid(DAY_MS);
        rig.http.on(
            &format!("end={}", iso8601(today)),
            &rows(today - 2 * DAY_MS, DAY_MS, &[10.0, 20.0]),
        );
        empty_days(&rig);
        for _ in 0..2 {
            rig.http
                .on("interval=minute", &rows(today, MINUTE, &[30.0]));
        }
        let venue = Robinhood::new(&rig.context());
        let month = Timeframe::parse("1M").unwrap();
        let symbol = symbol("BTC-USD");
        let refresh = || {
            venue
                .fetch_candles(&CandleRequest::latest(&symbol, month, TAIL_LIMIT as usize))
                .expect("candles")
        };
        let first = refresh();
        let walked = rig.http.urls().len();
        // The second time the newest window is all there is to ask.
        rig.http.on(
            &format!("end={}", iso8601(today)),
            &rows(today - 2 * DAY_MS, DAY_MS, &[10.0, 20.0]),
        );
        let second = refresh();
        assert_eq!(rig.http.urls().len(), walked + 2);
        assert_eq!(first.len(), second.len());
    }

    #[test]
    fn a_refresh_up_to_an_hour_reads_an_hour_of_minutes() {
        for (timeframe, history) in [
            ("5m", None),
            ("30m", Some("30minute")),
            ("1h", Some("hour")),
        ] {
            let rig = Rig::new();
            let timeframe = Timeframe::parse(timeframe).unwrap();
            rig.http.on(
                "span=hour",
                &rows(Rig::NOON - 59 * MINUTE, MINUTE, &[5.0; 60]),
            );
            if let Some(interval) = history {
                rig.http.on(
                    "span=all",
                    &rows(Rig::NOON - 4 * HOUR_MS, HOUR_MS, &[4.0; 4]),
                );
                assert!(Windows::of(timeframe).is_some_and(|w| w.interval == interval));
            }
            Robinhood::new(&rig.context())
                .fetch_candles(&CandleRequest::latest(
                    &symbol("BTC-USD"),
                    timeframe,
                    TAIL_LIMIT as usize,
                ))
                .expect("candles");
            let urls = rig.http.urls();
            assert_eq!(urls[0], url("minute", "hour"), "{timeframe:?}");
            assert_eq!(urls.len(), if history.is_some() { 2 } else { 1 });
        }
    }

    #[test]
    fn an_hour_the_window_only_ends_is_left_to_the_history() {
        let rig = Rig::new();
        let now = Rig::NOON;
        // Half a minute past the hour: every finished minute belongs to the hour before.
        rig.clock.advance(Duration::from_secs(30));
        rig.http
            .on("span=hour", &rows(now - 59 * MINUTE, MINUTE, &[5.0; 59]));
        rig.http.on(
            "span=all",
            &rows(now - 4 * HOUR_MS, HOUR_MS, &[1.0, 2.0, 3.0, 4.0]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC-USD"),
                Timeframe::HOUR_1,
                TAIL_LIMIT as usize,
            ))
            .expect("candles");
        assert_eq!(
            candles.iter().map(|c| c.open).collect::<Vec<_>>(),
            [1.0, 2.0, 3.0, 4.0],
            "the whole hour from the history, not its last 59 minutes"
        );
    }

    #[test]
    fn filler_rows_are_not_candles() {
        let body = r#"{"data_points":[
            {"begins_at":"2026-06-01T00:00:00Z","open_price":"1","close_price":"1",
             "high_price":"1","low_price":"1","interpolated":true},
            {"begins_at":"2026-06-01T01:00:00Z","open_price":"2","close_price":"2",
             "high_price":"2","low_price":"2","interpolated":false}]}"#;
        let candles = parse(body, Timeframe::HOUR_1).expect("candles");
        assert_eq!(candles.iter().map(|c| c.open).collect::<Vec<_>>(), [2.0]);
    }

    #[test]
    fn a_market_listed_inside_one_month_shows_that_month() {
        let rig = Rig::new();
        let today = Rig::NOON - Rig::NOON.rem_euclid(DAY_MS);
        // Rows from two days ago: the market is new.
        rig.http.on(
            "interval=day",
            &rows(today - 2 * DAY_MS, DAY_MS, &[10.0, 20.0]),
        );
        empty_days(&rig);
        rig.http.on(
            "interval=minute",
            &rows(today - MINUTE, MINUTE, &[29.0, 30.0]),
        );
        let candles = Robinhood::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(
                &symbol("BTC-USD"),
                Timeframe::parse("1M").unwrap(),
                500,
            ))
            .expect("candles");
        let newest = candles.last().expect("the forming month");
        assert_eq!(newest.close, 31.0);
    }

    #[test]
    fn longer_candles_fold_from_the_natives() {
        let base = |text: &str| {
            plan(DataSource::Robinhood, Timeframe::parse(text).unwrap())
                .unwrap()
                .base()
        };
        assert_eq!(base("15m"), Timeframe::parse("5m").unwrap());
        assert_eq!(base("4h"), Timeframe::HOUR_1);
        assert_eq!(base("1W"), Timeframe::DAY_1);
        assert_eq!(base("1M"), Timeframe::DAY_1);
    }

    #[test]
    fn an_unknown_market_and_an_odd_answer_are_told_apart() {
        let kind = |symbol: &VenueSymbol, status: u16, body: &str| {
            let rig = Rig::new();
            rig.http.on_raw("historicals", status, body, &[]);
            Robinhood::new(&rig.context())
                .fetch_candles(&CandleRequest::latest(symbol, Timeframe::MINUTE_1, 4))
                .unwrap_err()
                .kind
        };
        assert_eq!(kind(&symbol("NOPE-USD"), 404, ""), ErrorKind::UnknownSymbol);
        assert!(matches!(
            kind(
                &symbol("BTC-USD"),
                200,
                r#"{"data_points":[{"begins_at":"x"}]}"#
            ),
            ErrorKind::Malformed(_)
        ));
        // A name that would change the address is never sent.
        assert_eq!(
            kind(&symbol("BTC-USD/../X"), 200, ""),
            ErrorKind::UnknownSymbol
        );
    }
}
