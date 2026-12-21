//! What the view of one source shows. Reading and examining thousands of observations happens on
//! a thread of its own, and again only when the series or the last reading changed.

use super::{finished, on_thread};
use crate::ingest;
use crate::service::custom::import::{self, Imported};
use crate::service::custom::{Gaps, library, supervisor};
use crate::ui::settings::data_sources::{DetailInput, DetailView, LISTED, SourceRow};
use degenview_data::detect::PARQUET_START;
use degenview_data::source::Connector;
use degenview_data_core::{ObservationStore, Range, SymbolDefinition, inspect};
use degenview_market::ports::series::SeriesLibrary;
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// How many of a series' newest observations are examined.
const EXAMINED: usize = 20_000;
/// How much of the file is shown as it is.
const FILE_BYTES: u64 = 4 << 10;
const FILE_LINES: usize = 8;
const LINE_CHARS: usize = 200;

/// What was loaded for, so that a change loads again.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    view: DetailView,
    revision: u64,
    last_import: Option<Imported>,
    gaps: Option<Gaps>,
    /// Requests a push source has had refused.
    refused_requests: u64,
}

#[derive(Default)]
pub(super) struct Loader {
    loaded: Option<(Key, DetailInput)>,
    loading: Option<Receiver<(Key, DetailInput)>>,
}

impl Loader {
    /// What to show for `view`: the last thing loaded for it, while newer data is read.
    pub(super) fn shown(
        &mut self,
        ctx: &egui::Context,
        view: Option<&DetailView>,
        rows: &[SourceRow],
        now_ms: i64,
    ) -> Option<DetailInput> {
        if let Some(Some(loaded)) = finished(ctx, &mut self.loading) {
            self.loaded = Some(loaded);
        }
        let view = view?;
        let row = rows.iter().find(|row| row.source.id == view.id)?;
        let index = view.series.min(row.series.len().checked_sub(1)?);
        let definition = &row.series[index];
        let observations = library().observations().ok()?;
        let standing = supervisor().standing(&view.id);
        let key = Key {
            view: view.clone(),
            revision: observations.revision(&definition.code).unwrap_or(0),
            last_import: standing.last_import,
            gaps: standing.gaps,
            refused_requests: ingest::tally(&view.id).refused,
        };
        if self.loading.is_none() && self.loaded.as_ref().is_none_or(|(held, _)| *held != key) {
            let file = match &row.source.connector {
                Connector::File { path, .. } => Some(PathBuf::from(path)),
                Connector::Rest { .. }
                | Connector::Stream { .. }
                | Connector::Database { .. }
                | Connector::MetaTrader { .. }
                | Connector::Push { .. } => None,
            };
            let request = Request {
                key,
                name: row.source.name.clone(),
                codes: row
                    .series
                    .iter()
                    .map(|series| series.code.to_string())
                    .collect(),
                definition: definition.clone(),
                file,
                history: matches!(
                    &row.source.connector,
                    Connector::Stream { stream, .. } if stream.backfill.is_some()
                ),
            };
            self.loading = on_thread(ctx, "data-inspect", move || request.load(&observations)).ok();
        }
        let (held, input) = self.loaded.as_ref()?;
        (held.view == *view).then(|| DetailInput {
            now_ms,
            ..input.clone()
        })
    }
}

struct Request {
    key: Key,
    name: String,
    codes: Vec<String>,
    definition: SymbolDefinition,
    /// The source's file; a web API's or a stream's source has none.
    file: Option<PathBuf>,
    /// A stream with a history to ask for.
    history: bool,
}

impl Request {
    fn load(self, observations: &Arc<dyn ObservationStore>) -> (Key, DetailInput) {
        let code = &self.definition.code;
        let coverage = observations.coverage(code).ok().flatten();
        let mut examined = observations
            .read(
                code,
                Range {
                    from_ms: None,
                    until_ms: None,
                    newest: Some(EXAMINED),
                },
            )
            .unwrap_or_default();
        let inspection = inspect(&examined, &self.definition);
        let count = examined.len();
        examined.reverse();
        examined.truncate(LISTED);
        let report = self
            .key
            .last_import
            .as_ref()
            .map(|imported| &imported.report);
        let input = DetailInput {
            name: self.name,
            codes: self.codes,
            count: coverage.as_ref().map_or(0, |coverage| coverage.count),
            covers: coverage
                .as_ref()
                .map(|coverage| (coverage.first_event_ms, coverage.last_event_ms)),
            last_arrived_ms: coverage.as_ref().map(|coverage| coverage.last_ingested_ms),
            examined: count,
            inspection,
            latest: examined,
            refused: report
                .map(|report| report.errors.clone())
                .unwrap_or_default(),
            unknown: report
                .map(|report| report.unknown_symbols.iter().cloned().collect())
                .unwrap_or_default(),
            web: self.file.is_none(),
            gaps: self.key.gaps.map(|gaps| (gaps.count, gaps.last_ms)),
            history: self.history,
            refused_requests: ingest::tally(&self.key.view.id)
                .recent
                .iter()
                .rev()
                .map(|refusal| (refusal.at_ms, refusal.message.clone()))
                .collect(),
            start: match &self.file {
                Some(path) => file_start(path),
                None => self
                    .key
                    .last_import
                    .as_ref()
                    .map(|imported| imported.sample.clone())
                    .unwrap_or_default(),
            },
            now_ms: 0,
        };
        (self.key, input)
    }
}

/// The first lines of the file, cut to what fits a row. Nothing when it cannot be read.
fn file_start(path: &std::path::Path) -> Vec<String> {
    let Ok((bytes, _)) = import::sample(path, FILE_BYTES) else {
        return Vec::new();
    };
    if bytes.starts_with(PARQUET_START) {
        return first_rows(path);
    }
    String::from_utf8_lossy(&bytes)
        .lines()
        .take(FILE_LINES)
        .map(|line| line.chars().take(LINE_CHARS).collect())
        .collect()
}

/// A Parquet file is not text: its first rows, each as one line.
fn first_rows(path: &std::path::Path) -> Vec<String> {
    let mut lines = Vec::new();
    if let Ok(table) = import::table(path) {
        // What cannot be read is left out, as for a file of text.
        let _ = table.read(|row| {
            let line = serde_json::Value::Object(row.clone()).to_string();
            lines.push(line.chars().take(LINE_CHARS).collect());
            lines.len() < FILE_LINES
        });
    }
    lines
}
