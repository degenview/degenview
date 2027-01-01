//! The points of the script a chart marks (the selected one, or the one whose settings are up),
//! and dragging one to a new time or price. The drag shows where the point would go; the script
//! takes it on release, so a drag is one change however far it went.

use super::super::scripts;
use super::super::*;
use super::markers::{HANDLE, Surface};
use crate::model::MagnetMode;
use degenview_pine::inputs::points::PointValue;
use eframe::egui::{CursorIcon, PointerButton};

/// How far (points) from a line or a handle the pointer takes it.
const REACH: f32 = 4.0;

/// A point moved to a new place by the user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointMove {
    pub instance: u64,
    /// The point's place among the script's points.
    pub index: usize,
    pub time_ms: i64,
    pub price: f64,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui::chart::card) struct MarkerDrag {
    instance: u64,
    index: usize,
    /// Where the button went down.
    from: Pos2,
    /// What the point held then: the drag is of this value, and of nothing once the input holds
    /// another (an undo, or a change from outside, with the button still down).
    grabbed: PointValue,
    value: PointValue,
    /// Esc let the point go: it stays where it was though the button is still down.
    cancelled: bool,
    /// The button is up again; the press stays the marker's until the frame ends.
    released: bool,
}

/// The marked script's points and where they are drawn.
struct Marked {
    instance: u64,
    surface: Surface,
    points: Vec<PointValue>,
}

/// The pointer's shape over a point: a handle is grabbed, a line slides.
fn cursor_for(point: PointValue) -> CursorIcon {
    match (point.time_ms, point.price) {
        (Some(_), None) => CursorIcon::ResizeHorizontal,
        (None, Some(_)) => CursorIcon::ResizeVertical,
        _ => CursorIcon::Grab,
    }
}

/// The marked point under `at`, and the pointer's shape there. Handles of whole points lie over
/// the lines.
fn marker_at(marked: &Marked, projection: &Projection, at: Pos2) -> Option<(usize, CursorIcon)> {
    let rect = marked.surface.rect;
    let mut order: Vec<usize> = (0..marked.points.len()).collect();
    order.sort_by_key(|index| {
        let point = marked.points[*index];
        point.time_ms.is_some() && point.price.is_some()
    });
    order.into_iter().rev().find_map(|index| {
        let point = marked.points[index];
        let x = point.time_ms.map(|time_ms| projection.x(time_ms));
        let y = point.price.map(|price| marked.surface.scale.y(price));
        let area = match (x, y) {
            (Some(x), Some(y)) => {
                Rect::from_center_size(Pos2::new(x, y), Vec2::splat(2.0 * (HANDLE + REACH)))
            }
            (Some(x), None) => Rect::from_x_y_ranges(x - REACH..=x + REACH, rect.y_range()),
            (None, Some(y)) => Rect::from_x_y_ranges(rect.x_range(), y - REACH..=y + REACH),
            (None, None) => return None,
        };
        (rect.contains(at) && area.contains(at)).then(|| (index, cursor_for(point)))
    })
}

impl ChartCard {
    /// The script whose points show: the card draws them and lets them be dragged.
    pub fn set_marked_script(&mut self, instance: Option<u64>) {
        self.points.marked = instance;
        if self.points.drag.map(|drag| drag.instance) != instance {
            self.points.drag = None;
        }
    }

    pub fn take_point_moves(&mut self) -> Vec<PointMove> {
        std::mem::take(&mut self.points.moves)
    }

    /// Whether this frame's primary press, drag or click belongs to a marked point.
    pub(in crate::ui::chart::card) fn marker_claims_drag(&self) -> bool {
        self.points.drag.is_some()
    }

    /// Shows the pointer's shape over a marked point, over whatever the chart under it asked for.
    pub(in crate::ui::chart::card) fn set_marker_cursor(&self, ctx: &egui::Context) {
        if let Some(cursor) = self.points.cursor {
            ctx.set_cursor_icon(cursor);
        }
    }

    fn marked(&self, layout: &frame::FrameLayout, view: &View) -> Option<Marked> {
        let id = self.points.marked?;
        // While points are being picked only the picked ones show.
        if self.setup.pick.is_some() {
            return None;
        }
        let instance = self
            .instances
            .iter()
            .find(|instance| instance.id == id && instance.visible)?;
        let declaration = self.declaration(instance);
        let values = instance.input_values();
        let points: Vec<PointValue> = declaration
            .points
            .iter()
            .map(|point| point.value(&declaration.schema, &values))
            .collect();
        if points.is_empty() {
            return None;
        }
        // A script with its own pane has its points there; until it has run it has none.
        let pane = layout.pane_outputs.iter().position(|(pane, _)| *pane == id);
        let surface = match pane {
            Some(index) => {
                let rect = *layout.pane_rects.get(index)?;
                if !scripts::shows_values(rect) {
                    return None;
                }
                let plot = scripts::pane_plot(layout.plot, rect);
                let scale = scripts::pane_scale(
                    layout.pane_outputs[index].1,
                    view.visible,
                    &layout.bars[view.start..view.end],
                    plot,
                    view.slot_width,
                    layout.pane_specs.get(index)?.zoom,
                );
                Surface { rect: plot, scale }
            }
            None if declaration.overlay && layout.main_visible => Surface {
                rect: self.below_header(layout.plot),
                scale: view.scale.clone(),
            },
            None => return None,
        };
        // On a pane with no values there is no price scale: only the times stand on it.
        let priced = pane.is_none_or(|index| {
            crate::ui::pine::geometry::pane_has_scale(
                layout.pane_outputs[index].1,
                view.visible,
                &layout.bars[view.start..view.end],
            )
        });
        let points = points
            .into_iter()
            .map(|point| match point.price {
                Some(_) if !priced => PointValue {
                    time_ms: None,
                    price: None,
                },
                _ => point,
            })
            .collect();
        Some(Marked {
            instance: id,
            surface,
            points,
        })
    }

    /// Whether a marked point with a price is being dragged over the price chart, where the
    /// magnet pulls it.
    pub(in crate::ui::chart::card) fn dragging_price_point(
        &self,
        layout: &frame::FrameLayout,
    ) -> bool {
        self.points.drag.is_some_and(|drag| {
            !drag.released
                && !drag.cancelled
                && drag.grabbed.price.is_some()
                && !layout
                    .pane_outputs
                    .iter()
                    .any(|(pane, _)| *pane == drag.instance)
        })
    }

    /// Takes the chart's primary button for the marked points: a press on one is the point's, so
    /// it never pans or draws, and only a drag (egui's: past a click's reach) moves it. The chart
    /// keeps the other buttons. Returns whether Esc was spent letting a dragged point go.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::ui::chart::card) fn handle_markers(
        &mut self,
        ui: &egui::Ui,
        chart: &Response,
        layout: &frame::FrameLayout,
        view: &View,
        projection: &Projection,
        magnet: MagnetMode,
        allowed: bool,
    ) -> bool {
        self.points.cursor = None;
        if self.points.drag.is_some_and(|drag| drag.released) {
            self.points.drag = None;
        }
        let Some(marked) = allowed.then(|| self.marked(layout, view)).flatten() else {
            self.points.drag = None;
            return false;
        };
        let (pressed, released, down, other_button, at, origin) = ui.input(|input| {
            (
                input.pointer.primary_pressed(),
                input.pointer.primary_released(),
                input.pointer.primary_down(),
                input.pointer.secondary_down() || input.pointer.middle_down(),
                input.pointer.interact_pos(),
                input.pointer.press_origin(),
            )
        });
        // A tap that is pressed and let go within one frame leaves the button down on nothing:
        // the chart's click says the press was its own.
        if pressed
            && (chart.is_pointer_button_down_on() || chart.clicked())
            && let Some(from) = origin.or(at)
            && let Some((index, _)) = marker_at(&marked, projection, from)
        {
            self.points.drag = Some(MarkerDrag {
                instance: marked.instance,
                index,
                from,
                grabbed: marked.points[index],
                value: marked.points[index],
                cancelled: false,
                released: false,
            });
        }
        let held = self
            .points
            .drag
            .filter(|drag| drag.instance == marked.instance && drag.index < marked.points.len());
        let Some(mut drag) = held else {
            self.points.drag = None;
            self.points.cursor = chart
                .hover_pos()
                .filter(|_| !down && !other_button)
                .and_then(|over| marker_at(&marked, projection, over))
                .map(|(_, cursor)| cursor);
            return false;
        };
        let point = marked.points[drag.index];
        if !drag.released && point != drag.grabbed {
            drag.cancelled = true;
        }
        let mut escaped = false;
        // With ⌘ held to turn the magnet over, too: egui ends the drag on any Esc.
        if !drag.cancelled && crate::ui::kit::focus::take_escape(ui.ctx()) {
            drag.cancelled = true;
            escaped = true;
        }
        let dragging = chart.dragged_by(PointerButton::Primary)
            || chart.drag_stopped_by(PointerButton::Primary);
        if dragging
            && let Some(at) = at
            && (at != drag.from || drag.value != drag.grabbed)
        {
            let on_price_chart = !layout
                .pane_outputs
                .iter()
                .any(|(pane, _)| *pane == marked.instance);
            let magnet = if on_price_chart {
                magnet.inverted(ui.input(|input| input.modifiers.command))
            } else {
                MagnetMode::Off
            };
            let (anchor, snapped) = projection.bar_anchor(at, magnet);
            let price = if snapped {
                anchor.price
            } else {
                self.price_format().picked(marked.surface.scale.price(at.y))
            };
            drag.value = PointValue {
                time_ms: point.time_ms.map(|_| anchor.time_ms),
                price: point
                    .price
                    .map(|held| if price.is_finite() { price } else { held }),
            };
        }
        if !down {
            drag.released = true;
            // Only a release the chart saw drops the point: one that happened while the chart was
            // not drawn leaves it where it was.
            if released && !drag.cancelled && drag.value != drag.grabbed {
                self.points.moves.push(PointMove {
                    instance: drag.instance,
                    index: drag.index,
                    time_ms: drag.value.time_ms.unwrap_or_default(),
                    price: drag.value.price.unwrap_or_default(),
                });
            }
        } else {
            self.points.cursor = Some(cursor_for(point));
        }
        self.points.drag = Some(drag);
        escaped
    }

    pub(in crate::ui::chart::card) fn paint_markers(
        &self,
        painter: &egui::Painter,
        layout: &frame::FrameLayout,
        view: &View,
        projection: &Projection,
    ) {
        let Some(marked) = self.marked(layout, view) else {
            return;
        };
        for (index, point) in marked.points.iter().enumerate() {
            let shown = self
                .points
                .drag
                .filter(|drag| !drag.cancelled && drag.index == index)
                .map_or(*point, |drag| drag.value);
            self.paint_point(painter, &marked.surface, projection, layout, shown);
        }
    }
}
