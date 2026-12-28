//! The watchlist panel: header (list selector, add, filter, options), column header,
//! rows with native-feeling drag reorder, and the prompts around them.
//!
//! A pure view. It reads the lists, flags and quotes it is handed and returns
//! `WatchlistAction`s; the workspace applies them to the store. Which list a window
//! shows, its filter and its highlighted row live in `WatchlistSidebarState`.

use crate::i18n::tr;
use crate::model::custom::Draft;
use crate::model::watchlist;
use crate::model::watchlist::layout::{Filter, Flags, Row};
use crate::model::watchlist::quote::WatchlistQuote;
use crate::model::watchlist::text::{self, ImportReport};
use crate::model::watchlist::{
    EntryId, Watchlist, WatchlistColumn, WatchlistDisplaySettings, WatchlistError, WatchlistFlag,
    WatchlistInstrument, WatchlistNotice, WatchlistSort, WatchlistSymbolDisplay,
};
use crate::service::system::file_dialog;
use crate::service::work_queue::Pending;
use crate::ui::fundamentals::financials::Place;
use crate::ui::fundamentals::summary::SummaryState;
use crate::ui::icons::{self, Icon};
use crate::ui::settings::data_sources::sheet::{self, Sheet, SheetEvent};
use crate::ui::theme;
use crate::ui::watchlist::style;
use content::content;
use degenview_data::detect::detect;
use degenview_data::source::Connector;
use degenview_fundamentals::{Day, Snapshot};
use degenview_market_core::InstrumentId;
use degenview_market_core::market::trend::{DayVolume, Trend};
use eframe::egui::{self, Align, Rect, RichText, Sense, Stroke, Vec2};
use header::{filter_field, header};
use modals::modals;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

mod content;
mod detail;
mod header;
mod menus;
mod modals;

/// What the workspace should do on the sidebar's behalf.
#[derive(Clone, Debug, PartialEq)]
pub enum WatchlistAction {
    // Charts.
    /// Open in the tab's focused chart.
    Open(WatchlistInstrument),
    AddChart(WatchlistInstrument),
    OpenInNewTab(WatchlistInstrument),
    /// The "+" button: the host shows its Add Symbol sheet for the current list.
    AddSymbol {
        list: Option<EntryId>,
    },
    CreateAlert(WatchlistInstrument),
    /// A button under the detail card's fundamentals.
    OpenFinancials {
        instrument: InstrumentId,
        place: Place,
    },
    /// The button that sets up the SEC contact address.
    OpenSecSettings,
    // Lists.
    CreateList {
        name: String,
        /// Seed the new list with this market ("New Watchlist…" from a membership menu).
        with: Option<WatchlistInstrument>,
    },
    RenameList {
        id: EntryId,
        name: String,
    },
    DuplicateList {
        id: EntryId,
        name: String,
    },
    DeleteList(EntryId),
    // Contents.
    AddToList {
        list: EntryId,
        item: WatchlistInstrument,
    },
    RemoveFromList {
        list: EntryId,
        instrument: InstrumentId,
    },
    RemoveEntry {
        list: EntryId,
        entry: EntryId,
    },
    MoveToSection {
        list: EntryId,
        entry: EntryId,
        section: Option<EntryId>,
    },
    Move {
        list: EntryId,
        mv: watchlist::layout::Move,
    },
    MoveToSectionByDrop {
        list: EntryId,
        mv: watchlist::layout::SectionMove,
    },
    AddSection {
        list: EntryId,
        title: String,
    },
    RenameSection {
        list: EntryId,
        section: EntryId,
        title: String,
    },
    DeleteSection {
        list: EntryId,
        section: EntryId,
    },
    SetSectionCollapsed {
        list: EntryId,
        section: EntryId,
        collapsed: bool,
    },
    // Display.
    SetSort {
        list: EntryId,
        sort: WatchlistSort,
    },
    SetColumn {
        list: EntryId,
        column: WatchlistColumn,
        visible: bool,
    },
    SetShowsDescription {
        list: EntryId,
        shows: bool,
    },
    SetShowsChart {
        list: EntryId,
        shows: bool,
    },
    SetSymbolDisplay {
        list: EntryId,
        display: WatchlistSymbolDisplay,
    },
    SetFlag {
        instrument: InstrumentId,
        flag: Option<WatchlistFlag>,
    },
    // Exchange.
    Import {
        list: EntryId,
        text: String,
    },
    BeginImport,
    /// "Open File…" in the import sheet: the host owns the open dialog and hands the job back
    /// through [`WatchlistSidebarState::read_import_file`].
    ChooseImportFile,
    /// "Export to File…": the host owns the save dialog.
    Export {
        list: EntryId,
    },
    /// Import a local data source from a file: open the shared import sheet for the current list.
    ImportLocalSource {
        list: Option<EntryId>,
        add_to_favorites: bool,
    },
    /// The import sheet finished: add the drafted custom source to the catalog, then optionally to
    /// Favorites.
    ImportSource {
        draft: Box<Draft>,
        list: Option<EntryId>,
        add_to_favorites: bool,
    },
    CopyText(String),
    DismissError,
}

pub struct WatchlistSidebarInput<'a> {
    pub lists: &'a [Watchlist],
    pub flags: &'a Flags,
    pub quote: &'a dyn Fn(&InstrumentId) -> Option<WatchlistQuote>,
    /// Each market's last month of closes, by `InstrumentId::key()`, for the row charts.
    pub trends: &'a HashMap<String, Trend>,
    /// The market the tab's focused chart shows; the matching row is highlighted.
    pub focused_market: Option<&'a InstrumentId>,
    /// The saved lists couldn't be read, so changes are off.
    pub load_failed: bool,
    pub error: Option<&'a WatchlistNotice>,
    /// What the last import did, shown in the import sheet.
    pub import_report: Option<&'a ImportReport>,
    /// What is known about a market that is a stock, asking for it to be refreshed; `None` for
    /// any other market. Asked only for the market the detail card shows.
    pub fundamentals: &'a dyn Fn(&InstrumentId) -> Option<Snapshot>,
    /// The date in New York.
    pub today: Day,
    /// The market's newest daily volume and its average, once read.
    pub volume: &'a dyn Fn(&InstrumentId) -> Option<DayVolume>,
}

#[derive(Clone, Debug)]
enum PromptKind {
    NewList,
    RenameList(EntryId),
    CopyList(EntryId),
    NewSection(EntryId),
    RenameSection { list: EntryId, section: EntryId },
    NewListWith(Box<WatchlistInstrument>),
}

impl PromptKind {
    fn title(&self) -> &'static str {
        match self {
            Self::NewList | Self::NewListWith(_) => tr!("New Watchlist"),
            Self::RenameList(_) => tr!("Rename Watchlist"),
            Self::CopyList(_) => tr!("Make a Copy"),
            Self::NewSection(_) => tr!("New Section"),
            Self::RenameSection { .. } => tr!("Rename Section"),
        }
    }

    fn message(&self) -> String {
        match self {
            Self::NewList => tr!("Name the new watchlist.").to_owned(),
            Self::NewListWith(item) => {
                tr!(
                    "Name the new watchlist. {name} will be added to it.",
                    name = item.shown_name()
                )
            }
            Self::RenameList(_) => tr!("Enter a new name.").to_owned(),
            Self::CopyList(_) => tr!("Name the copy.").to_owned(),
            Self::NewSection(_) => tr!("Sections group symbols under a heading.").to_owned(),
            Self::RenameSection { .. } => tr!("Enter a new name.").to_owned(),
        }
    }

    fn confirm(&self) -> &'static str {
        match self {
            Self::NewList | Self::NewListWith(_) => tr!("Create"),
            Self::RenameList(_) | Self::RenameSection { .. } => tr!("Rename"),
            Self::CopyList(_) => tr!("Copy"),
            Self::NewSection(_) => tr!("Create"),
        }
    }
}

struct Drag {
    /// Index into the rows as shown.
    index: usize,
}

pub struct WatchlistSidebarState {
    selected_list: Option<EntryId>,
    pub filter: Filter,
    pub filter_visible: bool,
    focus_filter: bool,
    pub selected_entry: Option<EntryId>,
    /// Whether Enter and Delete act on the selected row. Only the person's own pick arms it: a
    /// row lit because the focused chart shows that market is not theirs to remove, or the key
    /// that deletes a drawing would also drop the symbol from its list. A press outside the
    /// sidebar takes it back.
    keys_armed: bool,
    prompt: Option<PromptKind>,
    prompt_text: String,
    confirm_delete: bool,
    import_text: Option<String>,
    import_picker: Option<Pending<Result<Option<String>, String>>>,
    import_error: Option<String>,
    /// A local-data import sheet opened from the header, while it is open.
    import_sheet: Option<Sheet>,
    /// The list (and whether to add to Favorites) the open import sheet belongs to.
    importing: Option<(Option<EntryId>, bool)>,
    shows_detail: bool,
    /// The fundamentals under the detail card.
    summary: SummaryState,
    /// The market the detail card drew this frame, for the volume feed.
    detail_demand: Option<InstrumentId>,
    drag: Option<Drag>,
    synced_focus: Option<String>,
    synced_list: Option<EntryId>,
    /// Markets of the rows drawn this frame, for the quote feed.
    demand: Vec<InstrumentId>,
    /// The filter box gave up focus this frame, so its Enter must not reach the rows.
    /// The list drawn this frame shows the month's chart, so `demand` also wants closes.
    demands_trends: bool,
    filter_blurred: bool,
}

impl Default for WatchlistSidebarState {
    fn default() -> Self {
        Self {
            selected_list: None,
            filter: Filter::default(),
            filter_visible: false,
            focus_filter: false,
            selected_entry: None,
            keys_armed: false,
            prompt: None,
            prompt_text: String::new(),
            confirm_delete: false,
            import_text: None,
            import_picker: None,
            import_error: None,
            import_sheet: None,
            importing: None,
            shows_detail: Self::default_shows_detail(),
            summary: SummaryState::default(),
            detail_demand: None,
            drag: None,
            synced_focus: None,
            synced_list: None,
            demand: Vec::new(),
            demands_trends: false,
            filter_blurred: false,
        }
    }
}

impl WatchlistSidebarState {
    /// The detail card stays visible until the user hides it.
    pub(crate) const fn default_shows_detail() -> bool {
        true
    }

    /// The import sheet's file being chosen and read, as the host started it for
    /// [`WatchlistAction::ChooseImportFile`]; its text fills the sheet when it arrives.
    pub fn read_import_file(&mut self, job: Pending<Result<Option<String>, String>>) {
        self.import_picker = Some(job);
    }

    /// The header asked to import a local source: remember the list and whether to add it to
    /// Favorites, so the import sheet knows what to fill in when it finishes.
    pub fn set_importing(&mut self, list: Option<EntryId>, add_to_favorites: bool) {
        self.importing = Some((list, add_to_favorites));
    }

    pub fn minimum_width(&self, lists: &[Watchlist]) -> f32 {
        match self.shown_list(lists) {
            Some(list) => style::minimum_panel_width(&list.display),
            None => style::minimum_panel_width(&WatchlistDisplaySettings::default()),
        }
    }

    /// Whether the detail card under the watchlist rows is shown.
    pub fn shows_detail(&self) -> bool {
        self.shows_detail
    }

    /// Sets whether the detail card under the watchlist rows is shown.
    pub fn set_shows_detail(&mut self, shows: bool) {
        self.shows_detail = shows;
    }

    pub fn selected_list_id(&self) -> Option<EntryId> {
        self.selected_list
    }

    /// Restores the tab's saved pick, whether or not its list is here yet.
    pub fn restore_selected_list(&mut self, id: Option<EntryId>) {
        self.selected_list = id;
    }

    /// Selects a row the person picked, so that Enter and Delete act on it.
    pub fn select_entry(&mut self, id: EntryId) {
        self.selected_entry = Some(id);
        self.keys_armed = true;
    }

    /// Takes the keys back from the rows when a press lands outside `panel`: the person is
    /// working somewhere else, and Delete there is not for a symbol.
    fn disarm_keys_outside(&mut self, ui: &egui::Ui, panel: Rect) {
        let pressed_elsewhere = ui.input(|input| {
            input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pos| !panel.contains(pos))
        });
        if pressed_elsewhere {
            self.keys_armed = false;
        }
    }

    pub fn select_list(&mut self, id: EntryId) {
        self.selected_list = Some(id);
    }

    /// Opens the "name your watchlist" prompt seeded with a market, for a membership
    /// menu's "New Watchlist…" elsewhere in the app.
    pub fn prompt_new_list_with(&mut self, item: WatchlistInstrument) {
        self.prompt_text.clear();
        self.prompt = Some(PromptKind::NewListWith(Box::new(item)));
    }

    fn open_prompt(&mut self, kind: PromptKind, text: String) {
        self.prompt_text = text;
        self.prompt = Some(kind);
    }

    fn clear_filter(&mut self) {
        self.filter = Filter::default();
    }

    /// The list this window shows: its pick if it exists, else Favorites, else the first. The
    /// pick itself stays as chosen, so a list that is unreadable or not yet synced comes back.
    pub fn shown_list<'a>(&self, lists: &'a [Watchlist]) -> Option<&'a Watchlist> {
        self.selected_list
            .and_then(|id| lists.iter().find(|list| list.id == id))
            .or_else(|| lists.iter().find(|list| list.is_favorites))
            .or_else(|| lists.first())
    }

    /// The markets whose quotes the rows drawn last frame need: nothing for a hidden row,
    /// a collapsed section, a filtered-out row or a portfolio card.
    pub fn quote_demand(&self) -> &[InstrumentId] {
        &self.demand
    }

    /// The market whose daily candles the detail card drawn last frame needs, for its volume.
    pub fn detail_demand(&self) -> Option<&InstrumentId> {
        self.detail_demand.as_ref()
    }

    /// Markets whose month of closes the rows drawn this frame chart; none when the chart is off.
    pub fn trend_demand(&self) -> &[InstrumentId] {
        if self.demands_trends {
            &self.demand
        } else {
            &[]
        }
    }

    /// The market the person's highlighted row names, once drawn: what a socket that follows the
    /// focused row streams, and nothing for an unselected or filtered-out row.
    pub fn selected_instrument(&self, list: &Watchlist) -> Option<InstrumentId> {
        let id = self.selected_entry?;
        list.instruments()
            .find(|item| item.id == id)
            .map(|item| item.instrument.clone())
    }

    /// Keeps the highlight on a row that is drawn: a filter, a collapsed section or
    /// another list can hide it, and Enter/Delete and the detail card act on it.
    fn reconcile_selection(&mut self, rows: &[Row]) {
        if let Some(id) = self.selected_entry
            && !rows
                .iter()
                .any(|row| matches!(row, Row::Instrument { item, .. } if item.id == id))
        {
            self.selected_entry = None;
        }
    }

    /// The highlighted row follows the focused chart's market.
    fn sync_selection(&mut self, list: &Watchlist, focused: Option<&InstrumentId>) {
        let key = focused.map(InstrumentId::key);
        if self.synced_focus == key && self.synced_list == Some(list.id) {
            return;
        }
        self.synced_focus = key.clone();
        self.synced_list = Some(list.id);
        let followed = key.and_then(|key| {
            list.instruments()
                .find(|item| item.instrument.key() == key)
                .map(|item| item.id)
        });
        if followed != self.selected_entry {
            self.keys_armed = false;
        }
        self.selected_entry = followed;
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
) -> Vec<WatchlistAction> {
    let mut actions = Vec::new();
    if let Some(picker) = &mut state.import_picker {
        match picker.poll() {
            Some(Ok(Some(text))) => state.import_text = Some(text),
            Some(Ok(None)) => {}
            Some(Err(error)) => state.import_error = Some(error),
            None => {}
        }
        if !picker.is_pending() {
            state.import_picker = None;
        }
    }
    state.demand.clear();
    state.demands_trends = false;
    state.detail_demand = None;
    state.filter_blurred = false;
    state.disarm_keys_outside(ui, ui.max_rect());
    let list = state.shown_list(input.lists);

    header(ui, state, input, list, &mut actions);
    if state.importing.is_some() && state.import_sheet.is_none() {
        state.import_sheet = Some(Sheet::default());
    }
    if state.import_sheet.is_some() {
        for event in sheet::show(ui.ctx(), &mut state.import_sheet) {
            match event {
                SheetEvent::ChooseFile => {
                    if let Ok(Some(path)) = file_dialog::choose_csv(tr!("Choose a data file"))
                        && let Some((connector, found)) = import_look_at(&path)
                        && let Some(sheet) = &mut state.import_sheet
                    {
                        sheet.draft = Some(Draft::new(connector, found, BTreeSet::new()));
                    }
                }
                SheetEvent::ReadPath(path) => {
                    if let Some((connector, found)) = import_look_at(Path::new(path.as_ref()))
                        && let Some(sheet) = &mut state.import_sheet
                    {
                        sheet.draft = Some(Draft::new(connector, found, BTreeSet::new()));
                    }
                }
                SheetEvent::Add(draft) => {
                    let (list, add_to_favorites) = state.importing.take().unwrap_or((None, false));
                    actions.push(WatchlistAction::ImportSource {
                        draft,
                        list,
                        add_to_favorites,
                    });
                    state.import_sheet = None;
                }
                SheetEvent::ChooseSetup | SheetEvent::TestRequest | SheetEvent::ChooseDatabase => {
                    // Entry points not supported from the watchlist header.
                }
            }
        }
        // The sheet was closed by Cancel/Esc without adding: drop the pending import so it does
        // not reopen on the next frame.
        if state.import_sheet.is_none() {
            state.importing = None;
        }
    }
    if state.filter_visible {
        filter_field(ui, state);
    }
    let separator = ui.painter().clone();
    let rect = ui.available_rect_before_wrap();
    separator.line_segment(
        [rect.left_top(), rect.right_top()],
        Stroke::new(1.0, theme::border()),
    );
    ui.add_space(1.0);

    if input.load_failed {
        centered_message(
            ui,
            Icon::Triangle,
            tr!("Watchlists Unavailable"),
            &WatchlistError::PersistenceUnavailable.to_string(),
        );
    } else if let Some(list) = list {
        state.sync_selection(list, input.focused_market);
        let rows = watchlist::layout::rows(
            list,
            &state.filter,
            input.flags,
            list.display.sort,
            input.quote,
        );
        state.reconcile_selection(&rows);
        state.demands_trends = list.display.shows_chart;
        state.demand = rows
            .iter()
            .filter_map(|row| match row {
                Row::Instrument { item, .. } if item.card.is_none() => {
                    Some(item.instrument.clone())
                }
                _ => None,
            })
            .collect();
        if state.shows_detail {
            detail::show(ui, state, input, list, &mut actions);
        }
        content(ui, state, input, list, &rows, &mut actions);
    } else {
        centered_message(
            ui,
            Icon::List,
            tr!("No Watchlists"),
            tr!("Create a watchlist from the menu above."),
        );
    }

    modals(ui.ctx(), state, input, list, &mut actions);
    actions
}

/// Read a chosen or typed file and turn it into the connector + detection the shared sheet needs.
fn import_look_at(
    path: &std::path::Path,
) -> Option<(Connector, degenview_data::detect::Detection)> {
    let text = file_dialog::read_text_up_to(path, text::MAX_IMPORT_BYTES).ok()?;
    let found = detect(&text.into_bytes(), true).ok()?;
    let connector = Connector::File {
        path: path.to_string_lossy().into_owned(),
        format: found.format.clone(),
        watch: false,
    };
    Some((connector, found))
}

fn centered_message(ui: &mut egui::Ui, icon: Icon, title: &str, detail: &str) {
    ui.add_space(((ui.available_height() - 170.0) / 2.0).max(24.0));
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
        icons::paint(ui.painter(), rect, icon, theme::text_tertiary());
        ui.add_space(12.0);
        ui.label(
            RichText::new(title)
                .strong()
                .size(16.0)
                .color(theme::text_primary()),
        );
        ui.add_space(5.0);
        ui.add_sized(
            [ui.available_width() - 36.0, 0.0],
            egui::Label::new(
                RichText::new(detail)
                    .size(12.0)
                    .color(ui.visuals().weak_text_color()),
            )
            .wrap()
            .halign(Align::Center),
        );
    });
}

#[cfg(test)]
mod tests;
