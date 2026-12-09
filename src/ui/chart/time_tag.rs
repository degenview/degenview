//! The tag on the time axis that names one moment: under the crosshair, a locked time line, a
//! point being picked and a drawing's time line. By default it reads as TradingView's does. The
//! chart's [`MomentFormat`] changes the date, the weekday before it and the clock.

use crate::i18n::tr;
use crate::model::MomentFormat;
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
/// chart's zone, with seconds below a minute. `format` is the chart's.
pub(in crate::ui) fn text(
    epoch_ms: i64,
    timeframe: Option<Timeframe>,
    grid: Grid,
    format: MomentFormat,
) -> String {
    let calendar = timeframe.is_some_and(|timeframe| !timeframe.is_intraday());
    let local_ms = if calendar {
        grid.dated_ms(epoch_ms)
    } else {
        let offset_secs = crate::model::timezone::effective_offset_secs(epoch_ms);
        epoch_ms.saturating_add(offset_secs.saturating_mul(1_000))
    };
    let seconds = local_ms.div_euclid(1_000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let date = format.date_text(year, month, day);
    if calendar {
        return date;
    }
    let of_day = seconds.rem_euclid(86_400);
    let second = timeframe
        .is_some_and(Timeframe::is_subminute)
        .then_some(of_day % 60);
    let clock = format.clock_text(of_day / 3_600, of_day % 3_600 / 60, second);
    format!("{date}{GAP}{clock}")
}

/// The bars from `from_ms` to `to_ms` on such a chart: one of them as [`text`], two as a range
/// that names a day they share once.
pub(in crate::ui) fn span(
    from_ms: i64,
    to_ms: i64,
    timeframe: Option<Timeframe>,
    grid: Grid,
    format: MomentFormat,
) -> String {
    let from = text(from_ms, timeframe, grid, format);
    if from_ms == to_ms {
        return from;
    }
    let to = text(to_ms, timeframe, grid, format);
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
    use crate::model::{DateFormat, TimeFormat};

    /// 2023-11-14 22:13:42 UTC, a Tuesday.
    const MOMENT: i64 = 1_700_000_022_000;

    fn text_default(epoch_ms: i64, timeframe: Option<Timeframe>, grid: Grid) -> String {
        text(epoch_ms, timeframe, grid, MomentFormat::default())
    }

    fn span_default(from_ms: i64, to_ms: i64, timeframe: Option<Timeframe>, grid: Grid) -> String {
        span(from_ms, to_ms, timeframe, grid, MomentFormat::default())
    }

    #[test]
    fn a_bar_of_a_day_or_longer_is_its_date_alone() {
        for timeframe in [Timeframe::DAY_1, Timeframe::WEEK_1, Timeframe::MONTH_1] {
            assert_eq!(
                text_default(MOMENT, Some(timeframe), Grid::Utc),
                "Tue 14 Nov '23",
                "{timeframe:?}"
            );
        }
    }

    #[test]
    fn a_shorter_bar_adds_the_time_of_day() {
        for timeframe in [None, Some(Timeframe::MINUTE_1), Some(Timeframe::HOUR_4)] {
            assert_eq!(
                text_default(MOMENT, timeframe, Grid::Utc),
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
        assert_eq!(
            span_default(from, from, hour, Grid::Utc),
            "Tue 14 Nov '23   21:13"
        );
        assert_eq!(
            span_default(from, MOMENT, hour, Grid::Utc),
            "Tue 14 Nov '23   21:13 – 22:13"
        );
        assert_eq!(
            span_default(MOMENT, MOMENT + day, hour, Grid::Utc),
            "Tue 14 Nov '23   22:13 – Wed 15 Nov '23   22:13"
        );
        assert_eq!(
            span_default(MOMENT, MOMENT + day, Some(Timeframe::DAY_1), Grid::Utc),
            "Tue 14 Nov '23 – Wed 15 Nov '23"
        );
    }

    #[test]
    fn a_bar_below_a_minute_adds_the_seconds() {
        assert_eq!(
            text_default(MOMENT, Some(Timeframe::SECOND_30), Grid::Utc),
            "Tue 14 Nov '23   22:13:42"
        );
    }

    #[test]
    fn a_chosen_time_format_replaces_the_24_hour_clock() {
        let twelve = MomentFormat {
            time: TimeFormat::Hour12,
            ..MomentFormat::default()
        };
        assert_eq!(
            text(MOMENT, Some(Timeframe::MINUTE_1), Grid::Utc, twelve),
            "Tue 14 Nov '23   10:13 PM"
        );
        let day_first = MomentFormat {
            date: DateFormat::DayMonthYearDash,
            weekday: false,
            time: TimeFormat::Hour12,
        };
        assert_eq!(
            text(MOMENT, Some(Timeframe::SECOND_30), Grid::Utc, day_first),
            "14-11-2023   10:13:42 PM"
        );
    }

    #[test]
    fn a_chosen_date_format_replaces_the_weekday_date() {
        let year_first = MomentFormat {
            date: DateFormat::YearMonthDayDash,
            weekday: false,
            ..MomentFormat::default()
        };
        assert_eq!(
            text(MOMENT, Some(Timeframe::DAY_1), Grid::Utc, year_first),
            "2023-11-14"
        );
        assert_eq!(
            text(MOMENT, Some(Timeframe::MINUTE_1), Grid::Utc, year_first),
            "2023-11-14   22:13"
        );
    }

    #[test]
    fn the_weekday_is_its_own_choice() {
        let slashes = MomentFormat {
            date: DateFormat::MonthDayYearSlash,
            ..MomentFormat::default()
        };
        assert_eq!(
            text(MOMENT, Some(Timeframe::DAY_1), Grid::Utc, slashes),
            "Tue 11/14/2023"
        );
        let plain = MomentFormat {
            weekday: false,
            ..slashes
        };
        assert_eq!(
            text(MOMENT, Some(Timeframe::DAY_1), Grid::Utc, plain),
            "11/14/2023"
        );
        // A shared day is still named once, whatever the format.
        let hour = Some(Timeframe::HOUR_1);
        assert_eq!(
            span(MOMENT - 3_600_000, MOMENT, hour, Grid::Utc, slashes),
            "Tue 11/14/2023   21:13 – 22:13"
        );
    }
}
