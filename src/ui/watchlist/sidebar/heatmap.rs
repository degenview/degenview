//! The sidebar as a heatmap: the list's markets as tiles coloured by the day's move, under the
//! same section headings and in the same order as the rows.

use super::content::{instrument_menus, row_keys, section_menus};
use super::{WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::model::watchlist::EntryId;
use crate::model::watchlist::layout::Row;
use crate::model::watchlist::quote::{self, WatchlistQuote};
use crate::model::watchlist::{Watchlist, WatchlistInstrument, WatchlistSymbolDisplay};
use crate::ui::accessibility;
use crate::ui::kit::{self, size};
use crate::ui::theme;
use crate::ui::watchlist::rows;
use crate::ui::watchlist::style::{self, LEADING_INSET, SCROLL_BAR, TRAILING_INSET};
use degenview_market_core::DataSource;
use eframe::egui::{self, Color32, Galley, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

const TILE_MIN_WIDTH: f32 = 84.0;
/// The height of a tile, which one saying more than a name and a move grows past.
const TILE_HEIGHT: f32 = 48.0;
/// Room a tile keeps between its edges and its words.
const TILE_PAD: f32 = 4.0;
const TILE_GAP: f32 = 4.0;
const TILE_RADIUS: f32 = 6.0;
/// How far a delay badge sits from its tile's corner.
const BADGE_INSET: f32 = 3.0;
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
            let about = about_lines(list);
            let mut tiles = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                match row {
                    Row::Instrument { item, .. } => tiles.push(item),
                    Row::Section { section, count } => {
                        let tiles = std::mem::take(&mut tiles);
                        grid(ui, state, input, list, &about, &tiles, actions);
                        let response = rows::section_row(ui, section, *count, index == 0, false);
                        section_menus(ui, state, list, section, &response, actions);
                    }
                    // Nothing is dragged into a section here, so an empty one is its heading.
                    Row::EmptySection { .. } => {}
                }
            }
            grid(ui, state, input, list, &about, &tiles, actions);
        });
    row_keys(ui, state, list, rows, actions);
}

/// How many tiles fit side by side in `width`: at least one.
fn columns(width: f32) -> usize {
    (((width + TILE_GAP) / (TILE_MIN_WIDTH + TILE_GAP)).floor() as usize).max(1)
}

/// The second line of each tile whose short name does not say which market it is: an option's
/// strike, and a name another market in the list goes by too. It is the line a row has under
/// its name.
fn about_lines(list: &Watchlist) -> HashMap<EntryId, String> {
    let mut named: HashMap<String, usize> = HashMap::new();
    for item in list.instruments() {
        *named
            .entry(rows::ticker_name(item).into_owned())
            .or_default() += 1;
    }
    list.instruments()
        .filter(|item| {
            rows::contract(item).is_some() || named[rows::ticker_name(item).as_ref()] > 1
        })
        .map(|item| {
            let line = rows::subtitle(item, WatchlistSymbolDisplay::CompanyName);
            (item.id, line)
        })
        .collect()
}

/// What a tile says, laid out for its width.
struct Face {
    name: Arc<Galley>,
    about: Option<Arc<Galley>>,
    moved: Arc<Galley>,
    /// The market's prices are late, marked in the tile's corner.
    delayed: bool,
    /// Room above the words for that mark, where a centred name would run under it.
    head: f32,
    /// The tile's colour as it is painted.
    plate: Color32,
    ink: Color32,
    /// Why there is no price.
    note: Option<String>,
    quote: Option<WatchlistQuote>,
}

impl Face {
    fn height(&self) -> f32 {
        let about = self.about.as_ref().map_or(0.0, |about| about.size().y);
        self.head + self.name.size().y + about + self.moved.size().y
    }
}

fn face(
    ui: &egui::Ui,
    input: &WatchlistSidebarInput,
    item: &WatchlistInstrument,
    about: Option<&String>,
    width: f32,
) -> Face {
    // A portfolio card has no price.
    let quote = (input.quote)(&item.instrument).filter(|_| item.card.is_none());
    let source = item.instrument.source;
    let stale = quote
        .as_ref()
        .is_some_and(|quote| quote.last.is_some() && !quote.freshness.is_current());
    let colour = fill(heat(quote.as_ref(), source));
    // A stale tile is faded into the panel, so its words are chosen for what is painted.
    let plate = if stale {
        theme::chrome().lerp_to_gamma(colour, 0.6)
    } else {
        colour
    };
    let ink = theme::text_on(plate).gamma_multiply(if stale { 0.6 } else { 1.0 });
    let note = quote
        .as_ref()
        .filter(|quote| quote.last.is_none())
        .and_then(|quote| quote.note.clone());
    let moved = match note {
        Some(_) => "⚠".to_owned(),
        None => quote::percent_text(quote.as_ref(), Some(source)),
    };
    let room = width - TILE_PAD * 2.0;
    let line = |text: &str, size, weight, rows| {
        kit::galley_centred(ui, text, size, weight, ink, room, rows)
    };
    // A prediction market is told from the next by the end of its question.
    let name = line(&rows::ticker_name(item), size::BODY, kit::SEMIBOLD, 3);
    let delayed = item.card.is_none() && source.data_delay(&item.instrument.symbol).is_some();
    let badge = kit::delay_badge_size(ui);
    let under_badge = delayed && name.size().x / 2.0 > width / 2.0 - badge.x - BADGE_INSET;
    Face {
        head: if under_badge { badge.y } else { 0.0 },
        delayed,
        name,
        about: about.map(|about| line(about, size::CAPTION, kit::REGULAR, 2)),
        moved: line(&moved, size::SUBHEADLINE, kit::REGULAR, 1),
        plate,
        ink,
        note,
        quote,
    }
}

/// The tiles of one section, in as many lines as they need, all as tall as the fullest.
fn grid(
    ui: &mut egui::Ui,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    about: &HashMap<EntryId, String>,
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
    let faces: Vec<Face> = items
        .iter()
        .map(|item| face(ui, input, item, about.get(&item.id), tile_width))
        .collect();
    let tile_height = faces
        .iter()
        .map(|face| face.height() + TILE_PAD * 2.0)
        .fold(TILE_HEIGHT, f32::max);
    let lines = items.len().div_ceil(columns);
    let height = lines as f32 * (tile_height + TILE_GAP);
    let (area, _) = ui.allocate_exact_size(Vec2::new(available, height), Sense::hover());
    for (index, (item, face)) in items.iter().zip(faces).enumerate() {
        let at = Pos2::new(
            area.left() + LEADING_INSET + (index % columns) as f32 * (tile_width + TILE_GAP),
            area.top() + (index / columns) as f32 * (tile_height + TILE_GAP),
        );
        let rect = Rect::from_min_size(at, Vec2::new(tile_width, tile_height));
        let response = tile(ui, state, input, item, face, rect);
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
    face: Face,
    rect: Rect,
) -> egui::Response {
    let response = ui.interact(
        rect,
        egui::Id::unique(("watchlist-tile", item.id)),
        Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, TILE_RADIUS, face.plate);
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

    let mut top = rect.center().y - face.height() / 2.0 + face.head;
    for galley in [Some(face.name), face.about, Some(face.moved)]
        .into_iter()
        .flatten()
    {
        let height = galley.size().y;
        painter.galley(Pos2::new(rect.center().x, top), galley, face.ink);
        top += height;
    }
    // A late market is marked in the corner, and says so under the pointer.
    if face.delayed {
        let badge = kit::delay_badge_size(ui);
        let at = Pos2::new(
            rect.right() - badge.x - BADGE_INSET,
            rect.top() + BADGE_INSET,
        );
        // The badge's tint is made for the panel, and cannot be read over a tile's colour.
        painter.rect_filled(Rect::from_min_size(at, badge), 4.0, theme::chrome());
        kit::paint_delay_badge(ui, &painter, at.x, at.y + badge.y / 2.0);
    }

    let response = accessibility::label(response, rows::spoken_name(item));
    response.on_hover_text(match face.note {
        Some(note) => note,
        None => hover_text(item, face.quote.as_ref()),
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
    let last = quote::last_text(quote, source, format);
    let change = quote::change_text(quote, source, format);
    let percent = quote::percent_text(quote, source);
    if percent == change {
        format!("{last}  {change}\n{about}")
    } else {
        format!("{last}  {change}  {percent}\n{about}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_says_more_where_its_name_leaves_the_market_open() {
        let mut list = Watchlist::new("L");
        let mut add = |source, symbol: &str| {
            let item = WatchlistInstrument::from_market(source, symbol, symbol);
            let id = item.id;
            list.add(item, None).expect("added");
            id
        };
        let january = add(DataSource::Yahoo, "AAPL260116C00200000");
        let february = add(DataSource::Yahoo, "AAPL260220C00200000");
        let binance = add(DataSource::Binance, "BTCUSDT");
        let bybit = add(DataSource::Bybit, "BTCUSDT");
        let alone = add(DataSource::Binance, "ETHUSDT");

        let about = about_lines(&list);
        assert_ne!(about[&january], about[&february]);
        assert_ne!(about[&binance], about[&bybit]);
        assert!(!about.contains_key(&alone));
    }
}
