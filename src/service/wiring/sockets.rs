//! [`Sockets`] over the app's WebSocket transport: through the proxy in force, and dropped when
//! that setting changes.

use crate::service::net::ws;
use degenview_market::ports::socket::{Sockets, TextSocket};
use std::io;
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// How long a read waits before the owner gets to send.
const POLL: Duration = Duration::from_millis(25);

pub struct NetSockets;

impl Sockets for NetSockets {
    fn connect(&self, url: &str, host: &str, port: u16) -> Result<Box<dyn TextSocket>, String> {
        let (mut socket, route) = ws::connect(url, host, port)?;
        ws::configure_timeout(&mut socket, POLL).map_err(|error| error.to_string())?;
        Ok(Box::new(Connection { socket, route }))
    }
}

struct Connection {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    route: ws::Route,
}

impl TextSocket for Connection {
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.socket
            .send(Message::Text(text.into()))
            .map_err(|error| error.to_string())
    }

    fn receive(&mut self) -> Result<Option<String>, String> {
        if !self.route.is_current() {
            return Err("the proxy setting changed".to_owned());
        }
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(Some(text.as_str().to_owned())),
            Ok(Message::Close(_)) => Err("the server closed the connection".to_owned()),
            // Pings are answered by the next read or send.
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.to_string()),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}
