//! The locked vertical cursor line: a line pinned to a time, kept when the pointer moves on.
//!
//! It belongs to the chart (view state, like the maximized pane), is placed through the chart's
//! own projection so it stays on its time through pans, zooms and resizes, and is clipped to the
//! plot and to each script pane. It is neither a drawing nor part of linked-chart navigation.

use super::scene::Scene;
use super::{ChartCard, Projection};
use crate::model::chart::canvas::COLLAPSED_PANE_HEIGHT;
use crate::ui::chart::canvas;

impl ChartCard {
    /// The time the vertical cursor line is locked at, if it is.
    pub fn time_lock(&self) -> Option<i64> {
        self.marks.lock
    }

    /// Locks the line at `time_ms`, or releases it.
    pub fn set_time_lock(&mut self, time_ms: Option<i64>) {
        self.marks.lock = time_ms;
    }

    pub(super) fn draw_time_lock(&self, scene: &Scene, projection: &Projection) {
        let (painter, layout) = (scene.painter, scene.layout);
        let plot = layout.plot;
        let Some(time_ms) = self.marks.lock else {
            return;
        };
        let x = projection.x(time_ms);
        if !x.is_finite() || x < plot.left() || x > plot.right() {
            return;
        }
        let line = layout.style.crosshair;
        if layout.main_visible {
            canvas::vertical(painter, x, (plot.top(), plot.bottom()), line);
        }
        for pane in &layout.pane_rects {
            if pane.height() > COLLAPSED_PANE_HEIGHT {
                canvas::vertical(painter, x, (pane.top(), pane.bottom()), line);
            }
        }
        let shown = projection.times.open_of(time_ms);
        self.paint_time_tag(scene, x, shown);
    }
}
