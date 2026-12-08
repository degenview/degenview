//! The tag on the time axis that names one moment: under the crosshair, a locked time line, a
//! point being picked and a drawing's time line. It reads as TradingView's does.

use crate::i18n::{datetime, tr};
use crate::ui::chart::canvas::CanvasStyle;
use crate::ui::kit::fit::keep_within;
use degenview_market_core::Timeframe;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::Grid;
use eframe::egui::{Color32, Painter, Pos2, Rect, Vec2};

/// Between the date and the time of day.
const GAP: &str = "   ";
/// Between the words and each end of the tag.
const PADDING: f32 = 8.0;

/// What the tag says for `epoch_ms` on a chart of `timeframe`: a bar of a day or longer is the
/// date it trades on, on the market's `grid`; a shorter one is the date and time of day in the
/// chart's zone, with seconds below a minute.
pub(in crate::ui) fn text(epoch_ms: i64, timeframe: Option<Timeframe>, grid: Grid) -> String {
    let calendar = timeframe.is_some_and(|timeframe| !timeframe.is_intraday());
    let local_ms = if calendar {
        grid.dated_ms(epoch_ms)
    } else {
        let offset_secs = crate::model::timezone::effective_offset_secs(epoch_ms);
        epoch_ms.saturating_add(offset_secs.saturating_mul(1_000))
    };
    let seconds = local_ms.div_euclid(1_000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let date = datetime::axis_date(year, month, day);
    if calendar {
        return date;
    }
    let of_day = seconds.rem_euclid(86_400);
    let mut clock = format!("{:02}:{:02}", of_day / 3_600, of_day % 3_600 / 60);
    if timeframe.is_some_and(Timeframe::is_subminute) {
        clock = format!("{clock}:{:02}", of_day % 60);
    }
    format!("{date}{GAP}{clock}")
}

/// The bars from `from_ms` to `to_ms` on such a chart: one of them as [`text`], two as a range
/// that names a day they share once.
pub(in crate::ui) fn span(
    from_ms: i64,
    to_ms: i64,
    timeframe: Option<Timeframe>,
    grid: Grid,
) -> String {
    let from = text(from_ms, timeframe, grid);
    if from_ms == to_ms {
        return from;
    }
    let to = text(to_ms, timeframe, grid);
    let to = match (from.split_once(GAP), to.split_once(GAP)) {
        (Some((day, _)), Some((other, clock))) if day == other => clock,
        _ => &to,
    };
    tr!("{from} – {to}", from = from, to = to)
}

/// Paints `text` as the tag at `x`, centred in the axis below `plot`. Near either end it moves in
/// so that the words stay whole. `rect` is the chart with its axes.
pub(in crate::ui) fn paint(
    painter: &Painter,
    plot: Rect,
    rect: Rect,
    x: f32,
    text: String,
    fill: Color32,
    style: &CanvasStyle,
) {
    let words = painter.layout_no_wrap(text, style.time_font(), Color32::WHITE);
    let width = words.size().x + 2.0 * PADDING;
    let x = keep_within(x, plot.left() + width / 2.0, plot.right() - width / 2.0);
    let tag = Rect::from_center_size(
        Pos2::new(x, rect.bottom() - style.time_axis_height() / 2.0),
        Vec2::new(width, style.time_axis_height() - 6.0),
    );
    painter.rect_filled(tag, 3.0, fill);
    painter.galley(tag.center() - words.size() / 2.0, words, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2023-11-14 22:13:42 UTC, a Tuesday.
    const MOMENT: i64 = 1_700_000_022_000;

    #[test]
    fn a_bar_of_a_day_or_longer_is_its_date_alone() {
        for timeframe in [Timeframe::DAY_1, Timeframe::WEEK_1, Timeframe::MONTH_1] {
            assert_eq!(
                text(MOMENT, Some(timeframe), Grid::Utc),
                "Tue 14 Nov '23",
                "{timeframe:?}"
            );
        }
    }

    #[test]
    fn a_shorter_bar_adds_the_time_of_day() {
        for timeframe in [None, Some(Timeframe::MINUTE_1), Some(Timeframe::HOUR_4)] {
            assert_eq!(
                text(MOMENT, timeframe, Grid::Utc),
                "Tue 14 Nov '23   22:13",
                "{timeframe:?}"
            );
        }
    }

    #[test]
    fn a_span_names_a_shared_day_once() {
        let hour = Some(Timeframe::HOUR_1);
        let day = 86_400_000;
        let from = MOMENT - 3_600_000;
        assert_eq!(span(from, from, hour, Grid::Utc), "Tue 14 Nov '23   21:13");
        assert_eq!(
            span(from, MOMENT, hour, Grid::Utc),
            "Tue 14 Nov '23   21:13 – 22:13"
        );
        assert_eq!(
            span(MOMENT, MOMENT + day, hour, Grid::Utc),
            "Tue 14 Nov '23   22:13 – Wed 15 Nov '23   22:13"
        );
        assert_eq!(
            span(MOMENT, MOMENT + day, Some(Timeframe::DAY_1), Grid::Utc),
            "Tue 14 Nov '23 – Wed 15 Nov '23"
        );
    }

    #[test]
    fn a_bar_below_a_minute_adds_the_seconds() {
        assert_eq!(
            text(MOMENT, Some(Timeframe::SECOND_30), Grid::Utc),
            "Tue 14 Nov '23   22:13:42"
        );
    }
}
