//! The archive of candles kept for good (`degenview_market::ports::archive`) and the ledger of
//! what a rationed plan has spent (`ports::ledger`), on the app's
//! `store::candle_archive`: `candle-archive.sqlite` in the data directory, opened on first use.
//! A file that cannot be opened is tried again on the next use, and says why until then. Tests
//! keep it in memory, so they never touch a person's archive.

use crate::store::candle_archive::{CandleArchiveStore, SeriesKey, Span};
use degenview_market::ports::archive::{CandleArchive, Coverage, Error, Series};
use degenview_market::ports::ledger::RequestLedger;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline};
use std::sync::{Arc, LazyLock, Mutex};

/// The archive's file name in the data directory.
pub const FILE_NAME: &str = "candle-archive.sqlite";

/// The app's one open archive: the venues write it and Settings measures and empties it.
pub fn shared() -> Arc<ArchiveFile> {
    static SHARED: LazyLock<Arc<ArchiveFile>> = LazyLock::new(Arc::default);
    SHARED.clone()
}

/// The bytes the archive takes on disk, its write-ahead log included.
pub fn bytes_on_disk() -> u64 {
    let Some(dir) = crate::paths::data_dir() else {
        return 0;
    };
    ["", "-wal", "-shm"]
        .iter()
        .filter_map(|suffix| std::fs::metadata(dir.join(format!("{FILE_NAME}{suffix}"))).ok())
        .map(|file| file.len())
        .sum()
}

#[derive(Default)]
pub struct ArchiveFile {
    store: Mutex<Option<CandleArchiveStore>>,
}

impl ArchiveFile {
    /// Deletes the candles kept, not the ledger (`CandleArchiveStore::delete_candles`).
    pub fn delete_candles(&self) -> Result<(), Error> {
        self.with(CandleArchiveStore::delete_candles)
    }

    /// Shrinks the file by what was deleted (`CandleArchiveStore::compact`).
    pub fn compact(&self) -> Result<(), Error> {
        self.with(CandleArchiveStore::compact)
    }

    /// Runs `work` on the open archive, opening it first if it is not.
    fn with<T>(
        &self,
        work: impl FnOnce(&mut CandleArchiveStore) -> rusqlite::Result<T>,
    ) -> Result<T, Error> {
        let mut store = lock(&self.store);
        if store.is_none() {
            *store = Some(open()?);
        }
        let archive = store.as_mut().expect("opened above");
        work(archive).map_err(|error| Error(error.to_string()))
    }
}

#[cfg(not(test))]
fn open() -> Result<CandleArchiveStore, Error> {
    let dir = crate::paths::data_dir()
        .ok_or_else(|| Error("cannot locate the application data directory".to_owned()))?;
    std::fs::create_dir_all(&dir).map_err(|error| Error(error.to_string()))?;
    CandleArchiveStore::open(&dir.join(FILE_NAME)).map_err(|error| Error(error.to_string()))
}

#[cfg(test)]
fn open() -> Result<CandleArchiveStore, Error> {
    CandleArchiveStore::in_memory().map_err(|error| Error(error.to_string()))
}

fn key(series: &Series) -> SeriesKey {
    SeriesKey {
        source: series.source,
        symbol: series.symbol.clone(),
        length: series.length,
    }
}

impl CandleArchive for ArchiveFile {
    fn candles(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, Error> {
        self.with(|store| store.candles(&key(series), start_ms, end_ms, max))
    }

    fn store(
        &self,
        series: &Series,
        candles: &[Kline],
        downloaded: Option<Coverage>,
    ) -> Result<(), Error> {
        let span = downloaded.map(|coverage| Span {
            start_ms: coverage.start_ms,
            end_ms: coverage.end_ms,
        });
        self.with(|store| store.store(&key(series), candles, span))
    }

    fn merge(
        &self,
        series: &Series,
        open_time: i64,
        merge: &mut dyn FnMut(Option<&Kline>, Option<Coverage>) -> Option<Kline>,
    ) -> Result<(), Error> {
        self.with(|store| {
            store.merge(&key(series), open_time, |held, span| {
                let coverage = span.map(|span| Coverage {
                    start_ms: span.start_ms,
                    end_ms: span.end_ms,
                });
                merge(held, coverage)
            })
        })
    }

    fn coverage(&self, series: &Series) -> Result<Option<Coverage>, Error> {
        let span = self.with(|store| store.coverage(&key(series)))?;
        Ok(span.map(|span| Coverage {
            start_ms: span.start_ms,
            end_ms: span.end_ms,
        }))
    }
}

/// The ledger is a table of the same file.
impl RequestLedger for ArchiveFile {
    fn record_request(&self, source: DataSource, at_ms: i64) -> Result<(), Error> {
        self.with(|store| store.record_request(source, at_ms))
    }

    fn requests_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error> {
        self.with(|store| store.requests_since(source, since_ms))
    }

    fn record_download(&self, source: DataSource, at_ms: i64, candles: usize) -> Result<(), Error> {
        self.with(|store| store.record_download(source, at_ms, candles))
    }

    fn downloaded_since(&self, source: DataSource, since_ms: i64) -> Result<u64, Error> {
        self.with(|store| store.downloaded_since(source, since_ms))
    }
}
