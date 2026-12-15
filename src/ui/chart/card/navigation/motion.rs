//! Wheel input sets the real viewport immediately, so a burst of notches, a linked chart
//! and a saved layout all get the same destination. Only the live projection eases toward it.

use super::super::{
    ChartCard, View,
    frame::{FrameData, FrameLayout},
};
use super::{BarAxis, ChartViewport, HorizontalViewport, Navigation, PriceRange, egui};
use crate::model::chart::canvas::window_for_span;
use crate::ui::pine::geometry::VisibleBars;

const DURATION: f64 = 0.18;

#[derive(Clone, Copy)]
pub(in crate::ui::chart::card) struct WheelZoom {
    elapsed: f64,
    progress: f64,
    last_frame: f64,
    held: bool,
    total: usize,
    destination: ChartViewport,
    from_span: f64,
    from_offset: f64,
    from_prices: PriceRange,
    from_logarithmic: bool,
    from_axis_width: f32,
    reserved: usize,
}

impl WheelZoom {
    /// Interpolate spacing (the reciprocal of the span). Move the right edge by the
    /// corresponding share of the span change to keep the zoom anchor still, even over
    /// volume-weighted candles.
    fn horizontal(&self, axis: BarAxis<'_>) -> (f64, f64) {
        let progress = self.progress;
        let to = self.destination.horizontal;
        let end = (to.visible + axis.reserved) as f64;
        let span = 1.0 / ((1.0 - progress) / self.from_span + progress / end);
        let share = progress * span / end;
        let shift = axis.right_edge(self.from_offset) - axis.right_edge(to.right_offset);
        (span, axis.moved(self.from_offset, shift * share))
    }
}

impl ChartCard {
    pub(super) fn start_wheel_zoom(
        &mut self,
        ui: &egui::Ui,
        nav: &Navigation<'_>,
        before: HorizontalViewport,
    ) {
        let Some(from_prices) = nav.shown else { return };
        let started = ui.input(|i| i.time);
        // Retarget from the projection already used for this frame's hit tests. A reversal
        // must not finish travelling to the previous notch first.
        let (from_span, from_offset) = self.wheel_zoom.map_or_else(
            || ((before.visible + nav.reserved) as f64, before.right_offset),
            |zoom| zoom.horizontal(nav.bar_axis()),
        );
        self.wheel_zoom = Some(WheelZoom {
            last_frame: started,
            elapsed: 0.0,
            progress: 0.0,
            held: false,
            total: nav.total,
            destination: self.viewport,
            from_span,
            from_offset,
            from_prices,
            from_logarithmic: nav.logarithmic,
            from_axis_width: nav.regions.chart.right() - nav.regions.plot.right(),
            reserved: nav.reserved,
        });
    }

    pub(in crate::ui::chart::card) fn advance_wheel_zoom(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        total: usize,
        layout: &mut FrameLayout<'_>,
    ) {
        let reserved = self.reserved_slots();
        let Some(zoom) = &mut self.wheel_zoom else {
            return;
        };
        // Keep the last painted projection under a drawing press. Other charts and
        // controls must not interrupt this chart's transition.
        let (now, pressed, down) =
            ui.input(|i| (i.time, i.pointer.any_pressed(), i.pointer.any_down()));
        if pressed && response.contains_pointer() {
            zoom.held = true;
        }
        if !zoom.held {
            zoom.elapsed += now - zoom.last_frame;
        }
        zoom.last_frame = now;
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
        let t = (zoom.elapsed / DURATION).clamp(0.0, 1.0);
        zoom.progress = 1.0 - (1.0 - t).powi(3);
        // A change in the number of digits on the axis would otherwise shift every candle
        // in one frame, even while the rest of the projection is easing.
        let old_right = layout.full_rect.right() - zoom.from_axis_width;
        // Keep the layout's visibility decision if either axis leaves no room to plot.
        if old_right > layout.plot.left() && layout.plot.width() > 0.0 {
            layout.plot.max.x = egui::lerp(old_right..=layout.plot.right(), zoom.progress as f32);
        }
    }

    pub(in crate::ui::chart::card) fn wheel_zoom_moving(&self) -> bool {
        self.wheel_zoom.is_some_and(|zoom| !zoom.held)
    }

    /// Start a drag at the nearest whole bar count to the projection under the press.
    pub(super) fn interrupt_wheel_zoom(&mut self, axis: BarAxis<'_>) {
        if let Some(zoom) = self.wheel_zoom.take() {
            let (span, offset) = zoom.horizontal(axis);
            let horizontal = &mut self.viewport.horizontal;
            horizontal.visible = (span.round() as usize).saturating_sub(axis.reserved);
            horizontal.right_offset = offset;
            horizontal.clamp(axis);
            self.zoom_exact = horizontal.visible as f64;
        }
    }

    /// Hit testing and every layer (including the panes) share the same fractional window.
    pub(in crate::ui::chart::card) fn live_view(
        &mut self,
        data: &FrameData<'_>,
        layout: &FrameLayout<'_>,
    ) -> Option<View> {
        let plot = layout.plot;
        let mut view = self.view(
            self.framing(),
            data.bars,
            (plot, layout.top_inset),
            data.scale_mode,
            data.chart_type,
        )?;
        if let Some(zoom) = self
            .wheel_zoom
            .filter(|zoom| zoom.destination == self.viewport)
        {
            // A nonpositive bar can force a linear fallback. Switch the window and
            // its scale together so that bar is never projected on a logarithmic axis.
            if zoom.from_logarithmic != view.scale.logarithmic {
                self.wheel_zoom = None;
                return Some(view);
            }
            let progress = zoom.progress;
            let axis = BarAxis::new(data.bars.len(), view.reserved, view.widths.as_deref());
            let (span, offset) = zoom.horizontal(axis);
            let window = window_for_span(axis.total, span, offset, axis.reserved, axis.widths);
            if window.start == window.end {
                return Some(view);
            }
            view.scale.reference =
                crate::model::chart::price_scale::reference_from(data.bars[window.start].close);
            view.start = window.start;
            view.end = window.end;
            view.lead = window.lead;
            view.slot_width = plot.width() / span as f32;
            view.visible = VisibleBars::from_window(window, axis.total);
            let scale = &mut view.scale;
            let prices = zoom.from_prices.interpolate(
                PriceRange::new(scale.minimum, scale.maximum),
                progress,
                scale.logarithmic,
            );
            scale.minimum = prices.minimum;
            scale.maximum = prices.maximum;
        }
        Some(view)
    }
}
