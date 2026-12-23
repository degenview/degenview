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
    headers: Vec<(String, String)>,
    connection: Connection,
    route: Route,
    since: Instant,
}

#[derive(Default)]
pub struct NetSocket {
    waiting: Mutex<Vec<Waiting>>,
}

impl NetSocket {
    /// A connection to `url`, made with `headers`, still fit to use.
    fn take(&self, url: &str, headers: &[(String, String)]) -> Option<Waiting> {
        let mut waiting = lock(&self.waiting);
        waiting.retain(|held| held.since.elapsed() < KEPT_FOR && held.route.is_current());
        let index = waiting
            .iter()
            .position(|held| held.url == url && held.headers == headers)?;
        Some(waiting.swap_remove(index))
    }

    fn keep(&self, question: &Question<'_>, connection: Connection, route: Route) {
        let mut waiting = lock(&self.waiting);
        if waiting.len() < KEPT {
            waiting.push(Waiting {
                url: question.url.to_owned(),
                headers: question.headers.to_vec(),
                connection,
                route,
                since: Instant::now(),
            });
        }
    }
}

/// Sends `message` and reads the answer to it: the first message, or the first that `answers`.
fn exchange(
    connection: &mut Connection,
    message: &str,
    answers: Option<fn(&str) -> bool>,
    within: Duration,
) -> Result<String, Error> {
    let failed = |error: tungstenite::Error| Error::Network(error.to_string());
    connection
        .send(Message::Text(message.into()))
        .map_err(failed)?;
    let asked = Instant::now();
    loop {
        match connection.read() {
            Ok(Message::Text(text)) if answers.is_none_or(|answers| answers(text.as_str())) => {
                return Ok(text.as_str().to_owned());
            }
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
        let ask = |connection: &mut Connection| {
            exchange(
                connection,
                question.message,
                question.answers,
                ANSWER_WITHIN,
            )
        };
        // A kept connection may have been closed under us: then a new one is asked. One signed in
        // under other headers is another login's.
        if let Some(mut held) = self.take(question.url, question.headers)
            && let Ok(answer) = ask(&mut held.connection)
        {
            self.keep(question, held.connection, held.route);
            return Ok(answer);
        }
        let (mut connection, route) =
            ws::connect(question.url, question.host, question.port, question.headers).map_err(
                |error| match error {
                    ws::ConnectError::Refused(status) => Error::Status(status),
                    ws::ConnectError::Failed(detail) => Error::Network(detail),
                },
            )?;
        if let Some(greeting) = question.greeting {
            exchange(&mut connection, greeting, question.answers, ANSWER_WITHIN)?;
        }
        let answer = ask(&mut connection)?;
        self.keep(question, connection, route);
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
            headers: &[],
            greeting: None,
            message,
            answers: None,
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
            ws::connect(&format!("ws://127.0.0.1:{port}"), "127.0.0.1", port, &[]).unwrap();
        ws::set_read_timeout(&mut connection, Duration::from_millis(20)).unwrap();
        let failed = exchange(&mut connection, "?", None, Duration::from_millis(100));
        assert!(matches!(failed, Err(Error::Network(_))), "{failed:?}");
        server.join().unwrap();
    }
}
