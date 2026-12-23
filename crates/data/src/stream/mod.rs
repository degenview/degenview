//! Listening to a WebSocket: how to open it, what to say once open, and what each message means.
//! Nothing here opens a connection. A host connects with [`StreamSettings::handshake`], sends
//! [`StreamSettings::opening`] and gives every text message to a [`Listener`], one per connection.
//!
//! The same rules as for a web API hold: no secret in the settings, only the server it was typed
//! for gets it, and TLS beyond this computer unless allowed.

use crate::decode::Record;
use crate::rest::{Auth, RestError, RestSettings, authenticate, check_address, check_headers};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// Where a message sent to the server takes the secret.
pub const SECRET: &str = "{secret}";

/// A history to ask for on every connection and after missed messages.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Backfill {
    pub request: RestSettings,
    pub format: crate::decode::Format,
}

fn silence_secs() -> u64 {
    60
}

/// The most seconds between two heartbeats a setting may ask for.
pub const MAX_HEARTBEAT_SECS: u64 = 3600;
/// What a form starts with: well within the minute most servers wait.
pub const DEFAULT_HEARTBEAT_SECS: u64 = 30;

/// A message the client sends on its own, again and again, for a server that closes a connection
/// that says nothing (dxFeed's `{"type":"KEEPALIVE"}` within 60 seconds).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Heartbeat {
    pub message: String,
    pub every_secs: u64,
}

/// A message the server sends that says it is ready for the rest of what the client has to say: dxLink's
/// `{"type":"AUTH_STATE","state":"AUTHORIZED"}` once a token is accepted. Some servers refuse
/// anything sent before it ("AUTH step missing").
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Reply {
    /// A JSON Pointer to a value of the message, `/state`.
    pub pointer: String,
    /// What it reads, as text: `AUTHORIZED`. A number or a flag is compared as it is written.
    pub equals: String,
}

impl Reply {
    fn matches(&self, message: &Value) -> bool {
        match message.pointer(&self.pointer) {
            Some(Value::String(text)) => *text == self.equals,
            Some(Value::Number(number)) => number.to_string() == self.equals,
            Some(Value::Bool(flag)) => flag.to_string() == self.equals,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct StreamSettings {
    /// `wss://…`, or `ws://…` on this computer.
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub auth: Auth,
    /// Messages to send once connected, such as a subscription.
    #[serde(default)]
    pub send: Vec<String>,
    /// Messages to send only once the server has sent `after`, such as a subscription to a server
    /// that must first accept the sign-in in `send`.
    #[serde(default)]
    pub then: Vec<String>,
    /// The reply `then` waits for. Both are set or neither is.
    #[serde(default)]
    pub after: Option<Reply>,
    /// A JSON Pointer to the row or rows in a message; empty for the message itself.
    #[serde(default)]
    pub rows: String,
    /// A JSON Pointer to a number that counts messages up; empty where there is none.
    #[serde(default)]
    pub sequence: String,
    #[serde(default)]
    pub backfill: Option<Backfill>,
    /// A message to send every so often once connected, as long as the connection lasts.
    #[serde(default)]
    pub heartbeat: Option<Heartbeat>,
    /// A connection silent for this long is made again; 0 waits for ever.
    #[serde(default = "silence_secs")]
    pub silence_secs: u64,
    /// Plain `ws` to another computer.
    #[serde(default)]
    pub allow_plain: bool,
}

/// What to connect with.
#[derive(Clone, Eq, PartialEq)]
pub struct Handshake {
    pub url: String,
    pub host: String,
    pub port: u16,
    pub headers: Vec<(String, String)>,
}

impl fmt::Debug for Handshake {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let address = self.url.split('?').next().unwrap_or_default();
        write!(formatter, "{address}")
    }
}

impl StreamSettings {
    pub fn validate(&self) -> Result<(), RestError> {
        check_address(&self.url, "ws", "wss", self.allow_plain)?;
        check_headers(&self.headers, &self.auth)?;
        // A wait with nothing to send afterwards, or messages that would never be sent.
        if self.after.is_some() != !self.then.is_empty()
            || self
                .after
                .as_ref()
                .is_some_and(|reply| !reply.pointer.starts_with('/') || reply.equals.is_empty())
        {
            return Err(RestError::Reply);
        }
        for message in self.send.iter().chain(&self.then) {
            if let Ok(value) = serde_json::from_str::<Value>(message)
                && let Some(name) = literal_secret(&value)
            {
                return Err(RestError::SecretInMessage(name));
            }
        }
        if let Some(heartbeat) = &self.heartbeat {
            // It is sent as written, and never with the secret.
            if heartbeat.message.trim().is_empty()
                || heartbeat.message.contains(SECRET)
                || !(1..=MAX_HEARTBEAT_SECS).contains(&heartbeat.every_secs)
            {
                return Err(RestError::Heartbeat);
            }
            if let Ok(value) = serde_json::from_str::<Value>(&heartbeat.message)
                && let Some(name) = literal_secret(&value)
            {
                return Err(RestError::SecretInMessage(name));
            }
        }
        if let Some(backfill) = &self.backfill {
            backfill.request.validate()?;
        }
        Ok(())
    }

    /// The server a secret is typed for, as the web address of the same one, so that a history
    /// request to it is given the secret too.
    pub fn origin(&self) -> Option<String> {
        let url = check_address(&self.url, "ws", "wss", self.allow_plain).ok()?;
        let origin = url.origin().ascii_serialization();
        Some(match origin.split_once("://")? {
            ("ws", rest) => format!("http://{rest}"),
            ("wss", rest) => format!("https://{rest}"),
            _ => origin,
        })
    }

    pub fn host(&self) -> String {
        check_address(&self.url, "ws", "wss", self.allow_plain)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default()
    }

    pub fn stem(&self) -> String {
        let Ok(url) = check_address(&self.url, "ws", "wss", self.allow_plain) else {
            return String::new();
        };
        url.path_segments()
            .and_then(|mut segments| segments.rfind(|part| !part.is_empty()))
            .map(str::to_owned)
            .unwrap_or_else(|| self.host())
    }

    pub fn handshake(&self, secret: Option<&str>) -> Result<Handshake, RestError> {
        self.validate()?;
        let mut url = check_address(&self.url, "ws", "wss", self.allow_plain)?;
        let mut headers: Vec<(String, String)> = self
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        if self.auth != Auth::Message {
            authenticate(&self.auth, secret, &mut url, &mut headers)?;
        }
        Ok(Handshake {
            host: url
                .host_str()
                .unwrap_or_default()
                .trim_matches(['[', ']'])
                .to_owned(),
            port: url.port_or_known_default().ok_or(RestError::Address)?,
            url: url.into(),
            headers,
        })
    }

    /// The messages to send at once, the secret in place where it goes in one.
    pub fn opening(&self, secret: Option<&str>) -> Result<Vec<String>, RestError> {
        self.fill(&self.send, secret)
    }

    /// What is left to say once the server has replied as `after` says; nothing where it asks for
    /// no wait.
    pub fn follow_up(&self, secret: Option<&str>) -> Result<FollowUp, RestError> {
        Ok(FollowUp {
            waiting: match &self.after {
                Some(reply) => Some((reply.clone(), self.fill(&self.then, secret)?)),
                None => None,
            },
        })
    }

    fn fill(&self, messages: &[String], secret: Option<&str>) -> Result<Vec<String>, RestError> {
        messages
            .iter()
            .map(|message| {
                if self.auth != Auth::Message || !message.contains(SECRET) {
                    return Ok(message.clone());
                }
                let secret = secret.ok_or(RestError::NoSecret)?;
                // As a JSON string's content, so that a secret cannot end the string early.
                let quoted = Value::String(secret.to_owned()).to_string();
                Ok(message.replace(SECRET, &quoted[1..quoted.len() - 1]))
            })
            .collect()
    }

    /// `text` without the secret, as [`RestSettings::redact`].
    pub fn redact(&self, text: &str, secret: Option<&str>) -> String {
        RestSettings {
            auth: self.auth.clone(),
            ..RestSettings::default()
        }
        .redact(text, secret)
    }
}

/// The messages that wait for the server's reply, on one connection.
#[derive(Debug)]
pub struct FollowUp {
    waiting: Option<(Reply, Vec<String>)>,
}

impl FollowUp {
    /// The messages to send now that the server has sent `message`: those of `then` once, when it
    /// is the reply waited for, and none otherwise.
    pub fn heard(&mut self, message: &str) -> Vec<String> {
        let Some((reply, _)) = &self.waiting else {
            return Vec::new();
        };
        let Ok(value) = serde_json::from_str::<Value>(message) else {
            return Vec::new();
        };
        if !reply.matches(&value) {
            return Vec::new();
        }
        self.waiting
            .take()
            .map(|(_, messages)| messages)
            .unwrap_or_default()
    }
}

/// The name of a key that looks like a secret and holds one written out.
pub(crate) fn literal_secret(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(name, value)| match value {
            Value::String(text)
                if crate::rest::looks_secret(name) && !text.is_empty() && text != SECRET =>
            {
                Some(name.clone())
            }
            other => literal_secret(other),
        }),
        Value::Array(items) => items.iter().find_map(literal_secret),
        _ => None,
    }
}

/// What a message held.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct Taken {
    /// Rows as JSON Lines.
    pub rows: Vec<u8>,
    pub count: u64,
    /// Messages the sequence says were missed before this one.
    pub missed: u64,
}

/// Reads the messages of one connection.
#[derive(Debug)]
pub struct Listener {
    rows: String,
    sequence: String,
    /// The column a row cannot do without.
    time: String,
    last: Option<u64>,
}

impl Listener {
    pub fn new(settings: &StreamSettings, time_column: &str) -> Self {
        Self {
            rows: settings.rows.clone(),
            sequence: settings.sequence.clone(),
            time: time_column.to_owned(),
            last: None,
        }
    }

    /// A message that is no JSON, or holds no rows (a greeting, an acknowledgement), gives none.
    pub fn take(&mut self, message: &str) -> Taken {
        let mut taken = Taken::default();
        let Ok(value) = serde_json::from_str::<Value>(message) else {
            return taken;
        };
        if !self.sequence.is_empty()
            && let Some(number) = number_at(&value, &self.sequence)
        {
            if let Some(last) = self.last {
                taken.missed = number.saturating_sub(last.saturating_add(1));
            }
            self.last = Some(number);
        }
        let Some(found) = value.pointer(&self.rows) else {
            return taken;
        };
        match found {
            // A list of rows; a list of plain values is one row.
            Value::Array(items)
                if items
                    .first()
                    .is_some_and(|first| first.is_array() || first.is_object()) =>
            {
                for item in items {
                    push(&mut taken, item);
                }
            }
            Value::Array(items) if !items.is_empty() => push(&mut taken, found),
            // A single object without a time is not data. An empty time column is not yet chosen.
            Value::Object(_)
                if self.time.is_empty() || Record::Json(found).get(&self.time).is_some() =>
            {
                push(&mut taken, found);
            }
            _ => {}
        }
        taken
    }
}

/// The rows, as JSON Lines, that have the shape most of them have, for proposing how to read a
/// stream. A greeting or an acknowledgement looks like a row until the columns are chosen, but
/// there are fewer of those.
pub fn common_shape(lines: &[u8]) -> Vec<u8> {
    let shape = |line: &&[u8]| -> Option<String> {
        match serde_json::from_slice(line).ok()? {
            Value::Object(map) => Some(map.keys().cloned().collect::<Vec<_>>().join("\u{1}")),
            Value::Array(items) => Some(items.len().to_string()),
            _ => None,
        }
    };
    let rows: Vec<(&[u8], String)> = lines
        .split(|byte| *byte == b'\n')
        .filter_map(|line| Some((line, shape(&line)?)))
        .collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, shape) in &rows {
        *counts.entry(shape).or_default() += 1;
    }
    let most = counts.values().copied().max().unwrap_or_default();
    // Of shapes seen as often, the one seen last: greetings come first.
    let Some((_, chosen)) = rows
        .iter()
        .rfind(|(_, shape)| counts[shape.as_str()] == most)
    else {
        return Vec::new();
    };
    rows.iter()
        .filter(|(_, shape)| shape == chosen)
        .flat_map(|(line, _)| line.iter().copied().chain(*b"\n"))
        .collect()
}

fn push(taken: &mut Taken, row: &Value) {
    // A `Value` writes on one line.
    taken.rows.extend_from_slice(row.to_string().as_bytes());
    taken.rows.push(b'\n');
    taken.count += 1;
}

fn number_at(value: &Value, pointer: &str) -> Option<u64> {
    match value.pointer(pointer)? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
