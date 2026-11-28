//! OKX candles. Rows are `[open time ms, open, high, low, close, base volume, quote volume, quote
//! volume, confirm]`, all strings, newest first. `/market/candles` serves the newest 300; older
//! ones are paged back with `/market/history-candles` and an `after` cursor.

use super::wire::data_rows;
use super::{BASE_URL, Okx};
use crate::model::market::bucket::next_bucket_start_ms;
use crate::model::{DataSource, InstrumentId, Kline, Timeframe};
use crate::service::ProviderError;
use crate::service::market::error::Asked;
use crate::service::market::kline_endpoint::{self, KlineEndpoint};
use crate::service::market::paging::Paging;
use crate::service::market::venue::candles::{CandleRange, CandleSource};
use serde_json::Value;
use std::time::Duration;

/// 300 rows a request, 120 pages (a 22-minute chart of 500 candles is 37), and a pause between
/// them for its 20 requests per 2 seconds per IP.
const PAGING: Paging = Paging {
    page: 300,
    max_candles: 36_000,
    pause: Duration::from_millis(100),
};

/// OKX's bar token for a candle length it serves itself: `5m`, `4H`, and the `utc` bars from six
/// hours up (`6Hutc`, `1Dutc`, `1Wutc`, `1Mutc`, `3Mutc`), because its plain ones are cut at UTC+8
/// and the app's buckets are UTC.
pub(crate) fn bar(timeframe: Timeframe) -> Option<String> {
    if !DataSource::Okx.natives().contains(&timeframe) {
        return None;
    }
    let token = timeframe.interval();
    let (count, unit) = token.split_at(token.len() - 1);
    Some(match unit {
        "s" | "m" => token,
        "h" if count.parse::<u16>().ok()? < 6 => format!("{count}H"),
        _ => format!("{count}{}utc", unit.to_uppercase()),
    })
}

/// OKX's id of a market: `BTC-USDT`. `BTC/USDT` and a bare `BTC` (USDT) are accepted.
pub(crate) fn instrument_id(symbol: &str) -> String {
    InstrumentId::new(DataSource::Okx, symbol).canonical_symbol()
}

/// OKX's candle endpoints.
impl KlineEndpoint for Okx {
    const SOURCE: DataSource = DataSource::Okx;
    const PAGING: Paging = PAGING;

    fn id(&self, symbol: &str) -> String {
        instrument_id(symbol)
    }

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.fetch_page(id, base, limit, before)
    }
}

impl CandleSource for Okx {
    fn fetch_klines(
        &self,
        symbol: &str,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::latest(self, self.clock.now_ms(), symbol, timeframe, limit as usize)
    }
}

impl CandleRange for Okx {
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

impl Okx {
    /// A page of candles: the newest 300 from `/market/candles`, those opening before `before`
    /// from `/market/history-candles`, which takes the `after` cursor.
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let bar = bar(base).ok_or_else(|| ProviderError::unsupported(DataSource::Okx, base))?;
        let endpoint = if before.is_some() {
            "history-candles"
        } else {
            "candles"
        };
        let mut url = format!("{BASE_URL}/market/{endpoint}?instId={id}&bar={bar}&limit={limit}");
        if let Some(before) = before {
            url.push_str(&format!("&after={before}"));
        }
        parse_candles(&self.get(&url)?, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let mut candles = data_rows(body, Asked::Markets)?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

pub(crate) fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let text = |index: usize| -> Result<&str, ProviderError> {
        row.get(index).and_then(Value::as_str).ok_or_else(|| {
            ProviderError::malformed(DataSource::Okx, format!("invalid field {index}"))
        })
    };
    let number = |index: usize| -> Result<f64, ProviderError> {
        text(index)?.parse().map_err(|_| {
            ProviderError::malformed(DataSource::Okx, format!("invalid field {index}"))
        })
    };
    let open_time: i64 = text(0)?
        .parse()
        .map_err(|_| ProviderError::malformed(DataSource::Okx, "invalid timestamp"))?;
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

    fn venue(rig: &Rig) -> Okx {
        Okx::new(&rig.context())
    }

    /// An answer of `count` one-minute rows, newest first, the newest opening at `newest`.
    fn minute_rows(newest: i64, count: usize) -> String {
        let rows: Vec<String> = (0..count as i64)
            .map(|back| {
                format!(
                    r#"["{}","10","12","9","11","1.5","16","16","1"]"#,
                    newest - back * MINUTE
                )
            })
            .collect();
        format!(r#"{{"code":"0","msg":"","data":[{}]}}"#, rows.join(","))
    }

    #[test]
    fn every_native_has_its_bar_and_nothing_else_does() {
        let bars: Vec<String> = DataSource::Okx
            .natives()
            .iter()
            .map(|native| bar(*native).expect("a native has a bar"))
            .collect();
        assert_eq!(
            bars,
            [
                "1s", "1m", "3m", "5m", "15m", "30m", "1H", "2H", "4H", "6Hutc", "12Hutc", "1Dutc",
                "1Wutc", "1Mutc", "3Mutc"
            ]
        );
        for other in ["2m", "8h", "2D", "3D", "2W", "2M", "6M", "1Y"] {
            assert_eq!(bar(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    fn base_of(timeframe: &str) -> (String, usize) {
        let plan = plan(DataSource::Okx, Timeframe::parse(timeframe).unwrap()).unwrap();
        (bar(plan.base()).unwrap(), plan.base_count(500))
    }

    #[test]
    fn other_lengths_fold_the_coarsest_native_that_nests() {
        // A request for 500 candles also asks for the one the start cuts.
        assert_eq!(base_of("1h"), ("1H".to_owned(), 500));
        assert_eq!(base_of("22m"), ("1m".to_owned(), 501 * 22));
        assert_eq!(base_of("45s"), ("1s".to_owned(), 501 * 45));
        assert_eq!(base_of("3h"), ("1H".to_owned(), 501 * 3));
        assert_eq!(base_of("8h"), ("4H".to_owned(), 501 * 2));
        assert_eq!(base_of("3D"), ("1Dutc".to_owned(), 501 * 3));
        assert_eq!(base_of("1Y"), ("3Mutc".to_owned(), 501 * 4));
    }

    #[test]
    fn symbols_are_okx_ids() {
        assert_eq!(instrument_id("btc-usdt"), "BTC-USDT");
        assert_eq!(instrument_id("ETH/USDC"), "ETH-USDC");
        assert_eq!(instrument_id("sol"), "SOL-USDT");
    }

    const ROWS: &str = r#"{"code":"0","msg":"","data":[
        ["1700002800000","11","13","10","12","5.5","60","60","0"],
        ["1699999200000","10","12","9","11","42.5","450","450","1"]
    ]}"#;

    #[test]
    fn rows_come_newest_first_and_leave_oldest_first() {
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
        assert_eq!(candles[1].open_time, 1_700_002_800_000);
    }

    #[test]
    fn a_row_that_is_not_numbers_is_malformed() {
        let bad_field = r#"{"code":"0","data":[["1700000000000","x","1","1","1","1"]]}"#;
        assert!(parse_candles(bad_field, Timeframe::HOUR_1).is_err());
    }

    #[test]
    fn a_month_closes_when_the_next_calendar_month_opens() {
        // 2026-02-01 00:00 UTC.
        let row = serde_json::json!(["1769904000000", "1", "2", "0.5", "1.5", "3", "4", "4", "1"]);
        let candle = parse_row(&row, Timeframe::MONTH_1).expect("row");
        // 2026-03-01 00:00 UTC, less a millisecond: February has 28 days.
        assert_eq!(candle.close_time, 1_772_323_200_000 - 1);
    }

    #[test]
    fn the_newest_candles_are_one_request_and_come_back_oldest_first() {
        let rig = Rig::new();
        rig.http.on("/market/candles?", ROWS);
        let candles = venue(&rig)
            .fetch_klines("btc/usdt", Timeframe::HOUR_1, 2)
            .expect("candles");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].url,
            "https://www.okx.com/api/v5/market/candles?instId=BTC-USDT&bar=1H&limit=2"
        );
        assert_eq!(sent[0].retry, Retry::Transient);
        let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
        assert_eq!(opens, [1_699_999_200_000, 1_700_002_800_000]);
    }

    #[test]
    fn a_long_request_for_the_newest_pages_back_from_the_clock_by_the_after_cursor() {
        let rig = Rig::new();
        rig.http
            .on("&limit=300&after=", &minute_rows(NOON - MINUTE, 300));
        rig.http
            .on("&limit=100&after=", &minute_rows(NOON - 301 * MINUTE, 100));
        let candles = venue(&rig)
            .fetch_klines("BTC-USDT", Timeframe::MINUTE_1, 400)
            .expect("candles");
        // History pages, each asked for the candles that open before the oldest one held.
        let base = "https://www.okx.com/api/v5/market/history-candles?instId=BTC-USDT&bar=1m";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{base}&limit=300&after={}", NOON + 1),
                format!("{base}&limit=100&after={}", NOON - 300 * MINUTE),
            ]
        );
        assert_eq!(candles.len(), 400);
        assert_eq!(candles[0].open_time, NOON - 400 * MINUTE);
    }

    #[test]
    fn a_range_asks_only_for_what_lies_before_its_end() {
        let rig = Rig::new();
        let (start, end) = (NOON - 500 * MINUTE, NOON - 100 * MINUTE);
        rig.http
            .on("&limit=300&after=", &minute_rows(end - MINUTE, 300));
        rig.http
            .on("&limit=100&after=", &minute_rows(end - 301 * MINUTE, 100));
        let candles = venue(&rig)
            .fetch_klines_range("BTC-USDT", Timeframe::MINUTE_1, start, end, 400)
            .expect("candles");
        // The second page is cut to what is left of the 400 candles asked for.
        let base = "https://www.okx.com/api/v5/market/history-candles?instId=BTC-USDT&bar=1m";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{base}&limit=300&after={end}"),
                format!("{base}&limit=100&after={}", end - 300 * MINUTE),
            ]
        );
        assert_eq!(candles.len(), 400);
        assert_eq!(candles[0].open_time, start);
        assert_eq!(candles[399].open_time, end - MINUTE);
    }

    #[test]
    fn what_okx_refuses_is_told_by_kind() {
        let kind_of = |answer: Result<&str, http::Error>| {
            let rig = Rig::new();
            match answer {
                Ok(body) => rig.http.on("/market/candles?", body),
                Err(error) => rig.http.fail("/market/candles?", error),
            };
            venue(&rig)
                .fetch_klines("BTC-USDT", Timeframe::HOUR_1, 5)
                .unwrap_err()
                .kind
        };
        assert_eq!(
            kind_of(Ok(
                r#"{"code":"51001","msg":"Instrument ID doesn't exist.","data":[]}"#
            )),
            ErrorKind::UnknownSymbol
        );
        assert_eq!(
            kind_of(Ok(
                r#"{"code":"50011","msg":"Too many requests","data":[]}"#
            )),
            ErrorKind::RateLimited
        );
        assert_eq!(
            kind_of(Ok(r#"{"code":"50013","msg":"System is busy","data":[]}"#)),
            ErrorKind::Refused(Some("System is busy".to_owned()))
        );
        assert_eq!(
            kind_of(Err(http::Error::Status(500))),
            ErrorKind::Transport(http::Error::Status(500))
        );
    }
}
