//! A zoom sets the real viewport at once, so a burst of notches, a linked chart and a saved
//! layout all get the same destination. Only what the card draws eases toward it.

use super::super::{ChartCard, frame::FrameData, view::Eased};
use super::{BarAxis, ChartViewport, HorizontalViewport, Navigation, PriceRange, egui};
use crate::model::chart::viewport::ease::{DURATION, HorizontalEase, cubic_out};
use degenview_market_core::Kline;

/// A zoom in motion. The card draws `ease` at `progress`; `destination` is the viewport the
/// zoom set, and any other change to the viewport ends the motion.
#[derive(Clone, Copy)]
pub(in crate::ui::chart::card) struct WheelZoom {
    /// `None` until the first frame that draws it, so a zoom started between frames (a linked
    /// chart following) does not count the wait.
    last_frame: Option<f64>,
    elapsed: f64,
    progress: f64,
    /// A press on the chart holds the painted view until the button is up.
    held: bool,
    total: usize,
    reserved: usize,
    destination: ChartViewport,
    ease: HorizontalEase,
    from_prices: PriceRange,
    from_logarithmic: bool,
    from_axis_width: f32,
}

impl WheelZoom {
    /// Bars that arrived while the view held on to its bars: the destination keeps them in view.
    pub(in crate::ui::chart::card) fn arrived(&mut self, bars: f64) {
        self.destination.horizontal.right_offset += bars;
        self.ease.arrived(bars);
    }
}

/// What a new transition starts from: the view on screen.
struct From {
    prices: PriceRange,
    logarithmic: bool,
    held: bool,
    time: Option<f64>,
}

impl ChartCard {
    /// The wheel moved the viewport from `before`: ease from what is on screen.
    pub(super) fn start_wheel_zoom(
        &mut self,
        ui: &egui::Ui,
        nav: &Navigation<'_>,
        before: HorizontalViewport,
    ) {
        let Some(prices) = nav.shown else { return };
        // A press already down on this chart keeps the painted view until it is released.
        let held = ui.input(|i| i.pointer.any_down()) && nav.response.contains_pointer();
        let from = From {
            prices,
            logarithmic: nav.logarithmic,
            held,
            time: Some(ui.input(|i| i.time)),
        };
        self.begin_ease(before, nav.bar_axis(), from);
    }

    /// A linked chart was moved by another one's zoom: it eases to the new range too, from the
    /// view it last drew.
    pub(in crate::ui::chart::card) fn start_follow_ease(
        &mut self,
        before: HorizontalViewport,
        candles: &[Kline],
    ) {
        let Some(drawn) = &self.last.view else { return };
        let from = From {
            prices: PriceRange::new(drawn.minimum, drawn.maximum),
            logarithmic: drawn.logarithmic,
            held: false,
            time: None,
        };
        let widths = self.bar_widths(candles);
        let axis = BarAxis::new(candles.len(), self.reserved_slots(), widths.as_deref());
        self.begin_ease(before, axis, from);
    }

    /// A transition from the view on screen (a moving one retargets, so a reversal does not
    /// first finish travelling to the previous notch) to the viewport as it is now.
    fn begin_ease(&mut self, before: HorizontalViewport, axis: BarAxis<'_>, from: From) {
        let to = self.viewport.horizontal;
        let (from_span, from_offset) = self.wheel_zoom.map_or_else(
            || ((before.visible + axis.reserved) as f64, before.right_offset),
            |zoom| zoom.ease.at(zoom.progress, axis),
        );
        self.wheel_zoom = Some(WheelZoom {
            last_frame: from.time,
            elapsed: 0.0,
            progress: 0.0,
            held: from.held,
            total: axis.total,
            reserved: axis.reserved,
            destination: self.viewport,
            ease: HorizontalEase {
                from_span,
                from_offset,
                to_span: (to.visible + axis.reserved) as f64,
                to_offset: to.right_offset,
            },
            from_prices: from.prices,
            from_logarithmic: from.logarithmic,
            from_axis_width: self.last.axis_width,
        });
    }

    /// Moves the transition on to this frame, or ends it. Runs before the frame's layout, which
    /// reads how far it has got.
    pub(in crate::ui::chart::card) fn advance_wheel_zoom(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        total: usize,
    ) {
        let reserved = self.reserved_slots();
        let Some(zoom) = &mut self.wheel_zoom else {
            return;
        };
        // Keep the last painted projection under a press. Other charts and controls must not
        // interrupt this chart's transition.
        let (now, pressed, down) =
            ui.input(|i| (i.time, i.pointer.any_pressed(), i.pointer.any_down()));
        if pressed && response.contains_pointer() {
            zoom.held = true;
        }
        if !zoom.held {
            zoom.elapsed += zoom.last_frame.map_or(0.0, |last| now - last);
        }
        zoom.last_frame = Some(now);
        zoom.held &= down;
        if zoom.elapsed >= DURATION
            || self.viewport != zoom.destination
            || zoom.reserved != reserved
            || total < zoom.total
            || self.snapshot_select
            || ui.style().animation_time <= 0.0
        {
            self.wheel_zoom = None;
            return;
        }
        zoom.progress = cubic_out(zoom.elapsed / DURATION);
    }

    pub(in crate::ui::chart::card) fn wheel_zoom_moving(&self) -> bool {
        self.wheel_zoom.is_some_and(|zoom| !zoom.held)
    }

    /// This frame of the transition, as the view reads it.
    pub(in crate::ui::chart::card) fn live_eased(&self, data: &FrameData<'_>) -> Option<Eased> {
        let zoom = self
            .wheel_zoom
            .filter(|zoom| zoom.destination == self.viewport)?;
        let widths = self.weigh(data.bars, data.chart_type);
        let axis = BarAxis::new(data.bars.len(), self.reserved_slots(), widths.as_deref());
        let (span, right_offset) = zoom.ease.at(zoom.progress, axis);
        Some(Eased {
            span,
            right_offset,
            from_prices: zoom.from_prices,
            from_logarithmic: zoom.from_logarithmic,
            from_axis_width: zoom.from_axis_width,
            progress: zoom.progress,
        })
    }

    /// A drag takes the view over at the nearest whole bar count to the one under the press.
    /// Returns whether a transition was ended, so the view is drawn again before the drag reads it.
    pub(in crate::ui::chart::card) fn interrupt_wheel_zoom(&mut self, axis: BarAxis<'_>) -> bool {
        let Some(zoom) = self.wheel_zoom.take() else {
            return false;
        };
        let (span, offset) = zoom.ease.at(zoom.progress, axis);
        let horizontal = &mut self.viewport.horizontal;
        horizontal.visible = (span.round() as usize).saturating_sub(axis.reserved);
        horizontal.right_offset = offset;
        horizontal.clamp(axis);
        self.zoom_exact = horizontal.visible as f64;
        true
    }

    /// The card's view at this frame: the viewport's, or the zoom's in motion. Hit testing and
    /// every layer (the panes included) read the same fractional window.
    pub(in crate::ui::chart::card) fn live_view(
        &mut self,
        data: &FrameData<'_>,
        layout: &super::super::frame::FrameLayout<'_>,
    ) -> Option<super::super::View> {
        let eased = self.live_eased(data);
        let framing = super::super::view::Framing {
            eased,
            ..self.framing()
        };
        let view = self.view(
            framing,
            data.bars,
            (layout.plot, layout.top_inset),
            data.scale_mode,
            data.chart_type,
        )?;
        // The view drew the destination alone if the axis changed kind under it: the
        // transition has nothing more to show.
        if eased.is_some_and(|eased| eased.from_logarithmic != view.scale.logarithmic) {
            self.wheel_zoom = None;
        }
        Some(view)
    }
}
