//! What Bitget answers in, whatever the request, and how it addresses its two markets. Every
//! answer is `{"code":"00000","msg":…,"data":…}`. A request naming a market it does not have is
//! HTTP 400 (code `40034`); some regions are refused with HTTP 403.

use super::Bitget;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use serde_json::{Value, json};
use std::time::Duration;

/// The product type of the perpetuals: USDT-margined. The USDC ones are named `BTCPERP`, which
/// the app would read as another market.
pub(crate) const PERPETUAL_PRODUCT: &str = "USDT-FUTURES";
const PERPETUAL_QUERY: &str = "productType=USDT-FUTURES";

/// The REST path of `market`'s market data and the query that picks its product.
pub(crate) fn endpoint(market: Market) -> (&'static str, &'static str) {
    match market {
        Market::Spot => ("spot", ""),
        Market::Perpetual => ("mix", PERPETUAL_QUERY),
    }
}

/// What the socket calls `market` (`instType`).
pub(crate) fn instrument_type(market: Market) -> &'static str {
    match market {
        Market::Spot => "SPOT",
        Market::Perpetual => PERPETUAL_PRODUCT,
    }
}

/// The market an `instType` names.
pub(crate) fn market_of(instrument_type: &str) -> Option<Market> {
    match instrument_type {
        "SPOT" => Some(Market::Spot),
        PERPETUAL_PRODUCT => Some(Market::Perpetual),
        _ => None,
    }
}

/// The listing of one of Bitget's markets: whose failures a request for it reports.
pub(crate) fn listing(market: Market) -> Listing {
    Listing::new(DataSource::Bitget, market)
}

/// What the statuses of a request for a whole list mean beyond a rate limit.
pub(crate) const LIST_STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// The same for a request that names a market, where a 400 says it is not one.
pub(crate) const MARKET_STATUSES: Statuses =
    &[(400, ErrorKind::UnknownSymbol), (403, ErrorKind::Blocked)];

impl Bitget {
    /// A request about `market` whose statuses mean what `statuses` says.
    pub fn get(
        &self,
        market: Market,
        url: &str,
        statuses: Statuses,
    ) -> Result<String, ProviderError> {
        self.http
            .fetch(listing(market), &Request::get(url).statuses(statuses))
    }
}

/// The `data` of an answer, or the provider's refusal.
pub(crate) fn data_of(market: Market, body: &str) -> Result<Value, ProviderError> {
    let venue = listing(market);
    let mut value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| ProviderError::malformed(venue, "expected a code"))?;
    match code {
        "00000" => value
            .get_mut("data")
            .map(Value::take)
            .ok_or_else(|| ProviderError::malformed(venue, "expected data")),
        "429" => Err(ProviderError::new(venue, ErrorKind::RateLimited)),
        "40034" => Err(ProviderError::new(venue, ErrorKind::UnknownSymbol)),
        _ => Err(ProviderError::refused_because(
            venue,
            value.get("msg").and_then(Value::as_str),
        )),
    }
}

/// The most subscriptions in one message: Bitget bounds a message's length.
const ARGS_PER_MESSAGE: usize = 50;

const HOST: &str = "ws.bitget.com";

/// The public socket, subscribed to `args` (`{"instType","channel","instId"}`). One unknown
/// market is refused alone, so markets share a message. The heartbeat is the text `"ping"`.
pub(crate) fn session(args: &[Value]) -> Session {
    Session {
        url: format!("wss://{HOST}/v2/ws/public"),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: args
            .chunks(ARGS_PER_MESSAGE)
            .map(|args| json!({"op": "subscribe", "args": args}).to_string())
            .collect(),
        // A thin market is quiet for minutes: the heartbeat answers say the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Text {
            ping: "ping",
            pong: "pong",
        },
        restart_on: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_told_apart_by_its_code() {
        let refused = |code: &str| {
            data_of(
                Market::Spot,
                &format!(r#"{{"code":"{code}","msg":"No","data":null}}"#),
            )
            .unwrap_err()
        };
        assert_eq!(
            refused("429"),
            ProviderError::new(DataSource::Bitget, ErrorKind::RateLimited)
        );
        assert_eq!(
            refused("40034"),
            ProviderError::new(DataSource::Bitget, ErrorKind::UnknownSymbol)
        );
        assert_eq!(
            refused("40053"),
            ProviderError::refused(DataSource::Bitget, "No")
        );
        assert_eq!(
            data_of(Market::Perpetual, r#"{"code":"40053"}"#)
                .unwrap_err()
                .venue,
            Listing::BITGET_PERPETUAL,
            "a failure names the market that was asked"
        );
        assert!(data_of(Market::Spot, "not json").is_err());
        assert!(data_of(Market::Spot, r#"{"data":[]}"#).is_err());
        assert!(data_of(Market::Spot, r#"{"code":"00000"}"#).is_err());
    }

    #[test]
    fn a_long_list_of_subscriptions_is_sent_in_several_messages() {
        let args: Vec<Value> = (0..120).map(|index| json!({"instId": index})).collect();
        let sizes: Vec<usize> = session(&args)
            .subscribe
            .iter()
            .map(|message| {
                let message: Value = serde_json::from_str(message).unwrap();
                assert_eq!(message["op"], "subscribe");
                message["args"].as_array().unwrap().len()
            })
            .collect();
        assert_eq!(sizes, [50, 50, 20]);
    }
}
