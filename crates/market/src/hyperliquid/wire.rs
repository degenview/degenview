//! What every Hyperliquid call has in common. Over HTTP every public query is a POST to `/info`.
//! Over a socket: where it connects, how it is kept alive, how a subscription is written and how a
//! message is split into its channel and data.
//!
//! One connection allows 1,000 subscriptions, and an address ten connections, thirty of them new
//! in a minute.

use super::Hyperliquid;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::{self, Request};
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const INFO_URL: &str = "https://api.hyperliquid.xyz/info";

const HOST: &str = "api.hyperliquid.xyz";

/// The most subscriptions one connection carries.
pub(super) const MAX_SUBSCRIPTIONS: usize = 1_000;

impl Hyperliquid {
    /// The answer to one `/info` query about `market`'s markets. `names_a_market` says the query
    /// names one: Hyperliquid answers `null` with an HTTP 500 for a name it does not list, and any
    /// other refusal is an outage or a limit, so nothing is asked again here.
    pub(super) fn info(
        &self,
        market: Market,
        query: &Value,
        names_a_market: bool,
    ) -> Result<String, ProviderError> {
        let venue = Listing::new(DataSource::Hyperliquid, market);
        let answer = self
            .http
            .post_json(&Request::get(INFO_URL), &query.to_string())
            .map_err(|error| ProviderError::http(venue, error))?;
        match answer.status {
            200..=299 => Ok(answer.body),
            403 => Err(ProviderError::new(venue, ErrorKind::Blocked)),
            500 if names_a_market && answer.body.trim() == "null" => {
                Err(ProviderError::new(venue, ErrorKind::UnknownSymbol))
            }
            status => Err(ProviderError::http(venue, http::Error::Status(status))),
        }
    }
}

/// What asks an open connection to `subscribe` to a channel, or to `unsubscribe` from it.
pub(super) fn message(method: &str, subscription: &Value) -> String {
    json!({"method": method, "subscription": subscription}).to_string()
}

/// A connection that subscribes to every one of `subscriptions`.
pub(super) fn session(subscriptions: impl IntoIterator<Item = Value>) -> Session {
    Session {
        url: format!("wss://{HOST}/ws"),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: subscriptions
            .into_iter()
            .map(|subscription| message("subscribe", &subscription))
            .collect(),
        // A market nobody trades is quiet for minutes: the pongs say the socket is alive.
        max_data_silence: Duration::from_secs(600),
        // The server closes a connection it sent nothing to for a minute.
        keepalive: Keepalive::Text {
            ping: r#"{"method":"ping"}"#,
            pong: r#"{"channel":"pong""#,
        },
        restart_on: None,
    }
}

/// `{"channel":"candle","data":{…}}` as its channel and data; nothing for a message that is not
/// one. Acknowledgements, errors and pongs are told apart by their channel.
pub(super) fn channel_message(text: &str) -> Option<(String, Value)> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    let channel = value.get("channel")?.as_str()?.to_owned();
    Some((channel, value.get_mut("data")?.take()))
}
