//! What a chart plot draws while a replay is open: the start-picker marker and the
//! "this chart is time-travelled" border and badge.

use crate::i18n::tr;
use crate::model::chart::viewport::zoom::Slots;
use crate::ui::kit::time_text;
use crate::ui::{replay::bar, theme};
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, Vec2};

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

/// Marker at `x`: a line, a "Start here" tag, and the hidden future dimmed.
pub(in crate::ui) fn paint_selection(
    painter: &Painter,
    plot: Rect,
    x: f32,
    open_time_ms: i64,
    kind: PickKind,
) {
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
    let text = tr!(
        "{words} · {time}",
        words = words,
        time = time_text::compact_text(open_time_ms)
    );
    let font = FontId::monospace(10.5);
    let galley = painter.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE);
    let size = galley.size() + Vec2::new(16.0, 6.0);
    let centre_x = crate::ui::kit::fit::keep_within(
        x,
        plot.left() + size.x / 2.0,
        plot.right() - size.x / 2.0,
    );
    let tag = Rect::from_center_size(Pos2::new(centre_x, plot.top() + 12.0), size);
    painter.rect_filled(tag, 999.0, accent);
    painter.text(
        tag.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        if kind == PickKind::StopAtBar && theme::is_light() {
            Color32::WHITE
        } else if kind == PickKind::StopAtBar {
            Color32::BLACK
        } else {
            Color32::WHITE
        },
    );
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
