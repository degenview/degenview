//! The edges between the grid's columns, and between the cards of one column: a drag on one moves
//! room between the two it separates, a double click evens them out. Nothing is changed while the
//! drag lasts: the grid is drawn from a preview and the new sizes are handed over on release, so
//! autosave never sees a half-made drag.

use crate::i18n::tr;
use crate::ui::theme;
use degenview_chart_core::grid::{self, ChartColumn, MIN_COLUMN_WIDTH, MIN_ROW_HEIGHT};
use eframe::egui::{self, CursorIcon, Id, Rect, Response, Role, Sense, Ui, Vec2, WidgetInfo, pos2};

/// How far either side of an edge the pointer still grabs it.
const GRAB: f32 = 3.0;

/// New sizes for the columns, or for the cards of one column.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resize {
    /// The column whose cards are sized; `None` sizes the columns.
    column: Option<u64>,
    shares: Vec<u32>,
}

impl Resize {
    pub fn apply(&self, columns: &mut [ChartColumn]) {
        match self.column {
            Some(column) => grid::set_row_heights(columns, column, &self.shares),
            None => grid::set_widths(columns, &self.shares),
        }
    }
}

/// One edge: after the card or column at `index`, in the column `column` for a card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Edge {
    column: Option<u64>,
    index: usize,
}

impl Edge {
    /// The shares of what the edge separates, as `columns` has them.
    fn shares(self, columns: &[ChartColumn]) -> Vec<u32> {
        match self.column {
            Some(id) => columns
                .iter()
                .find(|column| column.id == id)
                .map(ChartColumn::row_shares)
                .unwrap_or_default(),
            None => grid::column_shares(columns),
        }
    }
}

/// A drag in progress, and the grid as it found it. Every frame is measured from there, so
/// rounding never builds up over a slow drag.
#[derive(Clone, Debug)]
pub struct EdgeDrag {
    /// The edge's widget, which egui holds for as long as the drag lasts.
    id: Id,
    edge: Edge,
    size: Vec2,
    columns: Vec<ChartColumn>,
    preview: Resize,
}

impl EdgeDrag {
    /// The sizes to draw while the edge is held.
    pub fn preview(&self) -> &Resize {
        &self.preview
    }
}

/// Ends a drag that should be over before the grid is drawn from it.
///
/// Esc gives it up, and the press is spent on that: ask before the cards are drawn, or a chart
/// takes the key first. And a drag egui no longer holds is dropped: its release came while this
/// grid was not on screen (another tab turned to by keyboard), so no edge ever heard it.
pub fn settle(ctx: &egui::Context, drag: &mut Option<EdgeDrag>) {
    let Some(held) = drag else {
        return;
    };
    let id = held.id;
    if crate::ui::kit::focus::take_escape(ctx) {
        *drag = None;
        ctx.stop_dragging();
    } else if !ctx.is_being_dragged(id) && ctx.drag_stopped_id() != Some(id) {
        *drag = None;
    }
}

/// Lets the pointer take the edges of `columns` laid out in `area`; call after the cards, so an
/// edge wins over the plot under it. Returns the sizes to keep, once.
///
/// `enabled` is off while something else owns the pointer over the charts (a card being dragged,
/// a pick of bars, Select portion): then there are no edges at all.
pub fn show(
    ui: &Ui,
    area: Rect,
    columns: &[ChartColumn],
    drag: &mut Option<EdgeDrag>,
    enabled: bool,
) -> Option<Resize> {
    // Charts added or removed, or a window resized, leave a drag's start saying nothing.
    if !enabled
        || drag
            .as_ref()
            .is_some_and(|held| held.columns != columns || held.size != area.size())
    {
        *drag = None;
    }
    if !enabled {
        return None;
    }
    let mut shown = columns.to_vec();
    if let Some(held) = drag {
        held.preview.apply(&mut shown);
    }
    let widths = grid::spans(area.width(), &grid::column_shares(&shown));
    let mut kept = None;
    // The cards' edges first: where one meets a column's edge, the column's wins.
    for (column, (from, to)) in shown.iter().zip(&widths) {
        let heights = grid::spans(area.height(), &column.row_shares());
        for (index, (_, bottom)) in heights.iter().enumerate().take(heights.len() - 1) {
            let y = area.top() + bottom;
            let line = Rect::from_x_y_ranges(area.left() + from..=area.left() + to, y..=y);
            let edge = Edge {
                column: Some(column.id),
                index,
            };
            let id = Id::unique(("grid-card-edge", column.chart_ids()[index]));
            let grab = line.expand2(egui::vec2(0.0, GRAB));
            let response = ui.interact(grab, id, Sense::click_and_drag());
            response
                .widget_info(|| WidgetInfo::labeled(Role::Splitter, true, tr!("Resize charts")));
            kept = kept.or(follow(ui, &response, edge, area, columns, drag));
            paint(ui, &response, line, CursorIcon::ResizeRow);
        }
    }
    for (index, (_, to)) in widths
        .iter()
        .enumerate()
        .take(widths.len().saturating_sub(1))
    {
        let x = area.left() + to;
        let line = Rect::from_min_max(pos2(x, area.top()), pos2(x, area.bottom()));
        let edge = Edge {
            column: None,
            index,
        };
        let id = Id::unique(("grid-column-edge", shown[index].id));
        let grab = line.expand2(egui::vec2(GRAB, 0.0));
        let response = ui.interact(grab, id, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, tr!("Resize columns")));
        kept = kept.or(follow(ui, &response, edge, area, columns, drag));
        paint(ui, &response, line, CursorIcon::ResizeColumn);
    }
    kept
}

/// Carries one edge's pointer into `drag`, and returns the sizes once they are meant.
fn follow(
    ui: &Ui,
    response: &Response,
    edge: Edge,
    area: Rect,
    columns: &[ChartColumn],
    drag: &mut Option<EdgeDrag>,
) -> Option<Resize> {
    if response.double_clicked() {
        *drag = None;
        let count = edge.shares(columns).len();
        return Some(Resize {
            column: edge.column,
            shares: vec![1; count],
        });
    }
    if response.drag_started() {
        *drag = Some(EdgeDrag {
            id: response.id,
            edge,
            size: area.size(),
            columns: columns.to_vec(),
            preview: Resize {
                column: edge.column,
                shares: edge.shares(columns),
            },
        });
    }
    let held = drag.as_mut().filter(|held| held.edge == edge)?;
    if response.dragged()
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        && let Some(now) = response.interact_pointer_pos()
    {
        let (delta, total, min) = match edge.column {
            Some(_) => (now.y - origin.y, area.height(), MIN_ROW_HEIGHT),
            None => (now.x - origin.x, area.width(), MIN_COLUMN_WIDTH),
        };
        let shares = grid::drag_edge(&edge.shares(columns), edge.index, delta, total, min);
        if shares != held.preview.shares {
            held.preview.shares = shares;
            ui.ctx().request_repaint();
        }
    }
    if !response.drag_stopped() {
        return None;
    }
    let held = drag.take()?;
    ui.ctx().request_repaint();
    (held.preview.shares != edge.shares(columns)).then_some(held.preview)
}

/// An edge shows itself only under the pointer: at rest the seam between the cards is all there is.
fn paint(ui: &Ui, response: &Response, line: Rect, cursor: CursorIcon) {
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(cursor);
        let line = line.expand(0.5);
        ui.painter().rect_filled(line, 0.0, theme::text_tertiary());
    }
}
