//! MEXC candles. `/klines` answers up to 500 rows oldest first, `[open ms, open, high, low,
//! close, volume, close ms, quote volume]`, and takes either a `limit` (the newest rows) or a
//! `startTime` and `endTime` window; an `endTime` alone is ignored.

use super::wire::{MARKET_STATUSES, rows_of};
use super::{BASE_URL, Mexc};
use crate::model::market::bucket::{bucket_start_ms, next_bucket_start_ms};
use crate::model::{DataSource, InstrumentId, Kline, Timeframe};
use crate::service::ProviderError;
use crate::service::market::error::Asked;
use crate::service::market::kline_endpoint::{self, KlineEndpoint};
use crate::service::market::paging::Paging;
use crate::service::market::venue::candles::{CandleRange, CandleSource};
use serde_json::Value;
use std::time::Duration;

/// 500 rows a request and 20,000 base candles (a 22-minute chart of 500 candles is 22 pages, and
/// that is two years of hours). Its one-minute candles reach back about a month. Nothing limits
/// the pages that is worth spacing them for.
const PAGING: Paging = Paging {
    page: 500,
    max_candles: 20_000,
    pause: Duration::ZERO,
};

/// The oldest start a window may have: a `startTime` of 0 answers nothing.
const EARLIEST_MS: i64 = 1_500_000_000_000;

/// MEXC's `interval` for a candle length it serves itself: `1m`, `60m`, `4h`, `1d`, `1W`, `1M`.
pub(crate) fn interval(timeframe: Timeframe) -> Option<&'static str> {
    table(timeframe).map(|(rest, _)| rest)
}

/// The name of that interval in its websocket topics: `Min1`, `Min60`, `Hour4`, `Day1`, `Week1`,
/// `Month1`.
pub(crate) fn socket_interval(timeframe: Timeframe) -> Option<&'static str> {
    table(timeframe).map(|(_, socket)| socket)
}

fn table(timeframe: Timeframe) -> Option<(&'static str, &'static str)> {
    if !DataSource::Mexc.natives().contains(&timeframe) {
        return None;
    }
    [
        (Timeframe::MINUTE_1, ("1m", "Min1")),
        (Timeframe::MINUTE_5, ("5m", "Min5")),
        (Timeframe::MINUTE_15, ("15m", "Min15")),
        (Timeframe::MINUTE_30, ("30m", "Min30")),
        (Timeframe::HOUR_1, ("60m", "Min60")),
        (Timeframe::HOUR_4, ("4h", "Hour4")),
        (Timeframe::HOUR_8, ("8h", "Hour8")),
        (Timeframe::DAY_1, ("1d", "Day1")),
        (Timeframe::WEEK_1, ("1W", "Week1")),
        (Timeframe::MONTH_1, ("1M", "Month1")),
    ]
    .into_iter()
    .find_map(|(native, names)| (native == timeframe).then_some(names))
}

/// MEXC's name of a market, `BTCUSDT`. `BTC/USDT`, `btc-usdt` and a bare `BTC` (USDT) are
/// accepted.
pub(crate) fn symbol_id(symbol: &str) -> String {
    InstrumentId::new(DataSource::Mexc, symbol).canonical_symbol()
}

/// MEXC's `/klines` endpoint.
impl KlineEndpoint for Mexc {
    const SOURCE: DataSource = DataSource::Mexc;
    const PAGING: Paging = PAGING;

    fn id(&self, symbol: &str) -> String {
        symbol_id(symbol)
    }

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let Some(before) = before else {
            return self.fetch_page(id, base, limit, None);
        };
        let window = window_before(before, limit, base);
        if window.0 >= window.1 {
            return Ok(Vec::new());
        }
        self.fetch_page(id, base, limit, Some(window))
    }
}

impl CandleSource for Mexc {
    fn fetch_klines(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::latest(self, self.clock.now_ms(), symbol, timeframe, limit as usize)
    }
}

impl CandleRange for Mexc {
    fn fetch_klines_range(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::range(self, symbol, timeframe, start_ms, end_ms, max)
    }
}

/// The window `[start, end]` in milliseconds that holds `wanted` candles of `base` just before
/// `after_ms`: a window, because the end alone is ignored. A month is taken at its shortest, so
/// the window never holds more than the 500 a request returns.
fn window_before(after_ms: i64, wanted: usize, base: Timeframe) -> (i64, i64) {
    let step = if base == Timeframe::MONTH_1 {
        28 * 86_400_000
    } else {
        base.nominal_ms()
    };
    let end = after_ms - 1;
    let start = (after_ms - wanted as i64 * step).max(EARLIEST_MS);
    (start, end)
}

impl Mexc {
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        window: Option<(i64, i64)>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(DataSource::Mexc, base))?;
        let mut url = format!("{BASE_URL}/klines?symbol={id}&interval={interval}&limit={limit}");
        if let Some((start, end)) = window {
            url.push_str(&format!("&startTime={start}&endTime={end}"));
        }
        parse_candles(&self.get(&url, MARKET_STATUSES)?, base)
    }
}

/// Candles of length `base`, oldest first. The days, weeks and months MEXC cut at UTC+8 midnight
/// (its oldest history) are not on this app's grid and are left out.
fn parse_candles(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let mut candles = rows_of(body, Asked::Markets)?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.retain(|candle| bucket_start_ms(base, candle.open_time) == candle.open_time);
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let number = |index: usize| -> Result<f64, ProviderError> {
        row.get(index)
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| {
                ProviderError::malformed(DataSource::Mexc, format!("invalid field {index}"))
            })
    };
    let open_time = row
        .get(0)
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(DataSource::Mexc, "invalid timestamp"))?;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: number(1)?,
        high: number(2)?,
        low: number(3)?,
        close: number(4)?,
        volume: number(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::candles::plan;
    use crate::service::market::error::ErrorKind;
    use crate::service::market::ports::fakes::Rig;
    use crate::service::market::ports::http::{self, Retry};

    const MINUTE: i64 = 60_000;
    const NOON: i64 = Rig::NOON;

    fn venue(rig: &Rig) -> Mexc {
        Mexc::new(&rig.context())
    }

    /// An answer of the `count` one-minute rows that open from `first`, oldest first.
    fn minute_rows(first: i64, count: usize) -> String {
        let rows: Vec<String> = (0..count as i64)
            .map(|index| {
                let open = first + index * MINUTE;
                format!(
                    r#"[{open},"10","12","9","11","1.5",{},"15"]"#,
                    open + MINUTE
                )
            })
            .collect();
        format!("[{}]", rows.join(","))
    }

    #[test]
    fn every_native_has_its_interval_and_socket_name_and_nothing_else_does() {
        let names: Vec<(&str, &str)> = DataSource::Mexc
            .natives()
            .iter()
            .map(|native| {
                (
                    interval(*native).expect("a native has an interval"),
                    socket_interval(*native).expect("and a socket name"),
                )
            })
            .collect();
        assert_eq!(
            names,
            [
                ("1m", "Min1"),
                ("5m", "Min5"),
                ("15m", "Min15"),
                ("30m", "Min30"),
                ("60m", "Min60"),
                ("4h", "Hour4"),
                ("8h", "Hour8"),
                ("1d", "Day1"),
                ("1W", "Week1"),
                ("1M", "Month1"),
            ]
        );
        for other in ["3m", "2h", "6h", "12h", "2D", "2W", "3M", "1Y"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    fn base_of(timeframe: &str) -> (&'static str, usize) {
        let plan = plan(DataSource::Mexc, Timeframe::parse(timeframe).unwrap()).unwrap();
        (interval(plan.base()).unwrap(), plan.base_count(500))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("1h"), ("60m", 500));
        assert_eq!(base_of("22m"), ("1m", 501 * 22));
        assert_eq!(base_of("2h"), ("60m", 501 * 2));
        assert_eq!(base_of("12h"), ("4h", 501 * 3));
        assert_eq!(base_of("3D"), ("1d", 501 * 3));
        assert_eq!(base_of("3M"), ("1M", 501 * 3));
        assert_eq!(base_of("1Y"), ("1M", 501 * 12));
    }

    #[test]
    fn symbols_are_mexcs_however_they_are_spelled() {
        assert_eq!(symbol_id("btc/usdt"), "BTCUSDT");
        assert_eq!(symbol_id("ETH-USDC"), "ETHUSDC");
        assert_eq!(symbol_id("sol"), "SOLUSDT");
    }

    #[test]
    fn a_page_is_asked_for_as_a_window_that_holds_what_is_wanted_and_no_more() {
        let hour = 3_600_000;
        let after = 1_794_916_800_000;
        // The end is the millisecond before `after`; the start is `wanted` candles back.
        assert_eq!(
            window_before(after, 500, Timeframe::HOUR_1),
            (after - 500 * hour, after - 1)
        );
        // A month is taken at its shortest: 100 of them never hold more than 100 candles.
        let (start, end) = window_before(after, 100, Timeframe::MONTH_1);
        assert_eq!((end - start + 1) / (28 * 86_400_000), 100);
        // A window never starts before the first date MEXC answers for.
        assert_eq!(
            window_before(EARLIEST_MS + 1, 500, Timeframe::HOUR_1).0,
            EARLIEST_MS
        );
    }

    // A one-minute candle: the volume is the sixth field, the close time (the next open) the
    // seventh and the quote volume the eighth.
    const ROWS: &str = r#"[
        [1699999200000,"10.0","12.0","9.0","11.0","42.5",1700002800000,"450"],
        [1700002800000,"11.0","13.0","10.0","12.0","5.5",1700006400000,"60"]
    ]"#;

    #[test]
    fn rows_are_candles_with_the_close_of_their_bucket() {
        let candles = parse_candles(ROWS, Timeframe::HOUR_1).expect("valid response");
        assert_eq!(candles.len(), 2);
        assert_eq!(
            candles[0],
            Kline {
                open_time: 1_699_999_200_000,
                close_time: 1_700_002_799_999,
                open: 10.0,
                high: 12.0,
                low: 9.0,
                close: 11.0,
                volume: 42.5,
            }
        );
    }

    #[test]
    fn candles_cut_at_utc_plus_8_midnight_are_not_on_the_grid_and_are_left_out() {
        // 2018-06-01 16:00 UTC, which MEXC's oldest days open at, and 2018-12-04 00:00 UTC.
        let body = r#"[
            [1527868800000,"1","2","0.5","1.5","3",1527955200000,"4"],
            [1543881600000,"1","2","0.5","1.5","3",1543968000000,"4"]
        ]"#;
        let candles = parse_candles(body, Timeframe::DAY_1).unwrap();
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open_time, 1_543_881_600_000);
        // The same for months: one that opens at 16:00 on the last day of the month before.
        let months = r#"[
            [1506787200000,"1","2","0.5","1.5","3",1509465600000,"4"],
            [1509494400000,"1","2","0.5","1.5","3",1512086400000,"4"]
        ]"#;
        let candles = parse_candles(months, Timeframe::MONTH_1).unwrap();
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open_time, 1_509_494_400_000);
    }

    #[test]
    fn a_month_closes_when_the_next_calendar_month_opens() {
        // 2026-02-01 00:00 UTC.
        let row = serde_json::json!([
            1769904000000_i64,
            "1",
            "2",
            "0.5",
            "1.5",
            "3",
            1772323200000_i64,
            "4"
        ]);
        let candle = parse_row(&row, Timeframe::MONTH_1).expect("row");
        assert_eq!(candle.close_time, 1_772_323_200_000 - 1);
    }

    #[test]
    fn odd_answers_are_errors() {
        assert!(parse_candles("not json", Timeframe::HOUR_1).is_err());
        assert!(parse_candles(r#"{"x":1}"#, Timeframe::HOUR_1).is_err());
        assert_eq!(parse_candles("[]", Timeframe::HOUR_1), Ok(Vec::new()));
        let bad_field = r#"[[1700000000000,"x","1","1","1","1",1,"1"]]"#;
        assert!(parse_candles(bad_field, Timeframe::HOUR_1).is_err());
        assert!(parse_candles(r#"[["x","1","1","1","1","1",1,"1"]]"#, Timeframe::HOUR_1).is_err());
    }

    #[test]
    fn the_newest_candles_are_one_request_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/klines?", ROWS);
        let candles = venue(&rig)
            .fetch_klines("btc/usdt", Timeframe::HOUR_1, 2)
            .expect("candles");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://api.mexc.com/api/v3/klines?symbol=BTCUSDT&interval=60m&limit=2"
        );
        assert_eq!(sent[0].retry, Retry::Transient);
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [1_699_999_200_000, 1_700_002_800_000]);
    }

    #[test]
    fn a_range_is_paged_back_as_windows_because_an_end_alone_is_ignored() {
        let rig = Rig::new();
        let end = NOON;
        let (first, second) = (end - 500 * MINUTE, end - 700 * MINUTE);
        rig.http
            .on("&limit=500&startTime=", &minute_rows(first, 500));
        rig.http
            .on("&limit=200&startTime=", &minute_rows(second, 200));
        let candles = venue(&rig)
            .fetch_klines_range("BTCUSDT", Timeframe::MINUTE_1, 0, end, 700)
            .expect("candles");
        let base = "https://api.mexc.com/api/v3/klines?symbol=BTCUSDT&interval=1m";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{base}&limit=500&startTime={first}&endTime={}", end - 1),
                format!("{base}&limit=200&startTime={second}&endTime={}", first - 1),
            ]
        );
        assert_eq!(candles.len(), 700);
        assert_eq!(candles[0].open_time, second);
        assert_eq!(candles[699].open_time, end - MINUTE);
    }

    #[test]
    fn what_mexc_refuses_is_told_by_kind() {
        let kind_of = |answer: Result<&str, http::Error>| {
            let rig = Rig::new();
            match answer {
                Ok(body) => rig.http.on("/klines?", body),
                Err(error) => rig.http.fail("/klines?", error),
            };
            venue(&rig)
                .fetch_klines("BTCUSDT", Timeframe::HOUR_1, 5)
                .unwrap_err()
                .kind
        };
        assert_eq!(
            kind_of(Ok(r#"{"code":-1121,"msg":"Invalid symbol."}"#)),
            ErrorKind::UnknownSymbol
        );
        assert_eq!(
            kind_of(Ok(r#"{"code":-1003,"msg":"Too many requests"}"#)),
            ErrorKind::RateLimited
        );
        assert_eq!(
            kind_of(Err(http::Error::Status(400))),
            ErrorKind::UnknownSymbol
        );
        assert_eq!(kind_of(Err(http::Error::Status(403))), ErrorKind::Blocked);
        assert_eq!(
            kind_of(Err(http::Error::Status(429))),
            ErrorKind::RateLimited
        );
    }
}
