//! Carries out what Settings ▸ Data Sources asks: looking at a file on a thread of its own,
//! adding and removing sources, and reading what each is doing.

use crate::i18n::tr;
use crate::model::custom::Draft;
use crate::service::custom::{catalog, import, library, supervisor};
use crate::service::system::file_dialog;
use crate::store::Store;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::data_sources::{Action, Input, SourceRow, State};
use degenview_data::decode::MAX_DOCUMENT_BYTES;
use degenview_data::detect::{Detection, detect};
use degenview_data_core::SymbolCode;
use degenview_market::ports::series::SeriesLibrary;
use eframe::egui;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How much of a file is looked at, unless it is a JSON document, which has to be read whole.
const SAMPLE_BYTES: u64 = 1 << 20;
/// How old the page's rows may be.
const ROWS_FOR: Duration = Duration::from_millis(500);

/// A looked-at file: its path and what it seems to be. `None` when no file was chosen.
type Look = Result<Option<(PathBuf, Detection)>, String>;

#[derive(Default)]
pub struct DataSourcesHost {
    looking: Option<Receiver<Look>>,
    input: Input,
    read_at: Option<Instant>,
}

impl DataSourcesHost {
    /// What the page shows now.
    pub fn input(&mut self, store: &Store, now_ms: i64) -> &Input {
        if self.read_at.is_none_or(|at| at.elapsed() >= ROWS_FOR) {
            self.input.rows = rows(store);
            self.read_at = Some(Instant::now());
        }
        self.input.now_ms = now_ms;
        &self.input
    }

    /// Takes in what finished since the last frame.
    pub fn collect(&mut self, ctx: &egui::Context, store: &Store, state: &mut State) {
        let Some(looking) = &self.looking else {
            return;
        };
        let look = match looking.try_recv() {
            Ok(look) => look,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => Ok(None),
        };
        self.looking = None;
        // The sheet may have been closed meanwhile.
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        sheet.looking = false;
        match look {
            Ok(Some((path, found))) => {
                sheet.path = path.to_string_lossy().into_owned();
                sheet.draft = Some(Draft::new(&sheet.path, found, taken(store)));
                sheet.problem = None;
            }
            Ok(None) => {}
            Err(problem) => {
                sheet.draft = None;
                sheet.problem = Some(problem);
            }
        }
    }

    pub fn apply(&mut self, action: Action, ctx: &egui::Context, store: &Store, state: &mut State) {
        // Whatever it does, the rows are out of date.
        self.read_at = None;
        state.message = None;
        let outcome = match action {
            Action::ChooseFile => {
                self.look(ctx, state, None);
                Ok(())
            }
            Action::ReadPath(path) => {
                self.look(ctx, state, Some(PathBuf::from(path)));
                Ok(())
            }
            Action::Add(draft) => {
                if let Err(problem) = add(store, &draft)
                    && let Some(sheet) = state.sheet.as_mut()
                {
                    sheet.problem = Some(problem);
                } else {
                    state.sheet = None;
                }
                Ok(())
            }
            Action::SetEnabled { id, enabled } => set_enabled(store, &id, enabled),
            Action::ReadNow(id) => {
                supervisor().read_now(&id);
                Ok(())
            }
            Action::ClearData(id) => clear(store, &id),
            Action::Remove(id) => catalog::remove(store, &id)
                .and_then(catalog::Changed::activate)
                .map_err(|error| error.to_string()),
        };
        if let Err(error) = outcome {
            state.message = Some(StatusMessage::error(tr!(
                "Could not change the data sources: {error}",
                error = error
            )));
        }
        ctx.request_repaint();
    }

    /// Looks at the file at `path`, or the one chosen in the file panel.
    fn look(&mut self, ctx: &egui::Context, state: &mut State, path: Option<PathBuf>) {
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        if self.looking.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let repaint = ctx.clone();
        let prompt = tr!("Choose a data file");
        let spawned = std::thread::Builder::new()
            .name("data-look".to_owned())
            .spawn(move || {
                let _ = send.send(match path {
                    Some(path) => look_at(&path),
                    None => file_dialog::choose_data(prompt).and_then(|chosen| match chosen {
                        Some(path) => look_at(&path),
                        None => Ok(None),
                    }),
                });
                repaint.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.looking = Some(receive);
                sheet.looking = true;
            }
            Err(error) => sheet.problem = Some(error.to_string()),
        }
    }
}

fn look_at(path: &Path) -> Look {
    let read = |most| {
        import::sample(path, most).map_err(|error| {
            tr!(
                "Could not read {path}: {error}",
                path = path.display(),
                error = error
            )
        })
    };
    let (bytes, complete) = read(SAMPLE_BYTES)?;
    let mut found = detect(&bytes, complete);
    let document = matches!(
        bytes.iter().find(|byte| !byte.is_ascii_whitespace()),
        Some(b'{' | b'[')
    );
    if found.is_err() && !complete && document {
        let (bytes, complete) = read(MAX_DOCUMENT_BYTES as u64)?;
        found = detect(&bytes, complete);
    }
    let found = found.map_err(|error| {
        tr!(
            "This does not look like a CSV, JSON or JSON Lines file: {error}",
            error = error
        )
    })?;
    Ok(Some((path.to_path_buf(), found)))
}

fn taken(store: &Store) -> BTreeSet<SymbolCode> {
    store
        .data_series()
        .into_iter()
        .map(|series| series.code)
        .collect()
}

fn add(store: &Store, draft: &Draft) -> Result<(), String> {
    let id = format!(
        "file-{:x}",
        getrandom::u64().map_err(|error| error.to_string())?
    );
    let Some((source, series)) = draft.build(&id) else {
        return Err(tr!("Something is still missing.").to_owned());
    };
    catalog::save(store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())?;
    supervisor().read_now(&id);
    Ok(())
}

fn set_enabled(store: &Store, id: &str, enabled: bool) -> Result<(), String> {
    let Some(mut source) = store
        .data_sources()
        .into_iter()
        .find(|source| source.id == id)
    else {
        return Ok(());
    };
    source.enabled = enabled;
    let series = store
        .data_series()
        .into_iter()
        .filter(|series| series.source == id)
        .collect();
    catalog::save(store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())
}

/// Removes everything read from the source. A watched file is read in again.
fn clear(store: &Store, id: &str) -> Result<(), String> {
    let series = store.data_series();
    let observations = library()
        .observations()
        .map_err(|error| error.to_string())?;
    supervisor().stop(id);
    let cleared = series
        .iter()
        .filter(|series| series.source == id)
        .try_for_each(|series| observations.clear(&series.code));
    supervisor().apply(&store.data_sources(), &series);
    cleared.map_err(|error| error.to_string())
}

fn rows(store: &Store) -> Vec<SourceRow> {
    let series = store.data_series();
    let observations = library().observations().ok();
    store
        .data_sources()
        .into_iter()
        .map(|source| {
            let series: Vec<_> = series
                .iter()
                .filter(|series| series.source == source.id)
                .cloned()
                .collect();
            let standing = supervisor().standing(&source.id);
            let mut count = 0;
            let mut covers: Option<(i64, i64)> = None;
            for coverage in series
                .iter()
                .filter_map(|series| observations.as_ref()?.coverage(&series.code).ok()?)
            {
                count += coverage.count;
                let (first, last) = (coverage.first_event_ms, coverage.last_event_ms);
                covers = Some(match covers {
                    Some((from, until)) => (from.min(first), until.max(last)),
                    None => (first, last),
                });
            }
            SourceRow {
                source,
                series,
                status: standing.status,
                rejected: standing
                    .last_import
                    .map_or(0, |imported| imported.report.rejected),
                observations: count,
                covers,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
