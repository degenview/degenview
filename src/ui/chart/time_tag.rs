//! The tag on the time axis that names one moment: under the crosshair, a locked time line, a
//! point being picked and a drawing's time line. By default it reads as TradingView's does. The
//! app's [`MomentFormat`] changes the date, the weekday before it and the clock.

use crate::i18n::tr;
use crate::model::MomentFormat;
use crate::model::timezone::{bar_local_ms, moment_local_ms};
use crate::ui::chart::canvas::CanvasStyle;
use crate::ui::chart::price_text::on_color;
use crate::ui::kit::fit::keep_within;
use degenview_market_core::Timeframe;
use degenview_market_core::calendar::civil_from_days;
use degenview_market_core::market::bucket::{Calendar, Grid};
use eframe::egui::{Color32, Painter, Pos2, Rect, Vec2};

/// Between the date and the time of day.
const GAP: &str = "   ";
/// Between the words and each end of the tag.
const PADDING: f32 = 8.0;

/// What the tag says for `epoch_ms` on a chart of `timeframe`: a bar of a day or longer is the
/// date it trades on, on the market's `grid`; a shorter one is the date and time of day in the
/// chart's zone, with seconds below a minute. `format` writes both.
pub(in crate::ui) fn text(
    epoch_ms: i64,
    timeframe: Option<Timeframe>,
    grid: Grid,
    format: MomentFormat,
) -> String {
    let (day, of_day) = moment(epoch_ms, timeframe, grid);
    let (year, month, day) = civil_from_days(day);
    let date = format.date_text(year, month, day);
    match of_day {
        Some(of_day) => format!("{date}{GAP}{}", clock(of_day, timeframe, format)),
        None => date,
    }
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
    // The days themselves, not what is written of them: a quarter or a month writes two alike.
    let (first_day, _) = moment(from_ms, timeframe, grid);
    let to = match moment(to_ms, timeframe, grid) {
        (day, Some(of_day)) if day == first_day => clock(of_day, timeframe, format),
        _ => text(to_ms, timeframe, grid, format),
    };
    tr!("{from} – {to}", from = from, to = to)
}

/// The day `epoch_ms` falls on, counted from 1970, and for a bar under a day the seconds since
/// that day began.
fn moment(epoch_ms: i64, timeframe: Option<Timeframe>, grid: Grid) -> (i64, Option<u32>) {
    let bars = timeframe.map(|timeframe| Calendar { grid, timeframe });
    let calendar = bars.is_some_and(Calendar::is_dated);
    let local_ms = bars.map_or_else(
        || moment_local_ms(epoch_ms),
        |bars| bar_local_ms(epoch_ms, bars),
    );
    let seconds = local_ms.div_euclid(1_000);
    let of_day = (!calendar).then(|| seconds.rem_euclid(86_400) as u32);
    (seconds.div_euclid(86_400), of_day)
}

/// `of_day` seconds as the tag's clock, with the seconds below a minute.
fn clock(of_day: u32, timeframe: Option<Timeframe>, format: MomentFormat) -> String {
    let second = timeframe
        .is_some_and(Timeframe::is_subminute)
        .then_some(of_day % 60);
    format.time_text(of_day / 3_600, of_day % 3_600 / 60, second)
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
    let ink = on_color(fill);
    let words = painter.layout_no_wrap(text, style.time_font(), ink);
    let width = words.size().x + 2.0 * PADDING;
    let x = keep_within(x, plot.left() + width / 2.0, plot.right() - width / 2.0);
    let tag = Rect::from_center_size(
        Pos2::new(x, rect.bottom() - style.time_axis_height() / 2.0),
        Vec2::new(width, style.time_axis_height() - 6.0),
    );
    painter.rect_filled(tag, 3.0, fill);
    painter.galley(tag.center() - words.size() / 2.0, words, ink);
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
            date: Some(DateFormat::DayMonthYearDash),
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
            date: Some(DateFormat::YearMonthDayDash),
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
            date: Some(DateFormat::MonthDayYearSlash),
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

    #[test]
    fn a_span_over_two_days_keeps_both_when_their_dates_read_alike() {
        let quarter = MomentFormat {
            date: Some(DateFormat::QuarterYear),
            weekday: false,
            time: TimeFormat::Hour24,
        };
        assert_eq!(
            span(
                MOMENT,
                MOMENT + 86_400_000 - 3_600_000,
                Some(Timeframe::HOUR_1),
                Grid::Utc,
                quarter
            ),
            "Q4 2023   22:13 – Q4 2023   21:13"
        );
    }

    #[test]
    fn a_calendar_bar_keeps_its_session_date_in_any_zone() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        // 2026-07-01 00:00 UTC, which is the evening of 30 June in New York.
        let july_first = 1_782_864_000_000;
        with_timezone(ChartTimezone::NewYork, || {
            assert_eq!(
                text_default(july_first, Some(Timeframe::DAY_1), Grid::Utc),
                "Wed 01 Jul '26"
            );
            assert_eq!(
                text_default(july_first, Some(Timeframe::HOUR_1), Grid::Utc),
                "Tue 30 Jun '26   20:00"
            );
        });
    }

    #[test]
    fn a_tag_at_the_end_of_the_axis_keeps_its_words_inside_its_box() {
        use eframe::egui::{Context, RawInput, Shape};
        let rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(400.0, 300.0));
        let plot = Rect::from_min_max(Pos2::ZERO, Pos2::new(360.0, 280.0));
        let ctx = Context::default();
        let words = "Tue 14 Nov '23   22:13:42";
        for x in [plot.left(), plot.right()] {
            let mut output = ctx.run_ui(RawInput::default(), |ui| {
                let style = CanvasStyle::resolve(&Default::default());
                paint(
                    ui.painter(),
                    plot,
                    rect,
                    x,
                    words.to_owned(),
                    Color32::BLUE,
                    &style,
                );
            });
            output.textures_delta.clear();
            let (mut boxed, mut written) = (None, None);
            for clipped in &output.shapes {
                match &clipped.shape {
                    Shape::Rect(shape) if shape.fill == Color32::BLUE => boxed = Some(shape.rect),
                    Shape::Text(text) if text.galley.text() == words => {
                        written = Some(Rect::from_min_size(text.pos, text.galley.size()));
                    }
                    _ => {}
                }
            }
            let (boxed, written) = (boxed.expect("a box"), written.expect("the words"));
            assert!(boxed.contains_rect(written), "{boxed:?} {written:?}");
            assert!(boxed.left() >= plot.left() && boxed.right() <= plot.right());
        }
    }
}
