//! The sheet that adds a source in three steps: the file, web request or query, what its columns
//! mean, and the series it becomes. What a person does not touch is as it was found in the data.

mod database;
mod request;

use super::{detail, pinned, pinned_height, words};
use crate::i18n::{tr, tr_n};
use crate::model::custom::{Draft, Form, Problem, Reuse, Role, WebForm};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::settings::window::{card, row, status_message};
use crate::ui::theme;
use degenview_data::source::{Connector, Setup, SourceDefinition};
use degenview_data::time::TimeFormat;
use degenview_data_core::{Classification, DataKind, SessionCalendar};
use degenview_market_core::Timeframe;
use eframe::egui::{self, Id, Vec2};

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 500.0;
/// Rows of the file and of what they read as that are shown.
const SHOWN: usize = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Step {
    #[default]
    File,
    Columns,
    Series,
}

/// A setup the sheet starts from, in place of what the file suggests.
#[derive(Clone, Debug)]
pub struct From {
    pub setup: Setup,
    pub reuse: Reuse,
    /// The source being changed.
    pub editing: Option<SourceDefinition>,
}

/// What the sheet asks its caller to do: pick a file, read a path, test a request, add a source.
#[derive(Clone, Debug)]
pub enum SheetEvent {
    /// Open the file panel and look at what is chosen.
    ChooseFile,
    /// Choose a saved setup to read the next file with.
    ChooseSetup,
    /// Look at the file at a typed path.
    ReadPath(Box<str>),
    /// Send the request or run the query of the sheet's form once.
    TestRequest,
    /// Ask for the SQLite file in the file panel.
    ChooseDatabase,
    /// The sheet is finished: add the described source.
    Add(Box<Draft>),
}

#[derive(Default)]
pub struct Sheet {
    pub from: Option<From>,
    pub step: Step,
    /// The path as typed or chosen.
    pub path: String,
    /// What a server or database is asked, where the sheet adds one rather than a file.
    pub form: Option<Form>,
    pub draft: Option<Draft>,
    /// The file is being looked at, or the file panel is open.
    pub looking: bool,
    /// What was asked by the attempt that is still running.
    pub(super) tried: Option<Form>,
    pub(super) trouble: Option<Trouble>,
    pub advanced: bool,
    /// The step shown last frame. egui remembers scroll positions by id, which would open a step
    /// where an earlier sheet left it.
    pub(super) shown: Option<Step>,
}

/// Why the file or request could not be used, or the source not added.
pub(super) struct Trouble {
    /// What the first step asked when it happened.
    asked: Option<Form>,
    /// What an Add was refused with: the symbols and how they are read. `None` for a failure of
    /// the first step, which the draft has no say in.
    draft: Option<Box<Draft>>,
    said: String,
}

impl Sheet {
    /// A sheet that adds a web API.
    pub fn web() -> Self {
        Self::asking(Form::Web(Box::default()))
    }

    /// A sheet that adds a stream.
    pub fn stream() -> Self {
        Self::asking(Form::Web(Box::new(WebForm::for_stream())))
    }

    /// A sheet that adds a database.
    pub fn database() -> Self {
        Self::asking(Form::Database(Box::default()))
    }

    fn asking(form: Form) -> Self {
        Self {
            form: Some(form),
            ..Self::default()
        }
    }

    /// A sheet that reads the file at `path` the way `from` says.
    pub fn reusing(from: From, path: String) -> Self {
        Self {
            from: Some(from),
            path,
            ..Self::default()
        }
    }

    /// A sheet that asks `form` and reads the answer the way `from` says.
    pub fn reusing_form(from: From, form: Form) -> Self {
        Self {
            from: Some(from),
            ..Self::asking(form)
        }
    }

    /// Starts an attempt at what the first step now says.
    pub fn try_now(&mut self) {
        self.looking = true;
        self.tried = self.form.clone();
        self.trouble = None;
    }

    /// Says that something did not work with what the first step now says.
    pub fn fail(&mut self, said: String) {
        let asked = self.form.clone();
        self.trouble = Some(Trouble {
            asked,
            draft: None,
            said,
        });
    }

    /// Says why `draft` could not be added.
    pub fn fail_add(&mut self, draft: Box<Draft>, said: String) {
        self.fail(said);
        if let Some(trouble) = &mut self.trouble {
            trouble.draft = Some(draft);
        }
    }

    /// Says why the last attempt failed, which may be of a request since changed.
    pub fn fail_attempt(&mut self, said: String) {
        let asked = self.tried.take();
        self.trouble = Some(Trouble {
            asked,
            draft: None,
            said,
        });
    }

    pub fn clear_problem(&mut self) {
        self.trouble = None;
    }

    /// What did not work, for as long as the first step still asks the same: a changed request,
    /// key or sign-in has not been refused yet. A refused Add also lasts only as long as what was
    /// to be added.
    pub fn problem(&self) -> Option<&str> {
        self.trouble
            .as_ref()
            .filter(|trouble| trouble.asked == self.form)
            .filter(|trouble| {
                trouble
                    .draft
                    .as_deref()
                    .is_none_or(|refused| self.draft.as_ref() == Some(refused))
            })
            .map(|trouble| trouble.said.as_str())
    }

    /// What keeps the last step's button from working or made it fail, said above it. A symbol's
    /// own problem is said at its field.
    fn wrong_at_the_buttons(&self) -> Vec<String> {
        if self.step != Step::Series {
            return Vec::new();
        }
        let Some(draft) = &self.draft else {
            return Vec::new();
        };
        draft
            .problems()
            .iter()
            .filter(|problem| !matches!(problem, Problem::Code { .. } | Problem::CodeTaken { .. }))
            .map(words::problem)
            .chain(self.problem().map(str::to_owned))
            .collect()
    }

    /// Whether a source is being changed. Asked of what the sheet was opened for, not of the draft,
    /// which there is none of until the first answer is in.
    fn editing(&self) -> bool {
        self.from
            .as_ref()
            .is_some_and(|from| from.editing.is_some())
    }

    /// Whether the draft is of what the first step now says: a request changed since it was
    /// tested has to be tested again.
    fn tested(&self) -> bool {
        let Some(draft) = &self.draft else {
            return false;
        };
        match &self.form {
            None => true,
            Some(form) => form
                .settings()
                .is_ok_and(|asked| asked.describes(&draft.connector)),
        }
    }
}

enum Outcome {
    Stay,
    Close,
}

pub(crate) fn show(ctx: &egui::Context, sheet: &mut Option<Sheet>) -> Vec<SheetEvent> {
    let Some(open) = sheet.as_mut() else {
        return Vec::new();
    };
    let screen = ctx.content_rect().size();
    let width = WIDTH.min(screen.x - 40.0);
    let height = HEIGHT.min(screen.y - 150.0).max(240.0);
    let mut events = Vec::new();
    let (outcome, escaped) =
        sheet::show_escapable(ctx, Id::unique("data-source-sheet"), width, |ui| {
            ui.add_space(18.0);
            let editing = open.editing();
            let first = match &open.form {
                None => tr!("1  File"),
                Some(Form::Database(_)) => tr!("1  Query"),
                Some(form) if form.is_stream() => tr!("1  Stream"),
                Some(Form::Web(_)) => tr!("1  Request"),
            };
            sheet::inset(ui, |ui| header(ui, open.step, editing, first));
            ui.add_space(14.0);
            // What the messages take comes off the form, so the sheet stays in the window.
            let wrong = open.wrong_at_the_buttons();
            let height = height - pinned_height(ui, &wrong);
            let mut area = egui::ScrollArea::vertical()
                .id_salt(("data-source-step", open.step as u8))
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, false]);
            if open.shown.replace(open.step) != Some(open.step) {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                sheet::inset(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    match open.step {
                        Step::File => match open.form {
                            None => file_step(ui, open, &mut events),
                            Some(Form::Web(_)) => request::step(ui, open, &mut events),
                            Some(Form::Database(_)) => database::step(ui, open, &mut events),
                        },
                        Step::Columns => columns_step(ui, open),
                        Step::Series => series_step(ui, open),
                    }
                    ui.add_space(8.0);
                });
            });
            pinned(ui, &wrong);
            footer(ui, open, &mut events)
        });
    if matches!(outcome, Outcome::Close) || escaped {
        *sheet = None;
    }
    events
}

fn header(ui: &mut egui::Ui, step: Step, editing: bool, first: &str) {
    let title = if editing {
        tr!("Edit the data source")
    } else {
        tr!("Add a data source")
    };
    ui.label(kit::text(
        title,
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        for (this, label) in [
            (Step::File, first),
            (Step::Columns, tr!("2  Columns")),
            (Step::Series, tr!("3  Symbols")),
        ] {
            let (weight, color) = if this == step {
                (SEMIBOLD, theme::text_primary())
            } else {
                (REGULAR, theme::text_tertiary())
            };
            ui.label(kit::text(label, size::SUBHEADLINE, weight, color));
        }
    });
}

fn footer(ui: &mut egui::Ui, open: &mut Sheet, events: &mut Vec<SheetEvent>) -> Outcome {
    let mut outcome = Outcome::Stay;
    let step = open.step;
    let ready = open.tested();
    let addable = open
        .draft
        .as_ref()
        .is_some_and(|draft| draft.problems().is_empty());
    let mut next = None;
    sheet::footer_split(
        ui,
        |ui| {
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                outcome = Outcome::Close;
            }
        },
        |ui| {
            // Right to left: the way on first.
            match step {
                Step::File => {
                    if kit::sheet_button(ui, tr!("Continue"), true, ready).clicked() {
                        next = Some(Step::Columns);
                    }
                }
                Step::Columns => {
                    if kit::sheet_button(ui, tr!("Continue"), true, ready).clicked() {
                        next = Some(Step::Series);
                    }
                    if kit::sheet_button(ui, tr!("Back"), false, true).clicked() {
                        next = Some(Step::File);
                    }
                }
                Step::Series => {
                    let label = if open.editing() {
                        tr!("Save")
                    } else {
                        tr!("Add")
                    };
                    if kit::sheet_button(ui, label, true, addable).clicked()
                        && let Some(draft) = &open.draft
                    {
                        events.push(SheetEvent::Add(Box::new(draft.clone())));
                    }
                    if kit::sheet_button(ui, tr!("Back"), false, true).clicked() {
                        next = Some(Step::Columns);
                    }
                }
            }
        },
    );
    if let Some(next) = next {
        open.step = next;
        open.clear_problem();
    }
    outcome
}

/// A labelled field that keeps its own spacing to itself: the rows after it keep theirs.
fn text_field(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    title: &str,
    hint: Option<&str>,
    prompt: &str,
    value: &mut String,
) -> egui::Response {
    ui.scope(|ui| kit::field(ui, id_salt, title, hint, prompt, value, false))
        .inner
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn file_step(ui: &mut egui::Ui, open: &mut Sheet, events: &mut Vec<SheetEvent>) {
    note(
        ui,
        tr!(
            "CSV, JSON, JSON Lines and Parquet files. The file stays where it is and is only read."
        ),
    );
    ui.horizontal(|ui| {
        if kit::push_button(ui, Some(Icon::Folder), tr!("Choose file…"), !open.looking).clicked()
        {
            events.push(SheetEvent::ChooseFile);
        }
        let editing = open.editing();
        if !editing
            && kit::push_button(ui, None, tr!("Use a saved setup…"), !open.looking).clicked()
        {
            events.push(SheetEvent::ChooseSetup);
        }
        if open.looking {
            ui.add(kit::loading::LoadingIndicator::new().size(14.0));
        }
    });
    if open
        .from
        .as_ref()
        .is_some_and(|from| from.editing.is_none())
    {
        note(
            ui,
            tr!("The columns and symbols come from the saved setup."),
        );
    }
    let response = text_field(
        ui,
        "data-source-path",
        tr!("Or type its path"),
        None,
        "/Users/…/prices.csv",
        &mut open.path,
    );
    let entered = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    ui.add_space(8.0);
    if kit::push_button(
        ui,
        None,
        tr!("Read the file"),
        !open.looking && !open.path.trim().is_empty(),
    )
    .clicked()
        || entered
    {
        events.push(SheetEvent::ReadPath(Box::from(open.path.trim())));
    }
    ui.add_space(8.0);
    if let Some(problem) = open.problem() {
        status_message(ui, problem, true);
    }
    if let Some(draft) = &open.draft {
        found(ui, draft);
    }
}

/// What was found: how the data is written, and its first rows.
fn found(ui: &mut egui::Ui, draft: &Draft) {
    note(
        ui,
        &format!(
            "{} · {}",
            words::format(draft.connector.format()),
            tr_n!(
                draft.columns.len() as u64,
                "{count} column",
                "{count} columns"
            )
        ),
    );
    card(ui, |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("data-source-file")
            .show(ui, |ui| {
                egui::Grid::new("data-source-file-rows")
                    .spacing(Vec2::new(18.0, 5.0))
                    .show(ui, |ui| {
                        for column in &draft.columns {
                            cell(ui, column, true);
                        }
                        ui.end_row();
                        for values in draft.rows.iter().take(SHOWN) {
                            for value in values {
                                cell(ui, value, false);
                            }
                            ui.end_row();
                        }
                    });
            });
    });
}

fn cell(ui: &mut egui::Ui, text: &str, heading: bool) {
    let (weight, color) = if heading {
        (SEMIBOLD, theme::text_secondary())
    } else {
        (REGULAR, theme::text_primary())
    };
    // A long value would push every other column out of sight.
    let cut: String = text.chars().take(28).collect();
    let cut = if cut.len() < text.len() {
        format!("{cut}…")
    } else {
        cut
    };
    ui.label(kit::text(cut, size::SUBHEADLINE, weight, color));
}

/// A pull-down of `options` showing `current`; the one picked this frame.
fn pick<T: Clone + PartialEq>(
    ui: &mut egui::Ui,
    options: &[(T, String)],
    current: &T,
) -> Option<T> {
    let labels: Vec<String> = options.iter().map(|(_, label)| label.clone()).collect();
    let selected = options
        .iter()
        .position(|(value, _)| value == current)
        .unwrap_or(usize::MAX);
    kit::menu_picker(ui, 200.0, &labels, selected, true).map(|index| options[index].0.clone())
}

fn column_options(columns: &[String], optional: bool) -> Vec<(Option<String>, String)> {
    let none = optional.then(|| (None, tr!("None").to_owned()));
    none.into_iter()
        .chain(
            columns
                .iter()
                .map(|column| (Some(column.clone()), column.clone())),
        )
        .collect()
}

fn columns_step(ui: &mut egui::Ui, open: &mut Sheet) {
    let Some(draft) = open.draft.as_mut() else {
        return;
    };
    card(ui, |ui| {
        place_row(ui, draft);
        row(ui, tr!("The data is"), |ui| {
            let kinds = [
                DataKind::Candles,
                DataKind::Trades,
                DataKind::Ticks,
                DataKind::Quotes,
                DataKind::Values,
            ]
            .map(|kind| (kind, words::kind(kind).to_owned()));
            if let Some(kind) = pick(ui, &kinds, &draft.kind) {
                draft.kind = kind;
            }
        });
        kit::divider(ui);
        time_rows(ui, draft);
    });
    card(ui, |ui| value_rows(ui, draft));
    if advanced_toggle(ui, &mut open.advanced) {
        card(ui, |ui| advanced_rows(ui, draft));
    }
    preview(ui, draft);
}

/// The button that shows and hides what most files do not need; whether to show it.
fn advanced_toggle(ui: &mut egui::Ui, open: &mut bool) -> bool {
    let label = if *open {
        tr!("Hide advanced options")
    } else {
        tr!("Advanced options")
    };
    if kit::push_button(ui, None, label, true).clicked() {
        *open = !*open;
    }
    *open
}

fn metadata_fields(ui: &mut egui::Ui, draft: &mut Draft) {
    text_field(
        ui,
        "data-source-description",
        tr!("Description"),
        None,
        "",
        &mut draft.description,
    );
    row(ui, tr!("Category"), |ui| {
        let classes = [
            Classification::Price,
            Classification::Index,
            Classification::Rate,
            Classification::Volume,
            Classification::Sentiment,
            Classification::Economic,
            Classification::OnChain,
            Classification::Portfolio,
            Classification::Other,
        ]
        .map(|class| (class, words::class(class).to_owned()));
        if let Some(class) = pick(ui, &classes, &draft.class) {
            draft.class = class;
        }
    });
    row(ui, tr!("Trading hours"), |ui| {
        let calendars = [
            SessionCalendar::Continuous,
            SessionCalendar::UsEquities,
            SessionCalendar::Forex,
            SessionCalendar::Futures,
        ]
        .map(|calendar| (calendar, words::calendar(calendar).to_owned()));
        if let Some(calendar) = pick(ui, &calendars, &draft.calendar) {
            draft.calendar = calendar;
        }
    });
    text_field(
        ui,
        "data-source-tick",
        tr!("Smallest price step"),
        None,
        "0.01",
        &mut draft.min_tick,
    );
    text_field(
        ui,
        "data-source-every",
        tr!("New data expected every (minutes)"),
        Some(tr!(
            "The series is marked stale when updates stop. Leave empty for none."
        )),
        "",
        &mut draft.every_minutes,
    );
    text_field(
        ui,
        "data-source-keep",
        tr!("Keep data for (days)"),
        Some(tr!(
            "Older data is removed. Leave empty to keep everything."
        )),
        "",
        &mut draft.keep_days,
    );
    text_field(
        ui,
        "data-source-currency",
        tr!("Currency"),
        Some(tr!("For values that are money, such as USD.")),
        "",
        &mut draft.currency,
    );
    text_field(
        ui,
        "data-source-unit",
        tr!("Unit"),
        Some(tr!("For values that are not money, such as % or BTC.")),
        "",
        &mut draft.unit,
    );
    text_field(
        ui,
        "data-source-decimals",
        tr!("Decimal places"),
        Some(tr!(
            "Leave empty to follow the smallest price step, or the size of each value without one."
        )),
        "",
        &mut draft.decimals,
    );
    text_field(
        ui,
        "data-source-days",
        tr!("Days start at midnight in"),
        None,
        "UTC",
        &mut draft.days_zone,
    );
}

/// Which of a document's lists holds the data, where it has several.
fn place_row(ui: &mut egui::Ui, draft: &mut Draft) {
    let (places, read) = draft.row_places();
    if places.is_empty() {
        return;
    }
    let choices: Vec<(usize, String)> = places
        .iter()
        .enumerate()
        .map(|(index, pointer)| {
            let name = match pointer.strip_prefix('/') {
                Some(path) => path.to_owned(),
                None => tr!("The top level").to_owned(),
            };
            (index, name)
        })
        .collect();
    row(ui, tr!("Rows are in"), |ui| {
        if let Some(place) = pick(ui, &choices, &read) {
            draft.read_rows_from(place);
        }
    });
    kit::divider(ui);
}

fn time_rows(ui: &mut egui::Ui, draft: &mut Draft) {
    row(ui, tr!("Time column"), |ui| {
        let options = column_options(&draft.columns, false);
        if let Some(column) = pick(ui, &options, &draft.time) {
            draft.time = column;
        }
    });
    row(ui, tr!("Written as"), |ui| {
        let pattern = match &draft.time_format {
            TimeFormat::Pattern { pattern } => pattern.clone(),
            _ => "%d/%m/%Y %H:%M".to_owned(),
        };
        let formats = [
            TimeFormat::Iso8601,
            TimeFormat::UnixSeconds,
            TimeFormat::UnixMillis,
            TimeFormat::UnixMicros,
            TimeFormat::UnixNanos,
            TimeFormat::Pattern { pattern },
        ]
        .map(|format| {
            let label = words::time_format(&format).to_owned();
            (format, label)
        });
        if let Some(format) = pick(ui, &formats, &draft.time_format) {
            draft.time_format = format;
        }
    });
    if let TimeFormat::Pattern { pattern } = &mut draft.time_format {
        text_field(
            ui,
            "data-source-pattern",
            tr!("Pattern"),
            Some(tr!(
                "%Y year, %m month, %d day, %H hour, %M minute, %S second"
            )),
            "%d/%m/%Y %H:%M",
            pattern,
        );
    }
    if draft.ambiguous_dates {
        note(
            ui,
            tr!("These dates also read day first. Month first was assumed: check the preview."),
        );
    }
    text_field(
        ui,
        "data-source-zone",
        tr!("Time zone of the data"),
        Some(tr!("Used for times that name no zone of their own.")),
        "UTC",
        &mut draft.time_zone,
    );
    if draft.kind == DataKind::Candles {
        row(ui, tr!("Length of one candle"), |ui| {
            let mut lengths: Vec<Timeframe> = [
                Timeframe::SECOND_1,
                Timeframe::MINUTE_1,
                Timeframe::MINUTE_5,
                Timeframe::MINUTE_15,
                Timeframe::MINUTE_30,
                Timeframe::HOUR_1,
                Timeframe::HOUR_4,
                Timeframe::DAY_1,
                Timeframe::WEEK_1,
                Timeframe::MONTH_1,
                Timeframe::MONTH_3,
                Timeframe::YEAR_1,
            ]
            .to_vec();
            if let Some(found) = draft.resolution
                && !lengths.contains(&found)
            {
                lengths.insert(0, found);
            }
            let options: Vec<(Option<Timeframe>, String)> = lengths
                .into_iter()
                .map(|length| (Some(length), length.label()))
                .collect();
            if let Some(length) = pick(ui, &options, &draft.resolution) {
                draft.resolution = length;
            }
        });
        row(ui, tr!("Times are when candles closed"), |ui| {
            kit::switch(
                ui,
                &mut draft.time_is_close,
                tr!("Times are when candles closed"),
            );
        });
    }
}

fn value_rows(ui: &mut egui::Ui, draft: &mut Draft) {
    if draft.kind == DataKind::Values {
        note(
            ui,
            tr!("Columns to import. The first is what a chart shows."),
        );
        let columns: Vec<String> = draft
            .columns
            .iter()
            .filter(|column| Some(*column) != draft.time.as_ref())
            .cloned()
            .collect();
        for column in columns {
            let mut chosen = draft.fields.iter().any(|(_, held)| *held == column);
            row(ui, &column, |ui| {
                if kit::switch(ui, &mut chosen, &column).clicked() {
                    draft.toggle_field(&column);
                }
            });
        }
        return;
    }
    for &(role, required) in Role::of(draft.kind) {
        row(ui, words::role(role), |ui| {
            let options = column_options(&draft.columns, !required);
            let current = draft.column(role).map(str::to_owned);
            if let Some(column) = pick(ui, &options, &current) {
                draft.set_column(role, column);
            }
        });
    }
}

fn advanced_rows(ui: &mut egui::Ui, draft: &mut Draft) {
    row(ui, tr!("Column naming the series"), |ui| {
        let options = column_options(&draft.columns, true);
        if let Some(column) = pick(ui, &options, &draft.symbol_column) {
            draft.symbol_column = column;
            draft.name_series();
        }
    });
    if draft.kind == DataKind::Trades {
        row(ui, tr!("Trade id column"), |ui| {
            let options = column_options(&draft.columns, true);
            if let Some(column) = pick(ui, &options, &draft.key) {
                draft.key = column;
            }
        });
    }
    if draft.kind == DataKind::Values {
        row(ui, tr!("Publication time column"), |ui| {
            let options = column_options(&draft.columns, true);
            if let Some(column) = pick(ui, &options, &draft.published) {
                draft.published = column;
            }
        });
        if draft.published.is_none() {
            text_field(
                ui,
                "data-source-lag",
                tr!("Published days after the date"),
                Some(tr!(
                    "For figures released late. Charts and backtests see them only from then."
                )),
                "0",
                &mut draft.lag_days,
            );
        }
    }
    row(ui, tr!("Decimal comma"), |ui| {
        kit::switch(ui, &mut draft.decimal_comma, tr!("Decimal comma"));
    });
    text_field(
        ui,
        "data-source-scale",
        tr!("Multiply prices by"),
        Some(tr!("0.01 for prices written in cents.")),
        "1",
        &mut draft.scale,
    );
}

/// What the first rows read as, which shows a wrong column or format at once.
fn preview(ui: &mut egui::Ui, draft: &Draft) {
    let Some(read) = draft.preview(draft.rows.len()) else {
        return;
    };
    let good = read.iter().filter(|row| row.is_ok()).count();
    ui.label(kit::text(
        tr!(
            "{good} of {total} sample rows read",
            good = good,
            total = read.len()
        ),
        size::SUBHEADLINE,
        SEMIBOLD,
        theme::text_primary(),
    ));
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 5.0;
        let rows = read.iter().filter_map(|row| row.as_ref().ok()).take(SHOWN);
        detail::lines(ui, "data-source-preview", rows);
        if let Some((number, error)) = read
            .iter()
            .enumerate()
            .find_map(|(index, row)| Some((index + 1, row.as_ref().err()?)))
        {
            status_message(
                ui,
                &tr!(
                    "Row {number}: {error}",
                    number = number,
                    error = words::row(error)
                ),
                true,
            );
        }
    });
}

fn series_step(ui: &mut egui::Ui, open: &mut Sheet) {
    let Some(draft) = open.draft.as_mut() else {
        return;
    };
    let problems = draft.problems();
    for (index, series) in draft.series.iter_mut().enumerate() {
        card(ui, |ui| {
            if let Some(in_file) = &series.in_file {
                note(ui, &tr!("{name} in the data", name = in_file));
            }
            if series.fixed {
                row(ui, tr!("Symbol"), |ui| {
                    note(ui, &format!("CUSTOM:{}", series.code));
                });
            } else {
                text_field(
                    ui,
                    ("data-source-code", index),
                    tr!("Symbol"),
                    Some(&tr!(
                        "Appears as CUSTOM:{code}. It cannot be changed later.",
                        code = series.code.to_ascii_uppercase()
                    )),
                    "MY_SERIES",
                    &mut series.code,
                );
            }
            text_field(
                ui,
                ("data-source-name", index),
                tr!("Name"),
                None,
                &series.code,
                &mut series.name,
            );
            let wrong = problems.iter().find(|problem| {
                matches!(problem, Problem::Code { index: at, .. } | Problem::CodeTaken { index: at } if *at == index)
            });
            if let Some(problem) = wrong {
                status_message(ui, &words::problem(problem), true);
            }
        });
    }
    if let Connector::File { watch, .. } = &mut draft.connector {
        card(ui, |ui| {
            row(ui, tr!("Follow changes to the file"), |ui| {
                kit::switch(ui, watch, tr!("Follow changes to the file"));
            });
        });
    }
    if advanced_toggle(ui, &mut open.advanced) {
        card(ui, |ui| metadata_fields(ui, draft));
    }
    if let Some(from) = &open.from
        && let Some(source) = &from.editing
        && draft.rereads(source, &from.setup)
    {
        let text = match draft.connector {
            Connector::File { .. } => tr!(
                "Saving reads the file again from scratch: what was imported before is replaced."
            ),
            Connector::Rest { .. } | Connector::Database { .. } => {
                tr!("Saving asks for everything again: what was received before is replaced.")
            }
            Connector::Stream { .. } | Connector::Push { .. } => {
                tr!("Saving starts over: what was received before is removed.")
            }
        };
        note(ui, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_data::mapping::{Mapping, ValueColumns};
    use degenview_data::source::Connector;

    #[test]
    fn a_source_being_changed_says_so_before_anything_is_asked() {
        let source = SourceDefinition {
            id: "web-1".to_owned(),
            name: "Rates".to_owned(),
            enabled: true,
            connector: Connector::Push {
                token_sha256: String::new(),
                register: false,
                delete: false,
            },
            mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
            aliases: Default::default(),
        };
        let from = |editing| From {
            setup: Setup::of(&source, &[]),
            reuse: Reuse::Edit,
            editing,
        };
        assert!(Sheet::reusing(from(Some(source.clone())), String::new()).editing());
        assert!(!Sheet::reusing(from(None), String::new()).editing());
        assert!(!Sheet::default().editing());
    }

    fn type_key(sheet: &mut Sheet, key: &str) {
        let Some(Form::Web(form)) = &mut sheet.form else {
            panic!("a web sheet");
        };
        key.clone_into(&mut form.secret.0);
    }

    #[test]
    fn a_failure_is_said_of_the_request_that_was_tried_only() {
        let mut sheet = Sheet::web();
        sheet.try_now();
        sheet.fail_attempt("refused".to_owned());
        assert_eq!(sheet.problem(), Some("refused"));

        type_key(&mut sheet, "another");
        assert_eq!(sheet.problem(), None);

        // Changed while the answer was on its way.
        sheet.try_now();
        type_key(&mut sheet, "a third");
        sheet.fail_attempt("refused".to_owned());
        assert_eq!(sheet.problem(), None);
    }
}
