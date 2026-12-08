//! Reading for an app that is closed. The app reads its sources while it runs; the alert service,
//! which runs on, reads the watched files behind active alerts while it does not. The app says it
//! is there with a shared lock on a file beside the data, which the system drops with the process
//! however it ends.

use super::supervisor::Supervisor;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{SeriesRef, SymbolDefinition};
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

const LOCK_FILE: &str = "app_open.lock";

fn lock_file(directory: &Path) -> io::Result<File> {
    std::fs::create_dir_all(directory)?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join(LOCK_FILE))
}

/// Held by the app for as long as it runs.
pub struct AppOpen(#[allow(dead_code)] File);

impl AppOpen {
    /// Says the app of `directory` is open. Waits out a look ([`app_is_open`]) in progress.
    pub fn say(directory: &Path) -> io::Result<Self> {
        let file = lock_file(directory)?;
        file.lock_shared()?;
        Ok(Self(file))
    }
}

/// Whether an app holds [`AppOpen`] on `directory`. When that cannot be told it counts as open,
/// so that two processes do not read the same sources.
pub fn app_is_open(directory: &Path) -> bool {
    match lock_file(directory).map(|file| file.try_lock()) {
        // The lock goes with the file at the end of this.
        Ok(Ok(())) => false,
        Ok(Err(TryLockError::WouldBlock | TryLockError::Error(_))) | Err(_) => true,
    }
}

/// The sources that have to be read for alerts on `symbols` to hear of new values: the enabled
/// ones that read by themselves and feed one of them.
fn feeding(
    sources: Vec<SourceDefinition>,
    series: &[SymbolDefinition],
    symbols: &[String],
) -> Vec<SourceDefinition> {
    let wanted: Vec<_> = symbols
        .iter()
        .filter_map(|symbol| SeriesRef::parse(symbol).ok())
        .map(|name| name.code)
        .collect();
    sources
        .into_iter()
        .filter(|source| source.enabled)
        // A file nobody watches is read when someone asks.
        .filter(|source| match &source.connector {
            Connector::File { watch, .. } => *watch,
        })
        .filter(|source| {
            series
                .iter()
                .any(|series| series.source == source.id && wanted.contains(&series.code))
        })
        .collect()
}

/// The alert service's own reading.
#[derive(Default)]
pub struct AwayReader {
    supervisor: Supervisor,
}

impl AwayReader {
    /// Reads what the alerts on `symbols` need while no app is open, and nothing while one is.
    pub fn follow(
        &self,
        app_open: bool,
        sources: Vec<SourceDefinition>,
        series: &[SymbolDefinition],
        symbols: &[String],
    ) {
        let sources = if app_open {
            Vec::new()
        } else {
            feeding(sources, series, symbols)
        };
        self.supervisor.apply(&sources, series);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::custom::tests::{Scratch, flow_source, wait_for};
    use degenview_data::decode::Format;
    use degenview_data::mapping::{Mapping, ValueColumns};
    use degenview_data_core::{ConnectionState, DataKind, SymbolCode};

    #[test]
    fn the_app_is_open_while_anyone_says_so() {
        let id = crate::model::watchlist::new_id();
        let directory = std::env::temp_dir().join(format!("degenview-app-open-{id}"));
        assert!(!app_is_open(&directory));
        let first = AppOpen::say(&directory).unwrap();
        // A second app does not wait for the first.
        let second = AppOpen::say(&directory).unwrap();
        assert!(app_is_open(&directory));
        drop(first);
        assert!(app_is_open(&directory));
        drop(second);
        assert!(!app_is_open(&directory));
        std::fs::remove_dir_all(directory).unwrap();
    }

    fn source(id: &str, watch: bool, enabled: bool) -> SourceDefinition {
        SourceDefinition {
            id: id.to_owned(),
            name: id.to_owned(),
            enabled,
            connector: Connector::File {
                path: format!("/{id}.csv"),
                format: Format::Ndjson,
                watch,
            },
            mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
            aliases: Default::default(),
        }
    }

    fn series(code: &str, source: &str) -> SymbolDefinition {
        SymbolDefinition::new(SymbolCode::parse(code).unwrap(), source, DataKind::Values)
    }

    #[test]
    fn only_watched_sources_behind_an_alert_are_read() {
        let sources = vec![
            source("watched", true, true),
            source("once", false, true),
            source("off", true, false),
            source("unused", true, true),
        ];
        let series = [
            series("A", "watched"),
            series("B", "once"),
            series("C", "off"),
            series("D", "unused"),
        ];
        let symbols = ["a.value", "B", "C", "BTCUSDT"].map(str::to_owned);
        let read: Vec<String> = feeding(sources, &series, &symbols)
            .into_iter()
            .map(|source| source.id)
            .collect();
        assert_eq!(read, ["watched"]);
    }

    #[test]
    fn a_watched_file_is_read_only_while_no_app_is_open() {
        let file = Scratch::new("t,p\n2024-03-05,1\n");
        let (source, series) = flow_source("AWAY_READS", file.path(), true);
        let all = std::slice::from_ref(&series);
        let symbols = ["AWAY_READS".to_owned()];
        let reader = AwayReader::default();
        let state = |reader: &AwayReader| reader.supervisor.standing(&source.id).status.state;
        reader.follow(true, vec![source.clone()], all, &symbols);
        assert_eq!(state(&reader), ConnectionState::default());
        reader.follow(false, vec![source.clone()], all, &symbols);
        wait_for(|| state(&reader) == ConnectionState::Connected);
        // The app comes: what this read is no longer this reader's to follow.
        reader.follow(true, vec![source.clone()], all, &symbols);
        assert!(!reader.supervisor.read_now(&source.id));
    }
}
