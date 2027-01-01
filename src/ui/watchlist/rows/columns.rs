//! The list's columns: where each ends, and their titles over the rows.

use crate::i18n::{tr, tr_c};
use crate::model::watchlist::{
    WatchlistColumn, WatchlistDisplaySettings, WatchlistSort, WatchlistSortKey,
};
use crate::ui::watchlist::style::{self, COLUMN_GAP, LEADING_INSET, SCROLL_BAR, TRAILING_INSET};
use eframe::egui::{self, FontId, Id, Pos2, Rect, Sense, Vec2};

/// Column titles. Clicking one sorts by it; returns the key clicked.
pub fn column_header(
    ui: &mut egui::Ui,
    display: &WatchlistDisplaySettings,
) -> Option<WatchlistSortKey> {
    let width = ui.available_width();
    let (mut rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    // The rows under it give up this much to their scroll bar; the titles stay over them.
    rect.max.x -= SCROLL_BAR;
    let symbol = Title {
        id: "symbol",
        text: tr!("Symbol"),
        key: Some(WatchlistSortKey::Symbol),
        at: At::From(rect.left() + LEADING_INSET),
    };
    let mut clicked = symbol.show(ui, rect, display.sort);
    let (edges, values_left) = column_edges(display, rect.right() - TRAILING_INSET);
    for (column, right) in edges {
        let title = Title {
            id: &format!("{column:?}"),
            text: column.title(),
            key: column.sort_key(),
            at: At::UpTo(right),
        };
        clicked = title.show(ui, rect, display.sort).or(clicked);
    }
    if display.shows_chart {
        let chart = Title {
            id: "chart",
            // The sparkline draws one month: "1M" is how English abbreviates that.
            text: tr_c!("sparkline column", "1M"),
            key: None,
            at: At::UpTo(values_left),
        };
        chart.show(ui, rect, display.sort);
    }
    clicked
}

/// Which edge of a title is given.
enum At {
    From(f32),
    UpTo(f32),
}

struct Title<'a> {
    id: &'a str,
    text: &'a str,
    /// What clicking it sorts by, for a column that can be sorted.
    key: Option<WatchlistSortKey>,
    at: At,
}

impl Title<'_> {
    /// Draws the title in `header`, marked where the list is sorted by it. Returns its key when
    /// clicked.
    fn show(&self, ui: &egui::Ui, header: Rect, sort: WatchlistSort) -> Option<WatchlistSortKey> {
        let (colour, arrow) = match self.key {
            Some(key) if key == sort.key => (
                ui.visuals().strong_text_color(),
                if sort.ascending { " ▲" } else { " ▼" },
            ),
            _ => (ui.visuals().weak_text_color(), ""),
        };
        let galley = ui.painter().layout_no_wrap(
            format!("{}{arrow}", self.text),
            FontId::proportional(10.5),
            colour,
        );
        let left = match self.at {
            At::From(left) => left,
            At::UpTo(right) => right - galley.size().x,
        };
        let hit = Rect::from_min_size(
            Pos2::new(left, header.top()),
            Vec2::new(galley.size().x, header.height()),
        );
        ui.painter().galley(
            Pos2::new(left, header.center().y - galley.size().y / 2.0),
            galley,
            colour,
        );
        let sense = if self.key.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        };
        let id = Id::unique(("wl-col", self.id));
        let response = ui.interact(hit.expand2(Vec2::new(3.0, 0.0)), id, sense);
        if response.hovered() && self.key.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        self.key.filter(|_| response.clicked())
    }
}

/// Where each value column's text ends, right to left from `right`, and where the space left of
/// them ends. The column header and every row lay out from this one function.
pub(super) fn column_edges(
    display: &WatchlistDisplaySettings,
    right: f32,
) -> (Vec<(WatchlistColumn, f32)>, f32) {
    let mut x = right;
    let edges = display
        .columns
        .iter()
        .rev()
        .map(|column| {
            let edge = (*column, x);
            x -= style::column_width(*column) + COLUMN_GAP;
            edge
        })
        .collect();
    (edges, x)
}
