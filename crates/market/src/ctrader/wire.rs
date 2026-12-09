//! cTrader Open API v2 JSON wire protocol (`payloadType` IDs, error mapping, and delta-encoded
//! trendbar / scaled spot price decoding).

use crate::error::{Asked, ErrorKind, ProviderError};
use crate::ports::ctrader::CTraderSpotEvent;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde::Deserialize;
use serde_json::{Value, json};

pub const LIVE_WS_URL: &str = "wss://live.ctraderapi.com:5036";
pub const LIVE_WS_HOST: &str = "live.ctraderapi.com";
pub const DEMO_WS_URL: &str = "wss://demo.ctraderapi.com:5036";
pub const DEMO_WS_HOST: &str = "demo.ctraderapi.com";
pub const WS_PORT: u16 = 5036;

/// Spotware `ProtoPayloadType` / `ProtoOAPayloadType` numeric identifiers.
pub mod payload_type {
    pub const ERROR_RES: u32 = 50;
    pub const HEARTBEAT_EVENT: u32 = 51;

    pub const APPLICATION_AUTH_REQ: u32 = 2100;
    pub const APPLICATION_AUTH_RES: u32 = 2101;
    pub const ACCOUNT_AUTH_REQ: u32 = 2102;
    pub const ACCOUNT_AUTH_RES: u32 = 2103;

    pub const ASSET_LIST_REQ: u32 = 2112;
    pub const ASSET_LIST_RES: u32 = 2113;
    pub const SYMBOLS_LIST_REQ: u32 = 2114;
    pub const SYMBOLS_LIST_RES: u32 = 2115;
    pub const SYMBOL_BY_ID_REQ: u32 = 2116;
    pub const SYMBOL_BY_ID_RES: u32 = 2117;

    pub const SUBSCRIBE_SPOTS_REQ: u32 = 2127;
    pub const SUBSCRIBE_SPOTS_RES: u32 = 2128;
    pub const UNSUBSCRIBE_SPOTS_REQ: u32 = 2129;
    pub const UNSUBSCRIBE_SPOTS_RES: u32 = 2130;
    pub const SPOT_EVENT: u32 = 2131;

    pub const SUBSCRIBE_LIVE_TRENDBAR_REQ: u32 = 2135;
    pub const UNSUBSCRIBE_LIVE_TRENDBAR_REQ: u32 = 2136;
    pub const GET_TRENDBARS_REQ: u32 = 2137;
    pub const GET_TRENDBARS_RES: u32 = 2138;

    pub const OA_ERROR_RES: u32 = 2142;

    pub const GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ: u32 = 2149;
    pub const GET_ACCOUNTS_BY_ACCESS_TOKEN_RES: u32 = 2150;

    pub const ACCOUNT_DISCONNECT_EVENT: u32 = 2164;
    pub const SUBSCRIBE_LIVE_TRENDBAR_RES: u32 = 2165;
    pub const UNSUBSCRIBE_LIVE_TRENDBAR_RES: u32 = 2166;

    pub const REFRESH_TOKEN_REQ: u32 = 2173;
    pub const REFRESH_TOKEN_RES: u32 = 2174;
}

/// cTrader scales spot prices and trendbar prices by `10^5`.
const PRICE_SCALE: f64 = 100_000.0;
const MINUTE_MS: i64 = 60_000;

pub fn endpoint(environment: CTraderEnvironment) -> (&'static str, &'static str, u16) {
    match environment {
        CTraderEnvironment::Live => (LIVE_WS_URL, LIVE_WS_HOST, WS_PORT),
        CTraderEnvironment::Demo => (DEMO_WS_URL, DEMO_WS_HOST, WS_PORT),
    }
}

/// Spotware `ProtoOATrendbarPeriod` string token for a native `CTrader` timeframe.
pub fn period_name(timeframe: Timeframe) -> Option<&'static str> {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => Some("M1"),
        (TimeUnit::Minute, 2) => Some("M2"),
        (TimeUnit::Minute, 3) => Some("M3"),
        (TimeUnit::Minute, 4) => Some("M4"),
        (TimeUnit::Minute, 5) => Some("M5"),
        (TimeUnit::Minute, 10) => Some("M10"),
        (TimeUnit::Minute, 15) => Some("M15"),
        (TimeUnit::Minute, 30) => Some("M30"),
        (TimeUnit::Hour, 1) => Some("H1"),
        (TimeUnit::Day, 1) => Some("D1"),
        _ => None,
    }
}

/// Numeric `ProtoOATrendbarPeriod` code corresponding to [`period_name`], for servers that emit
/// enum numbers instead of string names.
pub fn period_code(timeframe: Timeframe) -> Option<u32> {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => Some(1),
        (TimeUnit::Minute, 2) => Some(2),
        (TimeUnit::Minute, 3) => Some(3),
        (TimeUnit::Minute, 4) => Some(4),
        (TimeUnit::Minute, 5) => Some(5),
        (TimeUnit::Minute, 10) => Some(6),
        (TimeUnit::Minute, 15) => Some(7),
        (TimeUnit::Minute, 30) => Some(8),
        (TimeUnit::Hour, 1) => Some(9),
        (TimeUnit::Day, 1) => Some(12),
        _ => None,
    }
}

/// Whether `raw_period` (JSON string like `"M1"` or enum integer like `1`) matches `expected`.
pub fn matches_period(raw_period: Option<&Value>, expected: Timeframe) -> bool {
    let Some(raw) = raw_period else {
        return true;
    };
    if let Some(text) = raw.as_str() {
        return period_name(expected) == Some(text);
    }
    if let Some(code) = raw.as_u64() {
        return period_code(expected).map(u64::from) == Some(code);
    }
    false
}

pub fn scale_price(raw: i64, digits: Option<u8>) -> f64 {
    round_digits(raw as f64 / PRICE_SCALE, digits)
}

pub fn scale_unsigned_price(raw: u64, digits: Option<u8>) -> f64 {
    round_digits(raw as f64 / PRICE_SCALE, digits)
}

fn round_digits(value: f64, digits: Option<u8>) -> f64 {
    let Some(digits) = digits else {
        return value;
    };
    let factor = 10_f64.powi(digits.min(8) as i32);
    (value * factor).round() / factor
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTrendbar {
    #[serde(default, deserialize_with = "de_i64_opt")]
    volume: Option<i64>,
    #[serde(default)]
    period: Option<Value>,
    #[serde(default, deserialize_with = "de_i64_opt")]
    low: Option<i64>,
    #[serde(default, deserialize_with = "de_u64")]
    delta_open: u64,
    #[serde(default, deserialize_with = "de_u64_opt")]
    delta_close: Option<u64>,
    #[serde(default, deserialize_with = "de_u64")]
    delta_high: u64,
    #[serde(default, deserialize_with = "de_i64_opt")]
    utc_timestamp_in_minutes: Option<i64>,
}

fn de_i64_opt<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    Ok(val.as_ref().and_then(json_i64))
}

fn de_u64<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    Ok(val.as_ref().and_then(json_u64).unwrap_or(0))
}

fn de_u64_opt<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u64>, D::Error> {
    let val = Option::<Value>::deserialize(deserializer)?;
    Ok(val.as_ref().and_then(json_u64))
}

/// Parses either a JSON integer or numeric string as `i64` (protobuf JSON compatibility).
pub fn json_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
}

/// Parses either a JSON integer or numeric string as `u64` (protobuf JSON compatibility).
pub fn json_u64(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_i64().and_then(|i| u64::try_from(i).ok()))
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
}

/// Decodes one `ProtoOASpotEvent` (`2131`) payload into a [`CTraderSpotEvent`].
pub fn parse_spot_event(payload: &Value) -> Option<CTraderSpotEvent> {
    let symbol_id = payload.get("symbolId").and_then(json_i64)?;
    let bid = payload.get("bid").and_then(json_u64);
    let ask = payload.get("ask").and_then(json_u64);
    let timestamp_ms = payload.get("timestamp").and_then(json_i64);
    let session_close = payload.get("sessionClose").and_then(json_u64);
    let trendbars = payload
        .get("trendbar")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Some(CTraderSpotEvent {
        symbol_id,
        bid,
        ask,
        timestamp_ms,
        session_close,
        trendbars,
    })
}

/// Decodes one `ProtoOATrendbar` JSON object into a [`Kline`].
///
/// For `1D`, `open_time` is aligned onto `Grid::Forex` (`forex::day_open_ms(trading_day)`), so
/// daily, weekly, monthly, quarterly, and yearly charts follow the 17:00 New York rollover even
/// if a server emits UTC-midnight daily timestamps.
pub fn decode_trendbar(raw: &Value, bar: Timeframe, digits: Option<u8>) -> Option<Kline> {
    decode_live_trendbar(raw, None, bar, digits)
}

/// Decodes one live or historical `ProtoOATrendbar`, falling back to `spot_price_raw` (from the
/// enclosing `ProtoOASpotEvent`'s `bid` or `ask`) when Spotware omits `deltaClose` on forming bars.
pub fn decode_live_trendbar(
    raw: &Value,
    spot_price_raw: Option<u64>,
    bar: Timeframe,
    digits: Option<u8>,
) -> Option<Kline> {
    let parsed: RawTrendbar = serde_json::from_value(raw.clone()).ok()?;
    if !matches_period(parsed.period.as_ref(), bar) {
        return None;
    }
    let minutes = parsed.utc_timestamp_in_minutes?;
    let raw_low = parsed.low?;
    let raw_open_ms = minutes.checked_mul(MINUTE_MS)?;
    let (open_time, close_time) = if bar == Timeframe::DAY_1 {
        let day = forex::trading_day(raw_open_ms);
        let open = forex::day_open_ms(day);
        let next = Grid::Forex.next_bucket_start_ms(bar, open);
        (open, next - 1)
    } else {
        (raw_open_ms, raw_open_ms + bar.nominal_ms() - 1)
    };
    let open_raw = raw_low.checked_add_unsigned(parsed.delta_open)?;
    let high_raw = raw_low.checked_add_unsigned(parsed.delta_high)?;
    let close_raw = match parsed.delta_close {
        Some(delta_close) => raw_low.checked_add_unsigned(delta_close)?,
        None => spot_price_raw
            .and_then(|price| i64::try_from(price).ok())
            .unwrap_or(raw_low),
    };
    let raw_low_price = scale_price(raw_low, digits);
    let open = scale_price(open_raw, digits);
    let close = scale_price(close_raw, digits);
    let high = scale_price(high_raw, digits)
        .max(open)
        .max(raw_low_price)
        .max(close);
    let low = raw_low_price.min(open).min(close);
    Some(Kline {
        open_time,
        close_time,
        open,
        high,
        low,
        close,
        volume: parsed.volume.unwrap_or(0).max(0) as f64,
    })
}

/// Classifies a `ProtoOAErrorRes` (`2142`) or `ProtoErrorRes` (`50`) payload into a [`ProviderError`].
pub fn classify_error_payload(asked: Asked, payload: &Value) -> ProviderError {
    let code = payload
        .get("errorCode")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let description = payload.get("description").and_then(Value::as_str);
    classify_error(asked, code, description)
}

pub fn classify_error(asked: Asked, code: &str, description: Option<&str>) -> ProviderError {
    let upper = code.trim().to_ascii_uppercase();
    let kind = match upper.as_str() {
        "REQUEST_FREQUENCY_EXCEEDED" | "TOO_MANY_REQUESTS" | "RATE_LIMIT_EXCEEDED" => {
            ErrorKind::RateLimited
        }
        "CH_ACCESS_TOKEN_INVALID"
        | "OA_AUTH_TOKEN_EXPIRED"
        | "CH_CLIENT_AUTH_FAILURE"
        | "CH_CLIENT_NOT_AUTHENTICATED"
        | "CH_CTID_TRADER_ACCOUNT_NOT_FOUND"
        | "ACCOUNT_NOT_AUTHORIZED"
        | "CANT_ROUTE_REQUEST"
        | "INVALID_TOKEN" => ErrorKind::Unauthorized,
        "SYMBOL_NOT_FOUND" | "UNKNOWN_SYMBOL" if asked == Asked::Markets => {
            ErrorKind::UnknownSymbol
        }
        _ => {
            let reason = match (code.trim(), description.map(str::trim)) {
                ("", Some(desc)) if !desc.is_empty() => Some(desc.to_owned()),
                (code, Some(desc)) if !code.is_empty() && !desc.is_empty() => {
                    Some(format!("{code}: {desc}"))
                }
                (code, _) if !code.is_empty() => Some(code.to_owned()),
                _ => None,
            };
            return ProviderError::refused_because(DataSource::CTrader, reason.as_deref());
        }
    };
    ProviderError::new(DataSource::CTrader, kind)
}

/// Extracts the `ctidTraderAccountId` field from an account-scoped response, or resolves the
/// matching account from a `ProtoOAGetAccountListByAccessTokenRes` (`2150`) payload.
pub fn resolve_account_id(
    login: &CTraderCredentials,
    accounts_payload: &Value,
) -> Result<u64, ProviderError> {
    let accounts = accounts_payload
        .get("ctidTraderAccount")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ProviderError::malformed(DataSource::CTrader, "expected ctidTraderAccount list")
        })?;
    let want_live = login.environment.is_live();
    let explicit = login.account_id.trim();
    if !explicit.is_empty() {
        let parsed = explicit.parse::<u64>().map_err(|_| {
            ProviderError::refused(
                DataSource::CTrader,
                format!("Invalid cTrader Account ID '{explicit}'"),
            )
        })?;
        for account in accounts {
            let id = account.get("ctidTraderAccountId").and_then(json_u64);
            let trader_login = account.get("traderLogin").and_then(json_u64);
            if id == Some(parsed) || trader_login == Some(parsed) {
                return id.ok_or_else(|| {
                    ProviderError::malformed(DataSource::CTrader, "missing ctidTraderAccountId")
                });
            }
        }
        return Err(ProviderError::new(
            DataSource::CTrader,
            ErrorKind::Unauthorized,
        ));
    }

    accounts
        .iter()
        .find(|account| {
            let is_live = account
                .get("isLive")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            is_live == want_live
        })
        .and_then(|account| account.get("ctidTraderAccountId").and_then(json_u64))
        .ok_or_else(|| {
            let env_name = match login.environment {
                CTraderEnvironment::Live => "Live",
                CTraderEnvironment::Demo => "Demo",
            };
            ProviderError::refused(
                DataSource::CTrader,
                format!("No {env_name} cTrader trading account found for this token"),
            )
        })
}

/// Builds a `ProtoOAGetTrendbarsReq` (`2137`) payload.
pub fn trendbars_request(
    account_id: u64,
    symbol_id: i64,
    period: &str,
    from_ms: i64,
    to_ms: i64,
    count: usize,
) -> Value {
    json!({
        "ctidTraderAccountId": account_id,
        "symbolId": symbol_id,
        "period": period,
        "fromTimestamp": from_ms,
        "toTimestamp": to_ms,
        "count": count as u32,
    })
}

/// Whether an incoming payload type is a cTrader error envelope (`ERROR_RES` 50 or `OA_ERROR_RES` 2142).
pub fn is_error_payload(payload_type: u32) -> bool {
    matches!(
        payload_type,
        payload_type::ERROR_RES | payload_type::OA_ERROR_RES
    )
}

/// Whether `payload` represents cTrader's `INCORRECT_BOUNDARIES` range error.
pub fn is_incorrect_boundaries(payload: &Value) -> bool {
    payload
        .get("errorCode")
        .and_then(Value::as_str)
        .is_some_and(|code| code.eq_ignore_ascii_case("INCORRECT_BOUNDARIES"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trendbar_decodes_deltas_and_rounds_to_digits() {
        // 2026-11-16T12:00:00Z = 1_794_830_400_000 ms = 29_913_840 minutes
        let raw = json!({
            "volume": 234,
            "period": "M1",
            "low": 108_500,
            "deltaOpen": 12,
            "deltaClose": 25,
            "deltaHigh": 40,
            "utcTimestampInMinutes": 29_913_840
        });
        let bar = decode_trendbar(&raw, Timeframe::MINUTE_1, Some(5)).expect("bar");
        assert_eq!(bar.open_time, 1_794_830_400_000);
        assert_eq!(bar.close_time, 1_794_830_459_999);
        assert_eq!(bar.low, 1.08500);
        assert_eq!(bar.open, 1.08512);
        assert_eq!(bar.close, 1.08525);
        assert_eq!(bar.high, 1.08540);
        assert_eq!(bar.volume, 234.0);
    }

    #[test]
    fn trendbar_accepts_omitted_zero_deltas_and_numeric_period() {
        let raw = json!({
            "volume": 0,
            "period": 9,
            "low": 265_000_000,
            "utcTimestampInMinutes": 29_913_840
        });
        let bar = decode_trendbar(&raw, Timeframe::HOUR_1, Some(2)).expect("bar");
        assert_eq!(bar.open, 2650.0);
        assert_eq!(bar.high, 2650.0);
        assert_eq!(bar.low, 2650.0);
        assert_eq!(bar.close, 2650.0);
        assert_eq!(bar.volume, 0.0);
    }

    #[test]
    fn daily_trendbar_aligns_to_forex_rollover() {
        // Sunday 2026-11-15T22:00:00Z = 1_794_780_000_000 ms = 29_913_000 min (Monday forex day)
        let raw = json!({
            "volume": 5000,
            "period": "D1",
            "low": 108_000,
            "deltaHigh": 500,
            "utcTimestampInMinutes": 29_913_000
        });
        let bar = decode_trendbar(&raw, Timeframe::DAY_1, Some(5)).expect("daily");
        assert_eq!(
            bar.open_time,
            forex::day_open_ms(forex::trading_day(1_794_780_000_000))
        );
    }

    #[test]
    fn resolves_account_by_id_login_or_environment() {
        let payload = json!({
            "ctidTraderAccount": [
                {"ctidTraderAccountId": 1001, "traderLogin": 5001, "isLive": false},
                {"ctidTraderAccountId": 2002, "traderLogin": 6002, "isLive": true}
            ]
        });
        let demo = CTraderCredentials {
            environment: CTraderEnvironment::Demo,
            ..CTraderCredentials::default()
        };
        assert_eq!(resolve_account_id(&demo, &payload), Ok(1001));

        let by_login = CTraderCredentials {
            account_id: "6002".into(),
            environment: CTraderEnvironment::Live,
            ..CTraderCredentials::default()
        };
        assert_eq!(resolve_account_id(&by_login, &payload), Ok(2002));
    }

    #[test]
    fn error_codes_classify_to_typed_kinds() {
        assert_eq!(
            classify_error(Asked::Markets, "SYMBOL_NOT_FOUND", None).kind,
            ErrorKind::UnknownSymbol
        );
        assert_eq!(
            classify_error(Asked::List, "SYMBOL_NOT_FOUND", None).kind,
            ErrorKind::Refused(Some("SYMBOL_NOT_FOUND".to_owned()))
        );
        assert_eq!(
            classify_error(Asked::Markets, "OA_AUTH_TOKEN_EXPIRED", None).kind,
            ErrorKind::Unauthorized
        );
        assert_eq!(
            classify_error(Asked::Markets, "REQUEST_FREQUENCY_EXCEEDED", None).kind,
            ErrorKind::RateLimited
        );
    }

    #[test]
    fn parses_spot_event_with_stringified_and_numeric_int64s() {
        let payload = json!({
            "ctidTraderAccountId": "42001",
            "symbolId": "1",
            "bid": "108512",
            "ask": 108_520,
            "timestamp": "1794830400000",
            "sessionClose": "108000",
            "trendbar": [{
                "low": "108500",
                "deltaClose": "12",
                "utcTimestampInMinutes": "29913840"
            }]
        });
        let event = parse_spot_event(&payload).expect("spot");
        assert_eq!(event.symbol_id, 1);
        assert_eq!(event.bid, Some(108_512));
        assert_eq!(event.ask, Some(108_520));
        assert_eq!(event.timestamp_ms, Some(1_794_830_400_000));
        assert_eq!(event.session_close, Some(108_000));
        assert_eq!(event.trendbars.len(), 1);
        let bar = decode_trendbar(&event.trendbars[0], Timeframe::MINUTE_1, Some(5)).expect("bar");
        assert_eq!(bar.close, 1.08512);
    }

    #[test]
    fn live_trendbar_without_delta_close_uses_spot_bid() {
        let live_raw = json!({
            "volume": 20,
            "period": 1,
            "low": 108_265,
            "deltaOpen": 4,
            "deltaHigh": 14,
            "utcTimestampInMinutes": 29_947_390
        });
        let live_bar = decode_live_trendbar(&live_raw, Some(108_279), Timeframe::MINUTE_1, Some(5))
            .expect("live bar");
        assert_eq!(live_bar.open, 1.08269);
        assert_eq!(live_bar.high, 1.08279);
        assert_eq!(live_bar.low, 1.08265);
        assert_eq!(live_bar.close, 1.08279);

        // Explicit `deltaClose: 0` (closed bar at the candle low) must take precedence over spot.
        let closed_at_low = json!({
            "volume": 20,
            "period": 1,
            "low": 108_265,
            "deltaOpen": 4,
            "deltaClose": 0,
            "deltaHigh": 14,
            "utcTimestampInMinutes": 29_947_390
        });
        let closed_bar =
            decode_live_trendbar(&closed_at_low, Some(108_279), Timeframe::MINUTE_1, Some(5))
                .expect("closed bar");
        assert_eq!(closed_bar.close, 1.08265);
    }
}
