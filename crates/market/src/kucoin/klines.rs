//! KuCoin candles. `/v1/market/candles` answers rows newest first, `[open s, open, close, high,
//! low, volume, turnover]`, all strings, and only the buckets that traded.
//!
//! How many rows hang on `startAt` (measured 2026-12-08): without one, or with 0, the newest 100.
//! With one, the newest 1,500 before `endAt` (exclusive, in seconds) that open from it. `startAt=1`
//! is therefore "the newest 1,500 before the cursor", and a shorter answer the start of history.
//!
//! Its `1week` is left out: those start on a Thursday, so weeks fold from days.

use super::{BASE_URL, KuCoin};
use crate::error::{Asked, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// 1,500 rows a request, 24 pages at most. A page costs 3 of the 2,000 an address may spend in 30
/// seconds, so the pages are not spaced.
const PAGING: Paging = Paging {
    page: 1_500,
    max_candles: 36_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// KuCoin's `type` for a candle length it serves itself.
pub(super) fn interval(timeframe: Timeframe) -> Option<&'static str> {
    Some(match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => "1min",
        (TimeUnit::Minute, 3) => "3min",
        (TimeUnit::Minute, 5) => "5min",
        (TimeUnit::Minute, 15) => "15min",
        (TimeUnit::Minute, 30) => "30min",
        (TimeUnit::Hour, 1) => "1hour",
        (TimeUnit::Hour, 2) => "2hour",
        (TimeUnit::Hour, 4) => "4hour",
        (TimeUnit::Hour, 6) => "6hour",
        (TimeUnit::Hour, 8) => "8hour",
        (TimeUnit::Hour, 12) => "12hour",
        (TimeUnit::Day, 1) => "1day",
        (TimeUnit::Month, 1) => "1month",
        _ => return None,
    })
}

impl CandleSource for KuCoin {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl KlineEndpoint for KuCoin {
    const SOURCE: DataSource = DataSource::KuCoin;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(DataSource::KuCoin, base))?;
        let id = encode_component(id);
        let mut url = format!("{BASE_URL}/v1/market/candles?symbol={id}&type={interval}&startAt=1");
        if let Some(before) = before {
            // Rounded up: a cursor inside a second still takes the candle that opens at its start.
            url.push_str(&format!("&endAt={}", (before + 999) / 1_000));
        }
        let rows = self.data(&url, Asked::Markets, Retry::Transient)?;
        // The request takes no count: the newest `limit` of the answer are the page.
        let mut candles = parse_candles(&rows, base)?;
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(rows: &Value, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let mut candles = rows
        .as_array()
        .ok_or_else(|| ProviderError::malformed(DataSource::KuCoin, "expected a candle array"))?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let invalid = |index: usize| {
        ProviderError::malformed(DataSource::KuCoin, format!("invalid field {index}"))
    };
    let number = |index: usize| -> Result<f64, ProviderError> {
        row.get(index)
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| invalid(index))
    };
    let seconds: i64 = row
        .get(0)
        .and_then(Value::as_str)
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| invalid(0))?;
    let open_time = seconds * 1_000;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: number(1)?,
        high: number(3)?,
        low: number(4)?,
        close: number(2)?,
        volume: number(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candles::plan;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const MINUTE: i64 = 60_000;

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::KuCoin, text)
    }

    /// An answer of `count` one-minute rows, newest first, the newest opening at `newest_ms`.
    fn rows(newest_ms: i64, count: i64) -> String {
        let rows: Vec<String> = (0..count)
            .map(|back| {
                let open = (newest_ms - back * MINUTE) / 1_000;
                format!(r#"["{open}","1","2","3","0.5","4","8"]"#)
            })
            .collect();
        format!(r#"{{"code":"200000","data":[{}]}}"#, rows.join(","))
    }

    #[test]
    fn every_native_has_its_type_and_nothing_else_does() {
        let types: Vec<&str> = DataSource::KuCoin
            .natives()
            .iter()
            .map(|native| interval(*native).expect("a native has a type"))
            .collect();
        assert_eq!(
            types,
            [
                "1min", "3min", "5min", "15min", "30min", "1hour", "2hour", "4hour", "6hour",
                "8hour", "12hour", "1day", "1month"
            ]
        );
        for other in ["1s", "2D", "1W", "3M", "1Y"] {
            assert_eq!(interval(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    #[test]
    fn weeks_fold_from_days_since_its_own_weeks_start_on_a_thursday() {
        let weeks = plan(DataSource::KuCoin, Timeframe::WEEK_1).unwrap();
        assert_eq!(weeks.base(), Timeframe::DAY_1);
        let year = plan(DataSource::KuCoin, Timeframe::YEAR_1).unwrap();
        assert_eq!(year.base(), Timeframe::MONTH_1);
    }

    #[test]
    fn a_row_is_open_close_high_low_and_the_newest_rows_come_first() {
        let rig = Rig::new();
        let newest = Rig::NOON;
        rig.http.on("/candles", &rows(newest, 3));
        let candles = KuCoin::new(&rig.context())
            .fetch_candles(&CandleRequest::latest(
                &symbol("btc"),
                Timeframe::MINUTE_1,
                2,
            ))
            .expect("candles");
        assert_eq!(
            rig.http.urls(),
            ["https://api.kucoin.com/api/v1/market/candles?symbol=BTC-USDT&type=1min&startAt=1"]
        );
        assert_eq!(
            candles.iter().map(|c| c.open_time).collect::<Vec<_>>(),
            [newest - MINUTE, newest]
        );
        let last = &candles[1];
        assert_eq!(
            (last.open, last.high, last.low, last.close, last.volume),
            (1.0, 3.0, 0.5, 2.0, 4.0)
        );
        assert_eq!(last.close_time, newest + MINUTE - 1);
    }

    #[test]
    fn older_candles_are_asked_for_before_the_cursor_in_seconds() {
        let rig = Rig::new();
        let end = Rig::NOON;
        rig.http.on("/candles", &rows(end - MINUTE, 5));
        let candles = KuCoin::new(&rig.context())
            .fetch_candles(&CandleRequest::between(
                &symbol("BTC-USDT"),
                Timeframe::MINUTE_1,
                0,
                end,
                500,
            ))
            .expect("candles");
        // Fewer rows than were wanted: the history starts there, and no second page is asked.
        assert_eq!(candles.len(), 5);
        assert_eq!(
            rig.http.urls(),
            [format!(
                "https://api.kucoin.com/api/v1/market/candles?symbol=BTC-USDT&type=1min&startAt=1&endAt={}",
                end / 1_000
            )]
        );
    }

    #[test]
    fn an_unknown_market_and_an_odd_answer_are_told_apart() {
        let kind = |body: &str| {
            let rig = Rig::new();
            rig.http.on("/candles", body);
            KuCoin::new(&rig.context())
                .fetch_candles(&CandleRequest::latest(
                    &symbol("NOPE-USDT"),
                    Timeframe::MINUTE_1,
                    10,
                ))
                .unwrap_err()
                .kind
        };
        assert_eq!(
            kind(r#"{"msg":"Unsupported trading pair.","code":"400100"}"#),
            ErrorKind::UnknownSymbol
        );
        assert!(matches!(
            kind(r#"{"code":"200000","data":[["x"]]}"#),
            ErrorKind::Malformed(_)
        ));
    }
}
