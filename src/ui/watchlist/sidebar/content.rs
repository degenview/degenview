//! The sidebar's rows, with drag reorder and its insertion line, and the empty state.

use super::menus::{instrument_menu, menu_width, section_menu, submenu_width};
use super::{
    Drag, WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState, centered_message,
};
use crate::ui::kit::focus::keys_reach;

use crate::i18n::tr;
use crate::model::watchlist;
use crate::model::watchlist::layout::Row;
use crate::model::watchlist::{Watchlist, WatchlistInstrument, WatchlistSection, WatchlistSortKey};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use crate::ui::watchlist::rows::{self, RowStyle};
use crate::ui::watchlist::style::{self, LEADING_INSET, TRAILING_INSET};
use eframe::egui::{self, Id, Pos2, Rect, Sense, Stroke, Vec2};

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

    // Order on screen is the stored order only in Manual with no filter.
    let derived_order =
        list.display.sort.key != WatchlistSortKey::Manual || state.filter.is_active();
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
                        section_menus(ui, state, list, section, &response, actions);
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
                        if more_button(ui, state, input, list, item, &response, actions) {
                            state.select_entry(item.id);
                            actions.push(WatchlistAction::Open(item.clone()));
                        }
                        instrument_menus(ui, state, input, list, item, &response, actions);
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

            // The bare arrows walk the symbol rows that are drawn — a filter, a collapsed
            // section or another list hides the rest — and stop at the first and last; a held
            // modifier leaves them to the editor's line chords, and a drawing selected on a
            // chart takes them for its nudge. A move is the person's own pick, so the Enter
            // below opens the row they land on. It runs inside the scroll area, where the row
            // it lands on can be scrolled into view.
            if keys_reach(ui)
                && !state.filter_blurred
                && !input.arrows_nudge_a_drawing
                && let Some(down) = ui.input(|input| {
                    input.events.iter().find_map(|event| {
                        let egui::Event::Key {
                            key,
                            pressed: true,
                            modifiers,
                            ..
                        } = event
                        else {
                            return None;
                        };
                        if *modifiers != egui::Modifiers::NONE {
                            return None;
                        }
                        match key {
                            egui::Key::ArrowDown => Some(true),
                            egui::Key::ArrowUp => Some(false),
                            _ => None,
                        }
                    })
                })
            {
                let symbols: Vec<usize> = rows
                    .iter()
                    .enumerate()
                    .filter_map(|(index, row)| match row {
                        Row::Instrument { .. } => Some(index),
                        _ => None,
                    })
                    .collect();
                let current = symbols
                    .iter()
                    .position(|&index| rows[index].entry_id() == state.selected_entry);
                let next = match (current, down) {
                    (Some(position), true) => (position + 1).min(symbols.len().saturating_sub(1)),
                    (Some(position), false) => position.saturating_sub(1),
                    (None, true) => 0,
                    (None, false) => symbols.len().saturating_sub(1),
                };
                if current != Some(next)
                    && let Some(&index) = symbols.get(next)
                    && let Row::Instrument { item, .. } = &rows[index]
                {
                    state.select_entry(item.id);
                    ui.scroll_to_rect(rects[index], None);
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
        }
        if drop_requested {
            if let Some(destination) = destination {
                let source = drag.index;
                let dragged_is_symbol = matches!(rows.get(source), Some(Row::Instrument { .. }));
                if derived_order && dragged_is_symbol {
                    if let Some(mv) =
                        watchlist::layout::resolve_section_move(rows, &[source], destination)
                    {
                        actions.push(WatchlistAction::MoveToSectionByDrop { list: list.id, mv });
                    }
                } else if let Some(mv) =
                    watchlist::layout::resolve_move(rows, &[source], destination)
                {
                    actions.push(WatchlistAction::Move { list: list.id, mv });
                }
            }
            state.drag = None;
        }
    }
    row_keys(ui, state, list, rows, actions);
}

/// A section heading's click, which folds it, and its right-click menu.
pub(super) fn section_menus(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    list: &Watchlist,
    section: &WatchlistSection,
    response: &egui::Response,
    actions: &mut Vec<WatchlistAction>,
) {
    if response.clicked() {
        actions.push(WatchlistAction::SetSectionCollapsed {
            list: list.id,
            section: section.id,
            collapsed: !section.is_collapsed,
        });
    }
    let width = submenu_width(ui, response);
    kit::context_popup(response).width(width).show(|ui| {
        section_menu(
            ui,
            state,
            list,
            section.id,
            &section.title,
            section.is_collapsed,
            actions,
        );
    });
}

/// The right-click menu of a market's row or tile.
pub(super) fn instrument_menus(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    item: &WatchlistInstrument,
    response: &egui::Response,
    actions: &mut Vec<WatchlistAction>,
) {
    let width = menu_width(ui, response);
    kit::context_popup(response)
        .width(width)
        .show(|ui| instrument_menu(ui, state, input, list, item, actions));
}

/// The "…" over a hovered row's right end. Returns whether the click was the row's own.
fn more_button(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    item: &WatchlistInstrument,
    response: &egui::Response,
    actions: &mut Vec<WatchlistAction>,
) -> bool {
    let more_rect = Rect::from_center_size(
        Pos2::new(
            response.rect.right() - TRAILING_INSET - 11.0,
            // Beside the values, which a row's extended line goes under.
            response.rect.top() + rows::row_height(&list.display) / 2.0,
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
    let popup = kit::menu_popup(&more).width(menu_width(ui, &more));
    let open = popup.is_open();
    if response.hovered() || more.hovered() || open {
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
    popup.show(|ui| instrument_menu(ui, state, input, list, item, actions));
    response.clicked() && !more.clicked()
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
