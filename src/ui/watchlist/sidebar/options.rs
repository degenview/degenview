//! The header's "…" button and its menu: how the shown list is sorted, filtered and drawn, and its
//! symbols in and out as text.

use super::command::Command;
use super::menus::{
    self, MENU_FRAME, check, flag_rows, menu_width, menu_width_now, pick, submenu_width_now,
};
use super::modals::PromptKind;
use super::{WatchlistAction, WatchlistSidebarState};

use crate::i18n::{tr, tr_c};
use crate::model::watchlist::{
    Watchlist, WatchlistColumn, WatchlistSort, WatchlistSortKey, WatchlistSymbolDisplay,
};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MenuRow};
use eframe::egui::{self, Id, Rect};

/// The button at `rect` with its menu; returns what was picked.
pub(super) fn options_button(
    ui: &mut egui::Ui,
    state: &WatchlistSidebarState,
    list: Option<&Watchlist>,
    rect: Rect,
    enabled: bool,
) -> Option<Command> {
    let response = kit::hover_button(
        ui,
        rect,
        Id::unique("watchlist-options"),
        Icon::Ellipsis,
        tr!("Watchlist options"),
        true,
        enabled,
    );
    let width = menu_width(ui, &response);
    let mut picked = None;
    kit::menu_popup(&response).width(width).show(|ui| {
        kit::menu_scope(ui, menu_width_now(ui) - MENU_FRAME);
        picked = list.and_then(|list| options(ui, state, list));
    });
    picked
}

fn options(ui: &mut egui::Ui, state: &WatchlistSidebarState, list: &Watchlist) -> Option<Command> {
    let width = submenu_width_now(ui);
    let mut picked = None;
    if menus::item(ui, Icon::Plus, tr!("Add Section…")) {
        picked = Some(Command::name(PromptKind::NewSection(list.id)));
    }
    kit::menu_separator(ui);
    picked = picked.or(menus::submenu(
        ui,
        Icon::ChevronUpDown,
        tr!("Sort By"),
        width,
        |ui| sort_rows(ui, list),
    ));
    // Tiles have no columns, and always lead with the ticker.
    if !state.heatmap {
        let columns = tr_c!("watchlist columns", "Columns");
        picked = picked.or(menus::submenu(
            ui,
            Icon::SplitColumns,
            columns,
            width,
            |ui| column_rows(ui, list),
        ));
        let names = WatchlistSymbolDisplay::ALL.map(|display| (display.title(), None));
        let names_width = kit::menu_width_for_rows(ui, &names, 0.0);
        picked = picked.or(menus::submenu(
            ui,
            Icon::TextFormat,
            tr!("Symbol Display"),
            names_width,
            |ui| symbol_display_rows(ui, list),
        ));
    }
    picked = picked.or(menus::submenu(
        ui,
        Icon::Tag,
        tr!("Filter by Flag"),
        width,
        |ui| flag_rows(ui, state.search.filter.flag, tr!("Show All")).map(Command::FilterByFlag),
    ));
    let details = MenuRow {
        icon: Some(Icon::Eye),
        current: state.shows_detail,
        ..MenuRow::new(tr!("Show Details"))
    };
    if kit::menu_row(ui, details).clicked() {
        picked = Some(Command::ToggleDetail);
    }
    kit::menu_separator(ui);
    picked.or(exchange_rows(ui, list))
}

fn sort_rows(ui: &mut egui::Ui, list: &Watchlist) -> Option<Command> {
    let current = list.display.sort;
    let manual = current.key == WatchlistSortKey::Manual;
    let mut picked = None;
    for key in WatchlistSortKey::ALL {
        if pick(ui, check(key.title(), current.key == key)) {
            picked = Some(if key == WatchlistSortKey::Manual {
                WatchlistSort::MANUAL
            } else {
                WatchlistSort {
                    key,
                    ascending: key == WatchlistSortKey::Symbol,
                }
            });
        }
    }
    kit::menu_separator(ui);
    let descending = MenuRow {
        enabled: !manual,
        ..check(tr!("Descending"), !current.ascending && !manual)
    };
    if kit::menu_row(ui, descending).clicked() {
        picked = Some(WatchlistSort {
            key: current.key,
            ascending: !current.ascending,
        });
    }
    picked.map(|sort| {
        Command::Ask(WatchlistAction::SetSort {
            list: list.id,
            sort,
        })
    })
}

/// The value columns and the parts of a row, each on or off. A tick leaves the menu open, so
/// several can be changed in one visit.
fn column_rows(ui: &mut egui::Ui, list: &Watchlist) -> Option<Command> {
    let display = &list.display;
    let list = list.id;
    let mut picked = None;
    for column in WatchlistColumn::ALL {
        let visible = display.columns.contains(&column);
        if kit::menu_row(ui, check(column.accessibility_title(), visible)).clicked() {
            picked = Some(WatchlistAction::SetColumn {
                list,
                column,
                visible: !visible,
            });
        }
    }
    kit::menu_separator(ui);
    let shown = display.shows_description;
    if kit::menu_row(ui, check(tr!("Show Symbol Subtitle"), shown)).clicked() {
        picked = Some(WatchlistAction::SetShowsDescription {
            list,
            shows: !shown,
        });
    }
    let shown = display.shows_chart;
    if kit::menu_row(ui, check(tr!("Show 1M Chart"), shown)).clicked() {
        picked = Some(WatchlistAction::SetShowsChart {
            list,
            shows: !shown,
        });
    }
    picked.map(Command::Ask)
}

fn symbol_display_rows(ui: &mut egui::Ui, list: &Watchlist) -> Option<Command> {
    let mut picked = None;
    for display in WatchlistSymbolDisplay::ALL {
        let current = list.display.symbol_display == display;
        if pick(ui, check(display.title(), current)) {
            let list = list.id;
            picked = Some(Command::Ask(WatchlistAction::SetSymbolDisplay {
                list,
                display,
            }));
        }
    }
    picked
}

/// The list's symbols in and out as text.
fn exchange_rows(ui: &mut egui::Ui, list: &Watchlist) -> Option<Command> {
    let mut picked = None;
    if menus::item(ui, Icon::Download, tr!("Import Symbols…")) {
        picked = Some(Command::Import);
    }
    if menus::item(ui, Icon::ShareUp, tr!("Export to File…")) {
        picked = Some(Command::Ask(WatchlistAction::Export { list: list.id }));
    }
    if menus::item(ui, Icon::CopyDoc, tr!("Copy as Text")) {
        let text = crate::model::watchlist::text::export(list);
        picked = Some(Command::Ask(WatchlistAction::CopyText(text)));
    }
    picked
}
