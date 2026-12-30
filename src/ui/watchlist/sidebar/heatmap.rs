//! The sidebar as a heatmap: the list's markets as tiles coloured by the day's move, under the
//! same section headings and in the same order as the rows.

use super::content::{instrument_menus, row_keys, section_menus};
use super::{WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::model::watchlist::layout::Row;
use crate::model::watchlist::quote::{self, WatchlistQuote};
use crate::model::watchlist::{Watchlist, WatchlistInstrument};
use crate::ui::accessibility;
use crate::ui::kit::{self, size};
use crate::ui::theme;
use crate::ui::watchlist::rows;
use crate::ui::watchlist::style::{self, LEADING_INSET, SCROLL_BAR, TRAILING_INSET};
use degenview_market_core::DataSource;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

const TILE_MIN_WIDTH: f32 = 80.0;
const TILE_HEIGHT: f32 = 48.0;
const TILE_GAP: f32 = 4.0;
const TILE_RADIUS: f32 = 6.0;
/// The day's move, in percent, at which a tile is at its strongest colour.
const FULL_MOVE: f64 = 3.0;
/// The share of the up or down colour in the faintest and in the strongest tile that moved.
const TINT: (f32, f32) = (0.22, 0.9);

pub(super) fn heatmap(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    rows: &[Row],
    actions: &mut Vec<WatchlistAction>,
) {
    style::scroll_bars(ui);
    egui::ScrollArea::vertical()
        .id_salt("watchlist-heatmap")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(TILE_GAP);
            let mut tiles = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                match row {
                    Row::Instrument { item, .. } => tiles.push(item),
                    Row::Section { section, count } => {
                        grid(ui, state, input, list, &std::mem::take(&mut tiles), actions);
                        let response = rows::section_row(ui, section, *count, index == 0, false);
                        section_menus(ui, state, list, section, &response, actions);
                    }
                    // Nothing is dragged into a section here, so an empty one is its heading.
                    Row::EmptySection { .. } => {}
                }
            }
            grid(ui, state, input, list, &tiles, actions);
        });
    row_keys(ui, state, list, rows, actions);
}

/// How many tiles fit side by side in `width`: at least one.
fn columns(width: f32) -> usize {
    (((width + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP)).floor() as usize).max(1)
}

/// The tiles of one section, in as many lines as they need.
fn grid(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    items: &[&WatchlistInstrument],
    actions: &mut Vec<WatchlistAction>,
) {
    if items.is_empty() {
        return;
    }
    let available = ui.available_width();
    let width = available - LEADING_INSET - (TRAILING_INSET - SCROLL_BAR).max(TILE_GAP);
    let columns = columns(width);
    let tile_width = (width - TILE_GAP * (columns - 1) as f32) / columns as f32;
    let lines = items.len().div_ceil(columns);
    let height = lines as f32 * (TILE_HEIGHT + TILE_GAP);
    let (area, _) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());
    for (index, item) in items.iter().enumerate() {
        let at = Pos2::new(
            area.left() + LEADING_INSET + (index % columns) as f32 * (tile_width + TILE_GAP),
            area.top() + (index / columns) as f32 * (TILE_HEIGHT + TILE_GAP),
        );
        let rect = Rect::from_min_size(at, Vec2::new(tile_width, TILE_HEIGHT));
        let response = tile(ui, state, input, item, rect);
        if response.clicked() {
            state.select_entry(item.id);
            actions.push(WatchlistAction::Open((*item).clone()));
        }
        instrument_menus(ui, state, input, list, item, &response, actions);
    }
}

/// The move a tile is coloured by, in percent. A probability moves in points, as its text says.
fn heat(quote: Option<&WatchlistQuote>, source: DataSource) -> Option<f64> {
    let shown = quote?.shown();
    if source.is_prediction_market() {
        shown.change.map(|change| change * 100.0)
    } else {
        shown.change_percent
    }
}

fn fill(heat: Option<f64>) -> Color32 {
    let base = theme::chrome();
    match heat {
        Some(heat) if heat != 0.0 => {
            let strength = (heat.abs() / FULL_MOVE).min(1.0) as f32;
            let tint = if heat > 0.0 {
                theme::up()
            } else {
                theme::down()
            };
            base.lerp_to_gamma(tint, TINT.0 + (TINT.1 - TINT.0) * strength)
        }
        _ => base.lerp_to_gamma(theme::text_primary(), 0.07),
    }
}

fn tile(
    ui: &mut egui::Ui,
    state: &WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    item: &WatchlistInstrument,
    rect: Rect,
) -> egui::Response {
    let response = ui.interact(
        rect,
        egui::Id::unique(("watchlist-tile", item.id)),
        Sense::click(),
    );
    // A portfolio card has no price.
    let quote = (input.quote)(&item.instrument).filter(|_| item.card.is_none());
    let quote = quote.as_ref();
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let source = item.instrument.source;
    let dimmed = quote.is_some_and(|quote| quote.last.is_some() && !quote.freshness.is_current());
    let alpha = if dimmed { 0.6 } else { 1.0 };
    let fill = fill(heat(quote, source));
    let ink = theme::text_on(fill).gamma_multiply(alpha);
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, TILE_RADIUS, fill.gamma_multiply(alpha));
    if state.selected_entry == Some(item.id) {
        painter.rect_stroke(
            rect,
            TILE_RADIUS,
            Stroke::new(2.0, theme::text_primary()),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        painter.rect_stroke(
            rect,
            TILE_RADIUS,
            Stroke::new(1.0, theme::ink(90)),
            StrokeKind::Inside,
        );
    }
    if let Some(flag) = input.flags.get(&item.instrument.key()) {
        style::paint_flag(&painter, rect.left(), rect.center().y, *flag);
    }

    let room = rect.width() - 16.0;
    let name = kit::galley(
        ui,
        &rows::ticker_name(item),
        size::BODY,
        kit::SEMIBOLD,
        ink,
        room,
    );
    let warning = quote
        .filter(|quote| quote.last.is_none())
        .and_then(|quote| quote.note.as_deref());
    let moved = match warning {
        Some(_) => "⚠".to_owned(),
        None => quote::percent_text(quote, Some(source)),
    };
    let moved = kit::digits(ui, &moved, size::SUBHEADLINE, kit::REGULAR, ink, room);
    let top = rect.center().y - (name.size().y + moved.size().y) / 2.0;
    let under = top + name.size().y;
    painter.galley(
        Pos2::new(rect.center().x - name.size().x / 2.0, top),
        name,
        ink,
    );
    painter.galley(
        Pos2::new(rect.center().x - moved.size().x / 2.0, under),
        moved,
        ink,
    );
    // A late market is marked in the corner, and says so under the pointer.
    if item.card.is_none() && source.data_delay(&item.instrument.symbol).is_some() {
        let badge = kit::delay_badge_size(ui);
        kit::paint_delay_badge(
            ui,
            &painter,
            rect.right() - badge.x - 3.0,
            rect.top() + badge.y / 2.0 + 3.0,
        );
    }

    let response = accessibility::label(response, rows::spoken_name(item));
    response.on_hover_text(match warning {
        Some(note) => note.to_owned(),
        None => hover_text(item, quote),
    })
}

/// A row's tooltip, under the figures its columns would show.
fn hover_text(item: &WatchlistInstrument, quote: Option<&WatchlistQuote>) -> String {
    let about = rows::hover_text(item, quote);
    if item.card.is_some() {
        return about;
    }
    let source = Some(item.instrument.source);
    let format = crate::model::PriceFormat::quoted(item.instrument.source, &item.instrument.symbol);
    format!(
        "{}  {}  {}\n{about}",
        quote::last_text(quote, source, format),
        quote::change_text(quote, source, format),
        quote::percent_text(quote, source),
    )
}
