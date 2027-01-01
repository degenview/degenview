//! The watchlist panel: header (list selector, add, filter, options), column header,
//! rows with native-feeling drag reorder, and the prompts around them.
//!
//! A pure view. It reads the lists, flags and quotes it is handed and returns
//! `WatchlistAction`s; the workspace applies them to the store. Which list a window
//! shows, its filter and its highlighted row live in `WatchlistSidebarState`.

use crate::i18n::tr;
use crate::model::watchlist;
use crate::model::watchlist::layout::{Filter, Flags, Row};
use crate::model::watchlist::quote::WatchlistQuote;
use crate::model::watchlist::text::ImportReport;
use crate::model::watchlist::{
    EntryId, Watchlist, WatchlistColumn, WatchlistDisplaySettings, WatchlistError, WatchlistFlag,
    WatchlistInstrument, WatchlistNotice, WatchlistSort, WatchlistSymbolDisplay,
};
use crate::service::work_queue::Pending;
use crate::ui::fundamentals::financials::Place;
use crate::ui::fundamentals::summary::SummaryState;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use crate::ui::watchlist::style;
use content::{content, empty_state};
use degenview_fundamentals::{Day, Snapshot};
use degenview_market_core::InstrumentId;
use degenview_market_core::market::trend::{DayVolume, Trend};
use eframe::egui::{self, Align, RichText, Sense, Stroke, Vec2};
use header::{filter_field, header};
use heatmap::heatmap;
use modals::{Dialog, modals};
use selection::Selection;
use std::collections::HashMap;

mod command;
mod content;
mod detail;
mod header;
mod heatmap;
mod menus;
mod modals;
mod options;
mod selection;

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

#[derive(Default)]
struct Search {
    filter: Filter,
    visible: bool,
    /// The field just opened and takes the keyboard.
    takes_focus: bool,
    /// The field gave up focus this frame, so its Enter must not reach the rows.
    blurred: bool,
}

impl Search {
    fn clear(&mut self) {
        self.filter = Filter::default();
    }

    fn close(&mut self) {
        self.visible = false;
        self.clear();
    }

    fn toggle(&mut self) {
        if self.visible {
            self.close();
        } else {
            self.visible = true;
            self.takes_focus = true;
        }
    }
}

/// What was drawn this frame, for the feeds to fetch.
#[derive(Default)]
struct Demand {
    /// Markets of the rows.
    rows: Vec<InstrumentId>,
    /// The rows show the month's chart, so their markets also want closes.
    trends: bool,
    /// The market of the detail card, for its volume.
    detail: Option<InstrumentId>,
}

pub struct WatchlistSidebarState {
    selected_list: Option<EntryId>,
    selection: Selection,
    search: Search,
    /// The one dialog that is open.
    dialog: Option<Dialog>,
    shows_detail: bool,
    /// Tiles coloured by the day's move in place of the rows.
    heatmap: bool,
    /// The fundamentals under the detail card.
    summary: SummaryState,
    /// The row being dragged: its place among the rows as shown.
    dragged: Option<usize>,
    demand: Demand,
}

impl Default for WatchlistSidebarState {
    fn default() -> Self {
        Self {
            selected_list: None,
            selection: Selection::default(),
            search: Search::default(),
            dialog: None,
            shows_detail: Self::default_shows_detail(),
            heatmap: false,
            summary: SummaryState::default(),
            dragged: None,
            demand: Demand::default(),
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
        if let Some(Dialog::Import(sheet)) = &mut self.dialog {
            sheet.read(job);
        }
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

    /// Whether the list shows as a heatmap.
    pub fn shows_heatmap(&self) -> bool {
        self.heatmap
    }

    /// Sets whether the list shows as a heatmap.
    pub fn set_shows_heatmap(&mut self, shows: bool) {
        self.heatmap = shows;
        self.dragged = None;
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
        self.selection.pick(id);
    }

    pub fn select_list(&mut self, id: EntryId) {
        self.selected_list = Some(id);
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
        &self.demand.rows
    }

    /// The market whose daily candles the detail card drawn last frame needs, for its volume.
    pub fn detail_demand(&self) -> Option<&InstrumentId> {
        self.demand.detail.as_ref()
    }

    /// Markets whose month of closes the rows drawn this frame chart; none when the chart is off.
    pub fn trend_demand(&self) -> &[InstrumentId] {
        if self.demand.trends {
            &self.demand.rows
        } else {
            &[]
        }
    }

    /// The market the person's highlighted row names, once drawn: what a socket that follows the
    /// focused row streams, and nothing for an unselected or filtered-out row.
    pub fn selected_instrument(&self, list: &Watchlist) -> Option<InstrumentId> {
        let item = self.selection.item(list)?;
        Some(item.instrument.clone())
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
) -> Vec<WatchlistAction> {
    let mut actions = Vec::new();
    if let Some(Dialog::Import(sheet)) = &mut state.dialog {
        sheet.poll();
    }
    state.demand = Demand::default();
    state.search.blurred = false;
    state.selection.disarm_outside(ui, ui.max_rect());
    let list = state.shown_list(input.lists);

    header(ui, state, input, list, &mut actions);
    if state.search.visible {
        filter_field(ui, &mut state.search);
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
        state.selection.follow(list, input.focused_market);
        let rows = watchlist::layout::rows(
            list,
            &state.search.filter,
            input.flags,
            list.display.sort,
            input.quote,
        );
        state.selection.keep_to(&rows);
        state.demand.trends = list.display.shows_chart && !state.heatmap;
        state.demand.rows = rows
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
        if rows.is_empty() {
            empty_state(ui, state, list, &mut actions);
        } else if state.heatmap {
            heatmap(ui, state, input, list, &rows, &mut actions);
        } else {
            content(ui, state, input, list, &rows, &mut actions);
        }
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
