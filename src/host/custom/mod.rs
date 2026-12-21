//! Carries out what Settings ▸ Data Sources asks: looking at a file or asking a web API on a
//! thread of its own, adding, changing and removing sources, and reading what each is doing.

mod detail;
mod metatrader;
mod push;

use crate::i18n::{tr, tr_n};
use crate::model::custom::{Asked, DatabaseForm, Draft, DxFeedForm, Form, Reuse, Secret, WebForm};
use crate::service::custom::import::ImportError;
use crate::service::custom::{
    HistoryFailure, Refusal, catalog, database, import, library, stream, supervisor, web,
};
use crate::service::keychain::data_secrets::DataSecrets;
use crate::service::system::file_dialog;
use crate::store::Store;
use crate::ui::settings::card::{StatusMessage, Words};
use crate::ui::settings::data_sources::{
    Action, Answer, DetailView, From, Input, MetaTraderSheet, Sheet, SourceRow, State, Step, words,
};
use degenview_data::database::DatabaseSettings;
use degenview_data::decode::MAX_DOCUMENT_BYTES;
use degenview_data::detect::{Detection, PARQUET_START, detect, detect_lines, detect_table};
use degenview_data::metatrader::{Survey, TerminalError};
use degenview_data::rest::RestSettings;
use degenview_data::source::{Connector, Setup, SetupError, SourceDefinition};
use degenview_data::stream::StreamSettings;
use degenview_data_core::{SymbolCode, SymbolDefinition};
use degenview_market::ports::series::SeriesLibrary;
use eframe::egui;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How much of a file is looked at, unless it is a JSON document, which has to be read whole.
const SAMPLE_BYTES: u64 = 1 << 20;
/// A setup is a few kilobytes of JSON.
const SETUP_BYTES: usize = 1 << 20;
/// How old the page's rows may be.
const ROWS_FOR: Duration = Duration::from_millis(500);

/// What was looked at, a file or a web API, and what it seems to be. `None` when no file was
/// chosen.
type Look = Result<Option<(Connector, Detection)>, String>;

/// What a file panel for a setup came to.
enum Panel {
    /// The chosen setup; `None` when none was chosen.
    Opened(Result<Option<Box<Setup>>, String>),
    Saved(Result<(), String>),
    /// The chosen database file; `None` when none was chosen.
    Database(Result<Option<PathBuf>, String>),
}

#[derive(Default)]
pub struct DataSourcesHost {
    looking: Option<Receiver<Look>>,
    panel: Option<Receiver<Panel>>,
    /// MetaTrader being asked what it has.
    surveying: Option<Receiver<Result<Survey, TerminalError>>>,
    detail: detail::Loader,
    input: Input,
    read_at: Option<Instant>,
}

impl DataSourcesHost {
    /// What the page shows now.
    pub fn input(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        view: Option<&DetailView>,
        now_ms: i64,
    ) -> &Input {
        if self.read_at.is_none_or(|at| at.elapsed() >= ROWS_FOR) {
            self.input.rows = rows(store);
            self.read_at = Some(Instant::now());
        }
        self.input.detail = self.detail.shown(ctx, view, &self.input.rows, now_ms);
        self.input.now_ms = now_ms;
        &self.input
    }

    /// Takes in what finished since the last frame.
    pub fn collect(&mut self, ctx: &egui::Context, store: &Store, state: &mut State) {
        self.collect_panel(ctx, state);
        self.collect_survey(ctx, store, state);
        let Some(look) = finished(ctx, &mut self.looking) else {
            return;
        };
        // The sheet may have been closed meanwhile.
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        sheet.looking = false;
        match look.unwrap_or(Ok(None)) {
            Ok(Some((connector, found))) => {
                if let Connector::File { path, .. } = &connector {
                    sheet.path.clone_from(path);
                }
                // A change starts at what is most often changed, once the file has been read.
                let editing = sheet
                    .from
                    .as_ref()
                    .is_some_and(|from| from.editing.is_some());
                if editing && sheet.draft.is_none() {
                    sheet.step = Step::Columns;
                }
                sheet.draft = Some(draft(store, connector, found, sheet.from.as_ref()));
                sheet.clear_problem();
            }
            Ok(None) => {}
            Err(problem) => {
                sheet.draft = None;
                sheet.step = Step::File;
                sheet.fail_attempt(problem);
            }
        }
    }

    fn collect_survey(&mut self, ctx: &egui::Context, store: &Store, state: &mut State) {
        let Some(answer) = finished(ctx, &mut self.surveying).flatten() else {
            return;
        };
        // The sheet may have been closed meanwhile.
        let Some(sheet) = state.metatrader.as_mut() else {
            return;
        };
        match answer {
            Ok(survey) => metatrader::read(store, sheet, survey),
            Err(error) => {
                sheet.answer = match error {
                    TerminalError::Several(terminals) => Answer::Failed {
                        problem: tr!("More than one MetaTrader 5 is running. Choose one:")
                            .to_owned(),
                        terminals,
                    },
                    error => Answer::Failed {
                        problem: words::terminal(&error),
                        terminals: Vec::new(),
                    },
                };
            }
        }
    }

    /// Asks the terminal of the MetaTrader sheet what it has, which takes a while the first time.
    fn ask_terminal(&mut self, ctx: &egui::Context, state: &mut State) {
        let Some(sheet) = state.metatrader.as_mut() else {
            return;
        };
        sheet.answer = Answer::Asking;
        sheet.problem = None;
        let path = sheet.form.terminal.clone();
        match on_thread(ctx, "metatrader-survey", move || {
            crate::service::custom::metatrader::survey(&path)
        }) {
            // An answer still on its way for another terminal is dropped.
            Ok(receive) => self.surveying = Some(receive),
            Err(problem) => {
                sheet.answer = Answer::Failed {
                    problem,
                    terminals: Vec::new(),
                };
            }
        }
    }

    fn collect_panel(&mut self, ctx: &egui::Context, state: &mut State) {
        match finished(ctx, &mut self.panel).flatten() {
            Some(Panel::Saved(Err(problem))) => {
                state.message = Some(StatusMessage::error(problem));
            }
            Some(Panel::Opened(opened)) => {
                let Some(sheet) = state.sheet.as_mut() else {
                    return;
                };
                sheet.looking = false;
                match opened {
                    Ok(Some(setup)) => {
                        sheet.form = form_from_file(&setup);
                        sheet.advanced = sheet.form.as_ref().is_some_and(Form::sends_more);
                        sheet.from = Some(From {
                            setup: *setup,
                            reuse: Reuse::Saved,
                            editing: None,
                        });
                        sheet.draft = None;
                        sheet.clear_problem();
                        // A file already named is read again, now with the setup. A request
                        // from a file is sent only when the person has seen it and says so.
                        let path = sheet.path.trim().to_owned();
                        if sheet.form.is_none() && !path.is_empty() {
                            self.look(ctx, state, Some(PathBuf::from(path)));
                        }
                    }
                    Ok(None) => {}
                    Err(problem) => sheet.fail(problem),
                }
            }
            Some(Panel::Database(chosen)) => {
                let Some(sheet) = state.sheet.as_mut() else {
                    return;
                };
                sheet.looking = false;
                match chosen {
                    Ok(Some(path)) => {
                        if let Some(Form::Database(form)) = &mut sheet.form {
                            form.path = path.to_string_lossy().into_owned();
                        }
                    }
                    Ok(None) => {}
                    Err(problem) => sheet.fail(problem),
                }
            }
            Some(Panel::Saved(Ok(()))) | None => {}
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
            Action::TestRequest => {
                self.test(ctx, state);
                Ok(())
            }
            Action::ChooseSetup => {
                self.choose_setup(ctx, state);
                Ok(())
            }
            Action::ChooseDatabase => {
                self.choose_database(ctx, state);
                Ok(())
            }
            Action::Edit(id) => {
                self.reopen(ctx, store, state, &id, Reuse::Edit);
                Ok(())
            }
            Action::Duplicate(id) => {
                self.reopen(ctx, store, state, &id, Reuse::Copy);
                Ok(())
            }
            Action::ExportSetup(id) => {
                self.export(ctx, store, &id);
                Ok(())
            }
            Action::Add(draft) => {
                let sheet = state.sheet.as_ref();
                let from = sheet.and_then(|sheet| sheet.from.as_ref());
                let secret = sheet
                    .and_then(|sheet| sheet.form.as_ref())
                    .map(|form| form.secret().clone())
                    .unwrap_or_default();
                if let Err(problem) = save(store, &draft, from, &secret)
                    && let Some(sheet) = state.sheet.as_mut()
                {
                    sheet.fail(problem);
                } else {
                    state.sheet = None;
                }
                Ok(())
            }
            Action::AddPush => {
                state.push = Some(push::blank(store));
                Ok(())
            }
            Action::SaveDxFeed(form) => {
                match save_dxfeed(store, &form) {
                    Ok(()) => state.dxfeed = None,
                    Err(problem) => {
                        if let Some(sheet) = state.dxfeed.as_mut() {
                            sheet.problem = Some(problem);
                        }
                    }
                }
                Ok(())
            }
            Action::AddMetaTrader if crate::platform::reads_metatrader() => {
                state.metatrader = Some(MetaTraderSheet::default());
                self.ask_terminal(ctx, state);
                Ok(())
            }
            Action::AskTerminal => {
                self.ask_terminal(ctx, state);
                Ok(())
            }
            Action::SaveMetaTrader(sheet) => {
                if let Answer::Read(survey) = &sheet.answer {
                    match metatrader::save(store, &sheet, survey) {
                        Ok(()) => state.metatrader = None,
                        Err(problem) => {
                            if let Some(open) = state.metatrader.as_mut() {
                                open.problem = Some(problem);
                            }
                        }
                    }
                }
                Ok(())
            }
            Action::AddMetaTrader => push::metatrader(store).map(|opened| match opened {
                push::MetaTrader::Sheet(sheet) => state.push = Some(sheet),
                push::MetaTrader::InUse => {
                    state.message = Some(StatusMessage::ok(Words::Written(Arc::new(|| {
                        tr!(
                            "MetaTrader 5 is already set up. To connect it again, use More ▸ New token… on its card."
                        )
                        .to_owned()
                    }))));
                }
            }),
            Action::EditPush(id) => {
                state.push = push::of(store, &id);
                Ok(())
            }
            Action::SavePush(sheet) => {
                state.push = push::save(store, *sheet);
                Ok(())
            }
            Action::NewToken(id) => push::new_token(store, &id).map(|sheet| state.push = sheet),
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
        // The app's own frame starts and stops listening for push sources.
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }

    /// Opens the sheet on a source's own setup: to change it, or to start another from it.
    fn reopen(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        state: &mut State,
        id: &str,
        reuse: Reuse,
    ) {
        let Some((source, series)) = held(store, id) else {
            return;
        };
        let connector = source.connector.clone();
        let from = From {
            setup: Setup::of(&source, &series),
            reuse,
            editing: (reuse == Reuse::Edit).then_some(source),
        };
        let sheet = match &connector {
            Connector::File { path, .. } => Sheet::reusing(from, path.clone()),
            Connector::Rest { request, .. } => {
                Sheet::reusing_form(from, Form::Web(Box::new(WebForm::of(request))))
            }
            Connector::Stream { stream, .. } => {
                Sheet::reusing_form(from, Form::Web(Box::new(WebForm::of_stream(stream))))
            }
            Connector::Database { database, .. } => {
                Sheet::reusing_form(from, Form::Database(Box::new(DatabaseForm::of(database))))
            }
            // Has a sheet of its own.
            Connector::MetaTrader { .. } => {
                state.metatrader = metatrader::of(store, id);
                return self.ask_terminal(ctx, state);
            }
            Connector::Push { .. } => return,
        };
        state.sheet = Some(sheet);
        self.looking = None;
        match connector {
            Connector::File { path, .. } => self.look(ctx, state, Some(PathBuf::from(path))),
            Connector::Rest { .. } | Connector::Stream { .. } | Connector::Database { .. } => {
                self.test(ctx, state)
            }
            Connector::MetaTrader { .. } | Connector::Push { .. } => {}
        }
    }

    /// Sends the request the sheet describes once, to see what comes back.
    fn test(&mut self, ctx: &egui::Context, state: &mut State) {
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        if self.looking.is_some() {
            return;
        }
        let Some(form) = &sheet.form else {
            return;
        };
        let settings = match form.settings() {
            Ok(settings) => settings,
            Err(problem) => {
                sheet.fail(words::form(&problem, form.is_stream()));
                return;
            }
        };
        let typed = form.secret().clone();
        let editing = sheet
            .from
            .as_ref()
            .and_then(|from| Some(from.editing.as_ref()?.id.clone()));
        let looking = on_thread(ctx, "data-look", move || {
            ask(settings, &typed, editing.as_deref())
        });
        match looking {
            Ok(looking) => {
                self.looking = Some(looking);
                sheet.try_now();
            }
            Err(error) => sheet.fail(error),
        }
    }

    fn choose_database(&mut self, ctx: &egui::Context, state: &mut State) {
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        if self.panel.is_some() || self.looking.is_some() {
            return;
        }
        let prompt = tr!("Choose a database file");
        let panel = on_thread(ctx, "data-setup", move || {
            Panel::Database(file_dialog::choose_database(prompt))
        });
        match panel {
            Ok(panel) => {
                self.panel = Some(panel);
                sheet.looking = true;
            }
            Err(error) => sheet.fail(error),
        }
    }

    fn choose_setup(&mut self, ctx: &egui::Context, state: &mut State) {
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        if self.panel.is_some() || self.looking.is_some() {
            return;
        }
        let prompt = tr!("Choose a saved setup");
        let panel = on_thread(ctx, "data-setup", move || {
            Panel::Opened(
                file_dialog::choose_json(prompt)
                    .and_then(|chosen| chosen.as_deref().map(read_setup).transpose())
                    .map(|setup| setup.map(Box::new)),
            )
        });
        match panel {
            Ok(panel) => {
                self.panel = Some(panel);
                sheet.looking = true;
            }
            Err(error) => sheet.fail(error),
        }
    }

    /// Saves how a source is read to a file the user names, without where its data is.
    fn export(&mut self, ctx: &egui::Context, store: &Store, id: &str) {
        let Some((source, series)) = held(store, id) else {
            return;
        };
        if self.panel.is_some() {
            return;
        }
        let name = series.first().map_or_else(
            || "data".to_owned(),
            |series| series.code.as_str().to_lowercase(),
        );
        let text = Setup::of(&source, &series).to_json();
        let prompt = tr!("Export the setup");
        self.panel = on_thread(ctx, "data-setup", move || {
            Panel::Saved(
                file_dialog::choose_save_path(prompt, &format!("{name}-setup.json")).and_then(
                    |chosen| match chosen {
                        Some(path) => file_dialog::write_text(&path, &text),
                        None => Ok(()),
                    },
                ),
            )
        })
        .ok();
    }

    /// Looks at the file at `path`, or the one chosen in the file panel.
    fn look(&mut self, ctx: &egui::Context, state: &mut State, path: Option<PathBuf>) {
        let Some(sheet) = state.sheet.as_mut() else {
            return;
        };
        if self.looking.is_some() {
            return;
        }
        let prompt = tr!("Choose a data file");
        let looking = on_thread(ctx, "data-look", move || match path {
            Some(path) => look_at(&path),
            None => file_dialog::choose_data(prompt).and_then(|chosen| match chosen {
                Some(path) => look_at(&path),
                None => Ok(None),
            }),
        });
        match looking {
            Ok(looking) => {
                self.looking = Some(looking);
                sheet.try_now();
            }
            Err(error) => sheet.fail(error),
        }
    }
}

/// Runs `work` off the UI thread, and wakes the window when it is done.
fn on_thread<T: Send + 'static>(
    ctx: &egui::Context,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<Receiver<T>, String> {
    let (send, receive) = mpsc::channel();
    let repaint = ctx.clone();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = send.send(work());
            repaint.request_repaint();
        })
        .map_err(|error| error.to_string())?;
    Ok(receive)
}

/// What a thread has finished with: `None` while it works or when there is none, `Some(None)` when
/// it ended without a word.
fn finished<T>(ctx: &egui::Context, waiting: &mut Option<Receiver<T>>) -> Option<Option<T>> {
    let outcome = match waiting.as_ref()?.try_recv() {
        Ok(outcome) => Some(outcome),
        Err(TryRecvError::Empty) => {
            ctx.request_repaint_after(Duration::from_millis(100));
            return None;
        }
        Err(TryRecvError::Disconnected) => None,
    };
    *waiting = None;
    Some(outcome)
}

fn read_setup(path: &Path) -> Result<Setup, String> {
    let text = file_dialog::read_text_up_to(path, SETUP_BYTES)?;
    Setup::parse(&text).map_err(|error| match error {
        SetupError::Newer(_) => {
            tr!("This setup was saved by a newer version of DegenView.").to_owned()
        }
        SetupError::Unreadable(error) => tr!("This is not a saved setup: {error}", error = error),
    })
}

/// The sheet's proposal for what was looked at: what it suggests, or what a setup says.
fn draft(store: &Store, connector: Connector, found: Detection, from: Option<&From>) -> Draft {
    let mut taken = taken(store);
    let Some(from) = from else {
        return Draft::new(connector, found, taken);
    };
    // A source being changed keeps its own codes.
    if let Some(source) = &from.editing {
        for series in store.data_series() {
            if series.source == source.id {
                taken.remove(&series.code);
            }
        }
    }
    Draft::from_setup(
        connector,
        found,
        from.setup.clone(),
        from.reuse,
        from.editing.as_ref(),
        taken,
    )
}

fn held(store: &Store, id: &str) -> Option<(SourceDefinition, Vec<SymbolDefinition>)> {
    let source = store
        .data_sources()
        .into_iter()
        .find(|source| source.id == id)?;
    let series = store
        .data_series()
        .into_iter()
        .filter(|series| series.source == id)
        .collect();
    Some((source, series))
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
    if bytes.starts_with(PARQUET_START) {
        return look_at_parquet(path);
    }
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
            "This does not look like a CSV, JSON, JSON Lines or Parquet file: {error}",
            error = error
        )
    })?;
    Ok(file_found(path, found))
}

fn look_at_parquet(path: &Path) -> Look {
    let unreadable = |error: String| {
        tr!(
            "Could not read {path}: {error}",
            path = path.display(),
            error = error
        )
    };
    let table = import::table(path).map_err(|error| unreadable(error.to_string()))?;
    let found = detect_table(&table).map_err(|error| unreadable(error.to_string()))?;
    Ok(file_found(path, found))
}

fn file_found(path: &Path, found: Detection) -> Option<(Connector, Detection)> {
    let connector = Connector::File {
        path: path.to_string_lossy().into_owned(),
        format: found.format.clone(),
        watch: false,
    };
    Some((connector, found))
}

/// The secret to send to the server at `origin`: what was typed, or else what the source being
/// changed has stored for that server.
fn secret_for(origin: Option<String>, typed: &Secret, editing: Option<&str>) -> Option<String> {
    if !typed.0.is_empty() {
        return Some(typed.0.clone());
    }
    DataSecrets::shared().read(editing?, &origin?)
}

fn ask(asked: Asked, typed: &Secret, editing: Option<&str>) -> Look {
    let secret = asked
        .needs_secret()
        .then(|| secret_for(asked.origin(), typed, editing))
        .flatten();
    if asked.needs_secret() && secret.is_none() {
        return Err(tr!("Type the key or password.").to_owned());
    }
    match asked {
        Asked::Api(request) => {
            let found = ask_api(&request, secret.as_deref())?;
            let connector = Connector::Rest {
                request,
                format: found.format.clone(),
            };
            Ok(Some((connector, found)))
        }
        Asked::Stream(stream) => ask_stream(*stream, secret.as_deref()),
        Asked::Database(settings) => ask_database(settings, secret.as_deref()),
    }
}

/// Why asking a server came to nothing, in the user's language.
fn unanswered(error: ImportError) -> String {
    if let Some(refusal) = Refusal::of(&error) {
        return said(&refusal);
    }
    match error {
        ImportError::NoRows(None) => tr!("No data arrived in 10 seconds.").to_owned(),
        ImportError::NoRows(Some(said)) => tr!(
            "No data arrived. The server's last message: {message}",
            message = said
        ),
        other => other.to_string(),
    }
}

fn ask_api(request: &RestSettings, secret: Option<&str>) -> Result<Detection, String> {
    let body = web::sample(request, secret).map_err(unanswered)?;
    detect(&body, true).map_err(|error| {
        tr!(
            "The answer holds no CSV, JSON or JSON Lines rows: {error}",
            error = error
        )
    })
}

/// Runs the query for its first rows.
fn ask_database(settings: DatabaseSettings, secret: Option<&str>) -> Look {
    let rows = database::sample(&settings, secret).map_err(|error| match error {
        ImportError::NoRows(_) => tr!("The query gives no rows.").to_owned(),
        error => unanswered(error),
    })?;
    let found = detect_lines(&rows).map_err(|error| {
        tr!(
            "The query's rows cannot be read as data: {error}",
            error = error
        )
    })?;
    let connector = Connector::Database {
        database: settings,
        format: found.format.clone(),
    };
    Ok(Some((connector, found)))
}

fn form_from_file(setup: &Setup) -> Option<Form> {
    let web = setup
        .request
        .as_ref()
        .map(WebForm::from_file)
        .or_else(|| setup.stream.as_ref().map(WebForm::from_file_stream));
    web.map(Box::new).map(Form::Web).or_else(|| {
        let database = setup.database.as_ref()?;
        Some(Form::Database(Box::new(DatabaseForm::from_file(database))))
    })
}

/// Listens to the stream a moment, and asks for its history once where it has one.
fn ask_stream(mut settings: StreamSettings, secret: Option<&str>) -> Look {
    let rows = stream::sample(&settings, secret).map_err(unanswered)?;
    let found = detect_lines(&rows).map_err(|error| {
        tr!(
            "The messages hold no rows that can be read: {error}",
            error = error
        )
    })?;
    let origin = settings.origin();
    if let Some(backfill) = &mut settings.backfill {
        let secret = secret.filter(|_| backfill.request.origin() == origin);
        let history = ask_api(&backfill.request, secret)
            .map_err(|error| tr!("The history: {error}", error = error))?;
        // One way of reading serves both, so both must name things alike.
        if let Some(mapping) = &found.mapping
            && !history.columns.contains(&mapping.time)
        {
            return Err(tr!(
                "The history names its columns differently from the messages: it has no {column}.",
                column = mapping.time
            ));
        }
        backfill.format = history.format;
    }
    let connector = Connector::Stream {
        stream: Box::new(settings),
        format: found.format.clone(),
    };
    Ok(Some((connector, found)))
}

/// Stores, keeps or removes the secret of the source about to be saved.
fn keep_secret(source: &SourceDefinition, typed: &Secret) -> Result<(), String> {
    if matches!(source.connector, Connector::File { .. }) {
        return Ok(());
    }
    let secrets = DataSecrets::shared();
    let said = |error: crate::service::webhook::delivery::SecretStoreError| error.to_string();
    let Some(origin) = source.connector.secret_origin() else {
        // One that was typed for the source before has no use left.
        let _ = secrets.remove(&source.id);
        return Ok(());
    };
    if !typed.0.is_empty() {
        return secrets.save(&source.id, &origin, &typed.0).map_err(said);
    }
    if secrets.read(&source.id, &origin).is_none() {
        return Err(tr!("Type the key or password.").to_owned());
    }
    Ok(())
}

fn taken(store: &Store) -> BTreeSet<SymbolCode> {
    store
        .data_series()
        .into_iter()
        .map(|series| series.code)
        .collect()
}

/// Adds the source the sheet describes, or writes the changes to the one it was opened on.
/// `name`, numbered where a source other than `id` already goes by it. Names are taken from where
/// the data is, so two requests to one server would otherwise look the same.
fn own_name(store: &Store, id: &str, name: &str) -> String {
    let others: BTreeSet<String> = store
        .data_sources()
        .into_iter()
        .filter(|source| source.id != id)
        .map(|source| source.name)
        .collect();
    std::iter::once(name.to_owned())
        .chain((2..).map(|number| format!("{name} ({number})")))
        .find(|candidate| !others.contains(candidate))
        .expect("an unbounded range")
}

fn save(store: &Store, draft: &Draft, from: Option<&From>, secret: &Secret) -> Result<(), String> {
    let editing = from.and_then(|from| Some((from.editing.as_ref()?, &from.setup)));
    let id = match editing {
        Some((source, _)) => source.id.clone(),
        None => {
            let kind = match draft.connector {
                Connector::File { .. } => "file",
                Connector::Rest { .. } => "web",
                Connector::Stream { .. } => "stream",
                Connector::Database { .. } => "database",
                Connector::MetaTrader { .. } => "mt5",
                Connector::Push { .. } => "push",
            };
            let random = getrandom::u64().map_err(|error| error.to_string())?;
            format!("{kind}-{random:x}")
        }
    };
    let Some((mut source, series)) = draft.build(&id) else {
        return Err(tr!("Something is still missing.").to_owned());
    };
    source.name = own_name(store, &id, &source.name);
    // What was read another way would sit beside what is read now: it goes first.
    let stale: Vec<SymbolCode> = match editing {
        Some((old, setup)) if draft.rereads(old, setup) => setup
            .series
            .iter()
            .map(|series| series.code.clone())
            .collect(),
        _ => Vec::new(),
    };
    // The secret first: the source is read as soon as it is in use.
    keep_secret(&source, secret)?;
    let changed = catalog::save(store, source, series).map_err(|error| {
        if editing.is_none() {
            let _ = DataSecrets::shared().remove(&id);
        }
        error.to_string()
    })?;
    if !stale.is_empty() {
        let observations = library()
            .observations()
            .map_err(|error| error.to_string())?;
        supervisor().stop(&id);
        stale
            .iter()
            .try_for_each(|code| observations.clear(code))
            .map_err(|error| error.to_string())?;
    }
    changed.activate().map_err(|error| error.to_string())
}

/// Adds the stream source of the dxFeed sheet, and its series. The sheet stays open with the reason
/// when it cannot be.
fn save_dxfeed(store: &Store, form: &DxFeedForm) -> Result<(), String> {
    let random = getrandom::u64().map_err(|error| error.to_string())?;
    let id = format!("stream-{random:x}");
    let (mut source, series) = form
        .build(&id, crate::clock::now_ms())
        .map_err(|problem| words::dxfeed(&problem))?;
    let held = taken(store);
    if let Some(code) = series
        .iter()
        .map(|series| &series.code)
        .find(|code| held.contains(*code))
    {
        return Err(tr!(
            "A series called {code} already exists. Remove it first, or use another symbol.",
            code = code.as_str()
        )
        .to_owned());
    }
    source.name = own_name(store, &id, &source.name);
    // The token first: the source is read as soon as it is in use.
    keep_secret(&source, &form.token)?;
    let changed = catalog::save(store, source, series).map_err(|error| {
        let _ = DataSecrets::shared().remove(&id);
        error.to_string()
    })?;
    changed.activate().map_err(|error| error.to_string())
}

fn set_enabled(store: &Store, id: &str, enabled: bool) -> Result<(), String> {
    let Some((mut source, series)) = held(store, id) else {
        return Ok(());
    };
    source.enabled = enabled;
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

fn said(refusal: &Refusal) -> String {
    match refusal {
        Refusal::Request(error) => words::rest(error),
        Refusal::Database(error) => words::database(error),
        Refusal::Query(error) => tr!("The database says: {error}", error = error),
        Refusal::SignIn(error) => {
            tr!("The database refused the sign-in: {error}", error = error)
        }
        Refusal::Network(error) => tr!("Could not reach the server: {error}", error = error),
        Refusal::Closed(None) => tr!("The server closed the connection.").to_owned(),
        Refusal::Closed(Some(reason)) => tr!(
            "The server closed the connection: {reason}",
            reason = reason
        ),
        Refusal::Terminal(error) => words::terminal(error),
        Refusal::Rows(number, error) => tr!(
            "Row {number}: {error}",
            number = number,
            error = words::row(error)
        ),
    }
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
            let mut standing = supervisor().standing(&source.id);
            let mut count = 0;
            let mut received = None;
            let mut covers: Option<(i64, i64)> = None;
            for coverage in series
                .iter()
                .filter_map(|series| observations.as_ref()?.coverage(&series.code).ok()?)
            {
                count += coverage.count;
                received = received.max(Some(coverage.last_ingested_ms));
                let (first, last) = (coverage.first_event_ms, coverage.last_event_ms);
                covers = Some(match covers {
                    Some((from, until)) => (from.min(first), until.max(last)),
                    None => (first, last),
                });
            }
            let push = push::row(store, &source, &mut standing.status, received);
            SourceRow {
                push,
                max_bars: standing.max_bars,
                source,
                series,
                status: standing.status,
                refusal: standing.refusal.as_ref().map(said),
                history_failure: standing.history_failure.map(|failure| match failure {
                    HistoryFailure::Refused(refusal) => said(&refusal),
                    HistoryFailure::Unread(rows) => tr_n!(
                        rows,
                        "{count} row could not be read",
                        "{count} rows could not be read"
                    ),
                    HistoryFailure::Other(detail) => detail,
                }),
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
