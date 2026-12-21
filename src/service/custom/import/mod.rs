//! One reading of a source's file into its series, and the writing every kind of reading shares.

use degenview_data::columnar::{Ranges, Table};
use degenview_data::database::DatabaseError;
use degenview_data::decode::Format;
use degenview_data::ingest::{Ingest, IngestError, Report};
use degenview_data::metatrader::TerminalError;
use degenview_data::rest::{LATE_MS, RestError};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    Observation, ObservationStore, StoreError, SymbolCode, SymbolDefinition,
};
use degenview_market_core::lock::lock;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use thiserror::Error;

const CHUNK: usize = 64 * 1024;
/// More than any line the decoders take.
const LONGEST_LINE: usize = 2 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("{0}")]
    File(#[from] std::io::Error),
    #[error("not a file")]
    NotAFile,
    #[error(transparent)]
    Rest(#[from] RestError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
    #[error(transparent)]
    Terminal(#[from] TerminalError),
    /// What the database says of the query.
    #[error("{0}")]
    Query(String),
    /// The database refused the sign-in.
    #[error("{0}")]
    SignIn(String),
    /// The server could not be asked, in words that hold no secret.
    #[error("{0}")]
    Network(String),
    #[error("the answer is larger than {} MB", .0 >> 20)]
    TooLarge(u64),
    /// A stream that gave no rows, with the last thing it said.
    #[error("no rows arrived{}", said(.0))]
    NoRows(Option<String>),
    /// The server ended the connection, for the reason it gave.
    #[error("the server closed the connection{}", said(.0))]
    Closed(Option<String>),
    #[error(transparent)]
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("stopped")]
    Stopped,
    /// A history asked to fill a gap held rows that were refused: the gap is not filled.
    #[error("{0} rows could not be read")]
    Unread(u64),
}

fn said(what: &Option<String>) -> String {
    what.as_ref()
        .map(|what| format!(": {what}"))
        .unwrap_or_default()
}

/// What came of one reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub report: Report,
    pub inserted: u64,
    /// Observations whose values the data now gives differently.
    pub replaced: u64,
    /// For a web API: the first lines of its last answer, without the secret.
    pub sample: Vec<String>,
}

/// Stops a reading. Once [`Gate::close`] has returned nothing more is written, which is what lets
/// a series be cleared right after.
#[derive(Debug, Default)]
pub struct Gate(Mutex<bool>);

impl Gate {
    pub fn close(&self) {
        *lock(&self.0) = true;
    }

    pub fn is_closed(&self) -> bool {
        *lock(&self.0)
    }
}

/// How a file's last line is taken when no line break ends it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tail {
    /// The file is finished: it is a row.
    Row,
    /// The file is being written: it is half a row, left for the next reading.
    Unfinished,
}

/// Reads the file of `source` into `series`, the series it feeds. Rows add and correct
/// observations; none are removed.
pub fn file(
    source: &SourceDefinition,
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
    tail: Tail,
    gate: &Gate,
) -> Result<Imported, ImportError> {
    let Connector::File { path, format, .. } = &source.connector else {
        return Err(ImportError::NotAFile);
    };
    let mut ingest = Ingest::new(format, &source.mapping, &source.aliases, series)?;
    if *format == Format::Parquet {
        let table = table(Path::new(path))?;
        let mut writer = Writer::new(series, observations, gate);
        let mut sink = |code: &SymbolCode, batch: &[Observation]| writer.write(code, batch);
        let open = || !gate.is_closed();
        ingest.table(&table, crate::clock::now_ms(), open, &mut sink)??;
        if gate.is_closed() {
            return Err(ImportError::Stopped);
        }
        trim(series, observations, gate)?;
        return Ok(writer.imported(ingest.report()));
    }
    let mut file = open(Path::new(path))?;
    let by_lines = matches!(format, Format::Csv { .. } | Format::Ndjson);
    let hold_tail = tail == Tail::Unfinished && by_lines;

    let mut writer = Writer::new(series, observations, gate);
    let mut sink = |code: &SymbolCode, batch: &[Observation]| writer.write(code, batch);
    let mut chunk = vec![0; CHUNK];
    // What follows the last line break read, held until the break that ends it arrives.
    let mut rest = Vec::new();
    loop {
        if gate.is_closed() {
            return Err(ImportError::Stopped);
        }
        let read = file.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        let bytes = &chunk[..read];
        if !hold_tail {
            ingest.push(bytes, crate::clock::now_ms(), &mut sink)??;
            continue;
        }
        match bytes.iter().rposition(|byte| *byte == b'\n') {
            Some(end) => {
                rest.extend_from_slice(&bytes[..=end]);
                ingest.push(&rest, crate::clock::now_ms(), &mut sink)??;
                rest.clear();
                rest.extend_from_slice(&bytes[end + 1..]);
            }
            None => rest.extend_from_slice(bytes),
        }
        // No line is this long: let the decoder say so.
        if rest.len() > LONGEST_LINE {
            ingest.push(&rest, crate::clock::now_ms(), &mut sink)??;
            rest.clear();
        }
    }
    ingest.finish(crate::clock::now_ms(), &mut sink)??;
    trim(series, observations, gate)?;
    Ok(writer.imported(ingest.report()))
}

/// Where one reading's observations go: nowhere once the gate is closed, and not those a series no
/// longer keeps.
pub(super) struct Writer<'a> {
    observations: &'a dyn ObservationStore,
    gate: &'a Gate,
    /// Written, only to be removed again, would be work for nothing.
    cutoffs: HashMap<SymbolCode, i64>,
    /// The newest time each series was given, held already or not.
    newest: HashMap<SymbolCode, i64>,
    inserted: u64,
    replaced: u64,
}

impl<'a> Writer<'a> {
    pub(super) fn new(
        series: &[SymbolDefinition],
        observations: &'a dyn ObservationStore,
        gate: &'a Gate,
    ) -> Self {
        Self {
            observations,
            gate,
            cutoffs: cutoffs(series, crate::clock::now_ms()),
            newest: HashMap::new(),
            inserted: 0,
            replaced: 0,
        }
    }

    pub(super) fn write(
        &mut self,
        code: &SymbolCode,
        batch: &[Observation],
    ) -> Result<(), ImportError> {
        let closed = lock(&self.gate.0);
        if *closed {
            return Err(ImportError::Stopped);
        }
        if let Some(newest) = batch.iter().map(|observation| observation.event_ms).max() {
            let held = self.newest.entry(code.clone()).or_insert(newest);
            *held = (*held).max(newest);
        }
        let kept;
        let batch = match self.cutoffs.get(code) {
            Some(cutoff) => {
                kept = batch
                    .iter()
                    .filter(|observation| observation.event_ms >= *cutoff)
                    .cloned()
                    .collect::<Vec<_>>();
                &kept[..]
            }
            None => batch,
        };
        if batch.is_empty() {
            return Ok(());
        }
        let outcome = self.observations.write(code, batch)?;
        self.inserted += outcome.inserted as u64;
        self.replaced += outcome.replaced as u64;
        Ok(())
    }

    /// How many observations were new.
    pub(super) fn inserted(&self) -> u64 {
        self.inserted
    }

    /// Remembers how far `series` have been brought by a read that has everything there is up to
    /// `up_to_ms`. A series behind the others stays where it stands, so what it is still to get
    /// is not skipped; one that has fallen silent does not hold the next read back for ever.
    pub(super) fn mark(
        &self,
        series: &[SymbolDefinition],
        up_to_ms: i64,
    ) -> Result<(), ImportError> {
        let closed = lock(&self.gate.0);
        if *closed {
            return Err(ImportError::Stopped);
        }
        for series in series {
            let held = self.observations.checkpoint(&series.code)?;
            let seen = held.max(self.newest.get(&series.code).copied());
            let floor = up_to_ms.saturating_sub(waited_ms(series));
            let point = seen.map_or(floor, |seen| seen.max(floor)).min(up_to_ms);
            // Never back: what was brought before stays brought.
            let point = held.map_or(point, |held| held.max(point));
            self.observations.set_checkpoint(&series.code, point)?;
        }
        Ok(())
    }

    /// Remembers that all of `series` have been read up to `event_ms`, with more still to come: a
    /// read cut short in the order of time.
    pub(super) fn mark_all(
        &self,
        series: &[SymbolDefinition],
        event_ms: i64,
    ) -> Result<(), ImportError> {
        let closed = lock(&self.gate.0);
        if *closed {
            return Err(ImportError::Stopped);
        }
        for series in series {
            self.observations.set_checkpoint(&series.code, event_ms)?;
        }
        Ok(())
    }

    pub(super) fn imported(&self, report: &Report) -> Imported {
        Imported {
            report: report.clone(),
            inserted: self.inserted,
            replaced: self.replaced,
            sample: Vec::new(),
        }
    }
}

/// How far behind the others of its source `series` is waited for.
fn waited_ms(series: &SymbolDefinition) -> i64 {
    let candles = series.resolution.map_or(0, |length| length.nominal_ms());
    let updates = series.update_every_secs.map_or(0, |secs| {
        i64::try_from(secs)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000)
    });
    LATE_MS.max(candles.max(updates).saturating_mul(3))
}

/// The oldest time each series with a limit still keeps.
fn cutoffs(series: &[SymbolDefinition], now_ms: i64) -> HashMap<SymbolCode, i64> {
    series
        .iter()
        .filter_map(|definition| {
            let kept_ms = i64::from(definition.retention_days?) * 86_400_000;
            Some((definition.code.clone(), now_ms.saturating_sub(kept_ms)))
        })
        .collect()
}

/// Removes what has grown older than a series keeps.
pub fn trim(
    series: &[SymbolDefinition],
    observations: &dyn ObservationStore,
    gate: &Gate,
) -> Result<(), ImportError> {
    for (code, cutoff) in cutoffs(series, crate::clock::now_ms()) {
        let closed = lock(&gate.0);
        if *closed {
            return Err(ImportError::Stopped);
        }
        observations.trim(&code, cutoff)?;
    }
    Ok(())
}

/// Only a plain file: a pipe or a device would never end.
fn open(path: &Path) -> Result<File, ImportError> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(ImportError::NotAFile);
    }
    Ok(File::open(path)?)
}

/// A file's parts, read as they are asked for.
pub struct FileRanges {
    file: Mutex<File>,
    size: u64,
}

impl Ranges for FileRanges {
    fn size(&self) -> u64 {
        self.size
    }

    fn read(&self, start: u64, length: usize) -> Result<Vec<u8>, String> {
        let mut file = lock(&self.file);
        file.seek(SeekFrom::Start(start))
            .map_err(|error| error.to_string())?;
        let mut bytes = Vec::new();
        (&mut *file)
            .take(length as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        Ok(bytes)
    }
}

/// The Parquet file at `path`.
pub fn table(path: &Path) -> Result<Table<FileRanges>, ImportError> {
    let file = open(path)?;
    let size = file.metadata()?.len();
    let ranges = FileRanges {
        file: Mutex::new(file),
        size,
    };
    Ok(Table::open(ranges).map_err(IngestError::from)?)
}

/// The start of a file, for proposing how to read it, and whether that is all of it.
pub fn sample(path: &Path, most: u64) -> Result<(Vec<u8>, bool), ImportError> {
    let mut bytes = Vec::new();
    let read = open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    let complete = read as u64 <= most;
    bytes.truncate(usize::try_from(most).unwrap_or(usize::MAX));
    Ok((bytes, complete))
}

#[cfg(test)]
mod tests;
