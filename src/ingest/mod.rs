//! The push API: programs on this computer send observations to DegenView over HTTP. It listens
//! only while a push source is switched on, and only on `127.0.0.1`. docs/push-api.md.

mod backend;
mod journal;
mod server;
pub mod token;

#[cfg(test)]
mod tests;

pub use journal::Tally;

use crate::service::custom::supervisor;
use crate::store::{SharedStore, Store};
use backend::AppBackend;
use degenview_data::push::ApiError;
use degenview_data::source::Connector;
use degenview_data_core::{ConnectionState, SourceStatus, SymbolDefinition};
use degenview_market_core::lock::lock;
use journal::Journal;
use server::Server;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The setting that holds the port.
pub const PORT_SETTING: &str = "data.pushPort";
pub const DEFAULT_PORT: u16 = 8766;
/// How soon a port that could not be opened is tried again.
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ListenState {
    /// No push source is switched on.
    Off,
    Listening {
        port: u16,
    },
    Failed {
        port: u16,
        error: String,
    },
}

#[derive(Default)]
struct Listener {
    server: Option<Server>,
    failed: Option<(u16, String, Instant)>,
    journal: Arc<Journal>,
}

static LISTENER: LazyLock<Mutex<Listener>> = LazyLock::new(Mutex::default);

/// Starts or stops listening to match the sources in use. Cheap when there is nothing to do:
/// the app calls it every frame.
pub fn follow(store: &SharedStore) {
    let wanted = supervisor()
        .sources()
        .iter()
        .any(|source| source.enabled && matches!(source.connector, Connector::Push { .. }));
    {
        let mut listener = lock(&LISTENER);
        if !wanted {
            listener.server = None;
            listener.failed = None;
            return;
        }
        let resting = listener
            .failed
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() < TRY_AGAIN_AFTER);
        if listener.server.is_some() || resting {
            return;
        }
    }
    // Read with the listener unlocked: whoever holds the settings database may be asking it.
    let port = port(&lock(store));
    let backend = Arc::new(AppBackend {
        store: store.clone(),
    });
    let mut listener = lock(&LISTENER);
    match Server::start(backend, listener.journal.clone(), port) {
        Ok(server) => {
            listener.server = Some(server);
            listener.failed = None;
        }
        Err(error) => listener.failed = Some((port, error.to_string(), Instant::now())),
    }
}

/// The port programs send to.
pub fn port(store: &Store) -> u16 {
    store
        .setting(PORT_SETTING)
        .filter(|port| *port != 0)
        .unwrap_or(DEFAULT_PORT)
}

/// Stops listening; the next [`follow`] starts again, on the port then set.
pub fn restart() {
    let mut listener = lock(&LISTENER);
    listener.server = None;
    listener.failed = None;
}

pub fn state() -> ListenState {
    let listener = lock(&LISTENER);
    match (&listener.server, &listener.failed) {
        (Some(server), _) => ListenState::Listening {
            port: server.port(),
        },
        (None, Some((port, error, _))) => ListenState::Failed {
            port: *port,
            error: error.clone(),
        },
        (None, None) => ListenState::Off,
    }
}

/// Where a push source stands: nothing is read, so its state is the listener's and its data is
/// what arrived. Returns the listener's state, whose failure the caller words.
pub fn push_status(
    enabled: bool,
    status: &mut SourceStatus,
    received_ms: Option<i64>,
) -> ListenState {
    status.last_success_ms = received_ms;
    status.last_data_ms = received_ms;
    let listening = state();
    if enabled {
        (status.state, status.detail) = match &listening {
            ListenState::Listening { .. } => (ConnectionState::Connected, None),
            ListenState::Off => (ConnectionState::Connecting, None),
            ListenState::Failed { error, .. } => (ConnectionState::Error, Some(error.clone())),
        };
    }
    listening
}

/// Keeps `definition` as a series of the source `id`, new or changed, and takes it into use. For
/// a sender other than the server, which has checked it as the server checks its own.
pub fn keep_series(store: &Store, id: &str, definition: SymbolDefinition) -> Result<(), ApiError> {
    backend::keep(store, id, backend::registered(definition))?
        .activate()
        .map_err(backend::refused)
}

/// Notes what became of a source's request from a sender other than the server.
pub fn record(source: &str, outcome: Result<u64, &ApiError>) {
    let journal = lock(&LISTENER).journal.clone();
    match outcome {
        Ok(observations) => journal.accepted(source, observations),
        Err(error) => journal.refused(source, error),
    }
}

/// What became of a source's requests since the app started.
pub fn tally(source: &str) -> Tally {
    lock(&LISTENER).journal.tally(source)
}
