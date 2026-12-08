//! One reading of a source's file into its series.

use degenview_data::decode::Format;
use degenview_data::ingest::{Ingest, IngestError, Report};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    Observation, ObservationStore, StoreError, SymbolCode, SymbolDefinition,
};
use degenview_market_core::lock::lock;
use std::fs::File;
use std::io::Read;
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
    Ingest(#[from] IngestError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("stopped")]
    Stopped,
}

/// What came of one reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub report: Report,
    pub inserted: u64,
    /// Observations whose values the file now gives differently.
    pub replaced: u64,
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
    let Connector::File { path, format, .. } = &source.connector;
    let mut file = open(Path::new(path))?;
    let mut ingest = Ingest::new(format, &source.mapping, &source.aliases, series)?;
    let by_lines = matches!(format, Format::Csv { .. } | Format::Ndjson);
    let hold_tail = tail == Tail::Unfinished && by_lines;

    let mut imported = Imported::default();
    let mut sink = |code: &SymbolCode, batch: &[Observation]| {
        let closed = lock(&gate.0);
        if *closed {
            return Err(ImportError::Stopped);
        }
        let outcome = observations.write(code, batch)?;
        imported.inserted += outcome.inserted as u64;
        imported.replaced += outcome.replaced as u64;
        Ok(())
    };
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
    imported.report = ingest.report().clone();
    Ok(imported)
}

/// Only a plain file: a pipe or a device would never end.
fn open(path: &Path) -> Result<File, ImportError> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(ImportError::NotAFile);
    }
    Ok(File::open(path)?)
}

/// The start of a file, for proposing how to read it, and whether that is all of it.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "called by the Data Sources window")
)]
pub fn sample(path: &Path, most: u64) -> Result<(Vec<u8>, bool), ImportError> {
    let mut bytes = Vec::new();
    let read = open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    let complete = read as u64 <= most;
    bytes.truncate(usize::try_from(most).unwrap_or(usize::MAX));
    Ok((bytes, complete))
}

#[cfg(test)]
mod tests;
