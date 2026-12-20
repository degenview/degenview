//! How a venue asks a question of a service that has no HTTP address: one message over a
//! WebSocket, one message back. The app's side (`service::wiring`) owns the connection, the proxy,
//! the deadlines and the pacing; a venue only words the question and reads the answer. A feed that
//! listens is not this: see `venue::socket`.

use super::http::{Error, Pace};

/// One question and where it is asked.
#[derive(Clone, Copy, Debug)]
pub struct Question<'a> {
    pub url: &'a str,
    pub host: &'a str,
    pub port: u16,
    /// Headers of the upgrade request.
    pub headers: &'a [(String, String)],
    /// Sent on a new connection ahead of the first question, and answered before it.
    pub greeting: Option<&'a str>,
    pub message: &'a str,
    /// Whether a message answers what was asked; `None` takes the first one. A server that also
    /// sends messages of its own says which are which.
    pub answers: Option<fn(&str) -> bool>,
    /// The host's schedule the question waits its turn on, before it is sent.
    pub pace: Option<Pace>,
}

pub trait Socket: Send + Sync {
    /// Sends the message and returns the first message answered. A connection carries one question
    /// at a time, so that is its answer.
    fn ask(&self, question: &Question<'_>) -> Result<String, Error>;
}
