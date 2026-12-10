//! A text WebSocket a venue holds a conversation on, for an API that is more than a feed: one
//! that authenticates in steps and answers requests on the connection it streams on (cTrader).
//! A feed that only subscribes and listens is a [`crate::venue::socket::Session`] the app runs.
//!
//! The app implements it over its proxy-aware transport; the venue owns the thread that talks.

/// One open connection.
pub trait TextSocket: Send {
    fn send(&mut self, text: &str) -> Result<(), String>;

    /// The next text message, or `Ok(None)` when none arrived within a short poll interval, so
    /// that the owner can send in between. An error ends the connection: closed by either side,
    /// a transport failure, or a proxy setting that changed under it.
    fn receive(&mut self) -> Result<Option<String>, String>;
}

pub trait Sockets: Send + Sync {
    fn connect(&self, url: &str, host: &str, port: u16) -> Result<Box<dyn TextSocket>, String>;
}
