//! How a venue describes a socket it wants listened to. The venue says where to connect, what to
//! send once connected, how a quiet connection is probed and what a message means; running it (the
//! proxy, TLS, the read deadlines, reconnecting with a backoff) is the transport's
//! (`service::net::ws`), so a venue and its tests never need a network.

use std::time::Duration;

/// One feed's connection: where it connects, what it subscribes to and how it is kept alive.
pub struct Session {
    pub url: String,
    pub host: String,
    pub port: u16,
    /// Sent in order, one message each, after every (re)connect; empty for a feed that subscribes
    /// through its URL.
    pub subscribe: Vec<String>,
    /// The least time between two messages sent, for a server that closes a connection which sends
    /// faster (Pionex). `None` sends them at once.
    pub message_gap: Option<Duration>,
    /// Messages held back until the server has said something ([`Gate`]).
    pub after: Option<Gate>,
    pub max_data_silence: Duration,
    pub keepalive: Keepalive,
}

/// What a server has to say before the rest is sent, for one that takes nothing until it has
/// accepted a sign-in (a dxFeed account's).
#[derive(Clone, Debug)]
pub struct Gate {
    /// Text of the message awaited.
    pub awaits: &'static str,
    /// Sent once it has come, on every (re)connect.
    pub then: Vec<String>,
}

/// One data message of a feed (a heartbeat answer or a close is not one).
#[derive(Clone, Copy, Debug)]
pub enum Frame<'a> {
    Text(&'a str),
    /// A binary message: Protocol Buffers for MEXC, JSON for KuCoin.
    Binary(&'a [u8]),
}

impl<'a> Frame<'a> {
    /// The message as text, for a feed of JSON however it is framed.
    pub fn text(self) -> Option<&'a str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Binary(bytes) => std::str::from_utf8(bytes).ok(),
        }
    }
}

/// How a quiet socket is probed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Keepalive {
    /// A WebSocket ping frame, answered by a pong frame.
    Frame,
    /// A text message answered by a text message, for servers that define their own heartbeat
    /// (OKX: `"ping"` and `"pong"`; Bybit: `{"op":"ping"}` and a JSON answer that starts
    /// `{"success":true,"ret_msg":"pong"`). An answer is a message that begins with `pong`, and is
    /// not data.
    Text {
        ping: &'static str,
        pong: &'static str,
    },
    /// [`Self::Text`]'s message sent every `every`, however busy the socket, for a server that
    /// closes a connection its client has said nothing on (Deriv, after two minutes). A quiet
    /// socket is probed with a ping frame, as [`Self::Frame`].
    Beat {
        ping: &'static str,
        pong: &'static str,
        every: Duration,
    },
    /// A server that compresses every message it sends and pings in a message of its own, which
    /// it wants answered (BingX: a gzipped `Ping` every five seconds, the connection closed after
    /// thirty without a `Pong`). The transport inflates each binary message into the text it
    /// holds, so a venue reads text, answers `ping` with `pong` and takes neither for data. A
    /// quiet socket is probed with a ping frame, as [`Self::Frame`].
    Gzipped {
        ping: &'static str,
        pong: &'static str,
    },
}
