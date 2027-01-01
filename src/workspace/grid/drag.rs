//! A card being dragged over the grid: what is under it, the cue for that, and the move on release.

use crate::ui::workspace::grid::drop::{self, DropTarget};
use crate::workspace::ChartWorkspace;
use degenview_chart_core::grid::{self, ChartColumn};
use eframe::egui;
use std::time::Instant;

/// The card drag as this frame began, which the cards are laid out for.
pub(super) struct CardDrag {
    /// The chart in hand.
    pub(super) chart: Option<u64>,
    /// There is room for another column.
    can_add_column: bool,
    /// The chart whose new column is being previewed.
    pub(super) previewed: Option<u64>,
}

/// A chart let go of over the grid.
pub(super) struct Dropped {
    chart_id: u64,
    landing: Landing,
}

/// Where a dropped chart goes.
enum Landing {
    Column { column: u64, before: Option<u64> },
    NewColumn { grid_width: f32 },
}

impl Landing {
    /// Where `target` puts the chart `dragged`; `None` above itself, where it is already.
    fn of(target: DropTarget, dragged: u64, grid_width: f32) -> Option<Self> {
        match target {
            DropTarget::Before { chart, .. } if chart == dragged => None,
            DropTarget::Before { column, chart } => Some(Self::Column {
                column,
                before: Some(chart),
            }),
            DropTarget::Append { column } => Some(Self::Column {
                column,
                before: None,
            }),
            DropTarget::NewColumn => Some(Self::NewColumn { grid_width }),
        }
    }
}

impl ChartWorkspace {
    /// Reads the drag in hand. With none, what the last one left is forgotten, so nothing about
    /// a drag shows until a chart is being dragged.
    pub(super) fn read_grid_drag(
        &mut self,
        ctx: &egui::Context,
        grid_width: f32,
        plan: &[ChartColumn],
    ) -> CardDrag {
        let chart = egui::DragAndDrop::payload::<u64>(ctx).map(|payload| *payload);
        if chart.is_none() {
            self.grid_drag.reset();
        }
        let can_add_column = grid::can_add_column(grid_width, plan);
        CardDrag {
            chart,
            can_add_column,
            previewed: self.grid_drag.previewed().filter(|_| can_add_column),
        }
    }

    /// While a chart is dragged: finds what is under the pointer, draws its cue (an insert
    /// line, or the new-column strip and its preview) and, on release, says where it went.
    pub(super) fn drive_grid_drag(
        &mut self,
        ctx: &egui::Context,
        drag: &CardDrag,
        grid_rect: egui::Rect,
        mut zones: drop::Zones,
    ) -> Option<Dropped> {
        let dragged = drag.chart?;
        // The press is spent on the drag: nothing else answers it.
        if crate::ui::kit::focus::take_escape(ctx) {
            egui::DragAndDrop::clear_payload(ctx);
            self.grid_drag.reset();
            return None;
        }
        if drag.can_add_column && zones.new_column.is_none() {
            zones.new_column = Some(egui::Rect::from_min_max(
                egui::pos2(
                    grid_rect.right() - drop::NEW_COLUMN_STRIP_WIDTH,
                    grid_rect.top(),
                ),
                grid_rect.right_bottom(),
            ));
        }
        let target = ctx
            .pointer_latest_pos()
            .and_then(|pos| zones.target_at(pos));
        if let Some(wait) = self.grid_drag.hover(dragged, target, Instant::now()) {
            ctx.request_repaint_after(wait);
        }

        self.show_drag_cues(ctx, drag, dragged, target, grid_rect, &zones);

        if !ctx.input(|input| input.pointer.any_released()) {
            return None;
        }
        self.grid_drag.reset();
        Some(Dropped {
            chart_id: dragged,
            landing: Landing::of(target?, dragged, grid_rect.width())?,
        })
    }

    /// Cues sit above the cards, on the grid's own layer.
    fn show_drag_cues(
        &self,
        ctx: &egui::Context,
        drag: &CardDrag,
        dragged: u64,
        target: Option<DropTarget>,
        grid_rect: egui::Rect,
        zones: &drop::Zones,
    ) {
        let painter_ui = egui::Ui::new(
            ctx.clone(),
            egui::Id::unique("grid-drop-cues"),
            egui::UiBuilder::new()
                .layer_id(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("grid-drop-cues-layer"),
                ))
                .max_rect(grid_rect),
        );
        if drag.can_add_column
            && drag.previewed.is_none()
            && let Some(strip) = zones.new_column
        {
            drop::new_column_strip(&painter_ui, strip, target == Some(DropTarget::NewColumn));
        }
        // No line above the card in hand: dropping it there leaves it where it is.
        let over_itself =
            matches!(target, Some(DropTarget::Before { chart, .. }) if chart == dragged);
        if !over_itself
            && let Some((column, y)) = target.and_then(|target| zones.insert_line(target))
        {
            drop::insert_line(&painter_ui, column, y);
        }
        if let Some(chart) = self.charts.iter().find(|chart| chart.id == dragged) {
            drop::drag_label(ctx, &chart.display_title());
        }
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }

    pub(super) fn apply_drop(&mut self, dropped: Dropped) {
        match dropped.landing {
            Landing::Column { column, before } => {
                self.move_chart(dropped.chart_id, column, before);
            }
            Landing::NewColumn { grid_width } => {
                self.move_to_new_trailing_column(dropped.chart_id, grid_width);
            }
        }
    }
}
