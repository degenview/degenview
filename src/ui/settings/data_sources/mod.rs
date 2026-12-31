//! Settings ▸ Custom Sources: the user's sources, what each is doing, and the sheet that adds one.
//! A pure view: it draws [`Input`] and returns [`Action`]s for `host::custom`.

mod detail;
mod kinds;
mod push;
mod sheet;
pub mod words;

#[cfg(test)]
mod gallery_tests;

pub use detail::LISTED;
pub use push::{Preset, PushSheet};
pub use sheet::{From, Sheet, Step};

use crate::i18n::{tr, tr_n};
use crate::model::custom::Draft;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, size, time_text};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::window::{card, status_message, status_message_height};
use crate::ui::theme;
use degenview_data::mapping::RowError;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    ConnectionState, Inspection, Observation, SourceStatus, SymbolDefinition,
};
use eframe::egui::{self, Id};
use kinds::Kind;

/// One source as the page shows it.
#[derive(Clone, Debug)]
pub struct SourceRow {
    pub source: SourceDefinition,
    pub series: Vec<SymbolDefinition>,
    pub status: SourceStatus,
    /// Why the last reading failed, in the user's language, where the app has words for it.
    pub refusal: Option<String>,
    /// Why a stream's history could not be read, in the user's language where it can be.
    pub history_failure: Option<String>,
    /// Rows the last reading refused.
    pub rejected: u64,
    pub observations: u64,
    /// The earliest and latest times the series describe.
    pub covers: Option<(i64, i64)>,
    /// What a push source's card shows besides.
    pub push: Option<PushRow>,
}

impl SourceRow {
    /// Whether "Read all" asks this source. A disabled one reads nothing, a push source is sent
    /// to, and a stream that is up or connecting is left alone: asking it would connect it again,
    /// and lose what it sends meanwhile.
    fn read_all_asks(&self) -> bool {
        let receiving = matches!(self.source.connector, Connector::Stream { .. })
            && (self.status.state.is_live() || self.status.state == ConnectionState::Connecting);
        self.source.enabled && self.push.is_none() && !receiving
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PushRow {
    /// Where programs send to.
    pub port: u16,
    /// What was wrong with the last request refused, and when.
    pub refused: Option<(i64, String)>,
}

/// What the view of one source shows.
#[derive(Clone, Debug, Default)]
pub struct DetailInput {
    pub name: String,
    /// The codes of its series; [`DetailView::series`] says which one this is about.
    pub codes: Vec<String>,
    pub count: u64,
    pub covers: Option<(i64, i64)>,
    pub last_arrived_ms: Option<i64>,
    /// How many of the newest observations were examined.
    pub examined: usize,
    pub inspection: Inspection,
    /// The newest observations, newest first.
    pub latest: Vec<Observation>,
    /// Rows the last reading refused, by number.
    pub refused: Vec<(u64, RowError)>,
    /// Series names the last reading skipped.
    pub unknown: Vec<String>,
    /// The source is a web API's or a stream's.
    pub web: bool,
    /// How often a stream was interrupted or skipped messages, and when last.
    pub gaps: Option<(u64, i64)>,
    /// A history is asked for to fill those.
    pub history: bool,
    /// A push source's refused requests, newest first.
    pub refused_requests: Vec<(i64, String)>,
    /// The first lines of the file or of the last answer.
    pub start: Vec<String>,
    pub now_ms: i64,
}

/// Above and below [`pinned`] messages, and between them.
const PINNED_GAP: f32 = 8.0;

/// Why a sheet's last attempt was refused, with what was asked: once that is changed, nothing has
/// been refused yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Refused<T> {
    asked: T,
    said: String,
}

impl<T: PartialEq> Refused<T> {
    pub fn new(asked: T, said: String) -> Self {
        Self { asked, said }
    }

    /// What was said, while `now` is still what was asked.
    pub fn of(&self, now: &T) -> Option<&str> {
        (self.asked == *now).then_some(self.said.as_str())
    }
}

/// What is wrong, between a sheet's scrolling form and its buttons, where it is seen without
/// scrolling.
fn pinned(ui: &mut egui::Ui, messages: &[String]) {
    if messages.is_empty() {
        return;
    }
    kit::sheet::inset(ui, |ui| {
        ui.spacing_mut().item_spacing.y = PINNED_GAP;
        ui.add_space(PINNED_GAP);
        for message in messages {
            status_message(ui, message, true);
        }
        ui.add_space(PINNED_GAP);
    });
}

/// How tall [`pinned`] is at this width, for a form to give up: messages wrap, and more so in a
/// longer language.
fn pinned_height(ui: &egui::Ui, messages: &[String]) -> f32 {
    if messages.is_empty() {
        return 0.0;
    }
    let width = ui.available_width() - 2.0 * f32::from(kit::sheet::INSET);
    let said: f32 = messages
        .iter()
        .map(|message| status_message_height(ui, message, width))
        .sum();
    said + PINNED_GAP * (messages.len() + 1) as f32
}

/// Which source is being looked into, and which of its series.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetailView {
    pub id: String,
    pub series: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub rows: Vec<SourceRow>,
    /// Filled while [`State::detail`] names a source.
    pub detail: Option<DetailInput>,
    pub now_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open the file panel and look at what is chosen.
    ChooseFile,
    /// Look at the file at a typed path.
    ReadPath(String),
    /// Ask for the SQLite file in the file panel.
    ChooseDatabase,
    /// Send the request or run the query of the sheet's form once.
    TestRequest,
    /// Choose a saved setup to read the next file with.
    ChooseSetup,
    Edit(String),
    Duplicate(String),
    ExportSetup(String),
    Add(Box<Draft>),
    SavePush(Box<PushSheet>),
    /// Open the sheet that adds a push source.
    AddPush,
    /// Add a push source for the MetaTrader 5 bridge and open the sheet that connects it.
    AddMetaTrader,
    EditPush(String),
    /// Replace a push source's token with a new one.
    NewToken(String),
    SetEnabled {
        id: String,
        enabled: bool,
    },
    ReadNow(String),
    ClearData(String),
    Remove(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Destroy {
    Data,
    Source,
    Token,
}

#[derive(Default)]
pub struct State {
    /// The add sheet, while it is open.
    pub sheet: Option<Sheet>,
    /// The sheet of a push source, while it is open.
    pub push: Option<PushSheet>,
    /// The source being looked into, in place of the list.
    pub detail: Option<DetailView>,
    /// What went wrong with the last thing asked.
    pub message: Option<StatusMessage>,
    /// Set until the page has scrolled to a new [`State::message`].
    reveal: bool,
    confirming: Option<(String, Destroy)>,
}

impl State {
    /// Shows `message` on the page, scrolling to it: what was asked may be far from where it is.
    pub fn say(&mut self, message: StatusMessage) {
        self.message = Some(message);
        self.reveal = true;
    }
}

pub fn body(ui: &mut egui::Ui, state: &mut State, input: &Input, actions: &mut Vec<Action>) {
    let mut listed = false;
    if let Some(shown) = &input.detail
        && state.detail.is_some()
    {
        detail::body(ui, state, shown);
    } else if input.rows.is_empty() {
        kinds::choices(ui, state, actions);
    } else {
        listed = true;
        // Above the cards, so that neither is scrolled to.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            read_all_button(ui, input, actions);
            add_button(ui, state, actions);
        });
        ui.add_space(10.0);
        // By the buttons it mostly answers, not under the last card.
        if state.message.is_some() {
            message(ui, state);
            ui.add_space(10.0);
        }
        for row in &input.rows {
            source_card(ui, state, row, input.now_ms, actions);
            ui.add_space(10.0);
        }
    }
    if !listed && state.message.is_some() {
        ui.add_space(10.0);
        message(ui, state);
    }
    confirm(ui.ctx(), state, input, actions);
    sheet::show(ui.ctx(), state, actions);
    push::show(ui.ctx(), state, input, actions);
}

fn message(ui: &mut egui::Ui, state: &mut State) {
    let Some(message) = &state.message else {
        return;
    };
    let shown = ui.scope(|ui| status_message(ui, &message.text(), message.is_error));
    if std::mem::take(&mut state.reveal) {
        shown.response.scroll_to_me(None);
    }
}

/// Asks every source there is something to read from, as its card's "Read now" does.
fn read_all_button(ui: &mut egui::Ui, input: &Input, actions: &mut Vec<Action>) {
    let asked = input.rows.iter().filter(|row| row.read_all_asks());
    let any = asked.clone().next().is_some();
    if kit::push_button(ui, None, tr!("Read all"), any).clicked() {
        actions.extend(asked.map(|row| Action::ReadNow(row.source.id.clone())));
    }
}

fn add_button(ui: &mut egui::Ui, state: &mut State, actions: &mut Vec<Action>) -> f32 {
    let button = kit::push_button(ui, Some(Icon::Plus), tr!("Add a source"), true);
    let offered = Kind::offered();
    let labels: Vec<&str> = offered.iter().map(|kind| kind.menu_label()).collect();
    kit::fitted_menu(ui, &button, egui::RectAlign::BOTTOM_START, &labels, |ui| {
        for &kind in &offered {
            if kit::menu_item(ui, kind.icon(), kind.menu_label(), true, false) {
                kind.start(state, actions);
                ui.close();
            }
        }
    });
    button.rect.width()
}

pub(in crate::ui) fn symbols(series: &[SymbolDefinition]) -> String {
    const SHOWN: usize = 3;
    let mut text = series
        .iter()
        .take(SHOWN)
        .map(|series| format!("CUSTOM:{}", series.code))
        .collect::<Vec<_>>()
        .join(", ");
    if series.len() > SHOWN {
        let more = series.len() - SHOWN;
        text.push_str(&format!(", +{more}"));
    }
    text
}

fn coverage(row: &SourceRow, now_ms: i64) -> String {
    let mut parts = vec![tr_n!(
        row.observations,
        "{count} observation",
        "{count} observations"
    )];
    if let Some((first, last)) = row.covers {
        let (first, last) = (time_text::date_text(first), time_text::date_text(last));
        parts.push(if first == last {
            first
        } else {
            format!("{first} – {last}")
        });
    }
    if let Some(read) = row.status.last_success_ms {
        let when = time_text::relative_time(now_ms, read);
        parts.push(match row.push {
            Some(_) => tr!("received {when}", when = when),
            None => tr!("read {when}", when = when),
        });
    }
    parts.join(" · ")
}

fn quiet(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .truncate(),
    );
}

fn source_card(
    ui: &mut egui::Ui,
    state: &mut State,
    row: &SourceRow,
    now_ms: i64,
    actions: &mut Vec<Action>,
) {
    let id = &row.source.id;
    let web = !matches!(row.source.connector, Connector::File { .. });
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.horizontal(|ui| {
            let (label, tone) = match (&row.push, row.status.state) {
                (Some(_), ConnectionState::Connected) => (tr!("Listening"), kit::Tone::Good),
                _ => words::state(&row.status, web),
            };
            let badge = kit::status_badge_size(ui, label);
            let name_width = ui.available_width() - badge.x - 12.0;
            ui.allocate_ui(egui::vec2(name_width, badge.y), |ui| {
                ui.set_min_width(name_width);
                ui.add(
                    egui::Label::new(kit::text(
                        &row.source.name,
                        size::HEADLINE,
                        SEMIBOLD,
                        theme::text_primary(),
                    ))
                    .truncate(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                kit::status_badge(ui, label, tone);
            });
        });
        match &row.push {
            Some(push) => {
                if row.series.is_empty() {
                    quiet(ui, tr!("No symbols yet: your program adds them."));
                } else {
                    quiet(ui, &symbols(&row.series));
                }
                quiet(ui, &format!("http://127.0.0.1:{}", push.port));
            }
            None => {
                quiet(ui, &symbols(&row.series));
                quiet(ui, row.source.connector.place());
            }
        }
        quiet(ui, &coverage(row, now_ms));
        let broken = matches!(
            row.status.state,
            ConnectionState::Error
                | ConnectionState::ConfigurationInvalid
                | ConnectionState::AuthenticationFailed
                | ConnectionState::RateLimited
                | ConnectionState::Reconnecting
        );
        let said = row.refusal.clone().or_else(|| row.status.detail.clone());
        if broken && let Some(said) = said {
            status_message(ui, &said, true);
        } else if let Some((at, said)) = row.push.as_ref().and_then(|push| push.refused.as_ref()) {
            status_message(
                ui,
                &tr!(
                    "A request was refused {when}: {error}",
                    when = time_text::relative_time(now_ms, *at),
                    error = said
                ),
                true,
            );
        } else if let Some(failure) = &row.history_failure {
            status_message(ui, &tr!("The history: {error}", error = failure), true);
        } else if row.rejected > 0 {
            status_message(
                ui,
                &tr_n!(
                    row.rejected,
                    "{count} row could not be read",
                    "{count} rows could not be read"
                ),
                true,
            );
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut enabled = row.source.enabled;
            if kit::switch(ui, &mut enabled, tr!("Enabled")).clicked() {
                actions.push(Action::SetEnabled {
                    id: id.clone(),
                    enabled,
                });
            }
            ui.label(kit::text(
                tr!("Enabled"),
                size::SUBHEADLINE + 1.0,
                REGULAR,
                theme::text_primary(),
            ));
            ui.add_space(8.0);
            // A push source is sent to: there is nothing to ask it for.
            if row.push.is_none() {
                let again = match row.source.connector {
                    Connector::Stream { .. } => tr!("Reconnect"),
                    _ => tr!("Read now"),
                };
                if kit::push_button(ui, None, again, row.source.enabled).clicked() {
                    actions.push(Action::ReadNow(id.clone()));
                }
            }
            if kit::push_button(ui, None, tr!("Details"), !row.series.is_empty()).clicked() {
                state.detail = Some(DetailView {
                    id: id.clone(),
                    series: 0,
                });
            }
            let more = kit::push_button(ui, Some(Icon::Ellipsis), tr!("More"), true);
            more_menu(ui, &more, state, row, actions);
        });
    });
}

/// What a source's "More" menu offers. A push source has no setup to copy and a token to renew.
#[derive(Clone, Copy)]
enum More {
    Edit,
    NewToken,
    Duplicate,
    Export,
    Clear,
    Remove,
}

fn more_menu(
    ui: &egui::Ui,
    button: &egui::Response,
    state: &mut State,
    row: &SourceRow,
    actions: &mut Vec<Action>,
) {
    let id = &row.source.id;
    let push = row.push.is_some();
    let mut rows = vec![(More::Edit, Icon::Pencil, tr!("Edit…"))];
    if push {
        rows.push((More::NewToken, Icon::Key, tr!("New token…")));
    } else {
        rows.push((More::Duplicate, Icon::CopyDoc, tr!("Duplicate…")));
        rows.push((More::Export, Icon::ArrowUpRightSquare, tr!("Export setup…")));
    }
    rows.push((More::Clear, Icon::CursorEraser, tr!("Clear data…")));
    rows.push((More::Remove, Icon::Trash, tr!("Remove…")));
    let labels: Vec<&str> = rows.iter().map(|(_, _, label)| *label).collect();
    kit::fitted_menu(ui, button, egui::RectAlign::BOTTOM_START, &labels, |ui| {
        for (what, icon, label) in rows {
            if matches!(what, More::Clear) {
                kit::menu_separator(ui);
            }
            let enabled = !matches!(what, More::Clear) || row.observations > 0;
            let destructive = matches!(what, More::Clear | More::Remove);
            if !kit::menu_item(ui, icon, label, enabled, destructive) {
                continue;
            }
            match what {
                More::Edit if push => actions.push(Action::EditPush(id.clone())),
                More::Edit => actions.push(Action::Edit(id.clone())),
                More::NewToken => state.confirming = Some((id.clone(), Destroy::Token)),
                More::Duplicate => actions.push(Action::Duplicate(id.clone())),
                More::Export => actions.push(Action::ExportSetup(id.clone())),
                More::Clear => state.confirming = Some((id.clone(), Destroy::Data)),
                More::Remove => state.confirming = Some((id.clone(), Destroy::Source)),
            }
            ui.close();
        }
    });
}

fn confirm(ctx: &egui::Context, state: &mut State, input: &Input, actions: &mut Vec<Action>) {
    let Some((id, what)) = state.confirming.clone() else {
        return;
    };
    let Some(row) = input.rows.iter().find(|row| row.source.id == id) else {
        state.confirming = None;
        return;
    };
    let name = &row.source.name;
    let (title, message, destructive) = match what {
        Destroy::Data => (
            tr!("Clear the data of {name}?", name = name),
            match &row.source.connector {
                Connector::Rest { .. } | Connector::Database { .. } if row.source.enabled => tr!(
                    "Everything received is removed and asked for again. What the server no longer gives is lost."
                ),
                Connector::Rest { .. } | Connector::Stream { .. } | Connector::Database { .. } => {
                    tr!("Everything received is removed. What the server no longer gives is lost.")
                }
                Connector::File { watch, .. } if *watch && row.source.enabled => tr!(
                    "Everything imported is removed and the file is read again. The file itself is not touched."
                ),
                Connector::File { .. } => tr!(
                    "Everything imported is removed. Charts of these symbols are empty until the file is read again. The file itself is not touched."
                ),
                Connector::Push { .. } => tr!(
                    "Everything received is removed. It comes back only if your program sends it again."
                ),
            },
            tr!("Clear data"),
        ),
        Destroy::Source => (
            tr!("Remove {name}?", name = name),
            match &row.source.connector {
                Connector::Rest { .. } | Connector::Stream { .. } | Connector::Database { .. } => {
                    tr!(
                        "Its symbols, everything received and the stored key are removed. Charts, scripts and alerts that use them stop getting data."
                    )
                }
                Connector::File { .. } => tr!(
                    "Its symbols and everything imported are removed. Charts, scripts and alerts that use them stop getting data. The file itself is not touched."
                ),
                Connector::Push { .. } => tr!(
                    "Its symbols, everything received and its token are removed. Charts, scripts and alerts that use them stop getting data."
                ),
            },
            tr!("Remove"),
        ),
        Destroy::Token => (
            tr!("Make a new token for {name}?", name = name),
            tr!("The current token stops working at once. Programs that use it need the new one."),
            tr!("New token"),
        ),
    };
    let spec = kit::Confirm {
        icon: match what {
            Destroy::Token => Icon::Key,
            Destroy::Data | Destroy::Source => Icon::Trash,
        },
        title: &title,
        message,
        destructive,
    };
    match kit::confirm(ctx, Id::unique("data-sources-confirm"), &spec) {
        Some(kit::ConfirmOutcome::Confirmed) => {
            actions.push(match what {
                Destroy::Data => Action::ClearData(id),
                Destroy::Source => Action::Remove(id),
                Destroy::Token => Action::NewToken(id),
            });
            state.confirming = None;
        }
        Some(kit::ConfirmOutcome::Cancelled) => state.confirming = None,
        None => {}
    }
}
