//! Fusion candles: `/candles/{pair}?interval=&to=&limit=`, up to 1440 counted back from `to`,
//! oldest first, with the volume in the base asset (of the whole market, not of Fusion alone). A
//! bar without a trade is listed with no volume and the close before it, and there is no limit to
//! how far back they reach.

use super::Bitpanda;
use super::wire::{Api, MARKET_STATUSES, code};
use crate::error::ProviderError;
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most candles one request returns.
const MAX_PER_REQUEST: usize = 1_440;

const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    max_candles: 40 * MAX_PER_REQUEST,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

/// The `interval` value Fusion takes for a native length: `5m`, `4h`, `1d`.
fn interval(bar: Timeframe) -> String {
    let unit = match bar.unit() {
        TimeUnit::Minute => "m",
        TimeUnit::Hour => "h",
        _ => "d",
    };
    format!("{}{unit}", bar.count())
}

impl Api {
    /// The candles `request` names, signed with `key`, as of `now_ms`.
    pub(super) fn candles(
        &self,
        key: &str,
        now_ms: i64,
        request: &CandleRequest<'_>,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(&Klines { api: self, key }, now_ms, request)
    }
}

struct Klines<'a> {
    api: &'a Api,
    key: &'a str,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Bitpanda;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let mut path = format!(
            "/candles/{}?interval={}&limit={}",
            code(id)?,
            interval(base),
            limit.clamp(1, MAX_PER_REQUEST),
        );
        if let Some(before) = before {
            // Seconds, and the bar that opens at the cursor is not wanted.
            path.push_str(&format!("&to={}", (before - 1).div_euclid(1000)));
        }
        let body = self
            .api
            .get(self.key, &path, MARKET_STATUSES, Retry::Transient)?;
        let mut candles = parse(&body, base)?;
        candles.retain(|candle| before.is_none_or(|before| candle.open_time < before));
        Ok(candles)
    }
}

impl CandleSource for Bitpanda {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        self.api.candles(&self.key()?, self.clock.now_ms(), request)
    }
}

/// `[{"timestamp": seconds, "open", "high", "low", "close", "volume"}]`, oldest first.
fn parse(body: &str, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::Bitpanda, what);
    let value = json(DataSource::Bitpanda, body)?;
    let rows = value
        .as_array()
        .ok_or_else(|| malformed("expected a candle list"))?;
    let mut candles = rows
        .iter()
        .map(|row| {
            let field = |key: &str| {
                number(row.get(key)).ok_or_else(|| malformed("expected candle numbers"))
            };
            let open_time = row
                .get("timestamp")
                .and_then(Value::as_i64)
                .ok_or_else(|| malformed("invalid candle time"))?
                .saturating_mul(1000);
            Ok(Kline {
                open_time,
                close_time: open_time + bar.nominal_ms() - 1,
                open: field("open")?,
                high: field("high")?,
                low: field("low")?,
                close: field("close")?,
                volume: field("volume")?,
            })
        })
        .collect::<Result<Vec<_>, ProviderError>>()?;
    // The order is not stated.
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const BARS: &str = r#"[
        {"timestamp":1794826800,"open":101,"high":103,"low":100,"close":102,"volume":0},
        {"timestamp":1794823200,"open":100,"high":102,"low":99,"close":101,"volume":1.5}
    ]"#;

    fn request(symbol: &VenueSymbol, count: usize) -> CandleRequest<'_> {
        CandleRequest {
            symbol,
            timeframe: Timeframe::HOUR_1,
            span: crate::venue::candles::Span::Latest(count),
        }
    }

    #[test]
    fn candles_are_signed_read_oldest_first_and_keep_their_volume() {
        let rig = Rig::new();
        rig.credentials.save_bitpanda("fusion-key");
        rig.http.on("/candles/BTC-EUR", BARS);
        let venue = Bitpanda::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Bitpanda, "BTC-EUR");

        let candles = venue.fetch_candles(&request(&symbol, 2)).expect("candles");
        assert_eq!(candles.len(), 2);
        assert_eq!(candles[0].open_time, 1_794_823_200_000);
        assert_eq!(candles[0].close_time, 1_794_826_800_000 - 1);
        assert_eq!(candles[0].volume, 1.5);
        assert_eq!(
            rig.http.urls(),
            ["https://api.fusion.bitpanda.com/v1/candles/BTC-EUR?interval=1h&limit=2"]
        );
        assert_eq!(
            rig.http.sent()[0].headers,
            [("x-api-key".to_owned(), "fusion-key".to_owned())]
        );
    }

    #[test]
    fn an_older_page_ends_before_the_cursor() {
        let rig = Rig::new();
        rig.http.on("/candles/BTC-EUR", BARS);
        let api = Api::new(rig.context().http.clone());
        let klines = Klines {
            api: &api,
            key: "k",
        };
        let older = klines
            .page("BTC-EUR", Timeframe::HOUR_1, 2, Some(1_794_826_800_000))
            .expect("a page");
        assert_eq!(older.len(), 1, "the bar at the cursor is left out");
        assert!(rig.http.urls()[0].ends_with("limit=2&to=1794826799"));
    }

    #[test]
    fn without_a_key_nothing_is_asked() {
        let rig = Rig::new();
        let venue = Bitpanda::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Bitpanda, "BTC-EUR");
        let error = venue
            .fetch_candles(&request(&symbol, 2))
            .expect_err("no key");
        assert_eq!(error.kind, ErrorKind::MissingKey);
        assert!(rig.http.urls().is_empty());
    }

    #[test]
    fn a_symbol_that_is_no_market_reaches_no_address() {
        let rig = Rig::new();
        rig.credentials.save_bitpanda("k");
        let venue = Bitpanda::new(&rig.context());
        let symbol = VenueSymbol::new(DataSource::Bitpanda, "../ACCOUNT");
        let error = venue
            .fetch_candles(&request(&symbol, 2))
            .expect_err("refused");
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
        assert!(rig.http.urls().is_empty());
    }
}
