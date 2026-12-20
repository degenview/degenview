//! The bridge protocol as this venue speaks it: where the bridge is, the messages and what its
//! answers mean. A bridge is another program, so what it sends is checked, and none of its words
//! are shown to the user.

use super::CTrader;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::http;
use crate::ports::socket::Question;
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::{DataSource, Kline, Timeframe};
use serde_json::{Value, json};
use std::time::Duration;

const HOST: &str = "127.0.0.1";
const PROTOCOL: u64 = 1;
/// The ids of the two requests a connection of ours makes.
const HELLO: u64 = 1;
pub(super) const REQUEST: u64 = 2;
/// The most candle entries and quote entries one connection follows: what a bridge must take.
pub(super) const FOLLOWED_CANDLES: usize = 200;
pub(super) const FOLLOWED_QUOTES: usize = 500;
/// The most bytes of one message.
const MOST_BYTES: usize = 4 * 1024 * 1024;
/// The bridge pings every 20 seconds, however quiet its markets are.
const MAX_SILENCE: Duration = Duration::from_secs(60);

fn url(port: u16) -> String {
    format!("ws://{HOST}:{port}/v1")
}

fn headers(login: &CTraderCredentials) -> Vec<(String, String)> {
    vec![(
        "Authorization".to_owned(),
        format!("Bearer {}", login.token.trim()),
    )]
}

fn request(id: u64, method: &str, params: Value) -> String {
    json!({"id": id, "method": method, "params": params}).to_string()
}

fn hello() -> String {
    request(
        HELLO,
        "hello",
        json!({
            "protocol": PROTOCOL,
            "client": {"name": "DegenView", "version": env!("CARGO_PKG_VERSION")},
        }),
    )
}

fn parse(text: &str) -> Option<Value> {
    (text.len() <= MOST_BYTES)
        .then(|| serde_json::from_str(text).ok())
        .flatten()
}

/// Whether a message answers a request: events carry no id.
fn is_answer(text: &str) -> bool {
    parse(text).is_some_and(|message| message.get("id").is_some())
}

/// Whether a message says the connection no longer follows what it was told to, or missed some of
/// it: the bridge reached cTrader again, or lost updates (`gap`). Following again brings the
/// current values, and the break makes the app read history again.
pub(super) fn restarts(text: &str) -> bool {
    parse(text).is_some_and(|message| match event_of(&message) {
        Some(("gap", _)) => true,
        Some(("status", data)) => data.get("state").and_then(Value::as_str) == Some("ready"),
        _ => false,
    })
}

fn event_of(message: &Value) -> Option<(&str, &Value)> {
    Some((message.get("event")?.as_str()?, message.get("data")?))
}

/// The data of the `name` event a message is, if it is one.
pub(super) fn event(text: &str, name: &str) -> Option<Value> {
    let message = parse(text)?;
    let (found, data) = event_of(&message)?;
    (found == name).then(|| data.clone())
}

fn failed(kind: ErrorKind) -> ProviderError {
    ProviderError::new(DataSource::CTrader, kind)
}

pub(super) fn malformed(detail: &str) -> ProviderError {
    ProviderError::malformed(DataSource::CTrader, detail)
}

/// What a bridge's error code means. Its `message` is for its own log.
fn refusal(code: &str, timeframe: Option<Timeframe>) -> ProviderError {
    failed(match (code, timeframe) {
        ("unknown_symbol", _) => ErrorKind::UnknownSymbol,
        ("unsupported_timeframe", Some(timeframe)) => ErrorKind::Unsupported { timeframe },
        ("rate_limited" | "too_many", _) => ErrorKind::RateLimited,
        ("sign_in_needed", _) => ErrorKind::BridgeSignedOut,
        ("upstream_unavailable", _) => ErrorKind::BridgeOffline,
        _ => ErrorKind::Refused(None),
    })
}

/// The `result` of an answer.
fn result_of(body: &str, timeframe: Option<Timeframe>) -> Result<Value, ProviderError> {
    let mut message = parse(body).ok_or_else(|| malformed("not a message"))?;
    if message.get("id").and_then(Value::as_u64) != Some(REQUEST) {
        return Err(malformed("an answer to something not asked"));
    }
    if let Some(error) = message.get("error") {
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Err(refusal(code, timeframe));
    }
    message
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| malformed("an answer with no result"))
}

impl CTrader {
    /// The login, or the failure that says to set the bridge up.
    pub(super) fn login(&self) -> Result<CTraderCredentials, ProviderError> {
        self.credentials
            .ctrader()
            .filter(CTraderCredentials::is_configured)
            .ok_or_else(|| failed(ErrorKind::MissingKey))
    }

    /// The bridge's answer to one request. `timeframe` is the one the request named.
    pub(super) fn ask(
        &self,
        method: &str,
        params: Value,
        timeframe: Option<Timeframe>,
    ) -> Result<Value, ProviderError> {
        self.ask_as(&self.login()?, method, params, timeframe)
    }

    fn ask_as(
        &self,
        login: &CTraderCredentials,
        method: &str,
        params: Value,
        timeframe: Option<Timeframe>,
    ) -> Result<Value, ProviderError> {
        let port = login
            .port_number()
            .ok_or_else(|| failed(ErrorKind::MissingKey))?;
        let body = self
            .socket
            .ask(&Question {
                url: &url(port),
                host: HOST,
                port,
                headers: &headers(login),
                greeting: Some(&hello()),
                message: &request(REQUEST, method, params),
                answers: Some(is_answer),
                pace: None,
            })
            .map_err(|error| {
                failed(match error {
                    http::Error::Status(401 | 403) => ErrorKind::Unauthorized,
                    http::Error::Network(_) => ErrorKind::BridgeUnreachable,
                    error => ErrorKind::Transport(error),
                })
            })?;
        result_of(&body, timeframe)
    }

    /// Whether the bridge `login` names answers, takes its token and has a market list, which it
    /// has once signed in to cTrader.
    pub fn test_connection(&self, login: &CTraderCredentials) -> Result<(), ProviderError> {
        self.ask_as(login, "search", json!({"query": "", "limit": 1}), None)
            .map(drop)
    }
}

/// A connection that says hello and follows `candles` and `quotes`.
pub(super) fn session(
    login: &CTraderCredentials,
    candles: Vec<Value>,
    quotes: Vec<&str>,
) -> Session {
    let port = login.port_number().unwrap_or_default();
    Session {
        url: url(port),
        host: HOST.to_owned(),
        port,
        headers: headers(login),
        subscribe: vec![
            hello(),
            request(
                REQUEST,
                "follow",
                json!({"candles": candles, "quotes": quotes}),
            ),
        ],
        max_data_silence: MAX_SILENCE,
        keepalive: Keepalive::Frame,
        restart_on: Some(restarts),
    }
}

/// A finite number.
pub(super) fn number(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|number| number.is_finite())
}

/// A candle of `timeframe`: `end` left out is one length after `t`, and one that could not have
/// been traded (a high under its low, open or close) is not read.
pub(super) fn candle(row: &Value, timeframe: Timeframe) -> Option<Kline> {
    let open_time = row.get("t")?.as_i64()?;
    let end = match row.get("end") {
        Some(end) => end.as_i64()?,
        None => open_time.checked_add(timeframe.nominal_ms())?,
    };
    let price = |name: &str| number(row.get(name));
    let (open, high, low, close) = (price("o")?, price("h")?, price("l")?, price("c")?);
    let sound = end > open_time && high >= open.max(close).max(low) && low <= open.min(close);
    sound.then(|| Kline {
        open_time,
        close_time: end - 1,
        open,
        high,
        low,
        close,
        volume: price("v").filter(|volume| *volume >= 0.0).unwrap_or(0.0),
    })
}

/// A market's name as the protocol allows one: 1 to 64 characters, none of them a control.
pub(super) fn name(value: Option<&Value>) -> Option<&str> {
    let name = value?.as_str()?;
    let length = name.chars().count();
    ((1..=64).contains(&length) && !name.chars().any(char::is_control)).then_some(name)
}
