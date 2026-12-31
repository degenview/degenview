//! The WebSocket transport of the live feeds: the connection through the proxy in force, read
//! deadlines, heartbeat checks and reconnect pacing. What a venue's socket is (where it connects,
//! what it subscribes to, how it is probed) is the venue's [`Session`]; this runs it.

use super::{current, proxy, rate_limit};
use degenview_market::venue::socket::{Frame, Keepalive, Session};
use degenview_market_core::lock::lock;
use std::collections::VecDeque;
use std::io;
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a socket with changeable subscriptions looks for a change.
const CHANGE_POLL: Duration = Duration::from_millis(250);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const PING_AFTER: Duration = Duration::from_secs(15);
const PONG_TIMEOUT: Duration = Duration::from_secs(10);

/// How often a connected feed asks whether its network route changed under it.
const ROUTE_CHECK: Duration = Duration::from_secs(1);

/// The generation of the network settings a connection was made under, to hand to
/// [`Health::new`]: the feed then reconnects when the proxy or the lookup of names changes instead
/// of keeping the old route.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Route(u64);

impl Route {
    /// Whether a connection made now would take this route: not after the proxy or the lookup of
    /// names changed.
    pub fn is_current(self) -> bool {
        current::refresh_if_stale();
        Route(current::generation()) == self
    }
}

/// Bound TCP connect and TLS/WebSocket handshakes before entering the read loop. The connection
/// goes through the proxy in force, unless it skips `host` (see `net::proxy`).
pub fn connect(
    url: &str,
    host: &str,
    port: u16,
) -> Result<(WebSocket<MaybeTlsStream<TcpStream>>, Route), String> {
    let (stream, route) = dial(host, port)?;
    let (mut socket, _) =
        tungstenite::client_tls(url, stream).map_err(|error| error.to_string())?;
    configure(&mut socket).map_err(|error| error.to_string())?;
    Ok((socket, route))
}

/// A connection to `host`, and the route it was made by, for a caller that does the handshake
/// itself.
pub fn dial(host: &str, port: u16) -> Result<(TcpStream, Route), String> {
    // Refreshed and read first: a change while dialling then counts as a change after.
    current::refresh_if_stale();
    let route = Route(current::generation());
    let stream = proxy::dial(host, port, CONNECT_TIMEOUT).map_err(|error| error.to_string())?;
    Ok((stream, route))
}

pub fn configure(socket: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> io::Result<()> {
    set_read_timeout(socket, READ_TIMEOUT)?;
    tcp(socket)?.set_write_timeout(Some(READ_TIMEOUT))
}

pub fn set_read_timeout(
    socket: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    timeout: Duration,
) -> io::Result<()> {
    tcp(socket)?.set_read_timeout(Some(timeout))
}

fn tcp(socket: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> io::Result<&mut TcpStream> {
    match socket.get_mut() {
        MaybeTlsStream::Plain(stream) => Ok(stream),
        MaybeTlsStream::Rustls(stream) => Ok(&mut stream.sock),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unsupported TLS stream",
        )),
    }
}

pub struct Health {
    route: Route,
    route_checked: Instant,
    last_message: Instant,
    last_data: Instant,
    ping_sent: Option<Instant>,
    /// When [`Keepalive::Beat`]'s message last went out.
    beat_sent: Instant,
    max_data_silence: Duration,
    keepalive: Keepalive,
}

impl Health {
    pub fn new(max_data_silence: Duration, keepalive: Keepalive, route: Route) -> Self {
        let now = Instant::now();
        Self {
            route,
            route_checked: now,
            last_message: now,
            last_data: now,
            ping_sent: None,
            beat_sent: now,
            max_data_silence,
            keepalive,
        }
    }

    /// A timeout lets the owning thread check shutdown and probe a quiet socket.
    // `tungstenite::Error` is large, but it is the error type the socket API hands back.
    #[allow(clippy::result_large_err)]
    pub fn read(
        &mut self,
        socket: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    ) -> tungstenite::Result<Option<Message>> {
        if self.route_changed() {
            return Err(tungstenite::Error::Io(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the network settings changed",
            )));
        }
        if let Keepalive::Beat { ping, every, .. } = self.keepalive
            && self.beat_sent.elapsed() >= every
        {
            socket.send(Message::Text(ping.into()))?;
            self.beat_sent = Instant::now();
        }
        match socket.read() {
            Ok(Message::Pong(_)) => {
                self.last_message = Instant::now();
                self.ping_sent = None;
                Ok(None)
            }
            Ok(Message::Text(text)) if matches!(self.keepalive, Keepalive::Text { pong, .. } | Keepalive::Beat { pong, .. } if text.as_str().starts_with(pong)) =>
            {
                self.last_message = Instant::now();
                self.ping_sent = None;
                Ok(None)
            }
            Ok(message) if matches!(self.keepalive, Keepalive::Gzipped { .. }) => {
                self.read_gzipped(socket, message)
            }
            Ok(message) => {
                let now = Instant::now();
                self.last_message = now;
                self.last_data = now;
                self.ping_sent = None;
                Ok(Some(message))
            }
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                self.on_timeout(socket)
            }
            Err(error) => Err(error),
        }
    }

    /// A message of a socket whose server compresses what it sends ([`Keepalive::Gzipped`]): its
    /// ping is answered and is not data, every other binary message is handed on as the text it
    /// inflates to, and one that does not inflate is dropped.
    #[allow(clippy::result_large_err)]
    fn read_gzipped(
        &mut self,
        socket: &mut WebSocket<MaybeTlsStream<TcpStream>>,
        message: Message,
    ) -> tungstenite::Result<Option<Message>> {
        let Keepalive::Gzipped { ping, pong } = self.keepalive else {
            return Ok(Some(message));
        };
        let now = Instant::now();
        self.last_message = now;
        self.ping_sent = None;
        let text = match message {
            Message::Binary(bytes) => match inflate(&bytes) {
                Some(text) => text,
                None => return Ok(None),
            },
            Message::Text(text) => text.as_str().to_owned(),
            other => {
                self.last_data = now;
                return Ok(Some(other));
            }
        };
        if text == ping {
            socket.send(Message::Text(pong.into()))?;
            return Ok(None);
        }
        self.last_data = now;
        Ok(Some(Message::Text(text.into())))
    }

    /// Whether the proxy in force is no longer the one this connection was made under. Asked
    /// once a second at most, not on every message; the feed's own thread, so it may refresh the
    /// system's proxy.
    fn route_changed(&mut self) -> bool {
        if self.route_checked.elapsed() < ROUTE_CHECK {
            return false;
        }
        self.route_checked = Instant::now();
        current::refresh_if_stale();
        Route(current::generation()) != self.route
    }

    #[allow(clippy::result_large_err)]
    fn on_timeout(
        &mut self,
        socket: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    ) -> tungstenite::Result<Option<Message>> {
        let now = Instant::now();
        if now.duration_since(self.last_data) >= self.max_data_silence
            || self
                .ping_sent
                .is_some_and(|sent| now.duration_since(sent) >= PONG_TIMEOUT)
        {
            return Err(tungstenite::Error::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "websocket heartbeat timed out",
            )));
        }
        if self.ping_sent.is_none() && now.duration_since(self.last_message) >= PING_AFTER {
            socket.send(match self.keepalive {
                Keepalive::Frame | Keepalive::Beat { .. } | Keepalive::Gzipped { .. } => {
                    Message::Ping(Vec::new().into())
                }
                Keepalive::Text { ping, .. } => Message::Text(ping.into()),
            })?;
            self.ping_sent = Some(now);
        }
        Ok(None)
    }
}

/// The most a compressed message may inflate to: far above any venue's message, so a corrupt or
/// hostile one cannot fill the memory.
const MAX_INFLATED: u64 = 16 * 1024 * 1024;

/// The text a gzip-compressed message holds; `None` for one that is not gzip, is not UTF-8 or
/// inflates past [`MAX_INFLATED`].
fn inflate(bytes: &[u8]) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    let mut decoder = flate2::read::GzDecoder::new(bytes).take(MAX_INFLATED + 1);
    decoder.read_to_string(&mut text).ok()?;
    (text.len() as u64 <= MAX_INFLATED).then_some(text)
}

pub struct Backoff {
    next: Duration,
}

impl Backoff {
    pub fn new() -> Self {
        Self {
            next: Duration::from_secs(1),
        }
    }

    pub fn reset(&mut self) {
        self.next = Duration::from_secs(1);
    }

    pub fn wait(&mut self, shutdown: &AtomicBool) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let delay = jittered(self.next, nanos);
        self.next = (self.next * 2).min(Duration::from_secs(30));
        let started = Instant::now();
        while !shutdown.load(Ordering::Acquire) {
            let remaining = delay.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(250)));
        }
    }
}

/// Connects, subscribes and reads until `shutdown`, reconnecting with backoff whenever the
/// socket fails. Every message that is text ([`Frame::text`]) goes to `on_text`; it answers
/// whether to keep reading (`false` when nobody is listening any more).
pub fn run(session: &Session, shutdown: &AtomicBool, mut on_text: impl FnMut(&str) -> bool) {
    run_frames(session, shutdown, |frame| {
        frame.text().is_none_or(&mut on_text)
    });
}

/// Like [`run`], for a feed that also sends binary messages.
pub fn run_frames(
    session: &Session,
    shutdown: &AtomicBool,
    on_frame: impl FnMut(Frame<'_>) -> bool,
) {
    run_linked(session, shutdown, |_| {}, on_frame);
}

/// Like [`run_frames`], and `on_link` hears when the socket is up (`true`, once
/// connected and subscribed) and when it is down again (`false`, however it ended): for a feed
/// that has to tell a quiet market from a socket that was not there.
pub fn run_linked(
    session: &Session,
    shutdown: &AtomicBool,
    on_link: impl FnMut(bool),
    on_frame: impl FnMut(Frame<'_>) -> bool,
) {
    run_session(session, None, shutdown, on_link, on_frame);
}

/// Like [`run`], for a socket whose subscriptions change while it is open: what `changes` is
/// handed goes out on the connection there is, and a reconnect asks for the latest set.
/// `on_link` hears the socket come up and go down, as for [`run_linked`].
pub fn run_changing(
    session: &Session,
    changes: &Changes,
    shutdown: &AtomicBool,
    on_link: impl FnMut(bool),
    mut on_text: impl FnMut(&str) -> bool,
) {
    run_session(session, Some(changes), shutdown, on_link, |frame| {
        frame.text().is_none_or(&mut on_text)
    });
}

/// The subscriptions of an open socket, changed by its owner and sent by its thread.
#[derive(Default)]
pub struct Changes(Mutex<Wanted>);

#[derive(Default)]
struct Wanted {
    /// What a connection asks for in place of its session's messages, once anything changed.
    subscribe: Option<Vec<String>>,
    /// What the open connection has yet to be told.
    unsent: Vec<String>,
}

impl Changes {
    /// `messages` tell the open connection about the change; `subscribe` asks a new one for
    /// everything wanted now.
    pub fn change(&self, subscribe: Vec<String>, messages: Vec<String>) {
        let mut wanted = lock(&self.0);
        wanted.subscribe = Some(subscribe);
        wanted.unsent.extend(messages);
    }

    /// Sends `messages` on the open connection without changing what a new one asks for: a
    /// subscription the venue has not acknowledged, asked for again.
    pub fn send(&self, messages: Vec<String>) {
        lock(&self.0).unsent.extend(messages);
    }

    /// What a new connection sends. It covers every change so far.
    fn on_connect(&self, session: &Session) -> Vec<String> {
        let mut wanted = lock(&self.0);
        wanted.unsent.clear();
        wanted
            .subscribe
            .clone()
            .unwrap_or_else(|| session.subscribe.clone())
    }

    fn take_unsent(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.0).unsent)
    }
}

/// Messages on their way out of a connection, no closer together than its server allows
/// ([`Session::message_gap`]).
struct Outbox {
    waiting: VecDeque<String>,
    gap: Option<Duration>,
    last_sent: Option<Instant>,
}

impl Outbox {
    fn new(gap: Option<Duration>) -> Self {
        Self {
            waiting: VecDeque::new(),
            gap,
            last_sent: None,
        }
    }

    fn add(&mut self, messages: impl IntoIterator<Item = String>) {
        self.waiting.extend(messages);
    }

    /// Sends what may go out now; `false` when the socket failed.
    fn send_due(&mut self, socket: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> bool {
        while !self.waiting.is_empty() {
            let too_soon = self
                .gap
                .zip(self.last_sent)
                .is_some_and(|(gap, sent)| sent.elapsed() < gap);
            if too_soon {
                break;
            }
            let Some(message) = self.waiting.pop_front() else {
                break;
            };
            if socket.send(Message::Text(message.into())).is_err() {
                return false;
            }
            self.last_sent = Some(Instant::now());
        }
        true
    }

    /// How long a read may block without holding up the next message.
    fn read_timeout(&self, idle: Duration) -> Duration {
        match self.gap {
            Some(gap) if !self.waiting.is_empty() => gap.min(idle),
            _ => idle,
        }
    }
}

fn run_session(
    session: &Session,
    changes: Option<&Changes>,
    shutdown: &AtomicBool,
    mut on_link: impl FnMut(bool),
    mut on_frame: impl FnMut(Frame<'_>) -> bool,
) {
    let mut backoff = Backoff::new();
    while !shutdown.load(Ordering::Acquire) {
        if let Some(turns) = rate_limit::handshakes(&session.host) {
            turns.wait_unless(shutdown);
            if shutdown.load(Ordering::Acquire) {
                return;
            }
        }
        if let Ok((mut socket, route)) = connect(&session.url, &session.host, session.port) {
            // Told to stop while the handshake was under way: signing in now would hold a venue's
            // one connection against whoever replaces this socket.
            if shutdown.load(Ordering::Acquire) {
                return;
            }
            // A quiet socket must still send a change soon.
            let idle = if changes.is_some() {
                CHANGE_POLL
            } else {
                READ_TIMEOUT
            };
            let mut outbox = Outbox::new(session.message_gap);
            outbox.add(changes.map_or_else(
                || session.subscribe.clone(),
                |changes| changes.on_connect(session),
            ));
            let mut read_timeout = outbox.read_timeout(idle);
            if set_read_timeout(&mut socket, read_timeout).is_ok() && outbox.send_due(&mut socket) {
                let mut health = Health::new(session.max_data_silence, session.keepalive, route);
                // Up once everything asked for on connecting has gone out.
                let mut up = false;
                // What is joined delivers while the rest is still being asked for.
                let mut delivered = false;
                let mut listening = true;
                let mut held = session.after.as_ref();
                while listening && !shutdown.load(Ordering::Acquire) {
                    if let Some(changes) = changes {
                        outbox.add(changes.take_unsent());
                    }
                    if !outbox.send_due(&mut socket) {
                        break;
                    }
                    if !up && outbox.waiting.is_empty() {
                        up = true;
                        on_link(true);
                    }
                    let wanted = outbox.read_timeout(idle);
                    if wanted != read_timeout {
                        if set_read_timeout(&mut socket, wanted).is_err() {
                            break;
                        }
                        read_timeout = wanted;
                    }
                    match health.read(&mut socket) {
                        Ok(Some(Message::Text(text))) => {
                            if let Some(gate) = held
                                && text.as_str().contains(gate.awaits)
                            {
                                outbox.add(gate.then.iter().cloned());
                                held = None;
                            }
                            backoff.reset();
                            delivered = true;
                            listening = on_frame(Frame::Text(text.as_str()));
                        }
                        Ok(Some(Message::Binary(bytes))) => {
                            backoff.reset();
                            delivered = true;
                            listening = on_frame(Frame::Binary(&bytes));
                        }
                        Ok(Some(Message::Close(_))) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
                if up || delivered {
                    on_link(false);
                }
                // Stopped, or given up for a new one: the venue hears of it either way.
                close(&mut socket);
                if !listening || shutdown.load(Ordering::Acquire) {
                    return;
                }
            }
        }
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        backoff.wait(shutdown);
    }
}

/// How long a connection being left waits for the server to close its side.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

/// Says goodbye and waits for the server's answer. A venue that allows one connection counts
/// this one until it has heard of the close, and refuses the next one dialled before that:
/// a replacement's, or this feed's own reconnect.
fn close(socket: &mut WebSocket<MaybeTlsStream<TcpStream>>) {
    if set_read_timeout(socket, CHANGE_POLL).is_err() || socket.close(None).is_err() {
        return;
    }
    let deadline = Instant::now() + CLOSE_WAIT;
    while Instant::now() < deadline {
        match socket.read() {
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) => {}
            Err(_) => return,
        }
    }
}

fn jittered(delay: Duration, random: u32) -> Duration {
    delay.mul_f64((75 + random % 51) as f64 / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn reconnect_delay_has_bounded_jitter() {
        assert_eq!(jittered(Duration::from_secs(4), 0), Duration::from_secs(3));
        assert_eq!(jittered(Duration::from_secs(4), 50), Duration::from_secs(5));
    }

    /// A server that reads `messages` messages, answers `replies`, then lingers so the client stays
    /// up. It returns what it read.
    fn serve_many(
        messages: usize,
        replies: &'static [&'static str],
    ) -> (u16, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let received: Vec<String> = (0..messages)
                .map(|_| socket.read().unwrap().into_text().unwrap().to_string())
                .collect();
            for reply in replies {
                socket.send(Message::Text((*reply).into())).unwrap();
            }
            std::thread::sleep(Duration::from_millis(300));
            received
        });
        (port, handle)
    }

    fn serve(replies: &'static [&'static str]) -> (u16, std::thread::JoinHandle<String>) {
        let (port, server) = serve_many(1, replies);
        let handle = std::thread::spawn(move || server.join().unwrap().remove(0));
        (port, handle)
    }

    #[test]
    fn a_session_sends_every_subscribe_message_in_order_after_each_connect() {
        let (port, server) = serve_many(3, &["tick"]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["one".to_owned(), "two".to_owned(), "three".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        run(&session, &AtomicBool::new(false), |_| false);
        assert_eq!(server.join().unwrap(), ["one", "two", "three"]);
    }

    #[test]
    fn a_server_that_limits_messages_gets_them_spaced_and_the_link_is_up_after_the_last() {
        const GAP: Duration = Duration::from_millis(60);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let arrived: Vec<(String, Instant)> = (0..4)
                .map(|_| {
                    let text = socket.read().unwrap().into_text().unwrap().to_string();
                    // A frame between two messages does not hurry the next.
                    socket.send(Message::Text("data".into())).unwrap();
                    (text, Instant::now())
                })
                .collect();
            std::thread::sleep(Duration::from_millis(300));
            arrived
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: ["one", "two", "three", "four"].map(str::to_owned).to_vec(),
            message_gap: Some(GAP),
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let mut up_at = None;
        let mut frames = 0;
        run_linked(
            &session,
            &AtomicBool::new(false),
            |up| {
                if up {
                    up_at = Some(Instant::now());
                }
            },
            |_| {
                frames += 1;
                frames < 4
            },
        );
        let arrived = server.join().unwrap();
        let texts: Vec<&str> = arrived.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["one", "two", "three", "four"]);
        // Arrivals can bunch up on a busy machine; the whole cannot take less than its gaps.
        assert!(arrived[3].1 - arrived[0].1 >= GAP * 2);
        assert!(up_at.expect("came up") > arrived[2].1);
    }

    #[test]
    fn a_connection_lost_while_still_asking_reports_the_break_of_what_it_delivered() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            socket.read().unwrap();
            socket.send(Message::Text("data".into())).unwrap();
            socket.close(None).unwrap();
            while socket.read().is_ok() {}
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["one".to_owned(), "two".to_owned()],
            message_gap: Some(Duration::from_secs(30)),
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let shutdown = AtomicBool::new(false);
        let mut heard = Vec::new();
        run_linked(
            &session,
            &shutdown,
            |up| {
                heard.push(up);
                shutdown.store(true, Ordering::Release);
            },
            |_| true,
        );
        assert_eq!(heard, [false]);
        server.join().unwrap();
    }

    #[test]
    fn a_change_goes_out_on_the_open_connection_and_a_new_one_asks_for_the_latest() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let read = |socket: &mut tungstenite::WebSocket<TcpStream>| {
                socket.read().unwrap().into_text().unwrap().to_string()
            };
            let (stream, _) = listener.accept().unwrap();
            let mut first = tungstenite::accept(stream).unwrap();
            let opened = read(&mut first);
            first.send(Message::Text("up".into())).unwrap();
            let changed = read(&mut first);
            drop(first);
            let (stream, _) = listener.accept().unwrap();
            let mut second = tungstenite::accept(stream).unwrap();
            let reopened = read(&mut second);
            second.send(Message::Text("again".into())).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            [opened, changed, reopened]
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["first".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let changes = Changes::default();
        run_changing(
            &session,
            &changes,
            &AtomicBool::new(false),
            |_| {},
            |text| {
                if text == "up" {
                    changes.change(vec!["latest".to_owned()], vec!["join".to_owned()]);
                }
                text != "again"
            },
        );
        assert_eq!(server.join().unwrap(), ["first", "join", "latest"]);
    }

    #[test]
    fn a_connection_given_up_on_says_goodbye_before_the_next_one() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Silent on the first connection, so the client gives it up and dials again.
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut first = tungstenite::accept(stream).unwrap();
            let _subscribe = first.read().unwrap();
            let goodbye = matches!(first.read(), Ok(Message::Close(_)));
            drop(first);
            let (stream, _) = listener.accept().unwrap();
            let mut second = tungstenite::accept(stream).unwrap();
            let _subscribe = second.read().unwrap();
            second.send(Message::Text("again".into())).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            goodbye
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_millis(100),
            keepalive: Keepalive::Frame,
        };
        run_changing(
            &session,
            &Changes::default(),
            &AtomicBool::new(false),
            |_| {},
            |_| false,
        );
        assert!(server.join().unwrap(), "it was dropped without a close");
    }

    #[test]
    fn a_server_that_keeps_streaming_does_not_hold_a_closing_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // Never reads, so never hears the close, and streams until the client has gone.
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let started = Instant::now();
            while started.elapsed() < CLOSE_WAIT * 6
                && socket.send(Message::Text("tick".into())).is_ok()
            {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: Vec::new(),
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let started = Instant::now();
        run(&session, &AtomicBool::new(false), |_| false);
        assert!(
            started.elapsed() < CLOSE_WAIT * 3,
            "{:?}",
            started.elapsed()
        );
        server.join().unwrap();
    }

    #[test]
    fn a_socket_told_to_stop_during_its_handshake_never_signs_in() {
        use std::sync::Arc;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // The server completes the handshake late, and then waits for a first message.
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            std::thread::sleep(Duration::from_millis(600));
            let mut socket = tungstenite::accept(stream).unwrap();
            let _ = socket
                .get_mut()
                .set_read_timeout(Some(Duration::from_millis(900)));
            matches!(socket.read(), Ok(Message::Text(_)))
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["auth".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker = {
            let shutdown = Arc::clone(&shutdown);
            std::thread::spawn(move || run(&session, &shutdown, |_| true))
        };
        std::thread::sleep(Duration::from_millis(150));
        shutdown.store(true, Ordering::Release);
        worker.join().unwrap();
        assert!(!server.join().unwrap(), "it signed in after it was stopped");
    }

    #[test]
    fn a_text_feed_reads_text_sent_in_binary_frames() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            // Not text: passed over without ending the feed.
            socket
                .send(Message::Binary(vec![0xff, 0xfe].into()))
                .unwrap();
            socket
                .send(Message::Binary(b"tick".to_vec().into()))
                .unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: Vec::new(),
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            false
        });
        server.join().unwrap();
        assert_eq!(seen, ["tick"]);
    }

    #[test]
    fn a_session_subscribes_and_hands_over_what_it_reads() {
        let (port, server) = serve(&["tick"]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            false
        });
        assert_eq!(seen, ["tick"]);
        assert_eq!(server.join().unwrap(), "subscribe");
    }

    /// A server that sends a binary message, then lingers.
    fn serve_binary(frame: &'static [u8]) -> (u16, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let _ = socket.read().unwrap();
            socket.send(Message::Binary(frame.to_vec().into())).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        });
        (port, handle)
    }

    #[test]
    fn a_binary_message_is_a_frame_and_text_only_callers_skip_it() {
        let (port, server) = serve_binary(&[1, 2, 3]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        let mut seen = Vec::new();
        run_frames(&session, &AtomicBool::new(false), |frame| {
            if let Frame::Binary(bytes) = frame {
                seen.push(bytes.to_vec());
            }
            false
        });
        assert_eq!(seen, [vec![1, 2, 3]]);
        server.join().unwrap();

        // `run` hands over text only: a binary message that is not UTF-8 ends nothing and reaches
        // no callback.
        let (port, server) = serve_binary(&[0xff]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_millis(400),
            keepalive: Keepalive::Frame,
        };
        let shutdown = AtomicBool::new(false);
        let mut texts = 0;
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(250));
                shutdown.store(true, Ordering::Release);
            });
            run(&session, &shutdown, |_| {
                texts += 1;
                true
            });
        });
        assert_eq!(texts, 0);
        server.join().unwrap();
    }

    #[test]
    fn a_text_heartbeat_answer_is_not_data() {
        let (port, server) = serve(&["pong", "tick"]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Text {
                ping: "ping",
                pong: "pong",
            },
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            false
        });
        assert_eq!(seen, ["tick"]);
        server.join().unwrap();
    }

    #[test]
    fn a_text_heartbeat_answer_is_recognised_by_its_start() {
        // Bybit's pong carries the connection id, so only its beginning is fixed.
        let (port, server) = serve(&[
            r#"{"success":true,"ret_msg":"pong","conn_id":"abc-1","op":"ping"}"#,
            r#"{"topic":"tickers.BTCUSDT","data":{}}"#,
        ]);
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Text {
                ping: r#"{"op":"ping"}"#,
                pong: r#"{"success":true,"ret_msg":"pong""#,
            },
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            false
        });
        assert_eq!(seen, [r#"{"topic":"tickers.BTCUSDT","data":{}}"#]);
        server.join().unwrap();
    }

    fn gzip(text: &str) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(text.as_bytes()).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn a_compressed_socket_is_read_as_text_and_its_ping_is_answered_and_is_not_data() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let _subscribe = socket.read().unwrap();
            socket.send(Message::Binary(gzip("Ping").into())).unwrap();
            let answer = socket.read().unwrap().into_text().unwrap().to_string();
            // Not gzip: dropped. Then the one message that is data.
            socket
                .send(Message::Binary(b"not gzip".to_vec().into()))
                .unwrap();
            socket
                .send(Message::Binary(gzip(r#"{"code":0}"#).into()))
                .unwrap();
            answer
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Gzipped {
                ping: "Ping",
                pong: "Pong",
            },
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            false
        });
        assert_eq!(seen, [r#"{"code":0}"#]);
        assert_eq!(server.join().unwrap(), "Pong");
    }

    #[test]
    fn a_message_that_inflates_past_the_limit_is_refused() {
        assert_eq!(inflate(&gzip("abc")).as_deref(), Some("abc"));
        let bomb = gzip(&"a".repeat(MAX_INFLATED as usize + 1));
        assert_eq!(inflate(&bomb), None);
        assert_eq!(inflate(b"plain"), None);
    }

    #[test]
    fn a_beat_goes_out_on_a_busy_socket_and_its_answer_is_not_data() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream.set_nonblocking(false).unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            let _subscribe = socket.read().unwrap();
            socket
                .get_mut()
                .set_read_timeout(Some(Duration::from_millis(5)))
                .unwrap();
            // Never quiet, until the beat is heard.
            for _ in 0..400 {
                socket.send(Message::Text("tick".into())).unwrap();
                if let Ok(Message::Text(text)) = socket.read() {
                    assert_eq!(text.as_str(), "beat");
                    socket.send(Message::Text("beaten".into())).unwrap();
                    socket.send(Message::Text("last".into())).unwrap();
                    return true;
                }
            }
            false
        });
        let session = Session {
            url: format!("ws://127.0.0.1:{port}"),
            host: "127.0.0.1".to_owned(),
            port,
            subscribe: vec!["subscribe".to_owned()],
            message_gap: None,
            after: None,
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Beat {
                ping: "beat",
                pong: "beaten",
                every: Duration::from_millis(50),
            },
        };
        let mut seen = Vec::new();
        run(&session, &AtomicBool::new(false), |text| {
            seen.push(text.to_owned());
            text != "last"
        });
        assert!(server.join().unwrap(), "no beat was sent");
        assert!(!seen.iter().any(|text| text == "beaten"), "{seen:?}");
    }

    /// A feed that was connected under one proxy setting reconnects when it changes, instead of
    /// keeping the route it was dialled with.
    #[test]
    fn a_feed_notices_that_the_proxy_setting_changed() {
        use crate::service::net::proxy::{ProxyConfig, ProxyMode};
        let _applied = proxy::AppliedProxy::new(ProxyConfig {
            mode: ProxyMode::Off,
            ..ProxyConfig::default()
        });
        let mut health = Health::new(
            Duration::from_secs(60),
            Keepalive::Frame,
            Route(current::generation()),
        );
        let due = |health: &mut Health| health.route_checked -= ROUTE_CHECK * 2;

        due(&mut health);
        assert!(!health.route_changed(), "nothing changed");
        current::apply_proxy(
            ProxyConfig {
                mode: ProxyMode::Manual,
                host: "127.0.0.1".to_owned(),
                port: Some(9),
                ..ProxyConfig::default()
            },
            None,
        );
        assert!(
            !health.route_changed(),
            "asked once a second at most, not on every message"
        );
        due(&mut health);
        assert!(health.route_changed(), "the proxy changed under the feed");
    }

    #[test]
    fn silent_socket_reaches_heartbeat_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _socket = tungstenite::accept(stream).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        let (mut socket, route) =
            connect(&format!("ws://127.0.0.1:{port}"), "127.0.0.1", port).unwrap();
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
        }
        let mut health = Health::new(Duration::ZERO, Keepalive::Frame, route);
        assert!(matches!(
            health.read(&mut socket),
            Err(tungstenite::Error::Io(error)) if error.kind() == io::ErrorKind::TimedOut
        ));
        server.join().unwrap();
    }
}
