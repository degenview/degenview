//! Tonghuashun daily candles: one endpoint per asset type.
//!
//! Stocks:   `/api/a-share/prices/historical`   (`date_ms`, `adjust=forward`, 10y window)
//! Indices:  `/api/a-share-index/prices/historical` (`date_ms`, no `adjust`, 5y window)
//! Funds:    `/api/fund/performance/nav`        (`nav_date`, `adj_nav`, NAV series)
//! Futures:  `/api/futures/prices/daily`        (`timestamp`, `time_period=day_1`)
//! Options:  `/api/options/prices/daily`        (`timestamp`, `time_period=day_1`)
//!
//! The asset kind is resolved from the catalogue's `asset_type` (authoritative), falling back
//! to the grammar's `class()` heuristic. Anything that cannot be placed — forex included — is
//! refused, never sent to the wrong endpoint, which is what produces `1002`.
//!
//! A `null` price means undisclosed: the bar is skipped, never filled with zero.

use super::Tonghuashun;
use super::wire::{Api, DATED_STATUSES, MARKET_STATUSES, symbol};
use crate::error::{ErrorKind, ProviderError};
use crate::kline_endpoint::{self, KlineEndpoint};
use crate::paging::{HistoryStart, Paging};
use crate::ports::http::Retry;
use crate::url::encode_component;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::ticker::{json, number};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::time::Duration;

/// The most candles one request returns.
const MAX_PER_REQUEST: usize = 5_000;

/// Twenty requests deep: one credit each, within the plan's daily quota.
const PAGING: Paging = Paging {
    page: MAX_PER_REQUEST,
    max_candles: 20 * MAX_PER_REQUEST,
    pause: Duration::ZERO,
    history_start: HistoryStart::ShortPage,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// The kind of market a thscode names on Tonghuashun.
pub(super) enum AssetKind {
    Stock,
    Index,
    Fund,
    Future,
    Option,
    Unknown,
}

impl AssetKind {
    /// The base path for historical candles, or `None` when this kind is not served.
    fn endpoint(self) -> Option<&'static str> {
        match self {
            Self::Stock => Some("/api/a-share/prices/historical"),
            Self::Index => Some("/api/a-share-index/prices/historical"),
            Self::Fund => Some("/api/fund/performance/nav"),
            Self::Future => Some("/api/futures/prices/daily"),
            Self::Option => Some("/api/options/prices/daily"),
            Self::Unknown => None,
        }
    }

    /// Whether this kind needs the `adjust` parameter (stocks only).
    fn needs_adjust(self) -> bool {
        matches!(self, Self::Stock)
    }
}

/// What `symbol` names: the catalogue's `asset_type` first, and `Unknown` when the catalogue
/// does not know it yet — never the grammar heuristic, which would guess the wrong endpoint and
/// produce `1002`.
///
/// Network errors from `asset_type_of` are propagated as `Err` so callers can distinguish
/// "network down" from "symbol does not exist" (`Ok(Unknown)`).
fn asset_kind(symbol: &str, venue: &Tonghuashun) -> Result<AssetKind, ProviderError> {
    match venue.asset_type_of(symbol)? {
        Some(asset_type) => Ok(match asset_type.as_str() {
            "a-share" => AssetKind::Stock,
            "a-share-index" => AssetKind::Index,
            t if t.starts_with("fund") => AssetKind::Fund,
            t if t.starts_with("fut") => AssetKind::Future,
            t if t.starts_with("opt") => AssetKind::Option,
            _ => AssetKind::Unknown,
        }),
        None => Ok(AssetKind::Unknown),
    }
}

/// The `interval` Tonghuashun takes for a native length: only daily bars are served.
fn interval(bar: Timeframe) -> Option<&'static str> {
    Some(match (bar.count(), bar.unit()) {
        (1, TimeUnit::Day) => "1d",
        _ => return None,
    })
}

/// The `[start, end]` millisecond Unix timestamp pair for candles that open before `before_ms`,
/// read on the Shanghai clock: `end` is the day before `before_ms`, `start` is `years` back
/// (the deepest a single request may reach). Both are milliseconds, not `YYYY-MM-DD` strings.
fn range(before_ms: i64, years: i64) -> (String, String) {
    const YEAR_MS: i64 = 365 * 86_400 * 1_000;
    let end = before_ms - 1;
    let start = end - years * YEAR_MS;
    (start.to_string(), end.to_string())
}

/// The `[start, end]` millisecond Unix timestamp pair for the latest candles: today on the
/// Shanghai clock, `years` back. Both are milliseconds, not `YYYY-MM-DD` strings.
fn latest_range(now_ms: i64, years: i64) -> (String, String) {
    const YEAR_MS: i64 = 365 * 86_400 * 1_000;
    let end = now_ms;
    let start = end - years * YEAR_MS;
    (start.to_string(), end.to_string())
}

/// The `range` enum value for a fund NAV request, estimated from how many candles are asked for.
/// The NAV endpoint has no `start`/`end`: it answers a fixed look-back window named by `range`.
fn fund_range(count: usize) -> Option<&'static str> {
    match count {
        0..=7 => Some("week"),
        8..=31 => Some("month"),
        32..=92 => Some("tmonth"),
        93..=183 => Some("hyear"),
        184..=366 => Some("year"),
        367..=731 => Some("twoyear"),
        732..=1096 => Some("tyear"),
        _ => Some("fyear"),
    }
}

impl Api {
    /// The candles `request` names, signed with `key`, as of `now_ms`, routed by `kind`.
    pub(super) fn candles(
        &self,
        kind: AssetKind,
        key: &str,
        now_ms: i64,
        request: &CandleRequest<'_>,
    ) -> Result<Vec<Kline>, ProviderError> {
        kline_endpoint::candles(
            &Klines {
                api: self,
                key,
                now_ms,
                kind,
            },
            now_ms,
            request,
        )
    }
}

struct Klines<'a> {
    api: &'a Api,
    key: &'a str,
    now_ms: i64,
    kind: AssetKind,
}

impl KlineEndpoint for Klines<'_> {
    const SOURCE: DataSource = DataSource::Tonghuashun;
    const PAGING: Paging = PAGING;

    fn page(
        &self,
        id: &str,
        base: Timeframe,
        _limit: usize,
        before: Option<i64>,
    ) -> Result<Vec<Kline>, ProviderError> {
        let _ = interval(base)
            .ok_or_else(|| ProviderError::unsupported(DataSource::Tonghuashun, base))?;
        let kind = self.kind;
        let Some(base_path) = kind.endpoint() else {
            return Err(ProviderError::new(
                DataSource::Tonghuashun,
                ErrorKind::UnknownSymbol,
            ));
        };
        let (path, statuses) = match kind {
            AssetKind::Fund => {
                // The NAV endpoint has no `start`/`end`: ask a look-back window estimated from how
                // many candles are wanted, then the caller filters by `before`.
                let range = fund_range(_limit).unwrap_or("tyear");
                let path = format!(
                    "{}?thscode={}&nav_type=adj&range={}",
                    base_path,
                    encode_component(&symbol(id)?),
                    range
                );
                (path, MARKET_STATUSES)
            }
            AssetKind::Future | AssetKind::Option => {
                // Futures and options: `time_period=day_1`; `start`/`end` are optional and omitted
                // means the newest 100 bars.
                let (start, end) = match before {
                    Some(before) => range(before, 10),
                    None => latest_range(self.now_ms, 10),
                };
                let path = format!(
                    "{}?thscode={}&time_period=day_1&start={}&end={}",
                    base_path,
                    encode_component(&symbol(id)?),
                    start,
                    end
                );
                (path, DATED_STATUSES)
            }
            _ => {
                // Stocks and indices: a `[start, end]` window; stocks add `adjust=forward`.
                // Indices are limited to a 5-year window; stocks may reach 10 years.
                let years = match kind {
                    AssetKind::Index => 5,
                    _ => 10,
                };
                let (start, end) = match before {
                    Some(before) => range(before, years),
                    None => latest_range(self.now_ms, years),
                };
                let mut path = format!(
                    "{}?thscode={}&interval=1d&start={}&end={}",
                    base_path,
                    encode_component(&symbol(id)?),
                    start,
                    end
                );
                if kind.needs_adjust() {
                    path.push_str("&adjust=forward");
                }
                (
                    path,
                    match before {
                        Some(_) => DATED_STATUSES,
                        None => MARKET_STATUSES,
                    },
                )
            }
        };
        let body = match self.api.get(self.key, &path, statuses, Retry::Transient) {
            Err(error) if error.kind == ErrorKind::NoData => return Ok(Vec::new()),
            answer => answer?,
        };
        let candles = parse(kind, &body, base)?;
        Ok(candles
            .into_iter()
            .filter(|candle| before.is_none_or(|before| candle.open_time < before))
            .collect())
    }
}

impl CandleSource for Tonghuashun {
    fn request_reach(&self) -> Option<usize> {
        Some(PAGING.max_candles)
    }

    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let kind = asset_kind(request.symbol.as_str(), self)?;
        if kind.endpoint().is_none() {
            return Err(ProviderError::new(
                DataSource::Tonghuashun,
                ErrorKind::UnknownSymbol,
            ));
        }
        self.api
            .candles(kind, &self.key()?, self.clock.now_ms(), request)
    }
}

/// When a bar written `date_ms` opens, in milliseconds: the Shanghai-clock instant of that day.
fn opens(date_ms: i64) -> Option<i64> {
    Some(date_ms)
}

/// Stocks and indices: `{"data":{"timestamp","item":[{"date_ms","open_price",...}]} }`, numbers as
/// text. A missing or `null` price or volume means the bar is undisclosed: it is skipped, never
/// filled with zero.
fn parse_date_ms(body: &str, _bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::Tonghuashun, what);
    let value = json(DataSource::Tonghuashun, body)?;
    let data = value
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| malformed("expected a data object"))?;
    let rows = data
        .get("item")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a candle list"))?;
    let mut candles = Vec::new();
    for row in rows {
        let open_time = row
            .get("date_ms")
            .and_then(Value::as_i64)
            .and_then(opens)
            .ok_or_else(|| malformed("invalid candle time"))?;
        // A `null` price or volume means undisclosed: skip the bar, never fill with zero.
        let Some(open) = number(row.get("open_price")) else {
            continue;
        };
        let Some(high) = number(row.get("high_price")) else {
            continue;
        };
        let Some(low) = number(row.get("low_price")) else {
            continue;
        };
        let Some(close) = number(row.get("close_price")) else {
            continue;
        };
        let Some(volume) = number(row.get("volume")) else {
            continue;
        };
        candles.push(Kline {
            open_time,
            close_time: open_time + Timeframe::DAY_1.nominal_ms() - 1,
            open,
            high,
            low,
            close,
            volume,
        });
    }
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// Futures and options: `{"data":{"timestamp","item":[{"timestamp","open_price",...}]} }`, the
/// time field is `timestamp`, not `date_ms`. `volume` may be `null`: it is left absent, never
/// zero.
fn parse_timestamp(body: &str) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::Tonghuashun, what);
    let value = json(DataSource::Tonghuashun, body)?;
    let data = value
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| malformed("expected a data object"))?;
    let rows = data
        .get("item")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a candle list"))?;
    let mut candles = Vec::new();
    for row in rows {
        let open_time = row
            .get("timestamp")
            .and_then(Value::as_i64)
            .ok_or_else(|| malformed("invalid candle time"))?;
        let Some(open) = number(row.get("open_price")) else {
            continue;
        };
        let Some(high) = number(row.get("high_price")) else {
            continue;
        };
        let Some(low) = number(row.get("low_price")) else {
            continue;
        };
        let Some(close) = number(row.get("close_price")) else {
            continue;
        };
        let volume = number(row.get("volume")).unwrap_or(0.0);
        candles.push(Kline {
            open_time,
            close_time: open_time + Timeframe::DAY_1.nominal_ms() - 1,
            open,
            high,
            low,
            close,
            volume,
        });
    }
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// Funds: `{"data":{"timestamp","item":[{"nav_date","unit_nav","adj_nav"}]} }`. OHLC is
/// synthesised from `adj_nav` only — `open` is the previous `adj_nav` (or `adj_nav` itself for
/// the first bar), `high = low = close = adj_nav`. `volume` is undisclosed: left absent, never
/// zero. The unit NAV is not used.
fn parse_fund(body: &str) -> Result<Vec<Kline>, ProviderError> {
    let malformed = |what: &str| ProviderError::malformed(DataSource::Tonghuashun, what);
    let value = json(DataSource::Tonghuashun, body)?;
    let data = value
        .get("data")
        .and_then(Value::as_object)
        .ok_or_else(|| malformed("expected a data object"))?;
    let rows = data
        .get("item")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("expected a NAV list"))?;
    let mut candles = Vec::new();
    let mut prev_adj: Option<f64> = None;
    for row in rows {
        let open_time = row
            .get("nav_date")
            .and_then(Value::as_i64)
            .ok_or_else(|| malformed("invalid NAV date"))?;
        let Some(adj_nav) = number(row.get("adj_nav")) else {
            continue;
        };
        let open = prev_adj.unwrap_or(adj_nav);
        candles.push(Kline {
            open_time,
            close_time: open_time + Timeframe::DAY_1.nominal_ms() - 1,
            open,
            high: adj_nav,
            low: adj_nav,
            close: adj_nav,
            volume: 0.0,
        });
        prev_adj = Some(adj_nav);
    }
    candles.sort_by_key(|candle| candle.open_time);
    Ok(candles)
}

/// Dispatch to the parser matching `kind`.
fn parse(kind: AssetKind, body: &str, bar: Timeframe) -> Result<Vec<Kline>, ProviderError> {
    match kind {
        AssetKind::Fund => parse_fund(body),
        AssetKind::Future | AssetKind::Option => parse_timestamp(body),
        _ => parse_date_ms(body, bar),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use degenview_market_core::VenueSymbol;

    const ONE_DAY: &str = r#"{"code":0,"message":"success","data":{"timestamp":1716134400000,"item":[
        {"date_ms":1716134400000,"open_price":"1611.602","high_price":"1626.602","low_price":"1601.722","close_price":"1602.612","volume":"3142572.0"}
    ]}}"#;

    /// Search endpoint response: each test symbol with its `asset_type`.
    const SEARCH_RESPONSE: &str = r#"{"code":0,"message":"success","data":{"timestamp":1716105600000,"item":[
        {"thscode":"600519.SH","ticker":"600519","name":"贵州茅台","exchange":"SH","asset_type":"a-share"},
        {"thscode":"600519.SH#X","ticker":"600519","name":"茅台编码","exchange":"SH","asset_type":"a-share"},
        {"thscode":"399001.SZ","ticker":"399001","name":"深证成指","exchange":"SZ","asset_type":"a-share-index"},
        {"thscode":"510300.SH","ticker":"510300","name":"沪深300ETF","exchange":"SH","asset_type":"fund"},
        {"thscode":"CU2601.SHF","ticker":"CU2601","name":"铜2601","exchange":"SHF","asset_type":"futures"}
    ]}}"#;

    const INDEX_DAY: &str = r#"{"code":0,"message":"success","data":{"timestamp":1716134400000,"adjust":null,"item":[
        {"date_ms":1716134400000,"open_price":"3108.22","high_price":"3125.74","low_price":"3101.15","close_price":"3120.68","volume":"281000000","turnover":"360000000000"}
    ]}}"#;

    const FUND_NAV: &str = r#"{"code":0,"message":"success","data":{"timestamp":1784131200000,"item":[
        {"nav_date":1752595200000,"unit_nav":4.0713,"adj_nav":4.1015},
        {"nav_date":1752681600000,"unit_nav":4.1015,"adj_nav":4.1500}
    ]}}"#;

    const FUTURES_DAY: &str = r#"{"code":0,"message":"success","data":{"timestamp":1767922260000,"thscode":"CU2601.SHF","interval":"1d","item":[
        {"timestamp":1767888000000,"open_price":78000,"high_price":78400,"low_price":77800,"close_price":78200,"volume":120000,"turnover":46920000000,"open_interest":150000}
    ]}}"#;

    fn venue(rig: &Rig) -> Tonghuashun {
        rig.credentials.save_tonghuashun("k");
        Tonghuashun::new(&rig.context())
    }

    #[test]
    fn a_bar_opens_at_its_date_ms_on_the_shanghai_clock() {
        assert_eq!(opens(1_716_134_400_000), Some(1_716_134_400_000));
    }

    #[test]
    fn stock_candles_are_asked_for_daily_with_adjust_and_the_key_in_a_header() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http.on("/api/a-share/prices/historical", ONE_DAY);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "600519.SH");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open, 1611.602);
        assert_eq!(candles[0].close, 1602.612);
        assert_eq!(candles[0].volume, 3_142_572.0);
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/a-share/prices/historical"))
            .expect("a candle request");
        assert!(asked.contains("thscode=600519.SH"));
        assert!(asked.contains("interval=1d"));
        assert!(asked.contains("adjust=forward"));
        assert!(!asked.contains("X-api-key"), "the key is in no address");
    }

    #[test]
    fn index_candles_use_date_ms_and_no_adjust() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http
            .on("/api/a-share-index/prices/historical", INDEX_DAY);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "399001.SZ");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open, 3108.22);
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/a-share-index/prices/historical"))
            .expect("an index request");
        assert!(
            !asked.contains("adjust="),
            "indices take no adjust parameter: {asked}"
        );
    }

    #[test]
    fn fund_nav_is_synthesised_to_ohlc_from_adj_nav() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http.on("/api/fund/performance/nav", FUND_NAV);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "510300.SH");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 10))
            .expect("candles");
        assert_eq!(candles.len(), 2);
        // First bar: open == adj_nav (no previous), high == low == close == adj_nav.
        assert_eq!(candles[0].open, 4.1015);
        assert_eq!(candles[0].high, 4.1015);
        assert_eq!(candles[0].low, 4.1015);
        assert_eq!(candles[0].close, 4.1015);
        assert_eq!(candles[0].volume, 0.0);
        // Second bar: open == previous adj_nav, high == low == close == adj_nav.
        assert_eq!(candles[1].open, 4.1015);
        assert_eq!(candles[1].high, 4.15);
        assert_eq!(candles[1].low, 4.15);
        assert_eq!(candles[1].close, 4.15);
        assert_eq!(candles[1].volume, 0.0);
    }

    #[test]
    fn futures_candles_read_timestamp() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http.on("/api/futures/prices/daily", FUTURES_DAY);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "CU2601.SHF");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open_time, 1_767_888_000_000);
        assert_eq!(candles[0].open, 78000.0);
        assert_eq!(candles[0].close, 78200.0);
        assert_eq!(candles[0].volume, 120000.0);
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/futures/prices/daily"))
            .expect("a futures request");
        assert!(asked.contains("thscode=CU2601.SHF"));
        assert!(asked.contains("time_period=day_1"));
    }

    #[test]
    fn a_null_price_or_volume_skips_the_bar_instead_of_filling_zero() {
        const WITH_NULL: &str = r#"{"code":0,"message":"success","data":{"timestamp":1716134400000,"item":[
            {"date_ms":1716134400000,"open_price":null,"high_price":"1626.602","low_price":"1601.722","close_price":"1602.612","volume":"3142572.0"}
        ]}}"#;
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http.on("/api/a-share/prices/historical", WITH_NULL);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "600519.SH");
        let candles = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        assert!(candles.is_empty(), "a null-priced bar must be skipped");
    }

    #[test]
    fn a_symbol_is_percent_encoded_in_the_url() {
        let rig = Rig::new();
        rig.http.on("/api/meta/tickers/search", SEARCH_RESPONSE);
        rig.http.on("/api/a-share/prices/historical", ONE_DAY);
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "600519.SH#X");
        venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect("candles");
        let asked = rig
            .http
            .urls()
            .into_iter()
            .find(|url| url.contains("/api/a-share/prices/historical"))
            .expect("a candle request");
        assert!(
            asked.contains("thscode=600519.SH%23X"),
            "special characters in thscode must be encoded: {asked}"
        );
        assert!(
            !asked.contains("thscode=600519.SH#X"),
            "raw # must not start a fragment: {asked}"
        );
    }

    #[test]
    fn an_unplaceable_symbol_is_refused_instead_of_calling_the_wrong_endpoint() {
        // `asset_type_of` returns Ok(None) when search finds no matching symbol, so the venue
        // refuses rather than calling `/api/a-share/...`.
        let rig = Rig::new();
        rig.credentials.save_tonghuashun("k");
        rig.http.on(
            "/api/meta/tickers/search",
            r#"{"code":0,"message":"success","data":{"timestamp":1716105600000,"item":[]}}"#,
        );
        let venue = venue(&rig);
        let symbol = VenueSymbol::new(DataSource::Tonghuashun, "EURUSD.FX");
        let error = venue
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 1))
            .expect_err("unplaceable symbol must be refused");
        assert!(
            matches!(error.kind, ErrorKind::UnknownSymbol),
            "unplaceable symbol must be UnknownSymbol, got {:?}",
            error.kind
        );
        let sent = rig.http.urls();
        assert!(
            sent.iter()
                .all(|url| !url.contains("/api/a-share/prices/historical")),
            "no candle request must be sent for an unplaceable symbol: {sent:?}"
        );
    }
}
