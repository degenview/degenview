//! The bars the Pine logs pane lists: marking them with a drag on the chart, and the band that
//! shows them afterwards.
//!
//! Like the locked cursor line the band is view state: neither a drawing nor part of linked
//! navigation, never saved, placed through the chart's own projection so it stays on its bars
//! through pans and zooms. The drag reuses the replay picker's plumbing (`ReplayChartFrame`,
//! `PickKind`): the owner turns `selecting` on, this paints the pending band and answers with
//! `picked_range`; the owner stores it in the pane's filter and hands it back through
//! [`ChartCard::set_logs_range`].

use super::{ChartCard, Projection, View};
use crate::i18n::tr;
use crate::model::chart::canvas::COLLAPSED_PANE_HEIGHT;
use crate::model::chart::viewport::zoom::Slots;
use crate::ui::chart::canvas::CanvasStyle;
use crate::ui::chart::time_tag;
use crate::ui::replay::overlay::{self, PickTag, ReplayChartFrame};
use degenview_market_core::market::bucket::Grid;
use eframe::egui::{self, Id, Painter, Pos2, Rect, Response, Stroke};

/// The candle whose slot holds `x`, the nearest end when `x` is past the candles: a drag that
/// leaves the plot still ends on the first or last candle shown.
fn candle_clamped(x: f32, slots: &Slots, start: usize, end: usize) -> Option<usize> {
    if slots.width <= 0.0 || end <= start {
        return None;
    }
    let slot = slots.at(x).floor() as isize;
    Some(slot.clamp(start as isize, end as isize - 1) as usize)
}

impl View {
    fn candle_clamped(&self, x: f32, plot: Rect) -> Option<usize> {
        candle_clamped(x, &self.slots(plot), self.start, self.end)
    }
}

impl ChartCard {
    /// The bars the logs pane is listing (open times, both ends included), if it is limiting them.
    #[cfg(test)]
    pub fn logs_range(&self) -> Option<(i64, i64)> {
        self.logs_range
    }

    /// Shows the band over the bars the logs pane lists, or takes it away.
    pub fn set_logs_range(&mut self, range: Option<(i64, i64)>) {
        self.logs_range = range;
    }

    /// "Drag over the bars" mode: the candle under the pointer is outlined, a drag paints the band
    /// from where it began, and letting go (or a click on one candle) answers with the open times
    /// of its ends in `replay.picked_range`. Panning is off meanwhile, see `drawing_claims` in
    /// `body.rs`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_range_pick(
        &self,
        ui: &egui::Ui,
        response: &Response,
        painter: &Painter,
        plot: Rect,
        time_of: &dyn Fn(usize) -> i64,
        view: &View,
        grid: Grid,
        replay: &mut ReplayChartFrame,
    ) -> Option<PickTag> {
        let anchor_id = Id::unique(("logs-range-anchor", response.id));
        let accent = overlay::range_accent();
        let pointer = response
            .hover_pos()
            .or_else(|| ui.input(|input| input.pointer.latest_pos()));
        let under = pointer
            .filter(|point| plot.contains(*point) || response.dragged() || response.drag_stopped())
            .and_then(|point| view.candle_clamped(point.x, plot));
        let under = under?;
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        if response.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui
                .input(|input| input.pointer.press_origin())
                .and_then(|point| view.candle_clamped(point.x, plot))
                .unwrap_or(under);
            ui.ctx()
                .data_mut(|data| data.insert_temp(anchor_id, origin));
        }
        let anchor: Option<usize> = ui.ctx().data(|data| data.get_temp(anchor_id));
        let from = anchor.filter(|_| response.dragged() || response.drag_stopped());
        let (first, last) = match from {
            Some(anchor) => (anchor.min(under), anchor.max(under)),
            None => (under, under),
        };
        let slots = view.slots(plot);
        let band = Rect::from_min_max(
            Pos2::new(slots.x(first as f64), plot.top()),
            Pos2::new(slots.x(last as f64 + 1.0), plot.bottom()),
        )
        .intersect(plot);
        let clipped = painter.with_clip_rect(plot);
        clipped.rect_filled(band, 0.0, accent.gamma_multiply(0.18));
        for x in [band.left(), band.right()] {
            clipped.line_segment(
                [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                Stroke::new(1.5, accent),
            );
        }
        let text = if from.is_some() {
            let (from, to) = (time_of(first), time_of(last));
            let appearance = self.appearance();
            tr!(
                "Logs · {range}",
                range = time_tag::span(
                    from,
                    to,
                    self.timeframe,
                    grid,
                    appearance.date_format,
                    appearance.time_format,
                )
            )
        } else {
            tr!("Logs · drag over the bars").to_owned()
        };

        if response.drag_stopped() {
            if from.is_some() {
                replay.picked_range = Some((time_of(first), time_of(last)));
            }
            ui.ctx().data_mut(|data| data.remove::<usize>(anchor_id));
        } else if response.clicked() {
            replay.picked_range = Some((time_of(under), time_of(under)));
            ui.ctx().data_mut(|data| data.remove::<usize>(anchor_id));
        }
        Some(PickTag::new(band.center().x, text, accent))
    }

    /// The band over the bars the pane lists, across the plot and every script pane.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_logs_range(
        &self,
        painter: &Painter,
        projection: &Projection,
        plot: Rect,
        pane_rects: &[Rect],
        _style: &CanvasStyle,
        main_visible: bool,
    ) {
        let Some((from_ms, to_ms)) = self.logs_range else {
            return;
        };
        let (from, to) = (from_ms.min(to_ms), from_ms.max(to_ms));
        let left = projection.x(from) - projection.width_at_time(from) / 2.0;
        let right = projection.x(to) + projection.width_at_time(to) / 2.0;
        if !(left.is_finite() && right.is_finite()) || right < plot.left() || left > plot.right() {
            return;
        }
        let accent = overlay::range_accent();
        let mut spans = Vec::new();
        if main_visible {
            spans.push((plot.top(), plot.bottom()));
        }
        spans.extend(
            pane_rects
                .iter()
                .filter(|pane| pane.height() > COLLAPSED_PANE_HEIGHT)
                .map(|pane| (pane.top(), pane.bottom())),
        );
        for (top, bottom) in spans {
            let band = Rect::from_min_max(
                Pos2::new(left.max(plot.left()), top),
                Pos2::new(right.min(plot.right()), bottom),
            );
            painter.rect_filled(band, 0.0, accent.gamma_multiply(0.12));
            for x in [left, right] {
                if x >= plot.left() && x <= plot.right() {
                    painter.line_segment(
                        [Pos2::new(x, top), Pos2::new(x, bottom)],
                        Stroke::new(1.0, accent.gamma_multiply(0.7)),
                    );
                }
            }
        }
        if main_visible {
            let centre = (left.max(plot.left()) + right.min(plot.right())) / 2.0;
            PickTag::new(centre, tr!("Logs").to_owned(), accent).paint_at(
                painter,
                plot,
                plot.bottom() - 12.0,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_candle_is_clamped_to_the_ones_shown() {
        // Slots of 100px, candles 3..8 shown.
        let slots = |width| Slots {
            first: 3.0,
            left: 0.0,
            width,
            widths: None,
        };
        let at = |x| candle_clamped(x, &slots(100.0), 3, 8);
        assert_eq!(at(-500.0), Some(3));
        assert_eq!(at(50.0), Some(3));
        assert_eq!(at(250.0), Some(5));
        assert_eq!(at(9_000.0), Some(7));
        assert_eq!(candle_clamped(10.0, &slots(0.0), 3, 8), None);
        assert_eq!(candle_clamped(10.0, &slots(100.0), 0, 0), None);
    }
}
