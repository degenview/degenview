//! What BingX answers in, whatever the request, and how it addresses its two markets. Every
//! answer is `{"code":0,"msg":…,"data":…}` with HTTP 200, a refusal included: the code says what
//! it was. A region it does not serve is refused with HTTP 403.

use super::BingX;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::{DataSource, Listing};
use serde_json::{Value, json};
use std::time::Duration;

/// The listing of one of BingX's markets: whose failures a request for it reports.
pub(crate) fn listing(market: Market) -> Listing {
    Listing::new(DataSource::BingX, market)
}

/// What the statuses of a request mean beyond a rate limit. BingX answers a refusal with 200.
pub(crate) const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// BingX's name of the market `id` names, `BTC-USDT`, and which of its markets that is. `None`
/// for an id that is no pair of a quote it lists.
pub(crate) fn native(id: &str) -> Option<(String, Market)> {
    let (pair, market) = split_market(id);
    let pair = pair.to_uppercase();
    let (base, quote) = grammar::of(DataSource::BingX).split_pair(&pair)?;
    Some((format!("{base}-{quote}"), market))
}

/// The app's id of BingX's `symbol` (`BTC-USDT`) on `market`.
pub(crate) fn id_of(symbol: &str, market: Market) -> String {
    degenview_market_core::market::grammar::perpetual::join_market(
        &symbol.to_uppercase().replace('-', ""),
        market,
    )
}

/// An answer's code, message and data.
pub(crate) struct Envelope {
    pub code: i64,
    pub message: Option<String>,
    pub data: Value,
}

impl Envelope {
    /// Whether the answer says the history behind a request is not there: spot answers "No
    /// K-line data" for a market that began later than asked, and "The maximum query range"
    /// for a request further back than it keeps candles of that length (both code `100204`).
    pub fn is_end_of_history(&self) -> bool {
        self.code == 100_204
            && self.message.as_deref().is_some_and(|message| {
                message.starts_with("No K-line data")
                    || message.starts_with("The maximum query range")
            })
    }
}

/// The envelope of `body`, whatever its code.
pub(crate) fn envelope(market: Market, body: &str) -> Result<Envelope, ProviderError> {
    let venue = listing(market);
    let mut value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    let code = value
        .get("code")
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(venue, "expected a code"))?;
    Ok(Envelope {
        code,
        message: value.get("msg").and_then(Value::as_str).map(str::to_owned),
        data: value
            .get_mut("data")
            .map(Value::take)
            .unwrap_or(Value::Null),
    })
}

/// The `data` of an answer, or the provider's refusal.
pub(crate) fn data_of(market: Market, body: &str) -> Result<Value, ProviderError> {
    let venue = listing(market);
    let answer = envelope(market, body)?;
    match answer.code {
        0 => Ok(answer.data),
        // A request weighed against the address's allowance.
        100_410 => Err(ProviderError::new(venue, ErrorKind::RateLimited)),
        // A perpetual BingX does not list, and a spot market it does not.
        109_425 => Err(ProviderError::new(venue, ErrorKind::UnknownSymbol)),
        100_204
            if answer
                .message
                .as_deref()
                .is_some_and(|message| message.starts_with("symbol is not found")) =>
        {
            Err(ProviderError::new(venue, ErrorKind::UnknownSymbol))
        }
        _ => Err(ProviderError::refused_because(
            venue,
            answer.message.as_deref(),
        )),
    }
}

impl BingX {
    /// A request about `market`.
    pub fn get(&self, market: Market, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(listing(market), &Request::get(url).statuses(STATUSES))
    }
}

/// The most topics one connection may carry: more are refused (`80403`, "your topic num over max
/// 200", measured 2026-12-22).
pub(crate) const TOPICS_PER_CONNECTION: usize = 200;

const SWAP_HOST: &str = "open-api-swap.bingx.com";
const SPOT_HOST: &str = "open-api-ws.bingx.com";

/// The public socket of `market`, subscribed to `topics` (`BTC-USDT@ticker`), one request each.
/// Everything it sends is gzip-compressed, and its server pings every five seconds and closes a
/// connection that does not answer `Pong` within thirty.
pub(crate) fn session(market: Market, topics: &[String]) -> Session {
    let (host, path) = match market {
        Market::Spot => (SPOT_HOST, "market"),
        Market::Perpetual => (SWAP_HOST, "swap-market"),
    };
    Session {
        url: format!("wss://{host}/{path}"),
        host: host.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: topics
            .iter()
            .map(|topic| json!({"id": topic, "reqType": "sub", "dataType": topic}).to_string())
            .collect(),
        // A thin market is quiet for minutes: the pings say the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Gzipped {
            ping: "Ping",
            pong: "Pong",
        },
        restart_on: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_market_is_named_as_bingx_names_it() {
        assert_eq!(
            native("BTCUSDT"),
            Some(("BTC-USDT".to_owned(), Market::Spot))
        );
        assert_eq!(
            native("1000pepeusdt.p"),
            Some(("1000PEPE-USDT".to_owned(), Market::Perpetual))
        );
        assert_eq!(native("ETHBTC"), Some(("ETH-BTC".to_owned(), Market::Spot)));
        assert_eq!(native("BTC"), None);
        assert_eq!(id_of("BTC-USDT", Market::Perpetual), "BTCUSDT.P");
        assert_eq!(id_of("1000PEPE-USDC", Market::Spot), "1000PEPEUSDC");
    }

    #[test]
    fn a_refusal_is_told_apart_by_its_code() {
        let refused = |market, body: &str| data_of(market, body).unwrap_err();
        assert_eq!(
            refused(
                Market::Perpetual,
                r#"{"code":100410,"msg":"Too many requests, please retry later"}"#
            ),
            ProviderError::new(Listing::BINGX_PERPETUAL, ErrorKind::RateLimited)
        );
        assert_eq!(
            refused(
                Market::Perpetual,
                r#"{"code":109425,"msg":"NOPE-USDT not exist","data":{}}"#
            ),
            ProviderError::new(Listing::BINGX_PERPETUAL, ErrorKind::UnknownSymbol)
        );
        assert_eq!(
            refused(
                Market::Spot,
                r#"{"code":100204,"msg":"symbol is not found.","timestamp":1}"#
            ),
            ProviderError::new(DataSource::BingX, ErrorKind::UnknownSymbol)
        );
        assert_eq!(
            refused(
                Market::Spot,
                r#"{"code":100204,"msg":"The maximum query range for BTC_USDT K-lines is 7 days and 0 hours."}"#
            ),
            ProviderError::refused(
                DataSource::BingX,
                "The maximum query range for BTC_USDT K-lines is 7 days and 0 hours."
            )
        );
        assert!(data_of(Market::Spot, "not json").is_err());
        assert!(data_of(Market::Spot, r#"{"data":[]}"#).is_err());
        assert_eq!(
            data_of(Market::Spot, r#"{"code":0,"data":[1]}"#).unwrap(),
            json!([1])
        );
    }

    #[test]
    fn the_end_of_a_markets_history_is_told_from_a_refusal() {
        let answer = |body| envelope(Market::Spot, body).unwrap();
        assert!(
            answer(
                r#"{"code":100204,"msg":"No K-line data found for BTC_USDT with 60min interval."}"#
            )
            .is_end_of_history()
        );
        assert!(
            answer(r#"{"code":100204,"msg":"The maximum query range for BTC_USDT K-lines is 380 days and 0 hours."}"#)
                .is_end_of_history()
        );
        assert!(!answer(r#"{"code":100204,"msg":"symbol is not found."}"#).is_end_of_history());
        assert!(!answer(r#"{"code":100400,"msg":"Unknown interval '7m'."}"#).is_end_of_history());
    }

    #[test]
    fn topics_are_subscribed_one_request_each_on_the_socket_of_their_market() {
        let topics = ["BTC-USDT@ticker".to_owned(), "ETH-USDT@ticker".to_owned()];
        let spot = session(Market::Spot, &topics);
        let swap = session(Market::Perpetual, &topics);
        assert_eq!(spot.url, "wss://open-api-ws.bingx.com/market");
        assert_eq!(swap.url, "wss://open-api-swap.bingx.com/swap-market");
        let first: Value = serde_json::from_str(&swap.subscribe[0]).unwrap();
        assert_eq!(
            first,
            json!({"id": "BTC-USDT@ticker", "reqType": "sub", "dataType": "BTC-USDT@ticker"})
        );
        assert_eq!(swap.subscribe.len(), 2);
        assert!(matches!(
            swap.keepalive,
            Keepalive::Gzipped {
                ping: "Ping",
                pong: "Pong"
            }
        ));
    }
}
