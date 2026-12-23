//! The one question every request goes through, what a refusal means, and what both live feeds
//! share.

use super::Deriv;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http::Pace;
use crate::ports::socket::Question;
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::Value;
use std::time::Duration;

pub(super) const URL: &str = "wss://api.derivws.com/trading/v1/options/ws/public";
const HOST: &str = "api.derivws.com";
const PORT: u16 = 443;

/// The most subscriptions a connection takes; it refuses each one past that
/// (`SubscriptionLimitExceeded`) and keeps the rest.
pub(super) const MAX_SUBSCRIPTIONS: usize = 50;

/// An index moves every second or two.
const MAX_DATA_SILENCE: Duration = Duration::from_secs(30);

/// Deriv closes a connection its client has sent nothing on for two minutes, however much it has
/// been sending itself.
const BEAT: Keepalive = Keepalive::Beat {
    ping: r#"{"ping":1}"#,
    pong: r#"{"echo_req":{"ping":1}"#,
    every: Duration::from_secs(30),
};

/// A connection that carries only baskets hears nothing while they are shut for the weekend, and
/// opening it again changes nothing. A connection that has really gone is the ping's to find
/// (the frame ping of a quiet socket).
const MAX_SHUT_SILENCE: Duration = Duration::from_secs(600);

impl Deriv {
    /// Deriv's answer to `message`.
    pub(super) fn ask(&self, message: &Value, pace: Option<Pace>) -> Result<Value, ProviderError> {
        let message = message.to_string();
        let body = self
            .socket
            .ask(&Question {
                url: URL,
                host: HOST,
                port: PORT,
                headers: &[],
                greeting: None,
                message: &message,
                answers: None,
                pace,
            })
            .map_err(|error| ProviderError::http(DataSource::Deriv, error))?;
        answer(&body)
    }
}

/// The answer in `body`, or what Deriv refused: `{"error":{"code":…,"message":…},…}`.
fn answer(body: &str) -> Result<Value, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Deriv, error))?;
    let Some(error) = value.get("error") else {
        return Ok(value);
    };
    let kind = match error.get("code").and_then(Value::as_str) {
        Some("InvalidSymbol") => ErrorKind::UnknownSymbol,
        Some("RateLimit") => ErrorKind::RateLimited,
        _ => ErrorKind::Refused(
            error
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned),
        ),
    };
    Err(ProviderError::new(DataSource::Deriv, kind))
}

/// One connection subscribing to `symbols`, each with its `message`.
pub(super) fn session(symbols: &[VenueSymbol], message: impl Fn(&VenueSymbol) -> Value) -> Session {
    let all_shut_weekends = symbols
        .iter()
        .all(|symbol| DataSource::Deriv.is_shutting_synthetic(symbol.as_str()));
    Session {
        url: URL.to_owned(),
        host: HOST.to_owned(),
        port: PORT,
        headers: Vec::new(),
        subscribe: symbols
            .iter()
            .map(|symbol| message(symbol).to_string())
            .collect(),
        max_data_silence: if all_shut_weekends {
            MAX_SHUT_SILENCE
        } else {
            MAX_DATA_SILENCE
        },
        keepalive: BEAT,
        restart_on: None,
    }
}

/// The markets one connection carries.
pub(super) fn carried(symbols: &[VenueSymbol]) -> &[VenueSymbol] {
    &symbols[..symbols.len().min(MAX_SUBSCRIPTIONS)]
}

/// The `kind` part of a pushed message of that `msg_type`; `None` for any other message, a
/// refusal among them.
pub(super) fn pushed(text: &str, kind: &str) -> Option<Value> {
    let mut value: Value = serde_json::from_str(text).ok()?;
    if value.get("msg_type")?.as_str()? != kind {
        return None;
    }
    Some(value.get_mut(kind)?.take())
}
