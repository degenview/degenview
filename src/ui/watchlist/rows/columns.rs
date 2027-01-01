//! The list's columns: where each ends, and their titles over the rows.

use crate::i18n::{tr, tr_c};
use crate::model::watchlist::{WatchlistColumn, WatchlistDisplaySettings, WatchlistSortKey};
use crate::ui::watchlist::style::{self, COLUMN_GAP, LEADING_INSET, SCROLL_BAR, TRAILING_INSET};
use eframe::egui::{self, Align2, FontId, Id, Pos2, Rect, Sense, Vec2};

/// Column titles. Clicking one sorts by it; returns the key clicked.
pub fn column_header(
    ui: &mut egui::Ui,
    display: &WatchlistDisplaySettings,
) -> Option<WatchlistSortKey> {
    let width = ui.available_width();
    let (mut rect, _) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::hover());
    // The rows under it give up this much to their scroll bar; the titles stay over them.
    rect.max.x -= SCROLL_BAR;
    let weak = ui.visuals().weak_text_color();
    let strong = ui.visuals().strong_text_color();
    let font = FontId::proportional(10.5);
    let mut clicked = None;

    let paint_title = |ui: &mut egui::Ui,
                       id: &str,
                       title: &str,
                       key: Option<WatchlistSortKey>,
                       anchor: Align2,
                       x: f32|
     -> Option<WatchlistSortKey> {
        let active = key.is_some_and(|key| display.sort.key == key);
        let color = if active { strong } else { weak };
        let arrow = if active {
            if display.sort.ascending {
                " ▲"
            } else {
                " ▼"
            }
        } else {
            ""
        };
        let galley = ui
            .painter()
            .layout_no_wrap(format!("{title}{arrow}"), font.clone(), color);
        let hit = match anchor {
            Align2::RIGHT_CENTER => Rect::from_min_size(
                Pos2::new(x - galley.size().x, rect.top()),
                Vec2::new(galley.size().x, rect.height()),
            ),
            _ => Rect::from_min_size(
                Pos2::new(x, rect.top()),
                Vec2::new(galley.size().x, rect.height()),
            ),
        };
        ui.painter().galley(
            Pos2::new(hit.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        let response = ui.interact(
            hit.expand2(Vec2::new(3.0, 0.0)),
            Id::unique(("wl-col", id)),
            if key.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if response.hovered() && key.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        (response.clicked()).then_some(key).flatten()
    };

    if let Some(key) = paint_title(
        ui,
        "symbol",
        tr!("Symbol"),
        Some(WatchlistSortKey::Symbol),
        Align2::LEFT_CENTER,
        rect.left() + LEADING_INSET,
    ) {
        clicked = Some(key);
    }
    let (edges, values_left) = column_edges(display, rect.right() - TRAILING_INSET);
    for (column, right) in edges {
        if let Some(key) = paint_title(
            ui,
            &format!("{column:?}"),
            column.title(),
            column.sort_key(),
            Align2::RIGHT_CENTER,
            right,
        ) {
            clicked = Some(key);
        }
    }
    if display.shows_chart {
        paint_title(
            ui,
            "chart",
            // The sparkline draws one month: "1M" is how English abbreviates that.
            tr_c!("sparkline column", "1M"),
            None,
            Align2::RIGHT_CENTER,
            values_left,
        );
    }
    clicked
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
