//! What the pointer did over the cards: the crosshair it leaves for the next frame, the chart's own
//! menu, and the press and the zoom that other charts answer.

use crate::model::Anchor;
use crate::ui::{ChartPointer, ContextRequest, CrosshairInfo, ViewMove};
use crate::workspace::ChartWorkspace;
use eframe::egui;

/// Where the pointer is, and the menu it asked for.
#[derive(Default)]
pub(super) struct PointerNotes {
    crosshair: Option<CrosshairInfo>,
    hover: Option<(u64, Anchor)>,
    menu: Option<(u64, ContextRequest)>,
}

impl PointerNotes {
    /// `previous` is the crosshair this frame drew. The chart that owned it keeps it while the
    /// pointer is on a control over its plot, unless the pointer is on a plot of some chart.
    pub(super) fn collect(
        &mut self,
        chart_id: u64,
        pointer: &ChartPointer,
        previous: Option<CrosshairInfo>,
    ) {
        self.crosshair = pointer
            .crosshair(chart_id)
            .or(self.crosshair)
            .or_else(|| pointer.held_crosshair(previous, chart_id));
        if let Some(anchor) = pointer.hover_anchor {
            self.hover = Some((chart_id, anchor));
        }
        if let Some(request) = &pointer.context {
            self.menu = Some((chart_id, request.clone()));
        }
    }
}

impl ChartWorkspace {
    pub(super) fn apply_pointer(&mut self, ctx: &egui::Context, notes: PointerNotes) {
        let previous = std::mem::replace(&mut self.crosshair, notes.crosshair);
        if self.crosshair != previous {
            ctx.request_repaint();
        }
        if let Some((chart_id, anchor)) = notes.hover {
            self.note_hover(chart_id, Some(anchor));
        }
        if let Some((chart_id, request)) = notes.menu {
            self.open_context_menu(chart_id, request);
        }
    }

    /// One measurement at a time: the next press on another chart takes it off. The Ruler's goes
    /// with it while Keep drawing is on; off, it stays until the press that puts the tool down
    /// (`ends_measurement` in the drawing layer).
    pub(super) fn end_measurements_beside(&mut self, pressed: u64) {
        let keep_drawing = self.tools.keeps_drawing();
        for chart in self.charts.iter_mut().filter(|chart| chart.id != pressed) {
            if keep_drawing {
                chart.drop_rulers();
            } else {
                chart.chart.end_measure();
            }
        }
    }

    /// A zoom puts the tool down, is an undo step, and the chart it was made on becomes the
    /// focused one, which is the one Zoom out goes back on. Every chart is asked, so none keeps
    /// a stale flag.
    pub(super) fn apply_zooms(&mut self) {
        let zoomed: Vec<(u64, _)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| chart.chart.take_zoomed().map(|before| (chart.id, before)))
            .collect();
        for &(chart_id, before) in &zoomed {
            self.remember_view(chart_id, before, ViewMove::Back);
        }
        if let Some(&(chart_id, _)) = zoomed.last() {
            self.tools.put_down();
            self.focus_chart(chart_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::HoverLevel;

    fn crosshair(owner_id: u64) -> CrosshairInfo {
        CrosshairInfo {
            frozen: false,
            owner_id,
            x_fraction: 0.25,
            time: Some(crate::model::chart::sync::BarPeriod {
                from: 1_700_000_000_000,
                until: 1_700_003_600_000,
                dated: false,
                opens: 1_700_000_000_000,
            }),
            level: Some(HoverLevel::Price(12.5)),
        }
    }

    #[test]
    fn a_frozen_crosshair_stays_where_it_was_and_only_for_its_own_chart() {
        let on_card = ChartPointer {
            on_control: true,
            ..Default::default()
        };
        let freeze = |previous, chart_id| on_card.held_crosshair(previous, chart_id);
        assert!(
            ChartPointer::default()
                .held_crosshair(Some(crosshair(3)), 3)
                .is_none(),
            "a pointer that is not on the card holds nothing"
        );
        let frozen = freeze(Some(crosshair(3)), 3).expect("kept");
        assert!(frozen.frozen);
        assert_eq!(
            (frozen.x_fraction, frozen.time, frozen.level),
            (0.25, crosshair(3).time, Some(HoverLevel::Price(12.5)))
        );
        assert!(
            freeze(Some(crosshair(3)), 4).is_none(),
            "another chart's is dropped"
        );
        assert!(freeze(None, 3).is_none());
        // Freezing again changes nothing: the pointer stays on the card for many frames.
        assert!(freeze(Some(frozen), 3).is_some_and(|again| again.frozen));
    }
}
