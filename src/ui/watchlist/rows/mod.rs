//! The rows of the watchlist panel: column header, symbol rows, section headings and
//! the empty-section placeholder. Each is painted by hand so the left and right edges
//! line up exactly (see `watchlist_style`), and each returns the `Response` the
//! sidebar uses for clicks, drags and menus.
//!
//! A symbol row is made in three steps: `face` works out what it says, `paint` lays that out and
//! draws it, and [`instrument_row`] here is what the pointer and a screen reader meet.

use crate::model::watchlist::layout::Flags;
use crate::model::watchlist::quote::WatchlistQuote;
use crate::model::watchlist::{WatchlistDisplaySettings, WatchlistInstrument};
use crate::ui::accessibility;
use crate::ui::watchlist::names::spoken_name;
use crate::ui::watchlist::style::{ROW_HEIGHT_COMPACT, ROW_HEIGHT_WITH_SUBTITLE};
use degenview_market_core::InstrumentId;
use degenview_market_core::market::quote::ExtendedSession;
use degenview_market_core::market::trend::Trend;
use eframe::egui::{self, Rect, Response, Sense, Vec2};
use face::{RowFace, extended_below};
use paint::{Ground, RowLayout, RowPainter};

mod columns;
mod face;
mod paint;
mod section;

pub use columns::column_header;
pub(super) use face::hover_text;
pub(super) use paint::paint_logo;
pub use section::{empty_section_row, section_row};

pub type QuoteLookup<'a> = &'a dyn Fn(&InstrumentId) -> Option<WatchlistQuote>;

/// What a row with an extended-hours price is taller by.
const EXTENDED_LINE_HEIGHT: f32 = 12.0;
/// How far around the small icon the pointer still counts as on it.
const ICON_HOVER_SLACK: f32 = 3.0;

pub struct RowStyle<'a> {
    pub display: &'a WatchlistDisplaySettings,
    pub flags: &'a Flags,
    pub quote: QuoteLookup<'a>,
    /// The market's month of closes; `None` while it loads.
    pub trend: Option<&'a Trend>,
    pub selected: bool,
    /// The row being dragged is drawn quieter.
    pub dragged: bool,
    /// A hairline at the top parts this row from the symbol row above. Never drawn while the
    /// row is lit.
    pub divider: bool,
}

pub fn row_height(display: &WatchlistDisplaySettings) -> f32 {
    if display.shows_description {
        ROW_HEIGHT_WITH_SUBTITLE
    } else {
        ROW_HEIGHT_COMPACT
    }
}

pub fn instrument_row(ui: &mut egui::Ui, item: &WatchlistInstrument, row: &RowStyle) -> Response {
    let quote = (row.quote)(&item.instrument);
    let body = row_height(row.display);
    let below = extended_below(item, row.display, quote.as_ref());
    let height = body + below.map_or(0.0, |_| EXTENDED_LINE_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height),
        Sense::click_and_drag(),
    );
    // A list holds thousands of markets: one scrolled out of sight keeps its room and its name,
    // and lays out no text and asks for no logo.
    if !ui.is_rect_visible(rect) {
        return accessibility::label(response, spoken_name(item));
    }

    let face = RowFace::new(item, row.display, quote.as_ref());
    let alpha = if row.dragged {
        0.4
    } else if face.outdated {
        0.6
    } else {
        1.0
    };
    let painter = RowPainter::new(ui, RowLayout::new(rect, body, row.display), alpha);
    painter.ground(if row.selected {
        Ground::Selected
    } else if response.hovered() && !row.dragged {
        Ground::Hovered
    } else if row.divider {
        Ground::Divided
    } else {
        Ground::Plain
    });
    if let Some(flag) = row.flags.get(&item.instrument.key()) {
        painter.flag(*flag);
    }
    painter.logo(item);
    painter.values(&face);
    if face.has_chart() {
        painter.chart(row.trend);
    }
    painter.name(&face);
    let mark = face
        .extended_line()
        .and_then(|line| Some((painter.extended(&line)?, line.session)));

    let on_mark = mark.is_some_and(|(icon, session)| session_hint(ui, &response, icon, session));
    let response = accessibility::label(response, spoken_name(item));
    if on_mark {
        response
    } else {
        response.on_hover_text(face.hover_text())
    }
}

/// Says what the session's icon at `icon` stands for when it is pointed at, and returns whether it
/// is. The icon is a hover target of its own, so its tooltip hangs from it and not from the row.
/// It senses no click: one on the icon is still the row's.
fn session_hint(ui: &egui::Ui, row: &Response, icon: Rect, session: ExtendedSession) -> bool {
    let words = crate::model::labels::extended_session(session);
    let icon = ui.interact(
        icon.expand(ICON_HOVER_SLACK),
        row.id.with("session-icon"),
        Sense::hover(),
    );
    accessibility::label_as(icon, egui::accesskit::Role::Image, words)
        .on_hover_text(words)
        .contains_pointer()
}

#[cfg(test)]
mod tests;
