//! `ports::socket`: one question and one answer over a WebSocket, through the proxy in force. A
//! connection that answered is kept a short while for the next question, as a history of several
//! pages would otherwise shake hands for each.

use crate::service::net::ws::{self, Route};
use degenview_market::ports::http::Error;
use degenview_market::ports::socket::{Question, Socket};
use degenview_market_core::lock::lock;
use std::io;
use std::net::TcpStream;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

/// How long a connection waits for its next question before it is dropped.
const KEPT_FOR: Duration = Duration::from_secs(30);
/// The most connections waiting.
const KEPT: usize = 4;
/// How long an answer may take.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);

type Connection = WebSocket<MaybeTlsStream<TcpStream>>;

struct Waiting {
    url: String,
    connection: Connection,
    route: Route,
    since: Instant,
}

#[derive(Default)]
pub struct NetSocket {
    waiting: Mutex<Vec<Waiting>>,
}

impl NetSocket {
    /// A connection to `url` still fit to use.
    fn take(&self, url: &str) -> Option<Waiting> {
        let mut waiting = lock(&self.waiting);
        waiting.retain(|held| held.since.elapsed() < KEPT_FOR && held.route.is_current());
        let index = waiting.iter().position(|held| held.url == url)?;
        Some(waiting.swap_remove(index))
    }

    fn keep(&self, url: &str, connection: Connection, route: Route) {
        let mut waiting = lock(&self.waiting);
        if waiting.len() < KEPT {
            waiting.push(Waiting {
                url: url.to_owned(),
                connection,
                route,
                since: Instant::now(),
            });
        }
    }
}

/// Sends `message` and reads the answer to it.
fn exchange(connection: &mut Connection, message: &str, within: Duration) -> Result<String, Error> {
    let failed = |error: tungstenite::Error| Error::Network(error.to_string());
    connection
        .send(Message::Text(message.into()))
        .map_err(failed)?;
    let asked = Instant::now();
    loop {
        match connection.read() {
            Ok(Message::Text(text)) => return Ok(text.as_str().to_owned()),
            Ok(Message::Close(_)) => {
                return Err(Error::Network("the connection closed".to_owned()));
            }
            Ok(_) => {}
            // A read that timed out, to be tried until the answer is overdue.
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(error) => return Err(failed(error)),
        }
        if asked.elapsed() >= within {
            return Err(Error::Network("no answer in time".to_owned()));
        }
    }
}

impl Socket for NetSocket {
    fn ask(&self, question: &Question<'_>) -> Result<String, Error> {
        if let Some(pace) = question.pace {
            super::http::wait(pace);
        }
        // A kept connection may have been closed under us: then a new one is asked.
        if let Some(mut held) = self.take(question.url)
            && let Ok(answer) = exchange(&mut held.connection, question.message, ANSWER_WITHIN)
        {
            self.keep(question.url, held.connection, held.route);
            return Ok(answer);
        }
        let (mut connection, route) =
            ws::connect(question.url, question.host, question.port).map_err(Error::Network)?;
        let answer = exchange(&mut connection, question.message, ANSWER_WITHIN)?;
        self.keep(question.url, connection, route);
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A server that takes `connections` connections and answers `each` questions on each with
    /// the connection's number and the question, then closes it.
    fn serve(connections: usize, each: usize) -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for number in 0..connections {
                let (stream, _) = listener.accept().unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                for _ in 0..each {
                    let question = socket.read().unwrap().into_text().unwrap();
                    let answer = format!("{number}:{}", question.as_str());
                    socket.send(Message::Text(answer.into())).unwrap();
                }
            }
        });
        (port, server)
    }

    fn ask(socket: &NetSocket, port: u16, message: &str) -> Result<String, Error> {
        socket.ask(&Question {
            url: &format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1",
            port,
            message,
            pace: None,
        })
    }

    #[test]
    fn a_connection_answers_the_next_question_and_a_closed_one_is_replaced() {
        let (port, server) = serve(2, 2);
        let socket = NetSocket::default();
        let answers: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|message| ask(&socket, port, message).unwrap())
            .collect();
        assert_eq!(answers, ["0:a", "0:b", "1:c", "1:d"]);
        server.join().unwrap();
    }

    #[test]
    fn an_answer_that_never_comes_is_a_failure() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _socket = tungstenite::accept(stream).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let (mut connection, _) =
            ws::connect(&format!("ws://127.0.0.1:{port}"), "127.0.0.1", port).unwrap();
        ws::set_read_timeout(&mut connection, Duration::from_millis(20)).unwrap();
        let failed = exchange(&mut connection, "?", Duration::from_millis(100));
        assert!(matches!(failed, Err(Error::Network(_))), "{failed:?}");
        server.join().unwrap();
    }
}
