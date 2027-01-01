//! The sidebar's rows, with drag reorder and its insertion line, and the empty state.

use super::command::Command;
use super::menus::{fold, instrument_menu, menu_width, section_menu, submenu_width};
use super::{
    Drag, WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState, centered_message,
};
use crate::ui::kit::focus::keys_reach;

use crate::i18n::tr;
use crate::model::watchlist;
use crate::model::watchlist::layout::Row;
use crate::model::watchlist::{
    EntryId, Watchlist, WatchlistInstrument, WatchlistSection, WatchlistSortKey,
};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::watchlist::rows::{self, RowStyle};
use crate::ui::watchlist::style::{self, LEADING_INSET, TRAILING_INSET};
use eframe::egui::{self, Id, Pos2, Rect, Sense, Stroke, Vec2};

/// Whether the rows on screen are in the order the list is stored in. Where they are not, a symbol
/// can only be dropped into another section, never at a place in it.
#[derive(Clone, Copy, PartialEq)]
enum Order {
    Stored,
    Derived,
}

impl WatchlistSidebarState {
    fn order(&self, list: &Watchlist) -> Order {
        if list.display.sort.key == WatchlistSortKey::Manual && !self.filter.is_active() {
            Order::Stored
        } else {
            Order::Derived
        }
    }
}

pub(super) fn content(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    rows: &[Row],
    actions: &mut Vec<WatchlistAction>,
) {
    if let Some(key) = rows::column_header(ui, &list.display) {
        let sort = list.display.sort.after_clicking(key);
        actions.push(WatchlistAction::SetSort {
            list: list.id,
            sort,
        });
    }

    let mut rects: Vec<Rect> = Vec::with_capacity(rows.len());
    let mut drop_requested = false;
    let mut drag_started = None;
    // A hairline parts two symbol rows unless either is lit (selected or hovered), so a lit
    // row's rounded fill never sits against a line.
    let mut previous_symbol_unlit = false;

    style::scroll_bars(ui);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (index, row) in rows.iter().enumerate() {
                let dragged = state.drag.as_ref().is_some_and(|drag| drag.index == index);
                let mut symbol_unlit = false;
                let response = match row {
                    Row::Section { section, count } => {
                        let response = rows::section_row(ui, section, *count, index == 0, dragged);
                        let picked = section_commands(ui, list, section, &response);
                        state.carry_out(picked, actions);
                        response
                    }
                    Row::Instrument { item, .. } => {
                        let selected = state.selected_entry == Some(item.id);
                        let style = RowStyle {
                            display: &list.display,
                            flags: input.flags,
                            quote: input.quote,
                            trend: input.trends.get(&item.instrument.key()),
                            selected,
                            dragged,
                            divider: previous_symbol_unlit,
                        };
                        let response = rows::instrument_row(ui, item, &style);
                        symbol_unlit = !selected && !response.hovered();
                        let picked = instrument_commands(ui, input, list, item, &response);
                        state.carry_out(picked, actions);
                        response
                    }
                    Row::EmptySection { .. } => rows::empty_section_row(ui),
                };
                previous_symbol_unlit = symbol_unlit;
                rects.push(response.rect);

                if row.entry_id().is_some() {
                    if response.drag_started() {
                        drag_started = Some(index);
                    }
                    if response.drag_stopped() {
                        drop_requested = true;
                    }
                }
            }
        });

    if let Some(index) = drag_started {
        state.drag = Some(Drag { index });
    }
    if let Some(drag) = &state.drag {
        let pointer = ui.input(|input| input.pointer.latest_pos());
        let destination = pointer.map(|pointer| insertion_index(&rects, pointer.y));
        if let Some(destination) = destination {
            paint_insertion_line(ui, &rects, destination);
            if drop_requested {
                let order = state.order(list);
                actions.extend(dropped(list.id, rows, order, drag.index, destination));
            }
        }
        if drop_requested {
            state.drag = None;
        }
    }
    row_keys(ui, state, list, rows, actions);
}

/// What puts the row at `source` before the one at `destination`. Nothing when it would not move.
fn dropped(
    list: EntryId,
    rows: &[Row],
    order: Order,
    source: usize,
    destination: usize,
) -> Option<WatchlistAction> {
    let is_symbol = matches!(rows.get(source), Some(Row::Instrument { .. }));
    if order == Order::Derived && is_symbol {
        let mv = watchlist::layout::resolve_section_move(rows, &[source], destination)?;
        Some(WatchlistAction::MoveToSectionByDrop { list, mv })
    } else {
        let mv = watchlist::layout::resolve_move(rows, &[source], destination)?;
        Some(WatchlistAction::Move { list, mv })
    }
}

/// What was picked on a section's heading: a click folds it, and a right click has its menu.
pub(super) fn section_commands(
    ui: &mut egui::Ui,
    list: &Watchlist,
    section: &WatchlistSection,
    response: &egui::Response,
) -> Option<Command> {
    let folded = response.clicked().then(|| fold(list, section));
    let width = submenu_width(ui, response);
    let mut picked = None;
    kit::context_popup(response)
        .width(width)
        .show(|ui| picked = section_menu(ui, list, section));
    folded.or(picked)
}

/// What was picked on a market's row: a click opens it, and its "…" and a right click have its
/// menu.
fn instrument_commands(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    item: &WatchlistInstrument,
    response: &egui::Response,
) -> Option<Command> {
    let more = more_button(ui, list, item, response);
    let mut picked = None;
    kit::menu_popup(&more)
        .width(menu_width(ui, &more))
        .show(|ui| picked = instrument_menu(ui, input, list, item));
    let opened = response.clicked() && !more.clicked();
    picked
        .or(opened.then(|| Command::OpenRow(item.clone())))
        .or(context_menu(ui, input, list, item, response))
}

/// The right-click menu of a market's row or tile.
pub(super) fn context_menu(
    ui: &mut egui::Ui,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    item: &WatchlistInstrument,
    response: &egui::Response,
) -> Option<Command> {
    let width = menu_width(ui, response);
    let mut picked = None;
    kit::context_popup(response)
        .width(width)
        .show(|ui| picked = instrument_menu(ui, input, list, item));
    picked
}

/// The "…" over the right end of a row that is hovered or whose menu is open.
fn more_button(
    ui: &egui::Ui,
    list: &Watchlist,
    item: &WatchlistInstrument,
    row: &egui::Response,
) -> egui::Response {
    let more_rect = Rect::from_center_size(
        Pos2::new(
            row.rect.right() - TRAILING_INSET - 11.0,
            // Beside the values, which a row's extended line goes under.
            row.rect.top() + rows::row_height(&list.display) / 2.0,
        ),
        Vec2::splat(22.0),
    );
    let more = ui.interact(
        more_rect,
        Id::unique(("watchlist-row-more", item.id)),
        Sense::click(),
    );
    let more =
        crate::ui::accessibility::label(more, tr!("Actions for {name}", name = item.shown_name()));
    let open = kit::menu_popup(&more).is_open();
    if row.hovered() || more.hovered() || open {
        // Opaque, so the row's own trailing text does not show through.
        ui.painter().rect_filled(more_rect, 6.0, theme::chrome());
        if open || more.is_pointer_button_down_on() {
            ui.painter().rect_filled(more_rect, 6.0, theme::ink(26));
        } else if more.hovered() {
            ui.painter().rect_filled(more_rect, 6.0, theme::ink(14));
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(more_rect.center(), Vec2::splat(13.0)),
            Icon::Ellipsis,
            theme::text_secondary(),
        );
    }
    more
}

/// Enter opens and Delete removes the picked market. Only one the person picked and that is drawn
/// takes them, and not on the frame the filter box lets go of focus (its Enter confirms the
/// filter, not a row).
pub(super) fn row_keys(
    ui: &egui::Ui,
    state: &mut WatchlistSidebarState,
    list: &Watchlist,
    rows: &[Row],
    actions: &mut Vec<WatchlistAction>,
) {
    if keys_reach(ui)
        && state.keys_armed
        && !state.filter_blurred
        && let Some(item) = state.selected_entry.and_then(|id| {
            rows.iter().find_map(|row| match row {
                Row::Instrument { item, .. } if item.id == id => Some(item),
                _ => None,
            })
        })
    {
        if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            actions.push(WatchlistAction::Open(item.clone()));
        }
        if ui.input(|input| {
            input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace)
        }) {
            actions.push(WatchlistAction::RemoveEntry {
                list: list.id,
                entry: item.id,
            });
            state.selected_entry = None;
        }
    }
}

/// The row boundary the pointer is nearest to: before the first row whose middle is
/// below it, or the end.
pub(super) fn insertion_index(rects: &[Rect], pointer_y: f32) -> usize {
    rects
        .iter()
        .position(|rect| rect.center().y > pointer_y)
        .unwrap_or(rects.len())
}

fn paint_insertion_line(ui: &egui::Ui, rects: &[Rect], destination: usize) {
    let Some(first) = rects.first() else {
        return;
    };
    let y = match rects.get(destination) {
        Some(rect) => rect.top(),
        None => rects.last().map_or(first.top(), |rect| rect.bottom()),
    };
    let painter = ui.painter();
    let (left, right) = (first.left() + LEADING_INSET, first.right() - TRAILING_INSET);
    painter.line_segment(
        [Pos2::new(left, y), Pos2::new(right, y)],
        Stroke::new(2.0, theme::accent()),
    );
    painter.circle_filled(Pos2::new(left, y), 3.0, theme::accent());
}

pub(super) fn empty_state(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    list: &Watchlist,
    actions: &mut Vec<WatchlistAction>,
) {
    if state.filter.is_active() {
        centered_message(
            ui,
            Icon::Magnifier,
            tr!("No Matches"),
            &tr!("Nothing in {name} matches this filter.", name = list.name),
        );
        ui.vertical_centered(|ui| {
            if ui.button(tr!("Clear Filter")).clicked() {
                state.clear_filter();
            }
        });
    } else {
        centered_message(
            ui,
            Icon::Star,
            tr!("No Symbols"),
            tr!("Add a stock, crypto, or prediction-market item to follow it here."),
        );
        ui.vertical_centered(|ui| {
            if ui.button(tr!("Add Symbol")).clicked() {
                actions.push(WatchlistAction::AddSymbol {
                    list: Some(list.id),
                });
            }
        });
    }
}
