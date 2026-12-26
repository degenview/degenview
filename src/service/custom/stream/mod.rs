//! Listening to a WebSocket: connects the way [`degenview_data::stream`] says, hands what arrives
//! to the source's series, and asks for the history after a gap.
//!
//! One thread reads the socket and writes, so a store that cannot keep up slows the reading, and
//! memory stays bounded: what the server then drops is a gap, filled like any other.

use super::import::{Gate, ImportError, Imported, Writer};
use super::web;
use crate::service::net::ws;
use degenview_data::ingest::{Ingest, Span};
use degenview_data::rest::RestError;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data::stream::{FollowUp, Heartbeat, Listener, StreamSettings, common_shape};
use degenview_data_core::{Observation, ObservationStore, SymbolCode, SymbolDefinition};
use degenview_market::venue::socket::Keepalive;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use tungstenite::client::IntoClientRequest;
use tungstenite::http::{HeaderName, HeaderValue};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// The most one message may hold.
const MAX_MESSAGE_BYTES: usize = 4 << 20;
/// How long a read waits before it looks up.
const POLL: Duration = Duration::from_millis(200);
/// What arrived is written this often, or once there is this much of it.
const FLUSH_EVERY: Duration = Duration::from_millis(250);
const FLUSH_BYTES: usize = 1 << 20;
/// What is shown of a message.
const SHOWN_CHARS: usize = 200;
const SHOWN_LINES: usize = 8;
/// How long a first look listens, how long it still does once it has a row, and how many rows
/// are enough.
const LOOK_AT_MOST: Duration = Duration::from_secs(10);
const LOOK_AFTER_FIRST: Duration = Duration::from_secs(3);
const LOOK_ROWS: u64 = 20;
/// How often one gap's history is asked for in a row, at most.
const HISTORY_ASKS: usize = 100;
const RETRY_HISTORY: Duration = Duration::from_secs(30);
const RETRY_HISTORY_AT_MOST: Duration = Duration::from_secs(15 * 60);

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// What happens while listening.
#[derive(Debug)]
pub enum Heard {
    /// Connected, and everything there is to say is said.
    Connected,
    /// Rows were written; the counts are of everything since the listening began.
    Data(Box<Imported>),
    /// A message that held no rows, shortened and without the secret.
    Said(String),
    /// The sequence says messages are missing.
    Missed,
    AskingHistory,
    History(Result<u64, ImportError>),
    /// Nothing; the chance to stop.
    Quiet,
}

fn cannot_connect(settings: &StreamSettings, secret: Option<&str>, error: String) -> ImportError {
    ImportError::Network(settings.redact(&error, secret))
}

fn refused(
    error: tungstenite::Error,
    settings: &StreamSettings,
    secret: Option<&str>,
) -> ImportError {
    let response = match error {
        tungstenite::Error::Http(response) => response,
        // In its own words, without the "IO error" in front of them.
        tungstenite::Error::Io(error) => {
            return cannot_connect(settings, secret, error.to_string());
        }
        error => return cannot_connect(settings, secret, error.to_string()),
    };
    ImportError::Rest(match response.status().as_u16() {
        status @ (401 | 403) => RestError::Unauthorized(status),
        429 => RestError::RateLimited {
            retry_after_secs: response
                .headers()
                .get("retry-after")
                .and_then(|value| value.to_str().ok()?.parse().ok()),
        },
        // Where a redirect leads is another server, and gets nothing.
        300..=399 => RestError::Redirects,
        status => RestError::Status(status),
    })
}

/// Connects and says what the settings say to at once; what waits for the server's reply is
/// said as it comes (`FollowUp`).
fn open(
    settings: &StreamSettings,
    secret: Option<&str>,
) -> Result<(Socket, ws::Route, FollowUp), ImportError> {
    let handshake = settings.handshake(secret)?;
    let opening = settings.opening(secret)?;
    let follow_up = settings.follow_up(secret)?;
    let broken = |error: String| cannot_connect(settings, secret, error);
    let mut request = handshake
        .url
        .as_str()
        .into_client_request()
        .map_err(|error| broken(error.to_string()))?;
    for (name, value) in &handshake.headers {
        let header = |_| ImportError::Rest(RestError::Header(name.clone()));
        let key =
            HeaderName::from_bytes(name.as_bytes()).map_err(|error| header(error.to_string()))?;
        let value = HeaderValue::from_str(value).map_err(|error| header(error.to_string()))?;
        request.headers_mut().insert(key, value);
    }
    let (stream, route) = ws::dial(&handshake.host, handshake.port).map_err(broken)?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    let mut socket = ws::handshake(request, stream, Some(config))
        .map_err(|error| refused(error, settings, secret))?;
    ws::configure(&mut socket).map_err(|error| broken(error.to_string()))?;
    ws::set_read_timeout(&mut socket, POLL).map_err(|error| broken(error.to_string()))?;
    for message in opening {
        socket
            .send(Message::text(message))
            .map_err(|error| broken(error.to_string()))?;
    }
    Ok((socket, route, follow_up))
}

/// Says what the server's message has been waited for to say.
fn say_follow_up(
    follow_up: &mut FollowUp,
    socket: &mut Socket,
    message: &str,
) -> Result<(), tungstenite::Error> {
    for next in follow_up.heard(message) {
        socket.send(Message::text(next))?;
    }
    Ok(())
}

/// When the client's own message is due again: a server may close a connection that says nothing.
struct Beat<'a> {
    heartbeat: &'a Heartbeat,
    sent: Instant,
}

impl<'a> Beat<'a> {
    /// Counts from the connection being made, which is when the opening messages went.
    fn new(settings: &'a StreamSettings) -> Option<Self> {
        Some(Self {
            heartbeat: settings.heartbeat.as_ref()?,
            sent: Instant::now(),
        })
    }

    /// Sends the message if its time has come. A message that cannot be sent ends the connection.
    fn send_if_due(&mut self, socket: &mut Socket) -> Result<(), tungstenite::Error> {
        if self.sent.elapsed() < Duration::from_secs(self.heartbeat.every_secs) {
            return Ok(());
        }
        self.sent = Instant::now();
        socket.send(Message::text(self.heartbeat.message.clone()))
    }
}

fn health(settings: &StreamSettings, route: ws::Route) -> ws::Health {
    let silence = match settings.silence_secs {
        0 => Duration::from_secs(365 * 24 * 60 * 60),
        seconds => Duration::from_secs(seconds),
    };
    ws::Health::new(silence, Keepalive::Frame, route)
}

fn shortened(text: &str) -> String {
    text.chars()
        .take(SHOWN_CHARS)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Listens a short while and gives the rows that came, as JSON Lines, for proposing how to read
/// them.
pub fn sample(settings: &StreamSettings, secret: Option<&str>) -> Result<Vec<u8>, ImportError> {
    let (mut socket, route, mut follow_up) = open(settings, secret)?;
    let mut health = health(settings, route);
    let mut beat = Beat::new(settings);
    // No column is chosen yet, so every object counts.
    let mut listener = Listener::new(settings, "");
    let mut rows = Vec::new();
    let mut count = 0;
    let mut said = None;
    let started = Instant::now();
    let mut first: Option<Instant> = None;
    while count < LOOK_ROWS
        && started.elapsed() < LOOK_AT_MOST
        && first.is_none_or(|first| first.elapsed() < LOOK_AFTER_FIRST)
    {
        match health.read(&mut socket) {
            Ok(Some(Message::Text(text))) => {
                let text = settings.redact(text.as_str(), secret);
                if let Err(error) = say_follow_up(&mut follow_up, &mut socket, &text) {
                    said.get_or_insert_with(|| {
                        shortened(&settings.redact(&error.to_string(), secret))
                    });
                    break;
                }
                let taken = listener.take(&text);
                if taken.count == 0 {
                    said = Some(shortened(&text));
                    continue;
                }
                first.get_or_insert_with(Instant::now);
                count += taken.count;
                rows.extend(taken.rows);
            }
            Ok(Some(Message::Binary(_))) => said = Some("a binary message".to_owned()),
            Ok(Some(Message::Close(frame))) => {
                if let Some(frame) = frame.filter(|frame| !frame.reason.is_empty()) {
                    said = Some(shortened(&settings.redact(frame.reason.as_str(), secret)));
                }
                break;
            }
            Err(error) => {
                said.get_or_insert_with(|| shortened(&settings.redact(&error.to_string(), secret)));
                break;
            }
            Ok(_) => {}
        }
        if let Some(beat) = &mut beat
            && let Err(error) = beat.send_if_due(&mut socket)
        {
            said.get_or_insert_with(|| shortened(&settings.redact(&error.to_string(), secret)));
            break;
        }
    }
    let _ = socket.close(None);
    let rows = common_shape(&rows);
    if rows.is_empty() {
        return Err(ImportError::NoRows(said));
    }
    Ok(rows)
}

/// The history after gaps: asked for on its own thread, so that listening goes on.
#[derive(Default)]
struct History {
    /// Counts the gaps; a connection that starts is one.
    gaps: u64,
    /// The gap count the history was last asked and received up to.
    filled: u64,
    running: Option<(u64, Receiver<Result<u64, ImportError>>)>,
    failures: u32,
    retry_at: Option<Instant>,
}

/// Asks for a history until it reaches `reach_ms` or has no more to give: a server may answer
/// with the first so many rows only. `ask` also says how far the series are brought then.
fn whole_history(
    reach_ms: i64,
    mut ask: impl FnMut() -> Result<(Imported, Option<i64>), ImportError>,
) -> Result<u64, ImportError> {
    let mut inserted = 0;
    let mut before = None;
    for _ in 0..HISTORY_ASKS {
        let (imported, brought) = ask()?;
        // A refused row leaves the gap open, so that it is asked for again and nothing later is
        // taken to be complete.
        if imported.report.rejected > 0 {
            return Err(ImportError::Unread(imported.report.rejected));
        }
        inserted += imported.inserted;
        if imported.inserted == 0 || brought <= before || brought >= Some(reach_ms) {
            break;
        }
        before = brought;
    }
    Ok(inserted)
}

/// One source being listened to, over however many connections that takes.
pub struct Reception<'a> {
    source: &'a SourceDefinition,
    series: &'a [SymbolDefinition],
    observations: &'a Arc<dyn ObservationStore>,
    gate: &'a Arc<Gate>,
    settings: &'a StreamSettings,
    ingest: Ingest,
    writer: Writer<'a>,
    /// Rows not yet written.
    pending: Vec<u8>,
    shown: Vec<String>,
    newest: Option<i64>,
    history: History,
}

impl<'a> Reception<'a> {
    pub fn new(
        source: &'a SourceDefinition,
        series: &'a [SymbolDefinition],
        observations: &'a Arc<dyn ObservationStore>,
        gate: &'a Arc<Gate>,
    ) -> Result<Self, ImportError> {
        let Connector::Stream { stream, format } = &source.connector else {
            return Err(ImportError::NotAFile);
        };
        Ok(Self {
            source,
            series,
            observations,
            gate,
            settings: stream,
            ingest: Ingest::new(format, &source.mapping, &source.aliases, series)?.endless(),
            writer: Writer::new(series, observations.as_ref(), gate),
            pending: Vec::new(),
            shown: Vec::new(),
            newest: None,
            history: History::default(),
        })
    }

    /// Connects and listens until the connection ends or `heard` says to stop, and says why it
    /// ended. What arrived is written either way.
    pub fn connection(
        &mut self,
        secret: Option<&str>,
        heard: &mut dyn FnMut(Heard) -> bool,
    ) -> ImportError {
        let (mut socket, route, mut follow_up) = match open(self.settings, secret) {
            Ok(open) => open,
            Err(error) => return error,
        };
        // Whatever was sent while there was no connection is missing.
        self.history.gaps += 1;
        let mut going = heard(Heard::Connected);
        let mut health = health(self.settings, route);
        let mut beat = Beat::new(self.settings);
        let mut listener = Listener::new(self.settings, &self.source.mapping.time);
        let mut flushed = Instant::now();
        // What the server last said, while it has sent no rows: the only account of why it hangs
        // up on a sign-in it sends in messages.
        let mut said = None;
        let mut brought = false;
        let ended = loop {
            if !going || self.gate.is_closed() {
                break ImportError::Stopped;
            }
            match health.read(&mut socket) {
                Ok(Some(Message::Text(text))) => {
                    let text = self.settings.redact(text.as_str(), secret);
                    if let Err(error) = say_follow_up(&mut follow_up, &mut socket, &text) {
                        break cannot_connect(self.settings, secret, error.to_string());
                    }
                    let taken = listener.take(&text);
                    if taken.missed > 0 {
                        self.history.gaps += 1;
                        going &= heard(Heard::Missed);
                    }
                    if taken.count == 0 {
                        let text = shortened(&text);
                        if !brought {
                            said = Some(text.clone());
                        }
                        going &= heard(Heard::Said(text));
                    } else {
                        brought = true;
                        said = None;
                        if self.shown.len() >= SHOWN_LINES {
                            self.shown.remove(0);
                        }
                        self.shown.push(shortened(&text));
                        self.pending.extend(taken.rows);
                    }
                }
                Ok(Some(Message::Close(frame))) => {
                    let reason = frame
                        .map(|frame| self.settings.redact(frame.reason.as_str(), secret))
                        .filter(|reason| !reason.is_empty())
                        .map(|reason| shortened(&reason));
                    break ImportError::Closed(reason.or(said.take()));
                }
                Ok(_) => {}
                Err(error) => {
                    break cannot_connect(self.settings, secret, error.to_string());
                }
            }
            if let Some(beat) = &mut beat
                && let Err(error) = beat.send_if_due(&mut socket)
            {
                break cannot_connect(self.settings, secret, error.to_string());
            }
            if self.pending.len() >= FLUSH_BYTES || flushed.elapsed() >= FLUSH_EVERY {
                flushed = Instant::now();
                match self.flush() {
                    Ok(Some(imported)) => going &= heard(Heard::Data(Box::new(imported))),
                    Ok(None) => {}
                    Err(error) => break error,
                }
                going &= self.follow_history(secret, heard);
                going &= heard(Heard::Quiet);
            }
        };
        let _ = socket.close(None);
        if !matches!(ended, ImportError::Stopped)
            && let Ok(Some(imported)) = self.flush()
        {
            heard(Heard::Data(Box::new(imported)));
        }
        // A gap from here on, which a history already running does not cover.
        self.history.gaps += 1;
        ended
    }

    fn flush(&mut self) -> Result<Option<Imported>, ImportError> {
        if self.pending.is_empty() {
            return Ok(None);
        }
        let writer = &mut self.writer;
        let mut sink = |code: &SymbolCode, batch: &[Observation]| writer.write(code, batch);
        let now = crate::clock::now_ms();
        self.ingest.push(&self.pending, now, &mut sink)??;
        let times: Span = self.ingest.end_document(now, &mut sink)??;
        self.pending.clear();
        self.newest = self.newest.max(times.map(|(_, last)| last));
        // With every gap filled, nothing is missing up to the newest row.
        if self.settings.backfill.is_some()
            && self.history.filled == self.history.gaps
            && self.ingest.report().rejected == 0
            && let Some(newest) = self.newest
        {
            self.writer.mark(self.series, newest)?;
        }
        let mut imported = self.writer.imported(self.ingest.report());
        imported.sample.clone_from(&self.shown);
        Ok(Some(imported))
    }

    /// Takes in a history that arrived, and asks for one where a gap is open.
    fn follow_history(
        &mut self,
        secret: Option<&str>,
        heard: &mut dyn FnMut(Heard) -> bool,
    ) -> bool {
        let Some(backfill) = &self.settings.backfill else {
            return true;
        };
        let history = &mut self.history;
        let mut going = true;
        if let Some((gaps, running)) = &history.running {
            let Ok(outcome) = running.try_recv() else {
                return true;
            };
            if outcome.is_ok() {
                history.filled = *gaps;
                history.failures = 0;
                history.retry_at = None;
            } else {
                history.failures = history.failures.saturating_add(1);
                let wait = RETRY_HISTORY
                    .saturating_mul(1 << (history.failures - 1).min(8))
                    .min(RETRY_HISTORY_AT_MOST);
                history.retry_at = Some(Instant::now() + wait);
            }
            history.running = None;
            going &= heard(Heard::History(outcome));
        }
        let due = history.retry_at.is_none_or(|at| Instant::now() >= at);
        if history.filled == history.gaps || !due {
            return going;
        }
        // The secret goes to the server it was typed for, whatever the history's address says.
        let secret = secret
            .filter(|_| backfill.request.origin() == self.settings.origin())
            .map(str::to_owned);
        let source = SourceDefinition {
            connector: Connector::Rest {
                request: backfill.request.clone(),
                format: backfill.format.clone(),
            },
            ..self.source.clone()
        };
        let series = self.series.to_vec();
        let observations = self.observations.clone();
        let gate = self.gate.clone();
        // Where listening has taken over: the history is to reach this far.
        let reach = self.newest.unwrap_or_else(crate::clock::now_ms);
        let (send, receive) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("data-history".to_owned())
            .spawn(move || {
                let outcome = whole_history(reach, || {
                    let imported = web::pull(
                        &source,
                        &series,
                        observations.as_ref(),
                        secret.as_deref(),
                        &gate,
                    )?;
                    Ok((imported, web::complete(&series, observations.as_ref())))
                });
                let _ = send.send(outcome);
            });
        if spawned.is_ok() {
            history.running = Some((history.gaps, receive));
            going &= heard(Heard::AskingHistory);
        }
        going
    }
}

#[cfg(test)]
mod tests;
