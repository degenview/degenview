//! What a chart plot draws while a replay is open: the start-picker marker and the
//! "this chart is time-travelled" border and badge.

use crate::i18n::tr;
use crate::model::chart::viewport::zoom::Slots;
use crate::ui::{replay::bar, theme};
use eframe::egui::{Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2};

/// What a click on a candle while selecting is for: it decides the marker's words and colour.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PickKind {
    /// "Start here": where a replay begins.
    #[default]
    Replay,
    /// "Stop here": the bar the debugger should stop at.
    StopAtBar,
    /// A drag over the bars whose Pine log messages the logs pane lists (`chart_card::logs_range`).
    LogsRange,
}

/// Per-frame exchange between the workspace and one chart card's replay overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReplayChartFrame {
    /// In: "click a candle" mode. Drawing input is bypassed while it is on.
    pub selecting: bool,
    /// In: a replay is open on this chart.
    pub active: bool,
    /// Out: `open_time` (ms) of the candle clicked while selecting.
    pub picked_ms: Option<i64>,
    /// Out: the open times (ms, first and last) of the bars dragged over in
    /// [`PickKind::LogsRange`] mode.
    pub picked_range: Option<(i64, i64)>,
}

/// The colour of the bar range the logs pane lists, on the chart and on its pill.
pub fn range_accent() -> Color32 {
    crate::ui::kit::ACCENT
}

/// Index of the candle whose slot contains `x`, or `None` over blank space.
pub(in crate::ui) fn candle_at(x: f32, slots: &Slots, start: usize, count: usize) -> Option<usize> {
    if slots.width <= 0.0 {
        return None;
    }
    // Only a bar from `start` on: what lies left of it is blank space or not shown.
    let index = usize::try_from(slots.at(x).floor() as isize).ok()?;
    (index >= start && index < count).then_some(index)
}

/// The words that go with a pick marker. They are painted once the chart's readouts are, so that
/// they can stand under them.
pub(in crate::ui) struct PickTag {
    x: f32,
    text: String,
    fill: Color32,
    ink: Color32,
}

/// Between a pick's tag and what is above it.
const TAG_GAP: f32 = 6.0;

impl PickTag {
    pub(in crate::ui) fn new(x: f32, text: String, fill: Color32) -> Self {
        Self {
            x,
            text,
            fill,
            ink: Color32::WHITE,
        }
    }

    /// Paints the tag at the top of `free`, the part of the plot that nothing is written on.
    /// Returns where it stands.
    pub(in crate::ui) fn paint(self, painter: &Painter, free: Rect) -> Rect {
        // Readouts that fill the plot leave it at the foot, over them.
        self.paint_where(painter, free, |height| {
            (free.top() + TAG_GAP + height / 2.0).min(free.bottom() - height / 2.0)
        })
    }

    /// Paints the tag in `plot`, centred on the height `y`.
    pub(in crate::ui) fn paint_at(self, painter: &Painter, plot: Rect, y: f32) -> Rect {
        self.paint_where(painter, plot, |_| y)
    }

    /// Near either side of `bounds` the tag moves in so that the words stay whole.
    fn paint_where(
        self,
        painter: &Painter,
        bounds: Rect,
        centre_y: impl FnOnce(f32) -> f32,
    ) -> Rect {
        let words = painter.layout_no_wrap(self.text, FontId::monospace(10.5), self.ink);
        let size = words.size() + Vec2::new(16.0, 6.0);
        let x = crate::ui::kit::fit::keep_within(
            self.x,
            bounds.left() + size.x / 2.0,
            bounds.right() - size.x / 2.0,
        );
        let tag = Rect::from_center_size(Pos2::new(x, centre_y(size.y)), size);
        painter.rect_filled(tag, 999.0, self.fill);
        painter.galley(tag.center() - words.size() / 2.0, words, self.ink);
        tag
    }
}

/// Marker at `x`: a line and the hidden future dimmed. Returns its "Start here" tag, which reads
/// `time`, to be painted over the chart's readouts.
pub(in crate::ui) fn paint_selection(
    painter: &Painter,
    plot: Rect,
    x: f32,
    time: String,
    kind: PickKind,
) -> PickTag {
    let (words, accent) = match kind {
        PickKind::Replay => (tr!("Start here"), theme::REPLAY),
        PickKind::StopAtBar => (tr!("Stop here"), theme::editor_debug_line()),
        PickKind::LogsRange => (tr!("Logs"), range_accent()),
    };
    let clipped = painter.with_clip_rect(plot);
    clipped.rect_filled(
        Rect::from_min_max(Pos2::new(x, plot.top()), plot.right_bottom()),
        0.0,
        Color32::from_black_alpha(36),
    );
    clipped.line_segment(
        [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
        Stroke::new(1.5, accent),
    );
    let mut tag = PickTag::new(
        x,
        tr!("{words} · {time}", words = words, time = time),
        accent,
    );
    if kind == PickKind::StopAtBar && !theme::is_light() {
        tag.ink = Color32::BLACK;
    }
    tag
}

/// The card itself has the replay border and header badge; show a plot badge only when
/// the narrow header cannot fit its own.
pub(in crate::ui) fn paint_active(painter: &Painter, plot: Rect) {
    if plot.width() < 430.0 {
        bar::badge(painter, Pos2::new(plot.right() - 8.0, plot.top() + 8.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picks_tag_stands_under_what_is_written_on_the_plot() {
        let ctx = eframe::egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
            let at = |x, top| {
                let free = plot.with_min_y(top);
                PickTag::new(x, "Start here".to_owned(), Color32::RED).paint(ui.painter(), free)
            };
            for readouts in [0.0, 40.0, 200.0] {
                assert!((at(200.0, readouts).top() - readouts - TAG_GAP).abs() < 0.01);
            }
            assert!(plot.contains_rect(at(2.0, 40.0)));
            assert!(plot.contains_rect(at(399.0, 40.0)));
            assert!((at(200.0, 295.0).bottom() - plot.bottom()).abs() < 0.01);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn candle_under_the_pointer() {
        // 10 slots of 100px starting at x=0, candles 3..8 shown, no blanks.
        let slots = |first| Slots {
            first,
            left: 0.0,
            width: 100.0,
            widths: None,
        };
        assert_eq!(candle_at(50.0, &slots(3.0), 3, 20), Some(3));
        assert_eq!(candle_at(250.0, &slots(3.0), 3, 20), Some(5));
        // Blank slots on the left push candles right.
        assert_eq!(candle_at(150.0, &slots(-2.0), 0, 5), None);
        assert_eq!(candle_at(250.0, &slots(-2.0), 0, 5), Some(0));
        // Past the last candle.
        assert_eq!(candle_at(950.0, &slots(15.0), 15, 20), None);
        assert_eq!(candle_at(-5.0, &slots(0.0), 0, 20), None);
    }
}
