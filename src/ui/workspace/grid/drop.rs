//! Drag-and-drop affordances for the chart grid, as the Swift app draws them. Nothing shows
//! until a chart is being dragged; then the cards' halves and the grid's right edge become drop
//! targets, each with its own cue: an accent line where the chart would land,
//! and a strip on the right that, held over for a moment, previews the new column.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, SEMIBOLD, size};
use crate::ui::theme;
use degenview_chart_core::grid;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};
use std::time::{Duration, Instant};

/// Width of the right-edge strip while a chart is dragged (Swift `gridNewColumnDropWidth`).
pub const NEW_COLUMN_STRIP_WIDTH: f32 = 56.0;
/// How long the pointer must rest on the strip before the new column is previewed.
pub const PREVIEW_DELAY: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropTarget {
    /// Insert before `chart` in `column`.
    Before {
        column: u64,
        chart: u64,
    },
    /// Append to the end of `column`.
    Append {
        column: u64,
    },
    NewColumn,
}

/// One column as it was drawn: where it is and where its cards are, top to bottom.
pub struct ColumnZone {
    pub id: u64,
    pub rect: Rect,
    /// Each chart with the top and bottom of its card.
    pub cards: Vec<(u64, (f32, f32))>,
}

/// Where a drop would land for each place the pointer can be.
#[derive(Default)]
pub struct Zones {
    pub columns: Vec<ColumnZone>,
    /// The right-edge strip (or, while previewed, the placeholder column).
    pub new_column: Option<Rect>,
}

impl Zones {
    /// The strip wins over the grid beneath it. Within a column the upper half of a card inserts
    /// above it and the lower half below it.
    pub fn target_at(&self, pos: Pos2) -> Option<DropTarget> {
        if self.new_column.is_some_and(|rect| rect.contains(pos)) {
            return Some(DropTarget::NewColumn);
        }
        let column = self.columns.iter().find(|zone| zone.rect.contains(pos))?;
        let spans: Vec<(f32, f32)> = column.cards.iter().map(|(_, span)| *span).collect();
        Some(match column.cards.get(grid::drop_row(&spans, pos.y)) {
            Some((chart, _)) => DropTarget::Before {
                column: column.id,
                chart: *chart,
            },
            None => DropTarget::Append { column: column.id },
        })
    }

    /// Where the insert line for `target` goes: the column's sides and the boundary's height.
    pub fn insert_line(&self, target: DropTarget) -> Option<(Rect, f32)> {
        match target {
            DropTarget::Before { column, chart } => {
                let zone = self.columns.iter().find(|zone| zone.id == column)?;
                let (_, (top, _)) = zone.cards.iter().find(|(id, _)| *id == chart)?;
                Some((zone.rect, *top))
            }
            DropTarget::Append { column } => {
                let zone = self.columns.iter().find(|zone| zone.id == column)?;
                Some((zone.rect, zone.rect.bottom()))
            }
            DropTarget::NewColumn => None,
        }
    }
}

/// What the grid remembers across frames of one drag.
#[derive(Default)]
pub struct GridDrag {
    target: Option<DropTarget>,
    since: Option<Instant>,
    /// The chart whose new column is being previewed: the pointer has rested on the strip.
    previewed: Option<u64>,
}

impl GridDrag {
    pub fn previewed(&self) -> Option<u64> {
        self.previewed
    }

    /// Moves the hover to `target`. Resting on the new-column strip for [`PREVIEW_DELAY`]
    /// previews the column; leaving it ends the preview. Returns how long until the preview
    /// is due, to schedule a repaint.
    pub fn hover(
        &mut self,
        dragged: u64,
        target: Option<DropTarget>,
        now: Instant,
    ) -> Option<Duration> {
        if self.target != target {
            self.target = target;
            self.since = Some(now);
            if target != Some(DropTarget::NewColumn) {
                self.previewed = None;
            }
        }
        if target != Some(DropTarget::NewColumn) {
            return None;
        }
        let waited = self
            .since
            .map_or(Duration::ZERO, |since| now.duration_since(since));
        if waited >= PREVIEW_DELAY {
            self.previewed = Some(dragged);
            None
        } else {
            Some(PREVIEW_DELAY - waited)
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The 3pt accent line that marks where the chart would be inserted: along the boundary at `y`,
/// inset 8pt from the column's sides and kept inside it.
pub fn insert_line(ui: &Ui, column: Rect, y: f32) {
    let y = y.clamp(column.top() + 1.5, column.bottom() - 2.5);
    ui.painter().rect_filled(
        Rect::from_min_max(
            pos2(column.left() + 8.0, y - 1.5),
            pos2(column.right() - 8.0, y + 1.5),
        ),
        CornerRadius::same(2),
        kit::ACCENT,
    );
}

/// The right-edge strip: a faint accent wash with a leading rule, a plus and the columns glyph.
/// It deepens and its rule thickens while the pointer is over it.
pub fn new_column_strip(ui: &Ui, rect: Rect, active: bool) {
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        0.0,
        theme::with_alpha(kit::ACCENT, if active { 0.16 } else { 0.07 }),
    );
    let rule = if active { 3.0 } else { 1.0 };
    painter.rect_filled(
        Rect::from_min_size(rect.min, vec2(rule, rect.height())),
        0.0,
        theme::with_alpha(kit::ACCENT, 0.75),
    );
    let centre = rect.center();
    icons::paint(
        painter,
        Rect::from_center_size(pos2(centre.x, centre.y - 16.0), vec2(13.0, 13.0)),
        Icon::Plus,
        kit::ACCENT,
    );
    icons::paint(
        painter,
        Rect::from_center_size(pos2(centre.x, centre.y + 8.0), vec2(18.0, 18.0)),
        Icon::SplitColumns,
        kit::ACCENT,
    );
}

/// The new column's placeholder: a dashed accent card with "New column" in it.
pub fn new_column_placeholder(ui: &Ui, rect: Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, 0.0, theme::with_alpha(kit::ACCENT, 0.08));
    let stroke = Stroke::new(2.0, kit::ACCENT);
    let edge = rect.shrink(1.0);
    painter.extend(Shape::dashed_line(
        &[
            edge.left_top(),
            edge.right_top(),
            edge.right_bottom(),
            edge.left_bottom(),
            edge.left_top(),
        ],
        stroke,
        7.0,
        5.0,
    ));
    // The line that stands for the card's header.
    painter.extend(Shape::dashed_line(
        &[
            pos2(rect.left() + 10.0, rect.top() + 5.0),
            pos2(
                (rect.right() - 10.0).max(rect.left() + 10.0),
                rect.top() + 5.0,
            ),
        ],
        stroke,
        7.0,
        5.0,
    ));
    let centre = rect.center();
    icons::paint(
        painter,
        Rect::from_center_size(pos2(centre.x, centre.y - 14.0), vec2(26.0, 26.0)),
        Icon::SplitColumns,
        kit::ACCENT,
    );
    let label = kit::galley(
        ui,
        tr!("New column"),
        size::HEADLINE,
        SEMIBOLD,
        kit::ACCENT,
        rect.width(),
    );
    painter.galley(
        pos2(centre.x - label.size().x / 2.0, centre.y + 12.0),
        label,
        kit::ACCENT,
    );
}

/// A small label that follows the pointer while a chart is dragged, so it is clear what is
/// being moved.
pub fn drag_label(ctx: &egui::Context, label: &str) {
    let Some(pos) = ctx.pointer_latest_pos() else {
        return;
    };
    egui::Area::new(egui::Id::unique("chart-drag-label"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pos + vec2(14.0, 14.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(
                    kit::ACCENT.r(),
                    kit::ACCENT.g(),
                    kit::ACCENT.b(),
                    235,
                ))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(10, 4))
                .shadow(egui::Shadow {
                    offset: [0, 3],
                    blur: 10,
                    spread: 0,
                    color: Color32::from_black_alpha(80),
                })
                .show(ui, |ui| {
                    ui.label(kit::text(
                        label,
                        size::SUBHEADLINE + 1.0,
                        SEMIBOLD,
                        Color32::WHITE,
                    ));
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones() -> Zones {
        Zones {
            columns: vec![ColumnZone {
                id: 1,
                rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 400.0)),
                cards: vec![(10, (0.0, 200.0)), (11, (200.0, 400.0))],
            }],
            new_column: Some(Rect::from_min_max(pos2(300.0, 0.0), pos2(356.0, 400.0))),
        }
    }

    fn before(chart: u64) -> Option<DropTarget> {
        Some(DropTarget::Before { column: 1, chart })
    }

    #[test]
    fn a_cards_upper_half_inserts_above_it_and_its_lower_half_below() {
        let zones = zones();
        assert_eq!(zones.target_at(pos2(50.0, 50.0)), before(10));
        assert_eq!(zones.target_at(pos2(50.0, 150.0)), before(11));
        assert_eq!(zones.target_at(pos2(50.0, 250.0)), before(11));
        assert_eq!(
            zones.target_at(pos2(50.0, 350.0)),
            Some(DropTarget::Append { column: 1 })
        );
        assert_eq!(zones.target_at(pos2(200.0, 50.0)), None);
    }

    #[test]
    fn the_strip_wins_over_the_grid_beneath_it() {
        let mut zones = zones();
        zones.columns[0].rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 400.0));
        assert_eq!(
            zones.target_at(pos2(320.0, 100.0)),
            Some(DropTarget::NewColumn)
        );
        zones.new_column = None;
        assert_eq!(zones.target_at(pos2(320.0, 50.0)), before(10));
    }

    #[test]
    fn resting_on_the_strip_previews_the_new_column_and_leaving_ends_it() {
        let mut drag = GridDrag::default();
        let start = Instant::now();
        assert_eq!(
            drag.hover(7, Some(DropTarget::NewColumn), start),
            Some(PREVIEW_DELAY)
        );
        assert_eq!(drag.previewed(), None);
        let later = start + Duration::from_millis(120);
        assert_eq!(
            drag.hover(7, Some(DropTarget::NewColumn), later),
            Some(PREVIEW_DELAY - Duration::from_millis(120))
        );
        assert_eq!(
            drag.hover(7, Some(DropTarget::NewColumn), start + PREVIEW_DELAY),
            None
        );
        assert_eq!(drag.previewed(), Some(7));
        // Moving to a card ends it, and coming back starts the wait over.
        drag.hover(
            7,
            Some(DropTarget::Append { column: 1 }),
            start + PREVIEW_DELAY,
        );
        assert_eq!(drag.previewed(), None);
        assert_eq!(
            drag.hover(7, Some(DropTarget::NewColumn), start + PREVIEW_DELAY),
            Some(PREVIEW_DELAY)
        );
        drag.reset();
        assert_eq!(drag.previewed(), None);
    }
}
