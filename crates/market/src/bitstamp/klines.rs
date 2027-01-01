//! Bitstamp candles: `/ohlc/{market}/?step=<seconds>&limit=<n>` answers up to 1,000 rows, oldest
//! first, and pages back with `end`, the latest second a candle may open at. A bucket nothing
//! traded in has a flat row, but a page is the window of `limit` buckets up to `end` (or now) and
//! the newest rows are written late: around the turn of a minute the newest page holds one row
//! fewer than asked (13 of 194 requests, measured 2026-12-24). So a short page says nothing, and
//! the market's history starts where a page is empty (BTC/USD: 2011, in minutes too).

use super::wire::MARKET_STATUSES;
use super::{BASE_URL, Bitstamp};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::number;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// 1,000 rows a request. The address's limit is 400 requests a second, so pages need no pause.
const PAGING: Paging = Paging {
    page: 1_000,
    max_candles: 20_000,
    pause: Duration::ZERO,
    history_start: HistoryStart::EmptyPage,
};

/// Bitstamp's `step`, in seconds, for a candle length it serves itself.
fn step(timeframe: Timeframe) -> Option<i64> {
    DataSource::Bitstamp
        .natives()
        .contains(&timeframe)
        .then(|| timeframe.nominal_ms() / 1_000)
}

impl KlineEndpoint for Bitstamp {
    const SOURCE: DataSource = DataSource::Bitstamp;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let step =
            step(base).ok_or_else(|| ProviderError::unsupported(DataSource::Bitstamp, base))?;
        let market = encode_component(&id.to_lowercase());
        let mut url = format!("{BASE_URL}/ohlc/{market}/?step={step}&limit={limit}");
        // An `end` past now answers only the forming candle, so the newest page names none.
        if let Some(before) = before.filter(|before| *before <= self.clock.now_ms()) {
            url.push_str(&format!("&end={}", (before - 1).div_euclid(1_000)));
        }
        parse_candles(&self.get(&url, MARKET_STATUSES)?, base)
    }
}

impl CandleSource for Bitstamp {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(self, self.clock.now_ms(), request)
    }
}

/// `{"data":{"pair":"BTC/USD","ohlc":[{"timestamp":"…","open":"…",…}]}}`.
fn parse_candles(body: &str, base: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Bitstamp, error))?;
    let mut candles = value
        .pointer("/data/ohlc")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError::malformed(DataSource::Bitstamp, "expected a candle array"))?
        .iter()
        .map(|row| parse_row(row, base))
        .collect::<Result<Vec<_>, _>>()?;
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

fn parse_row(row: &Value, base: Timeframe) -> Result<Kline, ProviderError> {
    let field = |name: &str| {
        number(row.get(name)).ok_or_else(|| {
            ProviderError::malformed(DataSource::Bitstamp, format!("invalid {name}"))
        })
    };
    let open_time = field("timestamp")? as i64 * 1_000;
    Ok(Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: field("open")?,
        high: field("high")?,
        low: field("low")?,
        close: field("close")?,
        volume: field("volume")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use crate::ports::http::Error;
    use degenview_market_core::VenueSymbol;

    /// 2026-11-16 00:00 UTC: the rig's clock is at its noon.
    const MIDNIGHT: i64 = 1_794_787_200_000;
    const HOUR: i64 = 3_600_000;

    fn symbol() -> VenueSymbol {
        VenueSymbol::new(DataSource::Bitstamp, "btc/usd")
    }

    #[test]
    fn every_native_has_its_step_and_nothing_else_does() {
        let steps: Vec<i64> = DataSource::Bitstamp
            .natives()
            .iter()
            .map(|native| step(*native).expect("a native has a step"))
            .collect();
        assert_eq!(
            steps,
            [
                60, 180, 300, 900, 1_800, 3_600, 7_200, 14_400, 21_600, 43_200, 86_400, 259_200
            ]
        );
        for other in ["1s", "3h", "1W", "1M"] {
            assert_eq!(step(Timeframe::parse(other).unwrap()), None, "{other}");
        }
    }

    #[test]
    fn rows_are_read_with_the_close_of_their_bucket() {
        let body = r#"{"data":{"pair":"BTC/USD","ohlc":[
            {"timestamp":"1796083200","open":"47665.17","high":"47665.17","low":"47611.83",
             "close":"47642.37","volume":"1.10137202"}]}}"#;
        let candles = parse_candles(body, Timeframe::HOUR_1).unwrap();
        assert_eq!(candles[0].open_time, 1_796_083_200_000);
        assert_eq!(candles[0].close_time, 1_796_086_799_999);
        assert_eq!(candles[0].low, 47_611.83);
        assert_eq!(candles[0].volume, 1.101_372_02);
        assert!(parse_candles(r#"{"code":"validation-error"}"#, Timeframe::HOUR_1).is_err());
    }

    #[test]
    fn older_candles_are_asked_up_to_the_second_before_the_cursor() {
        let rig = Rig::new();
        let empty = r#"{"data":{"ohlc":[]}}"#;
        rig.http
            .on("/ohlc/", empty)
            .on("/ohlc/", empty)
            .on("/ohlc/", empty);
        let venue = Bitstamp::new(&rig.context());
        venue
            .page("BTCUSD", Timeframe::HOUR_1, 5, Some(MIDNIGHT))
            .unwrap();
        venue.page("BTCUSD", Timeframe::HOUR_1, 5, None).unwrap();
        venue
            .page("BTCUSD", Timeframe::HOUR_1, 5, Some(MIDNIGHT + 100 * HOUR))
            .unwrap();
        let newest = "https://www.bitstamp.net/api/v2/ohlc/btcusd/?step=3600&limit=5";
        assert_eq!(
            rig.http.urls(),
            [
                format!("{newest}&end={}", MIDNIGHT / 1_000 - 1),
                newest.to_owned(),
                newest.to_owned(),
            ]
        );
    }

    #[test]
    fn a_newest_page_one_row_short_is_not_the_start_of_history() {
        // Answers recorded 2026-12-24 at 19:55:00 UTC, asked for 5 rows: the minute that had just
        // opened was not written yet.
        let newest = r#"{"data":{"pair":"BTC/USD","ohlc":[
            {"timestamp":"1798141860","open":"48325.86","high":"48350.86","low":"48325.86","close":"48340.98","volume":"0.32963921"},
            {"timestamp":"1798141920","open":"48340.97","high":"48353.70","low":"48322.12","close":"48338.17","volume":"1.13541831"},
            {"timestamp":"1798141980","open":"48350.82","high":"48369.35","low":"48339.43","close":"48359.52","volume":"0.36235237"},
            {"timestamp":"1798142040","open":"48359.51","high":"48359.51","low":"48310.00","close":"48310.00","volume":"1.00939884"}]}}"#;
        let older = r#"{"data":{"pair":"BTC/USD","ohlc":[
            {"timestamp":"1798141680","open":"48377.63","high":"48377.63","low":"48320.17","close":"48329.19","volume":"1.23475861"},
            {"timestamp":"1798141740","open":"48329.19","high":"48337.25","low":"48299.01","close":"48302.99","volume":"1.02270306"},
            {"timestamp":"1798141800","open":"48280.00","high":"48336.68","low":"48272.07","close":"48319.20","volume":"3.51239148"}]}}"#;
        let rig = Rig::new();
        rig.http
            .on("/ohlc/", newest)
            .on("/ohlc/", older)
            .on("/ohlc/", r#"{"data":{"ohlc":[]}}"#);
        let asked_at = 1_798_142_100_000 - Rig::NOON;
        rig.clock
            .advance(Duration::from_millis(asked_at.unsigned_abs()));
        let symbol = symbol();
        let request = CandleRequest::latest(&symbol, Timeframe::MINUTE_1, 1_500);
        let candles = Bitstamp::new(&rig.context())
            .fetch_candles(&request)
            .unwrap();
        assert_eq!(candles.len(), 7);
        assert_eq!(candles[0].open_time, 1_798_141_680_000);
        let url = "https://www.bitstamp.net/api/v2/ohlc/btcusd/?step=60&limit=1000";
        assert_eq!(
            rig.http.urls(),
            [
                url.to_owned(),
                format!("{url}&end=1798141859"),
                format!("{url}&end=1798141679"),
            ]
        );
    }

    #[test]
    fn a_404_is_a_market_it_does_not_list() {
        let rig = Rig::new();
        rig.http.fail("/ohlc/", Error::Status(404));
        let symbol = symbol();
        let request = CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5);
        let error = Bitstamp::new(&rig.context())
            .fetch_candles(&request)
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    }
}
