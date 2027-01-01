//! Pointer and button navigation of one chart.
//!
//! Every gesture edits `ChartCard::viewport` (see [`crate::model::chart::viewport`]) and nothing else, so
//! the series, grid, indicators, Pine visuals, drawings and crosshair all follow from the same
//! numbers. Which gesture a press starts is decided by where it lands: the plot pans the chart,
//! the price axis stretches the price range, the time axis stretches the bars, a script pane pans
//! through time with the main chart, and its axis stretches that pane's values. A pane's stretch is
//! the one number kept outside the viewport: it belongs to the script's pane, as its height does.

mod motion;
mod wheel;

pub(super) use motion::WheelZoom;

use std::sync::Arc;

use super::ChartCard;
use super::scripts::PaneAxis;
use crate::model::chart::synthetic::Construction;
use crate::model::chart::viewport::{
    BarAxis, BarWidths, ChartViewport, HorizontalViewport, PanGesture, PriceRange, VerticalViewport,
};
use crate::ui::chart::buttons::NavAction;
use degenview_market_core::Kline;
use eframe::egui::{self, CursorIcon, Pos2, Rect, Response};

/// How the price axis drag maps points to a stretch: this many points double or halve the range.
const AXIS_POINTS_PER_DOUBLING: f32 = 120.0;
/// The same for the time axis.
const TIME_POINTS_PER_DOUBLING: f32 = 160.0;

/// Where a pointer is on the chart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Region {
    /// The candles' plot.
    Plot,
    /// The price labels right of the plot.
    PriceAxis,
    /// The time labels under the plot.
    TimeAxis,
    /// A script pane under the main chart: it shares the time axis, not the price scale.
    Pane,
    /// The value labels right of a script pane.
    PaneAxis,
    /// The corner between the axes and anywhere else.
    Elsewhere,
}

/// The rects that decide a press's [`Region`].
#[derive(Clone, Copy, Debug)]
pub(super) struct Regions {
    pub plot: Rect,
    /// The main chart down to the bottom of its time axis.
    pub main: Rect,
    /// The whole chart, panes included.
    pub chart: Rect,
}

impl Regions {
    pub fn of(&self, point: Pos2) -> Region {
        if self.plot.contains(point) {
            Region::Plot
        } else if !self.chart.contains(point) {
            Region::Elsewhere
        } else if point.y >= self.main.bottom() {
            if point.x > self.plot.right() {
                Region::PaneAxis
            } else {
                Region::Pane
            }
        } else if point.x > self.plot.right() && point.y <= self.plot.bottom() {
            Region::PriceAxis
        } else if point.y > self.plot.bottom() && point.x <= self.plot.right() {
            Region::TimeAxis
        } else {
            Region::Elsewhere
        }
    }
}

/// The series a view was last drawn over, as far as telling how its newest bar moved needs it.
#[derive(Clone, Copy)]
pub(super) struct BarsSeen {
    oldest: i64,
    newest: i64,
    count: usize,
}

impl BarsSeen {
    fn of(bars: &[Kline]) -> Option<Self> {
        Some(Self {
            oldest: bars.first()?.open_time,
            newest: bars.last()?.open_time,
            count: bars.len(),
        })
    }

    /// How many bars the newest end of `bars` lies past the one seen: positive for bars that
    /// arrived, negative for bars a replay cut away. `None` where the two share no bar to count
    /// from.
    fn newest_moved(self, bars: &[Kline]) -> Option<i64> {
        if bars.last()?.open_time >= self.newest {
            let index = bars
                .binary_search_by_key(&self.newest, |bar| bar.open_time)
                .ok()?;
            Some((bars.len() - 1 - index) as i64)
        } else {
            // Counted from the oldest bar seen, as older ones may have loaded at the same time.
            let index = bars
                .binary_search_by_key(&self.oldest, |bar| bar.open_time)
                .ok()?;
            Some((bars.len() - index) as i64 - self.count as i64)
        }
    }
}

/// The series the viewport's offset counts in, as the last frame drew it.
#[derive(Default)]
pub(super) struct BarsDrawn {
    /// Its bars: how far the newest one has moved since is how far a view that does not show it
    /// has to move to stay on the same bars.
    pub(super) seen: Option<BarsSeen>,
    /// How many bars the newest end has moved by since this card began, whatever the view showed:
    /// up as bars arrive, down as a replay cuts them. What a stored view is translated by (see
    /// [`zoom_rect::ViewStep`](super::zoom_rect::ViewStep)).
    pub(super) arrivals: i64,
    /// Which series the offset counts in; moves when that changes meaning.
    pub(super) epoch: u64,
    /// The construction last drawn, to notice one being edited.
    pub(super) construction: Option<Construction>,
}

/// What a press that became a drag is doing.
pub(super) enum Kind {
    /// Dragging the chart; `vertical` is false in a pane, which has no price scale to move.
    Pan { drag: PanGesture },
    /// Dragging the price axis.
    PriceAxis { origin: VerticalViewport },
    /// Dragging the axis of the pane of script `id`.
    PaneAxis { id: u64, origin: VerticalViewport },
    /// Dragging the time axis.
    TimeAxis { origin_visible: usize },
}

/// The drag in progress, with the view to return to if it is cancelled.
pub(super) struct ActiveGesture {
    kind: Kind,
    start: ChartViewport,
    /// Escape was pressed: the drag is ignored until the button comes up.
    cancelled: bool,
}

impl ActiveGesture {
    /// The newest bar moved by `bars`: what the drag measures from moves with the view.
    fn arrived(&mut self, bars: f64) {
        self.start.horizontal.right_offset += bars;
        if let Kind::Pan { drag, .. } = &mut self.kind {
            drag.arrived(bars);
        }
    }
}

/// What the card gives a frame of input handling beyond the response.
pub(super) struct Navigation<'a> {
    pub regions: Regions,
    /// The script panes whose axis can be stretched.
    pub panes: Vec<PaneAxis>,
    /// The price range the axis shows now, if the main chart has one.
    pub shown: Option<PriceRange>,
    pub total: usize,
    pub slot_width: f32,
    /// Uneven slots (Volume Candles).
    pub widths: Option<Arc<BarWidths>>,
    /// The free slots past the newest bar that share the plot with the bars shown.
    pub reserved: usize,
    /// The height the price scale spans: the plot's, less the part the header covers.
    pub scale_height: f32,
    pub logarithmic: bool,
    /// Whether prices grow downward: dragging the chart up then moves toward lower prices.
    pub inverted: bool,
    /// Whether a drawing gesture owns the drag.
    pub drawing_claims: bool,
    /// A click on the chart answers a script's point.
    pub picking: bool,
    pub response: &'a Response,
}

/// The system pointer a plot shows for a cursor mode. The arrow is the platform's own, so nothing
/// is set for it.
fn plot_pointer(shape: crate::model::PointerShape) -> Option<CursorIcon> {
    use crate::model::PointerShape;
    match shape {
        PointerShape::Crosshair => Some(CursorIcon::Crosshair),
        PointerShape::Arrow => None,
        PointerShape::Hidden => Some(CursorIcon::None),
    }
}

impl Navigation<'_> {
    /// The pane whose axis `point` is on.
    fn pane_axis(&self, point: Pos2) -> Option<&PaneAxis> {
        (self.regions.of(point) == Region::PaneAxis)
            .then(|| self.panes.iter().find(|pane| pane.rect.contains(point)))
            .flatten()
    }

    /// What a horizontal limit or move is measured over.
    fn bar_axis(&self) -> BarAxis<'_> {
        BarAxis::new(self.total, self.reserved, self.widths.as_deref())
    }
}

impl ChartCard {
    /// Applies one frame of wheel, trackpad and drag input to the viewport. Returns whether an
    /// Escape press was spent cancelling a drag, so nothing else answers it too.
    pub(super) fn handle_input(&mut self, ui: &egui::Ui, nav: &Navigation<'_>) -> bool {
        let response = nav.response;
        let primary = egui::PointerButton::Primary;

        // A drag that lost its button (focus left the window, the pointer was released outside
        // it) must not stay half-alive.
        if self.gesture.is_some() && !ui.input(|input| input.pointer.primary_down()) {
            self.gesture = None;
        }

        // A row of the legend takes presses from the plot, not the wheel.
        let wheeled = response.hovered() || self.legend_has_pointer(ui.ctx());
        if wheeled && !self.snapshot_select {
            self.scroll_and_zoom(ui, nav);
        }

        if response.drag_started_by(primary)
            && !nav.drawing_claims
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            self.begin_gesture(nav, origin);
        }

        let escaped = self
            .gesture
            .as_ref()
            .is_some_and(|active| !active.cancelled)
            && ui.input(|input| input.key_pressed(egui::Key::Escape));
        if escaped {
            self.cancel_gesture();
        }

        if response.dragged_by(primary)
            && let Some(total) = response.total_drag_delta()
        {
            self.update_gesture(nav, (total.x, total.y));
        }
        if response.drag_stopped_by(primary) {
            self.gesture = None;
        }

        self.viewport.horizontal.clamp(nav.bar_axis());
        self.set_cursor(ui, nav);
        escaped
    }

    /// TradingView's rule (Lightweight Charts' `shiftVisibleRangeOnNewBar`): a bar that arrives
    /// while the previous newest bar is on screen keeps the offset, so the chart slides left by a
    /// slot and the new bar appears where the newest one was, wherever the user has scrolled to.
    /// Only a chart whose newest bar is already out of view is held on its bars: the offset counts
    /// from the newest bar, so it moves as that one does. Older bars loading need no such care: the
    /// offset never counted them.
    ///
    /// The newest bar also moves back, when a replay cuts the series. The same rule holds, so a
    /// start picked in history stays where it was picked; where that would leave the whole series
    /// left of the plot, the view goes to the newest bar instead.
    pub(super) fn keep_view_on_its_bars(&mut self, bars: &[Kline]) {
        let moved = self
            .bars_drawn
            .seen
            .and_then(|seen| seen.newest_moved(bars));
        if let Some(moved) = moved.filter(|moved| *moved != 0) {
            // Counted for every view, shown or stored: a stored one is translated by it.
            self.bars_drawn.arrivals += moved;
            if !self.viewport.horizontal.shows_newest(self.reserved_slots()) {
                let moved = moved as f64;
                self.viewport.horizontal.right_offset += moved;
                if let Some(zoom) = self.wheel_zoom.as_mut() {
                    zoom.arrived(moved);
                }
                if let Some(active) = self.gesture.as_mut() {
                    active.arrived(moved);
                }
                let view = &mut self.viewport.horizontal;
                if moved < 0.0 && view.right_offset <= 0.5 - view.visible as f64 {
                    view.follow_latest();
                }
            }
        }
        self.bars_drawn.seen = BarsSeen::of(bars);
    }

    /// The wheel zooms the bars about the right edge; Ctrl/⌘ with the wheel, and a pinch, zoom
    /// them about the pointer; either over the price axis stretches the price range. A sideways
    /// swipe scrolls through time.
    fn scroll_and_zoom(&mut self, ui: &egui::Ui, nav: &Navigation<'_>) {
        let zoom_modifier = ui
            .ctx()
            .options(|options| options.input_options.zoom_modifier);
        let (scroll, wheel, pinch) = ui.input(|input| {
            (
                input.smooth_scroll_delta,
                wheel::steps(
                    &input.events,
                    zoom_modifier,
                    crate::service::system::mouse::wheel_line_pixels,
                ),
                wheel::pinch(input),
            )
        });
        let pointer = nav
            .response
            .hover_pos()
            .or_else(|| ui.ctx().pointer_latest_pos());
        let on_price_axis = nav.shown.is_some()
            && pointer.is_some_and(|point| nav.regions.of(point) == Region::PriceAxis);
        if scroll.x.abs() > scroll.y.abs() {
            // Swiping right moves the chart right, as dragging does.
            let horizontal = &mut self.viewport.horizontal;
            horizontal.pan(
                horizontal.right_offset,
                scroll.x,
                nav.slot_width.max(1.0),
                nav.bar_axis(),
            );
        }
        // Keep raw notches separate for the speed and clamp rules. Only the transition to
        // their combined destination is smoothed.
        let before = self.viewport.horizontal;
        for step in wheel {
            let pane = pointer.and_then(|point| Some((point, nav.pane_axis(point)?)));
            if let Some((point, pane)) = pane {
                let factor = wheel::price_factor(
                    step.pixels,
                    pane.area.bottom() - point.y,
                    pane.area.height(),
                );
                self.stretch_pane(pane.id, factor);
                continue;
            }
            match pointer.filter(|_| on_price_axis) {
                Some(point) => {
                    let plot = nav.regions.plot;
                    let factor =
                        wheel::price_factor(step.pixels, plot.bottom() - point.y, plot.height());
                    self.stretch_prices(factor, nav);
                }
                None => {
                    let anchor = if step.about_pointer {
                        self.pointer_anchor(pointer, nav)
                    } else {
                        1.0
                    };
                    self.zoom_by(wheel::time_factor(step.pixels), anchor, nav);
                }
            }
        }
        if self.viewport.horizontal != before && ui.style().animation_time > 0.0 {
            self.start_wheel_zoom(ui, nav, before);
        }
        // A pinch spreading the fingers (above 1) shows fewer bars.
        if pinch.is_finite() && pinch > 0.0 && pinch != 1.0 {
            self.wheel_zoom = None;
            let factor = f64::from((1.0 / pinch).clamp(0.5, 2.0));
            if let Some(pane) = pointer.and_then(|point| nav.pane_axis(point)) {
                self.stretch_pane(pane.id, factor);
            } else if on_price_axis {
                self.stretch_prices(factor, nav);
            } else {
                self.zoom_by(factor, self.pointer_anchor(pointer, nav), nav);
            }
        }
    }

    /// Where the pointer is across the plot, 0 at its left edge and 1 at its right; off the plot
    /// the right edge.
    fn pointer_anchor(&self, pointer: Option<Pos2>, nav: &Navigation<'_>) -> f64 {
        let plot = nav.regions.plot;
        pointer.map_or(1.0, |point| {
            f64::from((point.x - plot.left()) / plot.width().max(1.0))
        })
    }

    /// Shows `factor` times the bars, the slot at `anchor` (a fraction of the plot's width)
    /// staying where it is.
    fn zoom_by(&mut self, factor: f64, anchor: f64, nav: &Navigation<'_>) {
        let horizontal = &mut self.viewport.horizontal;
        // The bars shown are whole, so a smooth scroll of less than one bar a frame would round
        // away: the unrounded count is kept while it still is the one shown.
        let from = if self.zoom_exact.round() as usize == horizontal.visible {
            self.zoom_exact
        } else {
            horizontal.visible as f64
        };
        let wanted = from * factor;
        horizontal.zoom_at(wanted.round() as usize, anchor, nav.bar_axis());
        self.zoom_exact = if wanted.round() as usize == horizontal.visible {
            wanted
        } else {
            horizontal.visible as f64
        };
    }

    /// Shows `factor` times the price range about its centre, as dragging the price axis does.
    fn stretch_prices(&mut self, factor: f64, nav: &Navigation<'_>) {
        let from = self.viewport.vertical;
        self.viewport
            .vertical
            .stretch(&from, factor, nav.logarithmic);
    }

    /// The stretch of the pane of script `id`, as the price axis' is told.
    fn pane_viewport(&self, id: u64) -> VerticalViewport {
        let zoom = self
            .instances
            .iter()
            .find(|instance| instance.id == id)
            .and_then(|instance| instance.pane.zoom);
        VerticalViewport {
            zoom: zoom.unwrap_or(1.0),
            manual: None,
        }
    }

    fn set_pane_zoom(&mut self, id: u64, zoom: f64) {
        if let Some(instance) = self.instances.iter_mut().find(|i| i.id == id) {
            instance.pane.zoom = (zoom != 1.0).then_some(zoom);
        }
    }

    /// Shows `factor` times the values of a pane about their centre.
    fn stretch_pane(&mut self, id: u64, factor: f64) {
        let mut scale = self.pane_viewport(id);
        scale.stretch(&scale.clone(), factor, false);
        self.set_pane_zoom(id, scale.zoom);
    }

    /// Every pane's axis back to the range its script fits.
    pub(super) fn reset_pane_scales(&mut self) {
        for instance in &mut self.instances {
            instance.pane.zoom = None;
        }
    }

    fn begin_gesture(&mut self, nav: &Navigation<'_>, origin: Pos2) {
        let start = self.viewport;
        let region = nav.regions.of(origin);
        let kind = match region {
            Region::PaneAxis if let Some(pane) = nav.pane_axis(origin) => Kind::PaneAxis {
                id: pane.id,
                origin: self.pane_viewport(pane.id),
            },
            // A folded pane's strip has no scale: it pans, as the rest of a pane does.
            Region::Plot | Region::Pane | Region::PaneAxis => {
                // Only the main plot has prices to move; a pane scrolls through time.
                let shown = nav.shown.filter(|_| region == Region::Plot);
                Kind::Pan {
                    drag: PanGesture::begin(&self.viewport, shown),
                }
            }
            Region::PriceAxis if nav.shown.is_some() => Kind::PriceAxis {
                origin: self.viewport.vertical,
            },
            Region::TimeAxis => Kind::TimeAxis {
                origin_visible: self.viewport.horizontal.visible,
            },
            _ => return,
        };
        self.gesture = Some(ActiveGesture {
            kind,
            start,
            cancelled: false,
        });
    }

    fn update_gesture(&mut self, nav: &Navigation<'_>, (dx, dy): (f32, f32)) {
        let Some(active) = self.gesture.as_mut().filter(|active| !active.cancelled) else {
            return;
        };
        // Dragging an axis up stretches the values taller: a smaller span is shown.
        let taller = 2_f64.powf(f64::from(dy) / f64::from(AXIS_POINTS_PER_DOUBLING));
        match &mut active.kind {
            Kind::PaneAxis { id, origin } => {
                let (id, origin, mut scale) = (*id, *origin, *origin);
                scale.stretch(&origin, taller, false);
                self.set_pane_zoom(id, scale.zoom);
            }
            Kind::Pan { drag } => {
                // Dragged content follows the pointer: on an inverted scale a drag down shows
                // lower prices, not higher.
                let dy = if nav.inverted { -dy } else { dy };
                drag.update(
                    &mut self.viewport,
                    (dx, dy),
                    nav.slot_width,
                    nav.scale_height,
                    nav.bar_axis(),
                    nav.logarithmic,
                );
            }
            Kind::PriceAxis { origin } => {
                self.viewport
                    .vertical
                    .stretch(origin, taller, nav.logarithmic);
            }
            Kind::TimeAxis { origin_visible } => {
                // Dragging right spreads the bars apart, so fewer fit.
                let factor = 2_f64.powf(-f64::from(dx) / f64::from(TIME_POINTS_PER_DOUBLING));
                self.viewport
                    .horizontal
                    .stretch(*origin_visible, factor, nav.bar_axis());
            }
        }
    }

    /// Escape: the view goes back to where the press found it.
    fn cancel_gesture(&mut self) {
        if let Some(active) = self.gesture.as_mut() {
            self.viewport = active.start;
            active.cancelled = true;
            if let Kind::PaneAxis { id, origin } = active.kind {
                self.set_pane_zoom(id, origin.zoom);
            }
        }
    }

    fn set_cursor(&mut self, ui: &egui::Ui, nav: &Navigation<'_>) {
        self.dot_shown = false;
        let icon = match &self.gesture {
            Some(active) if active.cancelled => None,
            Some(ActiveGesture {
                kind: Kind::Pan { .. },
                ..
            }) => Some(CursorIcon::Grabbing),
            Some(ActiveGesture {
                kind: Kind::PriceAxis { .. } | Kind::PaneAxis { .. },
                ..
            }) => Some(CursorIcon::ResizeVertical),
            Some(ActiveGesture {
                kind: Kind::TimeAxis { .. },
                ..
            }) => Some(CursorIcon::ResizeHorizontal),
            None if nav.drawing_claims => None,
            None => nav
                .response
                .hover_pos()
                .map(|point| nav.regions.of(point))
                .and_then(|region| match region {
                    // A click here answers the point being asked: the hand, as TradingView shows.
                    Region::Plot | Region::Pane if nav.picking => Some(CursorIcon::PointingHand),
                    // A drawing or its tool chose a cursor already: it keeps it.
                    Region::Plot | Region::Pane
                        if !self.layer.is_over_drawing()
                            && ui.ctx().output(|output| output.cursor_icon)
                                == CursorIcon::Default =>
                    {
                        plot_pointer(self.cursor.caps().pointer)
                    }
                    Region::PriceAxis => Some(CursorIcon::ResizeVertical),
                    Region::PaneAxis => nav
                        .response
                        .hover_pos()
                        .and_then(|point| nav.pane_axis(point))
                        .map(|_| CursorIcon::ResizeVertical),
                    Region::TimeAxis => Some(CursorIcon::ResizeHorizontal),
                    _ => None,
                }),
        };
        self.dot_shown = icon == Some(CursorIcon::None);
        if let Some(icon) = icon {
            ui.ctx().set_cursor_icon(icon);
        }
    }

    /// A double click on an axis puts it back: the price axis to autoscale at its natural scale,
    /// the time axis to the newest bars at the natural spacing.
    pub(super) fn handle_axis_double_click(&mut self, response: &Response, nav: &Navigation<'_>) {
        if !response.double_clicked_by(egui::PointerButton::Primary) {
            return;
        }
        let Some(point) = response.interact_pointer_pos() else {
            return;
        };
        match nav.regions.of(point) {
            Region::PriceAxis => self.viewport.vertical.reset(),
            Region::TimeAxis => self.viewport.horizontal = Default::default(),
            Region::PaneAxis => {
                if let Some(pane) = nav.pane_axis(point) {
                    self.set_pane_zoom(pane.id, 1.0);
                }
            }
            _ => {}
        }
        self.gesture = None;
    }

    /// Applies a navigation button to the one viewport the wheel and the drag also drive.
    pub(super) fn apply_navigation<'a>(&mut self, action: NavAction, axis: impl Into<BarAxis<'a>>) {
        let axis = axis.into();
        let visible = self.viewport.horizontal.visible;
        let offset = self.viewport.horizontal.right_offset;
        let step = (visible / 5).max(1) as f64;
        let maximum = self.viewport.horizontal.offset_limits(axis).1;
        match action {
            NavAction::ZoomIn => self.set_zoom(
                (visible as f32 * 0.8).round() as usize,
                visible.saturating_sub(1),
                axis,
            ),
            NavAction::ZoomOut => {
                self.set_zoom((visible as f32 * 1.25).round() as usize, visible + 1, axis)
            }
            // The chart's right edge moves back in time: older bars come into view.
            NavAction::ScrollLeft => {
                self.viewport.horizontal.right_offset = axis.moved(offset, step).min(maximum);
            }
            // The buttons stop at the newest bar; only a drag goes on into empty space.
            NavAction::ScrollRight => {
                if offset > 0.0 {
                    self.viewport.horizontal.right_offset = axis.moved(offset, -step).max(0.0);
                }
            }
            NavAction::Reset => self.reset_view(),
            NavAction::ScrollToLatest => self.scroll_to_latest(),
            NavAction::GoTo => self.go_to.requested = true,
        }
        self.viewport.horizontal.clamp(axis);
    }

    /// Sets how many candles are in view, at least one away from the current count when `forced`
    /// says where a rounded factor would stand still.
    fn set_zoom(&mut self, wanted: usize, forced: usize, axis: BarAxis) {
        let visible = self.viewport.horizontal.visible;
        let next = if wanted == visible { forced } else { wanted };
        let floor = self.viewport.horizontal.floor();
        self.viewport.horizontal.visible = next.clamp(floor, HorizontalViewport::max_visible(axis));
    }
}
