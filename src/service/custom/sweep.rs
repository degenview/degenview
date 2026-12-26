//! Frees the room of cleared series beside the app's work: the store makes a series empty at once
//! and leaves its observations to be removed a few at a time ([`ObservationStore::sweep`]).

use degenview_data_core::ObservationStore;
use degenview_market_core::lock::lock;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Between two parts, so that whoever waits to write to the store gets its turn.
const PAUSE: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum State {
    #[default]
    Idle,
    Running,
    /// Asked for again while it ran: the last look may have been before that.
    RunningAndAsked,
}

/// Sweeps one store, on one thread at a time.
#[derive(Default)]
pub(super) struct Sweeper {
    state: Mutex<State>,
}

impl Sweeper {
    /// Sweeps `store` until nothing is left. What an error or the app's end leaves is swept when
    /// the app next starts.
    pub(super) fn start(self: &Arc<Self>, store: &Arc<dyn ObservationStore>) {
        if !self.ask() {
            return;
        }
        let (sweeper, store) = (self.clone(), store.clone());
        let started = std::thread::Builder::new()
            .name("data-sweep".to_owned())
            .spawn(move || {
                loop {
                    while matches!(store.sweep(), Ok(true)) {
                        std::thread::sleep(PAUSE);
                    }
                    if !sweeper.go_on() {
                        break;
                    }
                }
            });
        if started.is_err() {
            *lock(&self.state) = State::Idle;
        }
    }

    /// Whether a thread has to be started for this.
    fn ask(&self) -> bool {
        let mut state = lock(&self.state);
        let idle = *state == State::Idle;
        *state = if idle {
            State::Running
        } else {
            State::RunningAndAsked
        };
        idle
    }

    /// Whether the thread has to look once more, having found nothing left.
    fn go_on(&self) -> bool {
        let mut state = lock(&self.state);
        let asked = *state == State::RunningAndAsked;
        *state = if asked { State::Running } else { State::Idle };
        asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::custom::changes::announcing;
    use crate::service::custom::tests::Scratch;
    use degenview_data_core::{Observation, SymbolCode, Values};
    use degenview_data_sqlite::SqliteStore;
    use std::path::Path;
    use std::time::Instant;

    fn open(path: &Path) -> Arc<dyn ObservationStore> {
        Arc::new(SqliteStore::open(path).expect("opens"))
    }

    fn wait_until_swept(path: &Path) {
        let file = rusqlite::Connection::open(path).expect("opens");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let held: i64 = file
                .query_row("SELECT COUNT(*) FROM observation", [], |row| row.get(0))
                .expect("counts");
            if held == 0 {
                return;
            }
            assert!(Instant::now() < deadline, "{held} observations are left");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_cleared_series_is_swept_at_once_or_when_the_app_next_starts() {
        let scratch = Scratch::new("");
        let code = SymbolCode::parse("SWEPT").expect("a code");
        let batch: Vec<_> = (0..100)
            .map(|at| Observation::at(at, Values::Tick { price: 1.0 }))
            .collect();

        // The app closed before anything was swept.
        let closed = open(scratch.path());
        closed.write(&code, &batch).expect("writes");
        closed.clear(&code).expect("clears");
        drop(closed);
        let store = announcing(open(scratch.path()));
        wait_until_swept(scratch.path());

        store.write(&code, &batch).expect("writes");
        store.clear(&code).expect("clears");
        wait_until_swept(scratch.path());
    }

    #[test]
    fn what_is_cleared_while_a_sweep_ends_is_not_left_behind() {
        let sweeper = Sweeper::default();
        assert!(sweeper.ask(), "nobody is sweeping");
        assert!(!sweeper.ask(), "one thread is enough");
        assert!(sweeper.go_on(), "it was asked for after the last look");
        assert!(!sweeper.go_on());
        assert!(sweeper.ask(), "the thread has ended");
    }
}
