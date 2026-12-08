//! A thread for each enabled source. A file's reads it when asked to and, for a watched one,
//! whenever the file changes: changes are seen by looking, and a file is read again once it has
//! stopped changing, or after a while if it never does. A web API's asks it when the thread starts
//! and then every so often, waiting longer after failures. A stream's stays connected, and
//! connects again when that ends.

use super::import::{self, Gate, ImportError, Imported, Tail};
use super::stream::{Heard, Reception};
use super::{database, web};
use crate::service::keychain::data_secrets::DataSecrets;
use degenview_data::database::DatabaseError;
use degenview_data::rest::{MIN_EVERY_SECS, RestError};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data::stream::StreamSettings;
use degenview_data_core::{ConnectionState, ObservationStore, SourceStatus, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// How often a watched file is looked at.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// How often what a series no longer keeps is removed.
const TRIM_EVERY: Duration = Duration::from_secs(60 * 60);
/// A file that is still changing after this long is read as far as its last whole line.
const SETTLE_AT_MOST: Duration = Duration::from_secs(10);
/// A file is not read again sooner than this many times what the last reading took.
const REST_FACTOR: u32 = 5;
/// The longest a server that keeps failing is left alone.
const BACK_OFF_AT_MOST: Duration = Duration::from_secs(15 * 60);
/// How soon a stream that ended is connected again, and the longest that is put off.
const RECONNECT_AFTER: Duration = Duration::from_secs(1);
const RECONNECT_AT_MOST: Duration = Duration::from_secs(60);

/// What is known about a source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub status: SourceStatus,
    /// The last reading that finished.
    pub last_import: Option<Imported>,
    /// Why a web API's or a database's last reading or a stream's connection failed, where the
    /// failure has words in the user's language.
    pub refusal: Option<Refusal>,
    /// Where a stream has been interrupted or has skipped messages.
    pub gaps: Option<Gaps>,
    /// Why a stream's history could not be read, until it is. Apart from the status, which the
    /// stream's own data keeps renewing.
    pub history_failure: Option<HistoryFailure>,
}

/// A failure the app has its own words for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The server or the request is the reason.
    Request(RestError),
    /// The database's setup or what its query gives.
    Database(DatabaseError),
    /// What the database says of the query.
    Query(String),
    /// The database refused the sign-in.
    SignIn(String),
    /// The server could not be asked.
    Network(String),
}

impl Refusal {
    pub fn of(error: &ImportError) -> Option<Self> {
        match error {
            ImportError::Rest(error) => Some(Self::Request(error.clone())),
            ImportError::Database(error) => Some(Self::Database(error.clone())),
            ImportError::Query(said) => Some(Self::Query(said.clone())),
            ImportError::SignIn(said) => Some(Self::SignIn(said.clone())),
            ImportError::Network(said) => Some(Self::Network(said.clone())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryFailure {
    /// The server or the request is the reason.
    Refused(Refusal),
    /// This many rows of it could not be read.
    Unread(u64),
    Other(String),
}

/// In English, for diagnostics read by programs: the window words it in the user's language.
impl std::fmt::Display for HistoryFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(Refusal::Request(error)) => error.fmt(formatter),
            Self::Refused(Refusal::Database(error)) => error.fmt(formatter),
            Self::Refused(
                Refusal::Query(said) | Refusal::SignIn(said) | Refusal::Network(said),
            ) => formatter.write_str(said),
            Self::Unread(rows) => ImportError::Unread(*rows).fmt(formatter),
            Self::Other(detail) => formatter.write_str(detail),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gaps {
    pub count: u64,
    pub last_ms: i64,
}

type Standings = Arc<Mutex<HashMap<String, Standing>>>;

struct Worker {
    source: SourceDefinition,
    series: Vec<SymbolDefinition>,
    gate: Arc<Gate>,
    /// Asks for a reading. Dropping it ends the thread.
    read: Sender<()>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.gate.close();
    }
}

#[derive(Default)]
pub struct Supervisor {
    sources: Mutex<Arc<[SourceDefinition]>>,
    workers: Mutex<HashMap<String, Worker>>,
    standings: Standings,
}

/// The app's one supervisor.
pub fn supervisor() -> &'static Supervisor {
    static SUPERVISOR: LazyLock<Supervisor> = LazyLock::new(Supervisor::default);
    &SUPERVISOR
}

impl Supervisor {
    /// Takes `sources` and `series` as all there are: starts, restarts and stops threads to match.
    /// A stopped one writes nothing after this returns.
    pub fn apply(&self, sources: &[SourceDefinition], series: &[SymbolDefinition]) {
        let mut workers = lock(&self.workers);
        *lock(&self.sources) = sources.into();
        workers.retain(|id, worker| {
            sources.iter().any(|source| {
                source.enabled
                    && source.id == *id
                    && *source == worker.source
                    && fed_by(source, series) == worker.series
            })
        });
        lock(&self.standings).retain(|id, _| sources.iter().any(|source| source.id == *id));
        for source in sources {
            if !source.enabled {
                self.set_state(&source.id, ConnectionState::Disabled);
                continue;
            }
            if workers.contains_key(&source.id) {
                continue;
            }
            self.set_state(&source.id, ConnectionState::Disconnected);
            let series = fed_by(source, series);
            match spawn(source.clone(), series, self.standings.clone()) {
                Ok(worker) => {
                    workers.insert(source.id.clone(), worker);
                }
                Err(error) => {
                    self.set_state(&source.id, ConnectionState::Error);
                    if let Some(standing) = lock(&self.standings).get_mut(&source.id) {
                        standing.status.detail = Some(error.to_string());
                    }
                }
            }
        }
    }

    /// [`Self::apply`] after `saved` was saved: its thread starts afresh and reads at once, with
    /// what was saved, a new secret included. A file's thread reads only when asked, so it is
    /// asked. The others read as they start, and asking a stream would make it connect twice.
    pub fn apply_saved(
        &self,
        saved: &str,
        sources: &[SourceDefinition],
        series: &[SymbolDefinition],
    ) {
        self.stop(saved);
        self.apply(sources, series);
        let file = sources
            .iter()
            .any(|source| source.id == saved && matches!(source.connector, Connector::File { .. }));
        if file {
            self.read_now(saved);
        }
    }

    /// The sources [`Self::apply`] was last given.
    pub fn sources(&self) -> Arc<[SourceDefinition]> {
        lock(&self.sources).clone()
    }

    /// Ends the source's thread, which writes nothing after this returns; [`Self::apply`] starts
    /// it again.
    pub fn stop(&self, id: &str) {
        lock(&self.workers).remove(id);
    }

    /// Reads the source now. `false` when it is not enabled.
    pub fn read_now(&self, id: &str) -> bool {
        lock(&self.workers)
            .get(id)
            .is_some_and(|worker| worker.read.send(()).is_ok())
    }

    pub fn standing(&self, id: &str) -> Standing {
        lock(&self.standings).get(id).cloned().unwrap_or_default()
    }

    fn set_state(&self, id: &str, state: ConnectionState) {
        let mut standings = lock(&self.standings);
        let standing = standings.entry(id.to_owned()).or_default();
        if standing.status.state != state {
            standing.status.state = state;
            standing.status.since_ms = crate::clock::now_ms();
            standing.status.detail = None;
        }
    }
}

fn fed_by(source: &SourceDefinition, series: &[SymbolDefinition]) -> Vec<SymbolDefinition> {
    series
        .iter()
        .filter(|definition| definition.source == source.id)
        .cloned()
        .collect()
}

fn spawn(
    source: SourceDefinition,
    series: Vec<SymbolDefinition>,
    standings: Standings,
) -> std::io::Result<Worker> {
    let gate = Arc::new(Gate::default());
    let (read, asked) = mpsc::channel();
    let reader = Reader {
        source: source.clone(),
        series: series.clone(),
        gate: gate.clone(),
        standings,
    };
    std::thread::Builder::new()
        .name("data-source".to_owned())
        .spawn(move || reader.run(&asked))?;
    Ok(Worker {
        source,
        series,
        gate,
        read,
    })
}

/// The size and time of a file, which change when it does.
type Stamp = (Option<SystemTime>, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let found = std::fs::metadata(path).ok()?;
    Some((found.modified().ok(), found.len()))
}

struct Reader {
    source: SourceDefinition,
    series: Vec<SymbolDefinition>,
    gate: Arc<Gate>,
    standings: Standings,
}

impl Reader {
    fn run(self, asked: &Receiver<()>) {
        match &self.source.connector {
            Connector::File { path, watch, .. } => self.follow_file(Path::new(path), *watch, asked),
            Connector::Rest { request, .. } => self.follow_asking(request.every_secs, asked),
            Connector::Database { database, .. } => self.follow_asking(database.every_secs, asked),
            Connector::Stream { stream, .. } => self.follow_stream(stream, asked),
            Connector::Push { .. } => self.follow_push(asked),
        }
    }

    fn follow_stream(&self, settings: &StreamSettings, asked: &Receiver<()>) {
        let observations: Arc<dyn ObservationStore> = match super::library().observations() {
            Ok(observations) => observations,
            Err(error) => return self.failed(ConnectionState::Error, error.to_string()),
        };
        let mut reception =
            match Reception::new(&self.source, &self.series, &observations, &self.gate) {
                Ok(reception) => reception,
                Err(error) => {
                    return self.failed(ConnectionState::ConfigurationInvalid, error.to_string());
                }
            };
        let mut failures: u32 = 0;
        let mut trimmed: Option<Instant> = None;
        let mut connected_before = false;
        loop {
            if trimmed.is_none_or(|at| at.elapsed() >= TRIM_EVERY) {
                self.trim();
                trimmed = Some(Instant::now());
            }
            self.record(|status, _| {
                if status.state != ConnectionState::Reconnecting {
                    status.state = ConnectionState::Connecting;
                }
            });
            let secret = settings
                .auth
                .needs_secret()
                .then(|| DataSecrets::shared().read(&self.source.id, &settings.origin()?))
                .flatten();
            // Asked to connect again, or told to end.
            let mut again = false;
            let mut gone = false;
            let mut delivered = false;
            let error = reception.connection(secret.as_deref(), &mut |heard| {
                if trimmed.is_none_or(|at| at.elapsed() >= TRIM_EVERY) {
                    self.trim();
                    trimmed = Some(Instant::now());
                }
                delivered |= matches!(heard, Heard::Data(_));
                if matches!(heard, Heard::Connected) {
                    if connected_before {
                        self.gap();
                    }
                    connected_before = true;
                }
                self.hear(heard);
                match asked.try_recv() {
                    Ok(()) => again = true,
                    Err(TryRecvError::Disconnected) => gone = true,
                    Err(TryRecvError::Empty) => {}
                }
                !again && !gone
            });
            if gone || self.gate.is_closed() {
                return;
            }
            if again {
                failures = 0;
                continue;
            }
            // A connection that brought data was working: start over with the shortest wait.
            failures = if delivered {
                1
            } else {
                failures.saturating_add(1)
            };
            let backed_off = RECONNECT_AFTER
                .saturating_mul(1 << (failures - 1).min(16))
                .min(RECONNECT_AT_MOST);
            let (state, wait) = failure(&error, RECONNECT_AFTER, backed_off);
            self.set_refusal(Refusal::of(&error));
            self.record(|status, _| {
                status.state = state;
                status.detail = Some(error.to_string());
                status.retry_at_ms =
                    wait.map(|wait| crate::clock::now_ms().saturating_add(wait.as_millis() as i64));
            });
            let woken = match wait {
                Some(wait) => asked.recv_timeout(wait),
                None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match woken {
                Ok(()) => failures = 0,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn hear(&self, heard: Heard) {
        match heard {
            Heard::Connected => {
                self.set_refusal(None);
                self.record(|status, _| {
                    status.state = ConnectionState::Connected;
                    status.detail = None;
                    status.retry_at_ms = None;
                    status.last_success_ms = Some(crate::clock::now_ms());
                });
            }
            Heard::Data(imported) => {
                let before = self.standing();
                // The counts are of everything so far: what is new is what they grew by.
                let counted = before
                    .as_ref()
                    .and_then(|standing| standing.last_import.as_ref())
                    .map_or(0, |last| last.inserted + last.replaced);
                let grew = imported.inserted + imported.replaced > counted;
                let when_read = match before.as_ref().map(|standing| standing.status.state) {
                    Some(ConnectionState::Backfilling) => ConnectionState::Backfilling,
                    _ => ConnectionState::Connected,
                };
                self.succeeded(*imported, when_read);
                if !grew {
                    let last_data_ms = before.and_then(|standing| standing.status.last_data_ms);
                    self.record(|status, _| status.last_data_ms = last_data_ms);
                }
            }
            // Until rows arrive, what the server says is the only sign of what is wrong.
            Heard::Said(text) => self.record(|status, last_import| {
                if last_import.is_none() {
                    status.detail = Some(text);
                }
            }),
            Heard::Missed => self.gap(),
            Heard::AskingHistory => {
                self.record(|status, _| status.state = ConnectionState::Backfilling);
            }
            Heard::History(outcome) => {
                self.record(|status, _| status.state = ConnectionState::Connected);
                let failure = outcome.err().map(|error| match error {
                    ImportError::Unread(rows) => HistoryFailure::Unread(rows),
                    other => match Refusal::of(&other) {
                        Some(refusal) => HistoryFailure::Refused(refusal),
                        None => HistoryFailure::Other(other.to_string()),
                    },
                });
                if !self.gate.is_closed()
                    && let Some(standing) = lock(&self.standings).get_mut(&self.source.id)
                {
                    standing.history_failure = failure;
                }
            }
            Heard::Quiet => {}
        }
    }

    fn standing(&self) -> Option<Standing> {
        lock(&self.standings).get(&self.source.id).cloned()
    }

    fn gap(&self) {
        if !self.gate.is_closed()
            && let Some(standing) = lock(&self.standings).get_mut(&self.source.id)
        {
            standing.gaps = Some(Gaps {
                count: standing.gaps.map_or(0, |gaps| gaps.count) + 1,
                last_ms: crate::clock::now_ms(),
            });
        }
    }

    fn failed(&self, state: ConnectionState, detail: String) {
        self.record(|status, _| {
            status.state = state;
            status.detail = Some(detail);
        });
    }

    /// What is pushed arrives through the push API; there is nothing to read, only what a series
    /// no longer keeps to remove.
    fn follow_push(&self, asked: &Receiver<()>) {
        loop {
            self.trim();
            match asked.recv_timeout(TRIM_EVERY) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn follow_file(&self, path: &Path, watch: bool, asked: &Receiver<()>) {
        let mut done: Option<Stamp> = None;
        let mut seen: Option<Stamp> = None;
        let mut changing_since: Option<Instant> = None;
        let mut rest = Duration::ZERO;
        if watch {
            seen = stamp(path);
        } else {
            self.recall_import();
        }
        let mut trimmed: Option<Instant> = None;
        loop {
            // Data grows old whether or not it is read again.
            if trimmed.is_none_or(|at| at.elapsed() >= TRIM_EVERY) {
                self.trim();
                trimmed = Some(Instant::now());
            }
            let ask = asked.recv_timeout(if watch {
                LOOK_EVERY.max(rest)
            } else {
                TRIM_EVERY
            });
            let tail = match ask {
                Ok(()) => {
                    seen = stamp(path);
                    Tail::Row
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if !watch => continue,
                Err(RecvTimeoutError::Timeout) => {
                    let now = stamp(path);
                    if now.is_some() && now == done {
                        continue;
                    }
                    let settled = now == seen;
                    seen = now;
                    let since = *changing_since.get_or_insert_with(Instant::now);
                    if !settled && since.elapsed() < SETTLE_AT_MOST {
                        rest = Duration::ZERO;
                        continue;
                    }
                    if settled { Tail::Row } else { Tail::Unfinished }
                }
            };
            let started = Instant::now();
            let finished = self.read(tail, watch);
            rest = started.elapsed() * REST_FACTOR;
            changing_since = None;
            // A file that could not be read is tried again; one read in part, once it settles.
            done = seen.filter(|_| finished && tail == Tail::Row);
        }
    }

    /// A web API or a database: asked when the thread starts and then every so often.
    fn follow_asking(&self, every_secs: u64, asked: &Receiver<()>) {
        let every = Duration::from_secs(every_secs.max(MIN_EVERY_SECS));
        let mut failures = 0;
        // When to ask next: `None` until someone does.
        let mut due = Some(Instant::now());
        let mut trimmed: Option<Instant> = None;
        loop {
            if trimmed.is_none_or(|at| at.elapsed() >= TRIM_EVERY) {
                self.trim();
                trimmed = Some(Instant::now());
            }
            let until_due = due.map_or(TRIM_EVERY, |due| {
                due.saturating_duration_since(Instant::now())
            });
            match asked.recv_timeout(until_due.min(TRIM_EVERY)) {
                Ok(()) => {}
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    if due.is_none_or(|due| Instant::now() < due) {
                        continue;
                    }
                }
            }
            // One pull answers everything that was asked meanwhile.
            while asked.try_recv().is_ok() {}
            due = self
                .pull(every, &mut failures)
                .map(|wait| Instant::now() + wait);
        }
    }

    /// Asks once and records how it went; how long to wait before the next time.
    fn pull(&self, every: Duration, failures: &mut u32) -> Option<Duration> {
        self.record(|status, last_import| {
            if matches!(
                status.state,
                ConnectionState::Disconnected | ConnectionState::Disabled
            ) {
                status.state = if last_import.is_none() {
                    ConnectionState::Connecting
                } else {
                    ConnectionState::Synchronizing
                };
            }
        });
        let secret = self
            .source
            .connector
            .secret_origin()
            .and_then(|origin| DataSecrets::shared().read(&self.source.id, &origin));
        let outcome = super::library()
            .observations()
            .map_err(ImportError::from)
            .and_then(|observations| {
                let pull = match self.source.connector {
                    Connector::Database { .. } => database::pull,
                    _ => web::pull,
                };
                pull(
                    &self.source,
                    &self.series,
                    observations.as_ref(),
                    secret.as_deref(),
                    &self.gate,
                )
            });
        match outcome {
            Ok(imported) => {
                *failures = 0;
                self.set_refusal(None);
                self.succeeded(imported, ConnectionState::Connected);
                Some(every)
            }
            Err(ImportError::Stopped) => Some(every),
            Err(error) => {
                *failures = failures.saturating_add(1);
                let backed_off = every
                    .saturating_mul(1 << (*failures - 1).min(16))
                    .min(BACK_OFF_AT_MOST.max(every));
                let (state, wait) = failure(&error, every, backed_off);
                self.set_refusal(Refusal::of(&error));
                self.record(|status, _| {
                    status.state = state;
                    status.detail = Some(error.to_string());
                    status.retry_at_ms = wait
                        .map(|wait| crate::clock::now_ms().saturating_add(wait.as_millis() as i64));
                });
                wait
            }
        }
    }

    fn succeeded(&self, imported: Imported, when_read: ConnectionState) {
        self.record(|status, last_import| {
            let now = crate::clock::now_ms();
            let report = &imported.report;
            // Rows that are all refused mean the data is not read as it should be.
            let refused = report.accepted == 0 && report.rejected > 0;
            status.state = if refused {
                ConnectionState::ConfigurationInvalid
            } else {
                when_read
            };
            status.detail = refused
                .then(|| report.errors.first())
                .flatten()
                .map(|(row, error)| format!("row {row}: {error}"));
            status.retry_at_ms = None;
            if !refused {
                status.last_success_ms = Some(now);
            }
            if imported.inserted + imported.replaced > 0 {
                status.last_data_ms = Some(now);
            }
            *last_import = Some(imported);
        });
    }

    /// Removes what is older than the series keep. A failure shows when the data is next read.
    fn trim(&self) {
        if self
            .series
            .iter()
            .all(|series| series.retention_days.is_none())
        {
            return;
        }
        if let Ok(observations) = super::library().observations() {
            let _ = import::trim(&self.series, observations.as_ref(), &self.gate);
        }
    }

    /// A file read once is not read again by itself, so that it was imported is known from what
    /// is held of it.
    fn recall_import(&self) {
        let Ok(observations) = super::library().observations() else {
            return;
        };
        let arrived = self
            .series
            .iter()
            .filter_map(|series| observations.coverage(&series.code).ok().flatten())
            .map(|coverage| coverage.last_ingested_ms)
            .max();
        self.record(|status, _| {
            status.last_success_ms = status.last_success_ms.or(arrived);
        });
    }

    /// Reads the file once and records how it went. `false` when it is worth trying again as it is.
    fn read(&self, tail: Tail, watch: bool) -> bool {
        // A retry of what failed stays failed until it succeeds.
        self.record(|status, _| {
            if status.state != ConnectionState::Error {
                status.state = ConnectionState::Synchronizing;
            }
        });
        let outcome = super::library()
            .observations()
            .map_err(ImportError::from)
            .and_then(|observations| {
                import::file(
                    &self.source,
                    &self.series,
                    observations.as_ref(),
                    tail,
                    &self.gate,
                )
            });
        match outcome {
            Ok(imported) => {
                let when_read = if watch {
                    ConnectionState::Connected
                } else {
                    ConnectionState::Disconnected
                };
                self.succeeded(imported, when_read);
                true
            }
            Err(ImportError::Stopped) => true,
            Err(error) => {
                let invalid = matches!(error, ImportError::Ingest(_));
                self.record(|status, _| {
                    status.state = if invalid {
                        ConnectionState::ConfigurationInvalid
                    } else {
                        ConnectionState::Error
                    };
                    status.detail = Some(error.to_string());
                });
                invalid
            }
        }
    }

    fn set_refusal(&self, refusal: Option<Refusal>) {
        if !self.gate.is_closed()
            && let Some(standing) = lock(&self.standings).get_mut(&self.source.id)
        {
            standing.refusal = refusal;
        }
    }

    fn record(&self, change: impl FnOnce(&mut SourceStatus, &mut Option<Imported>)) {
        let mut standings = lock(&self.standings);
        // A source that was removed or replaced is no longer this thread's to speak for.
        if self.gate.is_closed() {
            return;
        }
        let standing = standings.entry(self.source.id.clone()).or_default();
        let before = standing.status.state;
        change(&mut standing.status, &mut standing.last_import);
        if standing.status.state != before {
            standing.status.since_ms = crate::clock::now_ms();
        }
    }
}

/// What a failed pull means for the source, and when to try again: never by itself where only a
/// person can set it right.
fn failure(
    error: &ImportError,
    every: Duration,
    backed_off: Duration,
) -> (ConnectionState, Option<Duration>) {
    use ConnectionState as State;
    match error {
        ImportError::Rest(RestError::Unauthorized(_) | RestError::NoSecret)
        | ImportError::Database(DatabaseError::NoPassword)
        | ImportError::SignIn(_) => (State::AuthenticationFailed, None),
        ImportError::Rest(RestError::RateLimited { retry_after_secs }) => {
            let asked = retry_after_secs.map(|seconds| Duration::from_secs(seconds.min(3_600)));
            (
                State::RateLimited,
                Some(asked.unwrap_or(backed_off).max(every)),
            )
        }
        ImportError::Network(_)
        | ImportError::Closed(_)
        | ImportError::Rest(RestError::Status(408 | 500..=599)) => {
            (State::Reconnecting, Some(backed_off))
        }
        ImportError::Ingest(_)
        | ImportError::Database(_)
        | ImportError::Query(_)
        | ImportError::Rest(
            RestError::Address
            | RestError::PlainHttp
            | RestError::CredentialsInAddress
            | RestError::SecretInAddress(_)
            | RestError::SecretHeader(_)
            | RestError::Header(_)
            | RestError::NoStart
            | RestError::OtherOrigin(_)
            | RestError::Redirects
            | RestError::Loops
            | RestError::NotJson
            | RestError::SecretInBody(_)
            | RestError::SecretInMessage(_)
            | RestError::MessageAuth,
        ) => (State::ConfigurationInvalid, Some(backed_off)),
        _ => (State::Error, Some(backed_off)),
    }
}

#[cfg(test)]
mod tests;
