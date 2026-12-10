//! cTrader Open API v2 over JSON: the envelope, `payloadType` numbers, error codes, the account
//! of a token, and prices (trendbars are deltas over the low, everything in 1/100,000).

use crate::error::{Asked, ErrorKind, ProviderError};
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
    pub const ACCOUNTS_TOKEN_INVALIDATED_EVENT: u32 = 2147;
    pub const CLIENT_DISCONNECT_EVENT: u32 = 2148;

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

/// `ProtoOATrendbarPeriod`: each name the app asks for, with the number a server may answer with
/// instead.
const PERIODS: [(&str, u64); 10] = [
    ("M1", 1),
    ("M2", 2),
    ("M3", 3),
    ("M4", 4),
    ("M5", 5),
    ("M10", 6),
    ("M15", 7),
    ("M30", 8),
    ("H1", 9),
    ("D1", 12),
];

/// The period of a trendbar of a native `CTrader` timeframe.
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

/// The name of the period a message states, as a name or a number.
pub fn canonical_period(raw: &Value) -> Option<&'static str> {
    PERIODS
        .iter()
        .find(|(name, code)| raw.as_str() == Some(*name) || raw.as_u64() == Some(*code))
        .map(|(name, _)| *name)
}

/// A price as cTrader writes it, in 1/100,000. The division gives the nearest number there is,
/// so there is nothing to round to the symbol's digits.
pub fn price(raw: i64) -> f64 {
    raw as f64 / PRICE_SCALE
}

/// One message of the connection.
pub struct Message {
    /// The `clientMsgId` of the request this answers.
    pub id: Option<String>,
    pub payload_type: u32,
    pub payload: Value,
}

pub fn envelope(id: &str, payload_type: u32, payload: &Value) -> String {
    json!({ "clientMsgId": id, "payloadType": payload_type, "payload": payload }).to_string()
}

pub fn open_envelope(text: &str) -> Option<Message> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    let payload_type = u32::try_from(value.get("payloadType").and_then(json_u64)?).ok()?;
    let id = value
        .get("clientMsgId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let payload = value
        .get_mut("payload")
        .map_or_else(|| json!({}), Value::take);
    Some(Message {
        id,
        payload_type,
        payload,
    })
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

/// Decodes one historical `ProtoOATrendbar`.
pub fn decode_trendbar(raw: &Value, bar: Timeframe) -> Option<Kline> {
    decode_live_trendbar(raw, None, bar)
}

/// Decodes one `ProtoOATrendbar`; `None` for one of another period. A forming bar has no
/// `deltaClose`: its close is the bid it came with.
///
/// A daily bar is put on the forex day (17:00 New York), whatever hour the server stamps it with,
/// as weeks, months and years are folded from it.
pub fn decode_live_trendbar(raw: &Value, bid: Option<u64>, bar: Timeframe) -> Option<Kline> {
    let parsed: RawTrendbar = serde_json::from_value(raw.clone()).ok()?;
    if let Some(period) = &parsed.period
        && canonical_period(period) != period_name(bar)
    {
        return None;
    }
    let raw_open_ms = parsed.utc_timestamp_in_minutes?.checked_mul(MINUTE_MS)?;
    let (open_time, close_time) = if bar == Timeframe::DAY_1 {
        let open = forex::day_open_ms(forex::trading_day(raw_open_ms));
        (open, Grid::Forex.next_bucket_start_ms(bar, open) - 1)
    } else {
        (raw_open_ms, raw_open_ms + bar.nominal_ms() - 1)
    };
    let raw_low = parsed.low?;
    let above = |delta: u64| raw_low.checked_add_unsigned(delta).map(price);
    let low = price(raw_low);
    let open = above(parsed.delta_open)?;
    let close = match parsed.delta_close {
        Some(delta) => above(delta)?,
        None => bid
            .and_then(|bid| i64::try_from(bid).ok())
            .map_or(low, price),
    };
    Some(Kline {
        open_time,
        close_time,
        open,
        high: above(parsed.delta_high)?.max(open).max(close),
        low: low.min(close),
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
        "REQUEST_FREQUENCY_EXCEEDED"
        | "BLOCKED_PAYLOAD_TYPE"
        | "TOO_MANY_REQUESTS"
        | "RATE_LIMIT_EXCEEDED" => ErrorKind::RateLimited,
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

/// The most bars one `ProtoOAGetTrendbarsReq` is asked for.
pub const MAX_TRENDBARS: usize = 4_000;

/// Builds a `ProtoOAGetTrendbarsReq` (`2137`) payload for `closed` bars. Spotware spends one slot
/// of `count` on the forming bar and leaves that bar out of the answer, so one more is asked for:
/// a request for a single bar of an open market would otherwise come back empty.
pub fn trendbars_request(
    symbol_id: i64,
    period: &str,
    from_ms: i64,
    to_ms: i64,
    closed: usize,
) -> Value {
    json!({
        "symbolId": symbol_id,
        "period": period,
        "fromTimestamp": from_ms,
        "toTimestamp": to_ms,
        "count": closed.saturating_add(1).min(MAX_TRENDBARS) as u32,
    })
}

/// Whether an incoming payload type is a cTrader error envelope (`ERROR_RES` 50 or `OA_ERROR_RES` 2142).
pub fn is_error_payload(payload_type: u32) -> bool {
    matches!(
        payload_type,
        payload_type::ERROR_RES | payload_type::OA_ERROR_RES
    )
}

/// The `errorCode` of a range wider than a trendbar request takes.
pub const INCORRECT_BOUNDARIES: &str = "INCORRECT_BOUNDARIES";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trendbar_decodes_the_deltas_above_its_low() {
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
        let bar = decode_trendbar(&raw, Timeframe::MINUTE_1).expect("bar");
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
        let bar = decode_trendbar(&raw, Timeframe::HOUR_1).expect("bar");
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
        let bar = decode_trendbar(&raw, Timeframe::DAY_1).expect("daily");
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
    fn an_int64_may_be_a_string_and_a_period_a_name_or_a_number() {
        let raw = json!({
            "period": 1,
            "low": "108500",
            "deltaClose": "12",
            "utcTimestampInMinutes": "29913840"
        });
        let bar = decode_trendbar(&raw, Timeframe::MINUTE_1).expect("bar");
        assert_eq!(bar.close, 1.08512);
        assert_eq!(decode_trendbar(&raw, Timeframe::HOUR_1), None);
        assert_eq!(canonical_period(&json!("M1")), Some("M1"));
        assert_eq!(canonical_period(&json!(12)), Some("D1"));
        assert_eq!(canonical_period(&json!("H4")), None);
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
        let live_bar =
            decode_live_trendbar(&live_raw, Some(108_279), Timeframe::MINUTE_1).expect("live bar");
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
        let closed_bar = decode_live_trendbar(&closed_at_low, Some(108_279), Timeframe::MINUTE_1)
            .expect("closed bar");
        assert_eq!(closed_bar.close, 1.08265);
    }
}
