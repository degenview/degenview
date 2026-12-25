//! BingX candles (measured 2026-12-22). A perpetual answers
//! `{"open","close","high","low","volume","time"}` objects, texts and the open time in
//! milliseconds; spot answers `[open ms, open, high, low, close, volume, close ms, turnover]`
//! arrays of numbers. Both newest first, the forming candle among them, in the units of the base
//! asset.
//!
//! What each takes differs. A perpetual's `endTime` with a `startTime` is a cursor (candles that
//! open before it), but alone it also holds the candle after it, and a `startTime` of 0 reads as
//! none, so every older page is asked from 1. It keeps 365 days of one-minute candles and years
//! of the longer ones, and answers nothing past that. Spot answers `endTime` alone (candles that
//! open at or before it), and refuses with code `100204`, whatever the market, an end further
//! back than it keeps candles of that length (7 days of one minute, 105 of five, 1,260 of an
//! hour) or before the market began: both end its history, as an empty page does.
//!
//! From six hours up spot cuts its candles at UTC+8 and perpetuals at UTC, so those lengths are
//! not asked for: they fold from the hours, as every length BingX does not serve.

use super::wire::{data_of, envelope, listing, native};
use super::{BASE_URL, BingX, PAGE_PAUSE};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging, no_later_than_forming};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, Kline, Listing, TimeUnit, Timeframe};
use serde_json::Value;

/// 1,000 rows a request, in both markets (a perpetual's one-minute candles may be 1,440, spot's
/// longer ones fewer). A page holds what lies before its cursor however many rows were asked, so
/// only an empty one of the full size ends the history.
const PAGING: Paging = Paging {
    page: 1_000,
    max_candles: 30_000,
    pause: PAGE_PAUSE,
    history_start: HistoryStart::EmptyPage,
};

/// BingX's name of a candle length it serves, as REST and a perpetual's socket write it.
pub(super) fn interval(timeframe: Timeframe) -> Option<String> {
    if !DataSource::BingX.natives().contains(&timeframe) {
        return None;
    }
    let count = timeframe.count();
    match timeframe.unit() {
        TimeUnit::Minute => Some(format!("{count}m")),
        TimeUnit::Hour => Some(format!("{count}h")),
        TimeUnit::Second | TimeUnit::Day | TimeUnit::Week | TimeUnit::Month => None,
    }
}

/// What spot's socket calls a candle length it serves: `60min` for the hour, `2hour`, `4hour`.
pub(super) fn spot_channel_interval(timeframe: Timeframe) -> Option<String> {
    interval(timeframe)?;
    let count = timeframe.count();
    Some(match timeframe.unit() {
        TimeUnit::Minute if count == 60 => "60min".to_owned(),
        TimeUnit::Minute => format!("{count}min"),
        TimeUnit::Hour if count == 1 => "60min".to_owned(),
        TimeUnit::Hour => format!("{count}hour"),
        _ => return None,
    })
}

impl KlineEndpoint for BingX {
    const SOURCE: DataSource = DataSource::BingX;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let mut candles = self.fetch_page(id, base, limit, before)?;
        if let Some(before) = before {
            candles.retain(|candle| candle.open_time < before);
        }
        candles.drain(..candles.len().saturating_sub(limit));
        Ok(candles)
    }
}

impl CandleSource for BingX {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

impl BingX {
    /// One request: the newest candles when `before` is `None`, otherwise those that open before
    /// it.
    fn fetch_page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let Some((symbol, market)) = native(id) else {
            return Err(ProviderError::new(
                Listing::new(DataSource::BingX, split_market(id).1),
                ErrorKind::UnknownSymbol,
            ));
        };
        let interval =
            interval(base).ok_or_else(|| ProviderError::unsupported(listing(market), base))?;
        let symbol = encode_component(&symbol);
        let mut url = match market {
            Market::Spot => format!(
                "{BASE_URL}/spot/v2/market/kline?symbol={symbol}&interval={interval}&limit={limit}"
            ),
            Market::Perpetual => format!(
                "{BASE_URL}/swap/v3/quote/klines?symbol={symbol}&interval={interval}&limit={limit}"
            ),
        };
        if let Some(before) = before {
            // Before the instant itself: a cursor is the open of the candle after the page.
            let end = no_later_than_forming(base, before, self.clock.now_ms()) - 1;
            if market == Market::Perpetual {
                url.push_str("&startTime=1");
            }
            url.push_str(&format!("&endTime={end}"));
        }
        let body = self.get(market, &url)?;
        // The only answer that ends a history is one of spot's: a perpetual's is empty.
        let answer = envelope(market, &body)?;
        if answer.is_end_of_history() {
            return Ok(Vec::new());
        }
        parse_candles(market, &body, base)
    }
}

/// Candles of length `base`, oldest first.
fn parse_candles(market: Market, body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let data = data_of(market, body)?;
    let mut candles = data
        .as_array()
        .ok_or_else(|| ProviderError::malformed(listing(market), "expected a candle list"))?
        .iter()
        .map(|row| parse_row(market, row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// One REST row of `market`.
fn parse_row(market: Market, row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let venue = listing(market);
    let bad = |what: &str| ProviderError::malformed(venue, format!("invalid {what}"));
    let (open_time, open, high, low, close, volume) = match market {
        Market::Perpetual => {
            let field = |key: &str| number(row.get(key)).ok_or_else(|| bad(key));
            (
                row.get("time")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| bad("time"))?,
                field("open")?,
                field("high")?,
                field("low")?,
                field("close")?,
                field("volume")?,
            )
        }
        Market::Spot => {
            let cell = |index: usize| number(row.get(index)).ok_or_else(|| bad("field"));
            (
                row.get(0)
                    .and_then(Value::as_i64)
                    .ok_or_else(|| bad("time"))?,
                cell(1)?,
                cell(2)?,
                cell(3)?,
                cell(4)?,
                cell(5)?,
            )
        }
    };
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open,
        high,
        low,
        close,
        volume,
    })
}

/// A number BingX writes as a text (a perpetual's) or as a number (spot's).
pub(super) fn number(value: Option<&Value>) -> Option<f64> {
    crate::venue::ticker::number(value)
}

/// The forming candle of a socket push: the open time, and the prices in the order the socket
/// names them. Shared by both markets' sockets (`candle_stream`).
pub(super) struct Bar {
    pub open_time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Bar {
    pub fn into_kline(self, base: Timeframe) -> Kline {
        Kline {
            open_time: self.open_time,
            close_time: next_bucket_start_ms(base, self.open_time) - 1,
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: self.volume,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const MINUTE: i64 = 60_000;
    const NOON: i64 = Rig::NOON;
    const API: &str = "https://open-api.bingx.com/openApi";

    fn venue(rig: &Rig) -> BingX {
        BingX::new(&rig.context())
    }

    fn swap_answer(opens: &[i64]) -> String {
        let rows: Vec<String> = opens
            .iter()
            .rev()
            .map(|open| {
                format!(
                    r#"{{"open":"1","close":"2","high":"3","low":"0.5","volume":"10","time":{open}}}"#
                )
            })
            .collect();
        format!(r#"{{"code":0,"msg":"","data":[{}]}}"#, rows.join(","))
    }

    fn spot_answer(opens: &[i64]) -> String {
        let rows: Vec<String> = opens
            .iter()
            .rev()
            .map(|open| format!("[{open},1,3,0.5,2,10,{},20]", open + MINUTE - 1))
            .collect();
        format!(r#"{{"code":0,"timestamp":1,"data":[{}]}}"#, rows.join(","))
    }

    fn urls(rig: &Rig) -> Vec<String> {
        rig.http.sent().into_iter().map(|sent| sent.url).collect()
    }

    fn latest(rig: &Rig, symbol: &str, timeframe: Timeframe, count: usize) -> Vec<Kline> {
        let symbol = VenueSymbol::new(DataSource::BingX, symbol);
        venue(rig)
            .fetch_candles(&CandleRequest::latest(&symbol, timeframe, count))
            .expect("candles")
    }

    #[test]
    fn every_native_has_a_name_on_both_markets() {
        let names = |name: fn(Timeframe) -> Option<String>| -> Vec<String> {
            DataSource::BingX
                .natives()
                .iter()
                .map(|timeframe| name(*timeframe).expect("named"))
                .collect()
        };
        assert_eq!(
            names(interval),
            ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "8h"]
        );
        assert_eq!(
            names(spot_channel_interval),
            [
                "1min", "3min", "5min", "15min", "30min", "60min", "2hour", "4hour", "8hour"
            ]
        );
        assert!(interval(Timeframe::SECOND_1).is_none());
        assert!(interval(Timeframe::DAY_1).is_none());
    }

    #[test]
    fn a_perpetual_is_asked_of_the_swap_endpoint_under_bingxs_name() {
        let rig = Rig::new();
        rig.http.on(
            "/swap/v3/quote/klines",
            &swap_answer(&[NOON - MINUTE, NOON]),
        );
        let candles = latest(&rig, "BTCUSDT.P", Timeframe::MINUTE_1, 2);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/swap/v3/quote/klines?symbol=BTC-USDT&interval=1m&limit=2&startTime=1&endTime={NOON}"
            )]
        );
        assert_eq!(candles.len(), 2);
        assert!(candles[0].open_time < candles[1].open_time, "oldest first");
        assert_eq!(candles[1].close_time, NOON + MINUTE - 1);
        assert_eq!(
            (
                candles[1].open,
                candles[1].high,
                candles[1].low,
                candles[1].close,
                candles[1].volume
            ),
            (1.0, 3.0, 0.5, 2.0, 10.0)
        );
    }

    #[test]
    fn spot_rows_are_arrays_of_numbers() {
        let rig = Rig::new();
        rig.http.on(
            "/spot/v2/market/kline",
            &spot_answer(&[NOON - MINUTE, NOON]),
        );
        let candles = latest(&rig, "BTCUSDT", Timeframe::MINUTE_1, 2);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/spot/v2/market/kline?symbol=BTC-USDT&interval=1m&limit=2&endTime={NOON}"
            )]
        );
        assert_eq!(
            (
                candles[1].open,
                candles[1].high,
                candles[1].low,
                candles[1].close,
                candles[1].volume
            ),
            (1.0, 3.0, 0.5, 2.0, 10.0)
        );
    }

    #[test]
    fn older_perpetual_candles_are_asked_from_one_to_the_cursor() {
        let rig = Rig::new();
        let before = NOON - 100 * MINUTE;
        rig.http.on(
            "/swap/v3/quote/klines",
            &swap_answer(&[before - 2 * MINUTE, before - MINUTE]),
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "BTCUSDT.P");
        let candles = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol,
                Timeframe::MINUTE_1,
                0,
                before,
                2,
            ))
            .expect("candles");
        assert_eq!(candles.len(), 2);
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/swap/v3/quote/klines?symbol=BTC-USDT&interval=1m&limit=2&startTime=1&endTime={}",
                before - 1
            )]
        );
    }

    #[test]
    fn a_range_that_ends_after_now_is_asked_to_the_end_of_the_forming_candle() {
        let rig = Rig::new();
        rig.http.on(
            "/swap/v3/quote/klines",
            &swap_answer(&[NOON - MINUTE, NOON]),
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "BTCUSDT.P");
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol,
                Timeframe::MINUTE_1,
                0,
                NOON + 60 * MINUTE,
                2,
            ))
            .expect("candles");
        let urls = urls(&rig);
        assert!(
            urls[0].ends_with(&format!("&endTime={}", NOON + MINUTE - 1)),
            "{urls:?}"
        );
    }

    #[test]
    fn older_spot_candles_are_asked_by_their_end_alone() {
        let rig = Rig::new();
        let before = NOON - 100 * MINUTE;
        rig.http.on(
            "/spot/v2/market/kline",
            &spot_answer(&[before - 2 * MINUTE, before - MINUTE]),
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "BTCUSDT");
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol,
                Timeframe::MINUTE_1,
                0,
                before,
                2,
            ))
            .expect("candles");
        assert_eq!(
            urls(&rig),
            [format!(
                "{API}/spot/v2/market/kline?symbol=BTC-USDT&interval=1m&limit=2&endTime={}",
                before - 1
            )]
        );
    }

    /// A page reaching further back than spot keeps ends the history: what was read stays.
    #[test]
    fn spot_refusing_a_page_too_far_back_ends_the_history_without_an_error() {
        let rig = Rig::new();
        rig.http.on(
            &format!("endTime={}", NOON - 2 * MINUTE - 1),
            r#"{"code":100204,"msg":"The maximum query range for BTC_USDT K-lines is 7 days and 0 hours."}"#,
        );
        rig.http.on(
            "limit=5",
            &spot_answer(&[NOON - 2 * MINUTE, NOON - MINUTE, NOON]),
        );
        let candles = latest(&rig, "BTCUSDT", Timeframe::MINUTE_1, 5);
        assert_eq!(candles.len(), 3);
        assert_eq!(candles[0].open_time, NOON - 2 * MINUTE);
    }

    #[test]
    fn a_market_bingx_does_not_have_is_unknown() {
        let rig = Rig::new();
        rig.http.on(
            "/swap/v3/quote/klines",
            r#"{"code":109425,"msg":"NOPE-USDT not exist","data":{}}"#,
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "NOPEUSDT.P");
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
        rig.http.on(
            "/spot/v2/market/kline",
            r#"{"code":100204,"msg":"symbol is not found.","timestamp":1}"#,
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "NOPEUSDT");
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }

    #[test]
    fn a_rate_limited_page_says_so() {
        let rig = Rig::new();
        rig.http.on(
            "/swap/v3/quote/klines",
            r#"{"code":100410,"msg":"Too many requests, please retry later"}"#,
        );
        let symbol = VenueSymbol::new(DataSource::BingX, "BTCUSDT.P");
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5))
            .unwrap_err();
        assert!(error.is_rate_limited());
    }
}
