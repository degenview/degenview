//! A thread for each enabled source, which reads its file when asked to and, for a watched one,
//! whenever the file changes. Changes are seen by looking: a file is read again once it has
//! stopped changing, or after a while if it never does.

use super::import::{self, Gate, ImportError, Imported, Tail};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{ConnectionState, SourceStatus, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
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

/// What is known about a source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub status: SourceStatus,
    /// The last reading that finished.
    pub last_import: Option<Imported>,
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
        let Connector::File { path, watch, .. } = &self.source.connector;
        let (path, watch) = (Path::new(path), *watch);
        let mut done: Option<Stamp> = None;
        let mut seen: Option<Stamp> = None;
        let mut changing_since: Option<Instant> = None;
        let mut rest = Duration::ZERO;
        if watch {
            seen = stamp(path);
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

    /// Removes what is older than the series keep. A failure shows when the file is next read.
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
                self.record(|status, last_import| {
                    let now = crate::clock::now_ms();
                    let report = &imported.report;
                    // Rows that are all refused mean the file is not read as it should be.
                    let refused = report.accepted == 0 && report.rejected > 0;
                    status.state = match (refused, watch) {
                        (true, _) => ConnectionState::ConfigurationInvalid,
                        (false, true) => ConnectionState::Connected,
                        (false, false) => ConnectionState::Disconnected,
                    };
                    status.detail = refused
                        .then(|| report.errors.first())
                        .flatten()
                        .map(|(row, error)| format!("row {row}: {error}"));
                    if !refused {
                        status.last_success_ms = Some(now);
                    }
                    if imported.inserted + imported.replaced > 0 {
                        status.last_data_ms = Some(now);
                    }
                    *last_import = Some(imported);
                });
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

#[cfg(test)]
mod tests;
