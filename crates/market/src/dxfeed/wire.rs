//! The dxLink messages: what opens a conversation, what subscribes, and what the answers hold.

use crate::ports::dxlink::{Connection, Error};
use crate::venue::socket::{Gate, Keepalive, Session};
use degenview_market_core::Timeframe;
use degenview_market_core::market::grammar::dxfeed::{Class, class};
use serde_json::{Value, json};
use std::time::Duration;

/// How long dxFeed may collect events into one message, in seconds: its own default of a second
/// makes a live candle trail the market by that much.
const AGGREGATION_SECS: f64 = 0.1;

/// Well inside the minute dxLink allows a client to say nothing.
const BEAT_EVERY: Duration = Duration::from_secs(20);
const BEAT: &str = r#"{"type":"KEEPALIVE","channel":0}"#;
const BEAT_ANSWER: &str = r#"{"type":"KEEPALIVE""#;

/// Flags of an event in a snapshot: the oldest one ends it, or says it was cut off; a removal
/// holds no candle.
const REMOVE: u64 = 0x02;
const SNAPSHOT_END: u64 = 0x08;
const SNAPSHOT_SNIP: u64 = 0x10;

/// The connection's messages that subscribe to `asks`. An account's server takes no channel before
/// it has accepted the token, so there the rest waits for its word.
pub fn session(connection: &Connection, asks: Vec<Value>) -> Session {
    let message = |value: Value| value.to_string();
    let mut subscribe = vec![message(json!({
        "channel": 0,
        "type": "SETUP",
        "version": "0.1-degenview",
        "keepaliveTimeout": 60,
        "acceptKeepaliveTimeout": 60,
    }))];
    let feed = vec![
        message(json!({
            "channel": 1,
            "type": "CHANNEL_REQUEST",
            "service": "FEED",
            "parameters": {"contract": "AUTO"},
        })),
        message(json!({
            "channel": 1,
            "type": "FEED_SETUP",
            "acceptAggregationPeriod": AGGREGATION_SECS,
            "acceptDataFormat": "FULL",
        })),
        message(json!({"channel": 1, "type": "FEED_SUBSCRIPTION", "add": asks})),
    ];
    let after = match &connection.token {
        Some(token) => {
            subscribe.push(message(
                json!({"channel": 0, "type": "AUTH", "token": token}),
            ));
            Some(Gate {
                awaits: r#""state":"AUTHORIZED""#,
                then: feed,
            })
        }
        None => {
            subscribe.extend(feed);
            None
        }
    };
    Session {
        url: connection.url.clone(),
        host: connection.host.clone(),
        port: connection.port,
        subscribe,
        message_gap: None,
        after,
        max_data_silence: Duration::from_secs(300),
        keepalive: Keepalive::Beat {
            ping: BEAT,
            pong: BEAT_ANSWER,
            every: BEAT_EVERY,
        },
    }
}

/// The candle subscription's symbol: `AAPL{=5m,tho=true,a=s}`. A share's intraday candles are the
/// regular session's, cut from its open. An index is asked plainly: dxFeed tags no session on some
/// (`SPX`), and answers a session-cut subscription of those with nothing.
pub fn candle_symbol(symbol: &str, timeframe: Timeframe) -> String {
    let period = period(timeframe);
    let session = class(symbol) == Class::Stock && timeframe.is_intraday();
    if session {
        format!("{symbol}{{={period},tho=true,a=s}}")
    } else {
        format!("{symbol}{{={period}}}")
    }
}

fn period(timeframe: Timeframe) -> String {
    let minutes = timeframe.nominal_ms() / 60_000;
    let (count, unit) = match minutes {
        m if m % 1_440 == 0 => (m / 1_440, "d"),
        m if m % 60 == 0 => (m / 60, "h"),
        m => (m, "m"),
    };
    // dxFeed's own spelling leaves a count of one out, and writes it back that way.
    if count == 1 {
        unit.to_owned()
    } else {
        format!("{count}{unit}")
    }
}

/// The events a message of the feed holds; none for any other message.
pub fn events(text: &str) -> Vec<Value> {
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    if value["type"] != "FEED_DATA" {
        return Vec::new();
    }
    match value["data"].take() {
        Value::Array(events) => events,
        _ => Vec::new(),
    }
}

/// What a conversation's messages say went wrong, one message after another: an error, or a token
/// not accepted. A server that asks for one says `UNAUTHORIZED` once on connecting, and again if
/// the token sent does not pass.
#[derive(Default)]
pub struct Refusals {
    unauthorized: u8,
}

impl Refusals {
    pub fn read(&mut self, text: &str) -> Option<Error> {
        let value = serde_json::from_str::<Value>(text).ok()?;
        match value["type"].as_str()? {
            "AUTH_STATE" if value["state"] == "UNAUTHORIZED" => {
                self.unauthorized = self.unauthorized.saturating_add(1);
                (self.unauthorized > 1).then_some(Error::Unauthorized)
            }
            "ERROR" if value["error"] == "UNAUTHORIZED" => Some(Error::Unauthorized),
            "ERROR" => {
                let words = value["message"]
                    .as_str()
                    .or_else(|| value["error"].as_str())
                    .unwrap_or_default();
                Some(Error::Refused(words.to_owned()))
            }
            _ => None,
        }
    }
}

/// A figure of an event; dxFeed writes a missing one as the text `"NaN"`.
pub fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

/// The market an event is of, without its candle length.
pub fn event_market(event: &Value) -> Option<&str> {
    let symbol = event["eventSymbol"].as_str()?;
    Some(symbol.split('{').next().unwrap_or(symbol))
}

fn flags(event: &Value) -> u64 {
    event["eventFlags"].as_u64().unwrap_or_default()
}

/// Whether the event is the last of a snapshot.
pub fn ends_snapshot(event: &Value) -> bool {
    flags(event) & (SNAPSHOT_END | SNAPSHOT_SNIP) != 0
}

/// The candle an event holds: `(opens at, open, high, low, close, volume)`.
pub fn candle(event: &Value) -> Option<(i64, [f64; 4], f64)> {
    if flags(event) & REMOVE != 0 {
        return None;
    }
    let time = event["time"].as_i64()?;
    let prices = [
        number(&event["open"])?,
        number(&event["high"])?,
        number(&event["low"])?,
        number(&event["close"])?,
    ];
    Some((time, prices, number(&event["volume"]).unwrap_or_default()))
}
