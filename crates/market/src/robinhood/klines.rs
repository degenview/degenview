//! Robinhood candles. `historicals/{pair}/?interval=…&span=…&bounds=24_7` answers
//! `{"data_points":[{"begins_at","open_price","close_price","high_price","low_price",…}]}`, oldest
//! first, prices as strings and volume always 0.
//!
//! Two things differ from an exchange's candle endpoint (measured 2026-12-18):
//!
//! * A request takes a span, not a count or a cursor. Each interval has a few spans, and the
//!   longest is all the history there is: a day of minutes, a week of 5 minutes, a month of 30
//!   minutes, three months of hours, five years of days.
//! * **Only finished candles are answered.** The forming one is folded from the rows of a finer
//!   interval, so a page is two requests: the history, and the finer rows that end it.

use super::{BASE_URL, Robinhood, code};
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::{Request, Retry};
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::market::bucket::{FoldPlan, next_bucket_start_ms};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// One page is all of a window: the longest holds 2,016 rows, and what a shorter page than asked
/// ends is what can be read, not the market's history.
const PAGING: Paging = Paging {
    page: 3_000,
    max_candles: 3_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::Rolling,
};

/// What the statuses of a candle request mean: it names its market.
const STATUSES: Statuses = &[(403, ErrorKind::Blocked), (404, ErrorKind::UnknownSymbol)];

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The finer rows the newest candles are folded from.
#[derive(Clone, Copy)]
struct Tail {
    interval: &'static str,
    span: &'static str,
    length: Timeframe,
    /// How far back its window reaches.
    covers_ms: i64,
    /// How many whole candles of the base it holds, so that a request for no more needs no
    /// history.
    holds: usize,
}

/// How one of Robinhood's candle lengths is read.
struct Windows {
    interval: &'static str,
    /// The spans it takes with the candles each holds, shortest first.
    spans: &'static [(&'static str, usize)],
    tail: Tail,
}

/// Minutes over the last day: what the longer candles end with.
fn minutes_of_a_day(holds: usize) -> Tail {
    Tail {
        interval: "minute",
        span: "day",
        length: Timeframe::MINUTE_1,
        covers_ms: DAY_MS,
        holds,
    }
}

impl Windows {
    fn of(base: Timeframe) -> Option<Self> {
        Some(match (base.unit(), base.count()) {
            (TimeUnit::Minute, 1) => Self {
                interval: "minute",
                spans: &[("hour", 60), ("day", 1_440)],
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
                spans: &[("day", 288), ("week", 2_016)],
                tail: minutes_of_a_day(287),
            },
            (TimeUnit::Minute, 30) => Self {
                interval: "30minute",
                spans: &[("day", 48), ("week", 336), ("month", 1_440)],
                tail: minutes_of_a_day(47),
            },
            (TimeUnit::Hour, 1) => Self {
                interval: "hour",
                spans: &[("week", 168), ("month", 720), ("3month", 2_184)],
                tail: minutes_of_a_day(23),
            },
            // A day's minutes hold today and part of yesterday: no request is served by them alone.
            (TimeUnit::Day, 1) => Self {
                interval: "day",
                spans: &[
                    ("week", 7),
                    ("month", 30),
                    ("3month", 91),
                    ("year", 365),
                    ("5year", 1_826),
                ],
                tail: minutes_of_a_day(0),
            },
            _ => return None,
        })
    }

    /// The shortest span that holds `limit` candles and the one the fold may cut off; the longest
    /// for older candles than the newest, or for more than any holds.
    fn span(&self, limit: usize, before: Option<i64>) -> Option<&'static str> {
        let fits = before
            .is_none()
            .then(|| self.spans.iter().find(|(_, rows)| *rows > limit))
            .flatten();
        fits.or(self.spans.last()).map(|(span, _)| *span)
    }

    /// How far back the longest span reaches.
    fn longest_ms(&self, base: Timeframe) -> Option<i64> {
        let (_, rows) = self.spans.last()?;
        Some(next_bucket_start_ms(base, 0) * i64::try_from(*rows).ok()?)
    }
}

impl CandleSource for Robinhood {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl Robinhood {
    /// Every candle of length `length` a window holds, oldest first.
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

impl KlineEndpoint for Robinhood {
    const SOURCE: DataSource = DataSource::Robinhood;
    const PAGING: Paging = PAGING;

    /// The longest window is a known stretch of time, so rows that begin well inside it began with
    /// the market. A twentieth of it is left for a window that runs a little short.
    fn begins_market(&self, base: Timeframe, first_ms: i64) -> bool {
        let Some(window_ms) = Windows::of(base).and_then(|windows| windows.longest_ms(base)) else {
            return false;
        };
        first_ms > self.clock.now_ms() - window_ms + window_ms / 20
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
        let reaches = before.is_none_or(|before| before > self.clock.now_ms() - tail.covers_ms);
        let fresh = if reaches {
            let rows = self.window(&code, tail.interval, tail.span, tail.length)?;
            // The window starts inside a candle of the base: that one is not whole.
            FoldPlan::new(base, &[tail.length])
                .ok_or_else(|| ProviderError::unsupported(DataSource::Robinhood, base))?
                .fold(rows, true)
        } else {
            Vec::new()
        };
        let mut candles = if before.is_none() && limit <= tail.holds {
            fresh
        } else {
            let span = windows
                .span(limit, before)
                .ok_or_else(|| ProviderError::unsupported(DataSource::Robinhood, base))?;
            let mut history = self.window(&code, windows.interval, span, base)?;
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
        assert_eq!(rig.http.urls(), [url("minute", "day"), url("day", "week")]);
        assert_eq!(
            candles.iter().map(|c| c.open_time).collect::<Vec<_>>(),
            [today - 2 * DAY_MS, today - DAY_MS, today]
        );
        assert_eq!((candles[2].open, candles[2].close), (40.0, 42.0));
    }

    #[test]
    fn older_candles_come_from_the_longest_window_and_end_there() {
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
                500,
            ))
            .expect("candles");
        // Before the minutes' window, so they are not asked for.
        assert_eq!(rig.http.urls(), [url("hour", "3month")]);
        assert_eq!(
            candles.len(),
            3,
            "what is at or after the cursor is not older"
        );
    }

    #[test]
    fn a_market_listed_inside_one_month_shows_that_month() {
        let rig = Rig::new();
        let today = Rig::NOON - Rig::NOON.rem_euclid(DAY_MS);
        // Rows from two days ago: the market is new, not cut off by the five year window.
        rig.http.on(
            "interval=day",
            &rows(today - 2 * DAY_MS, DAY_MS, &[10.0, 20.0]),
        );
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
