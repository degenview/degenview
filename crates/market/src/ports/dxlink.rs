//! dxFeed over dxLink: a JSON conversation on a WebSocket. A venue words it and reads it; the
//! app's side holds the connection, the proxy and the deadline. The server to talk to, and the
//! token of an account, are what the user set up.

use crate::venue::socket::Session;
use std::time::Duration;

/// Where to talk and how to sign in. Its token is a secret: never logged.
#[derive(Clone, Eq, PartialEq)]
pub struct Connection {
    pub url: String,
    pub host: String,
    pub port: u16,
    /// An account's token; `None` for the public demo, which takes none.
    pub token: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The user has not turned dxFeed on.
    Off,
    /// It is on for the user's own account, whose address or token is missing.
    NotSetUp,
    /// The server could not be reached, or the connection broke.
    Unreachable,
    /// The server did not accept the account's token.
    Unauthorized,
    /// The server turned the question down, in words of its own.
    Refused(String),
    /// The deadline passed with the answer unfinished: dxFeed says nothing of a symbol it does
    /// not know.
    Silent,
}

pub trait DxLink: Send + Sync {
    /// What the user set up, or [`Error::Off`] or [`Error::NotSetUp`].
    fn connection(&self) -> Result<Connection, Error>;

    /// [`Self::connection`] without asking anyone over the network, for the streams, which may
    /// be opened on the UI thread. An error while a sign-in is still on its way; the
    /// [`Self::stamp`] changes when it lands.
    fn connection_at_hand(&self) -> Result<Connection, Error> {
        self.connection()
    }

    /// Whether a connection could be made, told without reading the token: this is asked often.
    fn available(&self) -> bool;

    /// A number that changes whenever what a connection is made with does.
    fn stamp(&self) -> u64;

    /// Connects, sends `session`'s messages and hands `hear` every answer until it returns true
    /// (the answer is complete) or `deadline` passes.
    fn converse(
        &self,
        session: &Session,
        deadline: Duration,
        hear: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error>;
}

/// dxFeed on a computer that has not set it up.
pub struct NoDxLink;

impl DxLink for NoDxLink {
    fn connection(&self) -> Result<Connection, Error> {
        Err(Error::Off)
    }

    fn available(&self) -> bool {
        false
    }

    fn stamp(&self) -> u64 {
        0
    }

    fn converse(
        &self,
        _: &Session,
        _: Duration,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        Err(Error::Off)
    }
}
