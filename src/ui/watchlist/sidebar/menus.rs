//! The sidebar's menus: their widths and rows, and the menus of a section and of a market. Each
//! returns what was picked in it.

use super::command::Command;
use super::modals::PromptKind;
use super::{WatchlistAction, WatchlistSidebarInput};

use crate::i18n::{tr, tr_c};
use crate::model::watchlist::{
    Watchlist, WatchlistColumn, WatchlistFlag, WatchlistInstrument, WatchlistSection,
    WatchlistSortKey,
};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MenuRow};
use crate::ui::watchlist::style;
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{self, Color32, Rect};

/// The header "…" menu and the row menus, and their submenus. Measured against their rows by
/// `menu_widths_fit_their_rows`, which fails if either drifts too narrow or wide. (The list menu
/// is sized from its list names when it opens.)
///
/// The bundled UI font (Inter) sets the width, the same on every platform: the rows need 195.4 and
/// 187.8, so these are a point or so over.
pub(super) const MENU_WIDTH: f32 = 196.0;
pub(super) const SUBMENU_WIDTH: f32 = 189.0;
/// What the menu frame's margins take from its width.
pub(super) const MENU_FRAME: f32 = 10.0;

/// The width of the options and row menus: `MENU_WIDTH` (measured in English) or what their rows
/// need in the language in use, whichever is more. Inside a menu's body.
pub(super) fn menu_width_now(ui: &egui::Ui) -> f32 {
    let labels = [
        tr!("Add Section…"),
        tr!("Sort By"),
        tr_c!("watchlist columns", "Columns"),
        tr!("Symbol Display"),
        tr!("Filter by Flag"),
        tr!("Show Details"),
        tr!("Import Symbols…"),
        tr!("Export to File…"),
        tr!("Copy as Text"),
        tr!("Open in Focused Chart"),
        tr!("Add as New Chart"),
        tr!("Open in New Tab"),
        tr!("Move to Section"),
        tr!("Set Flag"),
        tr!("Add to Watchlist"),
        tr!("Create Price Alert…"),
        tr!("Copy Symbol"),
        tr!("Copy Qualified Symbol"),
        tr!("Remove from Watchlist"),
    ];
    fitted(ui, &labels, MENU_WIDTH)
}

/// The width of the submenus and the section menu, as `menu_width_now`.
pub(super) fn submenu_width_now(ui: &egui::Ui) -> f32 {
    let mut labels = vec![
        tr!("Expand Section"),
        tr!("Collapse Section"),
        tr!("Rename Section…"),
        tr!("Add Section…"),
        tr!("Delete Section"),
        tr!("Show Symbol Subtitle"),
        tr!("Show 1M Chart"),
        tr!("Descending"),
        tr!("No Section"),
        tr!("Clear Flag"),
        tr!("New Watchlist…"),
    ];
    labels.extend(WatchlistColumn::ALL.map(WatchlistColumn::accessibility_title));
    labels.extend(WatchlistSortKey::ALL.map(WatchlistSortKey::title));
    labels.extend(WatchlistFlag::ALL.map(WatchlistFlag::title));
    fitted(ui, &labels, SUBMENU_WIDTH)
}

/// `menu_width_now` for a popup's builder, which runs every frame: the rows are measured only
/// once `trigger` has opened the menu (or is about to).
pub(super) fn menu_width(ui: &egui::Ui, trigger: &egui::Response) -> f32 {
    if opens(ui, trigger) {
        menu_width_now(ui)
    } else {
        MENU_WIDTH
    }
}

/// `submenu_width_now` for a popup's builder; see `menu_width`.
pub(super) fn submenu_width(ui: &egui::Ui, trigger: &egui::Response) -> f32 {
    if opens(ui, trigger) {
        submenu_width_now(ui)
    } else {
        SUBMENU_WIDTH
    }
}

fn opens(ui: &egui::Ui, trigger: &egui::Response) -> bool {
    trigger.clicked()
        || trigger.secondary_clicked()
        || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(trigger))
}

fn fitted(ui: &egui::Ui, labels: &[&str], floor: f32) -> f32 {
    let rows: Vec<(&str, Option<&str>)> = labels.iter().map(|label| (*label, None)).collect();
    floor.max(kit::menu_width_for_rows(ui, &rows, 0.0))
}

/// A plain row. A click on it closes the menu and returns true.
pub(super) fn item(ui: &mut egui::Ui, icon: Icon, label: &str) -> bool {
    let row = MenuRow {
        icon: Some(icon),
        ..MenuRow::new(label)
    };
    pick(ui, row)
}

/// A row that ends the visit: a click on it closes the menu and returns true.
pub(super) fn pick(ui: &mut egui::Ui, row: MenuRow) -> bool {
    let enabled = row.enabled;
    let clicked = kit::menu_row(ui, row).clicked() && enabled;
    if clicked {
        ui.close();
    }
    clicked
}

/// A row with a check while `on`.
pub(super) fn check(label: &str, on: bool) -> MenuRow<'_> {
    MenuRow {
        checked: on,
        ..MenuRow::new(label)
    }
}

/// A row that opens a menu of its own; returns what was picked in that.
pub(super) fn submenu(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    width: f32,
    content: impl FnOnce(&mut egui::Ui) -> Option<Command>,
) -> Option<Command> {
    let row = MenuRow {
        icon: Some(icon),
        ..MenuRow::new(label)
    };
    let mut picked = None;
    kit::menu_submenu(ui, row, width, |ui| picked = content(ui));
    picked
}

/// The flags, with their swatches in the icons' place, and under them the row `none`, which is
/// live while one is `current`. Returns the flag picked, or `Some(None)` for that last row.
pub(super) fn flag_rows(
    ui: &mut egui::Ui,
    current: Option<WatchlistFlag>,
    none: &str,
) -> Option<Option<WatchlistFlag>> {
    let mut picked = None;
    for flag in WatchlistFlag::ALL {
        let row = MenuRow {
            glyph: Some(&|painter: &egui::Painter, rect: Rect, _: Color32| {
                style::paint_swatch(painter, rect, flag);
            }),
            current: current == Some(flag),
            ..MenuRow::new(flag.title())
        };
        if pick(ui, row) {
            picked = Some(Some(flag));
        }
    }
    kit::menu_separator(ui);
    let row = MenuRow {
        icon: Some(Icon::Xmark),
        enabled: current.is_some(),
        ..MenuRow::new(none)
    };
    if pick(ui, row) {
        picked = Some(None);
    }
    picked
}

fn destructive(label: &str) -> MenuRow<'_> {
    MenuRow {
        icon: Some(Icon::Trash),
        destructive: true,
        ..MenuRow::new(label)
    }
}

pub(super) fn section_menu(
    ui: &mut egui::Ui,
    list: &Watchlist,
    section: &WatchlistSection,
) -> Option<Command> {
    kit::menu_scope(ui, submenu_width_now(ui) - MENU_FRAME);
    let mut picked = None;
    let (icon, label) = if section.is_collapsed {
        (Icon::ChevronDown, tr!("Expand Section"))
    } else {
        (Icon::ChevronUp, tr!("Collapse Section"))
    };
    if item(ui, icon, label) {
        picked = Some(fold(list, section));
    }
    if item(ui, Icon::Pencil, tr!("Rename Section…")) {
        picked = Some(Command::name_from(
            PromptKind::RenameSection {
                list: list.id,
                section: section.id,
            },
            section.title.clone(),
        ));
    }
    if item(ui, Icon::Plus, tr!("Add Section…")) {
        picked = Some(Command::name(PromptKind::NewSection(list.id)));
    }
    kit::menu_separator(ui);
    if pick(ui, destructive(tr!("Delete Section"))) {
        let deleted = WatchlistAction::DeleteSection {
            list: list.id,
            section: section.id,
        };
        picked = Some(Command::Ask(deleted));
    }
    picked
}

/// Folds an open section and opens a folded one.
pub(super) fn fold(list: &Watchlist, section: &WatchlistSection) -> Command {
    Command::Ask(WatchlistAction::SetSectionCollapsed {
        list: list.id,
        section: section.id,
        collapsed: !section.is_collapsed,
    })
}

/// The actions for one market, used by its context menu.
pub(super) fn instrument_menu(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    market: &WatchlistInstrument,
) -> Option<Command> {
    let width = menu_width_now(ui);
    let narrow = submenu_width_now(ui);
    kit::menu_scope(ui, width - MENU_FRAME);
    let mut picked = open_rows(ui, market);
    kit::menu_separator(ui);
    picked = picked.or(membership_rows(ui, input, market, narrow));
    if list.sections().next().is_some() {
        picked = picked.or(submenu(
            ui,
            Icon::Layers,
            tr!("Move to Section"),
            narrow,
            |ui| sections(ui, list, market),
        ));
    }
    picked = picked.or(submenu(ui, Icon::Tag, tr!("Set Flag"), narrow, |ui| {
        let current = input.flags.get(&market.instrument.key()).copied();
        let flag = flag_rows(ui, current, tr!("Clear Flag"))?;
        // Picking the flag it has takes it off.
        let flag = flag.filter(|flag| current != Some(*flag));
        let instrument = market.instrument.clone();
        Some(Command::Ask(WatchlistAction::SetFlag { instrument, flag }))
    }));
    let source = market.instrument.source;
    if !source.is_prediction_market()
        && source != DataSource::CoinMarketCap
        && item(ui, Icon::Bell, tr!("Create Price Alert…"))
    {
        picked = Some(Command::Ask(WatchlistAction::CreateAlert(market.clone())));
    }
    kit::menu_separator(ui);
    picked = picked.or(copy_rows(ui, market));
    kit::menu_separator(ui);
    if pick(ui, destructive(tr!("Remove from Watchlist"))) {
        let removed = WatchlistAction::RemoveEntry {
            list: list.id,
            entry: market.id,
        };
        picked = Some(Command::Ask(removed));
    }
    picked
}

fn open_rows(ui: &mut egui::Ui, market: &WatchlistInstrument) -> Option<Command> {
    let mut picked = None;
    if item(ui, Icon::ChartLine, tr!("Open in Focused Chart")) {
        picked = Some(WatchlistAction::Open(market.clone()));
    }
    if item(ui, Icon::Plus, tr!("Add as New Chart")) {
        picked = Some(WatchlistAction::AddChart(market.clone()));
    }
    if item(ui, Icon::ArrowUpRightSquare, tr!("Open in New Tab")) {
        picked = Some(WatchlistAction::OpenInNewTab(market.clone()));
    }
    picked.map(Command::Ask)
}

fn copy_rows(ui: &mut egui::Ui, market: &WatchlistInstrument) -> Option<Command> {
    let InstrumentId { source, symbol } = &market.instrument;
    let mut picked = None;
    if item(ui, Icon::CopyDoc, tr!("Copy Symbol")) {
        picked = Some(symbol.clone());
    }
    if item(ui, Icon::Clipboard, tr!("Copy Qualified Symbol")) {
        picked = Some(format!("{}:{symbol}", source.watchlist_slug()));
    }
    picked.map(|text| Command::Ask(WatchlistAction::CopyText(text)))
}

/// The list's sections, with a check on the one `market` is in.
fn sections(ui: &mut egui::Ui, list: &Watchlist, market: &WatchlistInstrument) -> Option<Command> {
    let owner = list.owning_section(market.id).map(|section| section.id);
    let mut picked = None;
    if pick(ui, check(tr!("No Section"), owner.is_none())) {
        picked = Some(None);
    }
    for section in list.sections() {
        if pick(ui, check(&section.title, owner == Some(section.id))) {
            picked = Some(Some(section.id));
        }
    }
    picked.map(|section| {
        Command::Ask(WatchlistAction::MoveToSection {
            list: list.id,
            entry: market.id,
            section,
        })
    })
}

/// "Add to Watchlist": every list with a check where the market already is, then New
/// Watchlist…. Ticking a list leaves the menu open, so a market can join several in one visit.
fn membership_rows(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    market: &WatchlistInstrument,
    width: f32,
) -> Option<Command> {
    let row = MenuRow {
        icon: Some(Icon::Star),
        enabled: !input.load_failed,
        ..MenuRow::new(tr!("Add to Watchlist"))
    };
    let mut picked = None;
    let response = kit::menu_submenu(ui, row, width, |ui| {
        for list in input.lists {
            let member = list.contains(&market.instrument);
            if kit::menu_row(ui, check(&list.name, member)).clicked() {
                let list = list.id;
                picked = Some(Command::Ask(if member {
                    WatchlistAction::RemoveFromList {
                        list,
                        instrument: market.instrument.clone(),
                    }
                } else {
                    WatchlistAction::AddToList {
                        list,
                        item: market.clone(),
                    }
                }));
            }
        }
        kit::menu_separator(ui);
        if item(ui, Icon::Plus, tr!("New Watchlist…")) {
            let kind = PromptKind::NewListWith(Box::new(market.clone()));
            picked = Some(Command::name(kind));
        }
    });
    if input.load_failed {
        response.on_hover_text(tr!("Watchlists are unavailable"));
    }
    picked
}
