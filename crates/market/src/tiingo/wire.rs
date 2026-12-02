//! What Tiingo answers to and in: the token every request carries, the forex endpoints, what their
//! statuses mean, and the shapes of a price row and of a quote on the socket.

use super::Tiingo;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Http, Pace, Request, Retry};
use degenview_market_core::calendar::{iso8601, parse_timestamp};
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline};
use serde_json::Value;
use std::sync::Arc;

const API: &str = "https://api.tiingo.com/tiingo/fx";

/// A request for prices: a 401 or 403 refuses the token (`{"detail":"Invalid token."}`). An
/// instrument Tiingo does not list is answered with an empty list, not a status.
const STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// A price page of half-hour bars is the largest answer: about 800 KB.
const MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

impl Tiingo {
    /// The saved token, once per answer.
    pub(super) fn token(&self) -> Result<String, ProviderError> {
        self.credentials
            .tiingo()
            .map(|token| token.trim().to_owned())
            .filter(|token| !token.is_empty())
            .ok_or(ProviderError::new(
                DataSource::Tiingo,
                ErrorKind::MissingKey,
            ))
    }
}

/// Tiingo's forex REST API over the venue's `Http`. Every request keeps Tiingo's gap
/// (`Pace::Tiingo`) and is not asked again on failure: each costs a share of the plan, which
/// `history` counts.
pub(super) struct Api {
    http: Arc<dyn Http>,
}

impl Api {
    pub(super) fn new(http: Arc<dyn Http>) -> Self {
        Self { http }
    }

    fn get(&self, token: &str, url: &str) -> Result<String, ProviderError> {
        let authorization = format!("Token {token}");
        self.http.fetch(
            DataSource::Tiingo,
            &Request::get(url)
                .headers(&[("Authorization", authorization.as_str())])
                .retry(Retry::Never)
                .max_body_bytes(MAX_BODY_BYTES)
                .paced(Pace::Tiingo)
                .statuses(STATUSES),
        )
    }

    /// The half-hour bars of `id` on the UTC days `first_day` to `last_day`, both included (days
    /// since the epoch). Tiingo takes whole dates: a time of day in them is ignored.
    pub(super) fn half_hours(
        &self,
        token: &str,
        id: &str,
        first_day: i64,
        last_day: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let url = format!(
            "{API}/{id}/prices?startDate={}&endDate={}&resampleFreq=30min",
            date(first_day),
            date(last_day),
        );
        parse_prices(id, &self.get(token, &url)?)
    }

    /// The top of the book of one pair: what Settings ▸ Tiingo ▸ Test Connection asks.
    pub(super) fn top(&self, token: &str, id: &str) -> Result<(), ProviderError> {
        self.get(token, &format!("{API}/top?tickers={id}"))
            .map(|_| ())
    }
}

/// `YYYY-MM-DD` of a day since the epoch.
fn date(day: i64) -> String {
    iso8601(day * 86_400_000)[..10].to_owned()
}

/// The instant a Tiingo timestamp names: `2020-01-01T00:00:00.000Z` on REST,
/// `2026-11-30T10:31:49.705000+00:00` on the socket. Both are UTC; the fraction is dropped.
fn instant(text: &str) -> Option<i64> {
    parse_timestamp(text.get(..19)?)
}

/// The decimal places `id` is quoted to, as OANDA and TradingView quote it (their price scales,
/// read 2026-12-02): pipettes for currency pairs, thousandths for yen and forint pairs, gold,
/// platinum, palladium and oil, tenths for index CFDs.
fn quoted_decimals(id: &str) -> i32 {
    match id {
        "xauusd" | "xptusd" | "xpdusd" | "usoilusd" | "ukoilusd" => 3,
        "xagusd" | "copperusd" => 5,
        // The index CFDs, named for their index: `us500usd`, `jpn225jpy`.
        _ if id.bytes().any(|byte| byte.is_ascii_digit()) => 1,
        _ if id.ends_with("jpy") || id.ends_with("huf") => 3,
        _ => 5,
    }
}

/// Tiingo sends the middle of bid and ask, which runs past the places the market is quoted in
/// (`1.423155` for a pair quoted to `1.42316`): every price is taken in at those places.
fn quoted(id: &str, price: f64) -> f64 {
    let scale = 10f64.powi(quoted_decimals(id));
    (price * scale).round() / scale
}

/// `[{"date", "ticker", "open", "high", "low", "close"}]` of `id`, oldest first: quotes have no
/// volume.
pub(super) fn parse_prices(id: &str, body: &str) -> Result<Vec<Kline>, ProviderError> {
    let rows: Vec<Value> = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Tiingo, error))?;
    rows.iter()
        .map(|row| {
            let price = |field: &str| {
                row.get(field)
                    .and_then(Value::as_f64)
                    .map(|price| quoted(id, price))
            };
            let open_time = row.get("date").and_then(Value::as_str).and_then(instant);
            match (
                open_time,
                price("open"),
                price("high"),
                price("low"),
                price("close"),
            ) {
                (Some(open_time), Some(open), Some(high), Some(low), Some(close)) => Ok(Kline {
                    open_time,
                    close_time: open_time + super::HALF_HOUR_MS - 1,
                    open,
                    high,
                    low,
                    close,
                    volume: 0.0,
                }),
                _ => Err(ProviderError::malformed(
                    DataSource::Tiingo,
                    "a price row without its date or prices",
                )),
            }
        })
        .collect()
}

/// One top-of-book update of the socket.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tick {
    pub symbol: String,
    pub at_ms: i64,
    pub price: f64,
}

/// `{"service":"fx","messageType":"A","data":["Q", ticker, date, bidSize, bid, mid, askSize,
/// ask]}`: the mid price, or the middle of bid and ask when Tiingo left it out. Heartbeats and
/// subscription answers are no tick, and neither is a quote while the market is closed (Tiingo
/// quotes through the weekend).
pub(super) fn parse_tick(text: &str) -> Option<Tick> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("messageType")?.as_str()? != "A" {
        return None;
    }
    let data = value.get("data")?.as_array()?;
    if data.first()?.as_str()? != "Q" {
        return None;
    }
    let number = |index: usize| data.get(index).and_then(Value::as_f64);
    let price = number(5).or_else(|| Some((number(4)? + number(7)?) / 2.0))?;
    let symbol = data.get(1)?.as_str()?.to_lowercase();
    let price = quoted(&symbol, price);
    Some(Tick {
        symbol,
        at_ms: instant(data.get(2)?.as_str()?)?,
        price,
    })
    .filter(|tick| tick.price.is_finite() && tick.price > 0.0 && forex::is_open(tick.at_ms))
}

/// What the socket is told once connected: the pairs to follow, every update of each.
pub(super) fn subscription(token: &str, symbols: &[String]) -> String {
    serde_json::json!({
        "eventName": "subscribe",
        "authorization": token,
        "eventData": { "thresholdLevel": 5, "tickers": symbols },
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_row_is_a_half_hour_without_volume() {
        let body = r#"[{"date":"2020-01-01T00:00:00.000Z","ticker":"eurusd","open":1.123315,"high":1.12332,"low":1.12329,"close":1.12332}]"#;
        let candles = parse_prices("eurusd", body).unwrap();
        assert_eq!(candles.len(), 1);
        assert_eq!(candles[0].open_time, 1_577_836_800_000);
        assert_eq!(candles[0].close_time, 1_577_836_800_000 + 30 * 60_000 - 1);
        assert_eq!(candles[0].close, 1.12332);
        assert_eq!(candles[0].volume, 0.0);
        assert!(parse_prices("eurusd", "[]").unwrap().is_empty());
        assert!(parse_prices("eurusd", r#"[{"date":"x"}]"#).is_err());
    }

    #[test]
    fn a_quote_gives_its_mid_price_and_a_heartbeat_gives_nothing() {
        let quote = r#"{"service":"fx","messageType":"A","data":["Q","EURAUD","2026-11-30T10:31:49.705000+00:00",1000000.0,1.64763,1.64767,1000000.0,1.64771]}"#;
        let tick = parse_tick(quote).unwrap();
        assert_eq!(tick.symbol, "euraud");
        assert_eq!(tick.price, 1.64767);
        assert_eq!(tick.at_ms, parse_timestamp("2026-11-30 10:31:49").unwrap());
        let no_mid = r#"{"service":"fx","messageType":"A","data":["Q","eurusd","2026-11-30T10:31:49+00:00",1.0,1.1,null,1.0,1.3]}"#;
        assert!((parse_tick(no_mid).unwrap().price - 1.2).abs() < 1e-12);
        let heartbeat = r#"{"response":{"code":200,"message":"HeartBeat"},"messageType":"H"}"#;
        assert_eq!(parse_tick(heartbeat), None);
        // Saturday 28 Nov 2026: the market is closed.
        let weekend = r#"{"service":"fx","messageType":"A","data":["Q","eurusd","2026-11-28T12:00:00+00:00",1.0,1.1,1.1001,1.0,1.1002]}"#;
        assert_eq!(parse_tick(weekend), None);
    }

    #[test]
    fn a_mid_price_is_taken_at_the_places_the_market_is_quoted_in() {
        for (id, sent, taken) in [
            ("usdcad", 1.423_155, 1.423_16),
            ("eurusd", 1.123_314_9, 1.123_31),
            ("usdjpy", 151.234_567, 151.235),
            ("eurhuf", 402.123_49, 402.123),
            ("xauusd", 2_651.234_5, 2_651.235),
            ("xagusd", 30.123_456, 30.123_46),
            ("us500usd", 6_012.349, 6_012.3),
            ("jpn225jpy", 38_999.95, 39_000.0),
        ] {
            assert_eq!(quoted(id, sent), taken, "{id}");
        }
    }

    #[test]
    fn the_subscription_carries_the_token_and_every_pair() {
        let text = subscription("t0k", &["eurusd".to_owned(), "gbpjpy".to_owned()]);
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["authorization"], "t0k");
        assert_eq!(value["eventData"]["tickers"][1], "gbpjpy");
        assert_eq!(value["eventData"]["thresholdLevel"], 5);
    }
}
