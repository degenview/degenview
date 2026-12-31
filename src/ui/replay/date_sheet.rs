//! Modal "Start Replay" sheet: choose the date and time the chart rewinds to, with
//! presets and a live "snaps to bar" preview. Pure view — it renders an egui window
//! over `ctx` and returns a `ReplayDateSheetResult` only when the user commits or cancels.

use crate::i18n::{datetime, tr};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};

use crate::clock::now_ms;
use crate::model::timezone::{
    bar_local_ms, effective_offset_secs, moment_local_ms, utc_from_local_ms,
};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, time_text::date_text};
use crate::ui::kit::{sheet, time_text::time_text};
use crate::ui::theme;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::market::bucket::Calendar;

/// Owned by the workspace; `show` mutates it. `open` gates the modal, `draft_ms` is the
/// UTC instant (epoch milliseconds) the fields currently hold.
#[derive(Default)]
pub struct ReplayDateSheetState {
    open: bool,
    draft_ms: i64,
    display_year: i64,
    display_month: i64,
    /// The chart's bars when they are told by a date: they are picked by date alone.
    dated: Option<Calendar>,
}

impl ReplayDateSheetState {
    /// Whether the sheet is on screen. The workspace uses this to keep its global Esc /
    /// tool handling out of the way while the modal is up.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the sheet, seeding the draft to the midpoint of the loaded chart (or now
    /// when the chart has no data yet).
    pub fn open(&mut self, timeline: &[i64], calendar: Option<Calendar>) {
        self.dated = calendar.filter(|calendar| calendar.is_dated());
        self.open = true;
        self.draft_ms = match range_of(timeline) {
            Some((lo, hi)) => lo + (hi - lo) / 2,
            None => now_ms(),
        };
        (self.display_year, self.display_month, ..) =
            shown_fields(self.draft_ms, timeline, self.dated);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReplayDateSheetResult {
    /// Commit: the requested start instant, UTC, in epoch milliseconds.
    Start(i64),
    Cancel,
}

/// Render the sheet when `state.is_open()`. `timeline` is the loaded chart's bar open
/// times, sorted ascending; it bounds the picker and drives the snap preview.
pub fn show(
    ctx: &egui::Context,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
) -> Option<ReplayDateSheetResult> {
    if !state.open {
        return None;
    }
    let range = range_of(timeline);
    let mut result = None;
    sheet::show(ctx, egui::Id::unique("start-replay"), 400.0, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin::same(20))
            .show(ui, |ui| {
                ui.set_width(360.0);
                ui.spacing_mut().item_spacing.y = 14.0;
                header(ui);
                let before_preset = state.draft_ms;
                presets(ui, &mut state.draft_ms, range);
                if state.draft_ms != before_preset {
                    (state.display_year, state.display_month, ..) =
                        shown_fields(state.draft_ms, timeline, state.dated);
                }
                picker(ui, state, timeline, range);
                snap_preview(ui, state.draft_ms, timeline, state.dated);
                buttons(ui, &mut result, state.draft_ms, range.is_some());
            });
    });
    if result.is_none() && ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        result = Some(ReplayDateSheetResult::Cancel);
    }
    state.open = result.is_none();
    result
}

// MARK: Pieces

fn header(ui: &mut egui::Ui) {
    sheet::header(
        ui,
        Icon::ClockArrow,
        tr!("Start Replay"),
        tr!("Pick the moment the chart rewinds to."),
        theme::REPLAY,
    );
}

fn presets(ui: &mut egui::Ui, draft_ms: &mut i64, range: Option<(i64, i64)>) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_enabled_ui(range.is_some(), |ui| {
            for (label, fraction) in [
                (tr!("Start of data"), Some(0.0)),
                ("25%", Some(0.25)),
                ("50%", Some(0.5)),
                ("75%", Some(0.75)),
                (tr!("Random"), None),
            ] {
                let button = egui::Button::new(RichText::new(label).size(11.5))
                    .fill(theme::ink(14))
                    .corner_radius(7.0)
                    .stroke(Stroke::NONE);
                if ui.add(button).clicked()
                    && let Some((lo, hi)) = range
                {
                    let span = (hi - lo) as f64;
                    // "Random" leaves the last fifth free, like the bar's Random Bar.
                    let offset = match fraction {
                        Some(f) => span * f,
                        None => span * 0.8 * random_unit(),
                    };
                    *draft_ms = lo + offset as i64;
                }
            }
        });
    });
}

fn picker(
    ui: &mut egui::Ui,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    range: Option<(i64, i64)>,
) {
    let Some((lo, hi)) = range else {
        ui.label(RichText::new(tr!("Load a chart with data first.")).weak());
        return;
    };
    egui::Frame::new()
        .fill(theme::surface())
        .stroke(Stroke::new(1.0, theme::separator().gamma_multiply(0.65)))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(336.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            calendar_header(ui, state, lo, hi);
            ui.add_space(7.0);
            calendar_grid(ui, state, timeline, lo, hi);
            if state.dated.is_none() {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                time_picker(ui, state, lo, hi);
            }
        });
}

fn calendar_header(ui: &mut egui::Ui, state: &mut ReplayDateSheetState, lo: i64, hi: i64) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(datetime::month_year(
                state.display_year,
                state.display_month,
            ))
            .strong()
            .size(14.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let upper = local_fields(hi, state.dated);
            let lower = local_fields(lo, state.dated);
            let current = month_index(state.display_year, state.display_month);
            if ui
                .add_enabled(
                    current < month_index(upper.0, upper.1),
                    egui::Button::new("›").frame(false),
                )
                .clicked()
            {
                shift_month(state, 1);
            }
            if ui
                .add_enabled(
                    current > month_index(lower.0, lower.1),
                    egui::Button::new("‹").frame(false),
                )
                .clicked()
            {
                shift_month(state, -1);
            }
        });
    });
}

fn calendar_grid(
    ui: &mut egui::Ui,
    state: &mut ReplayDateSheetState,
    timeline: &[i64],
    lo: i64,
    hi: i64,
) {
    let first_day = days_from_civil(state.display_year, state.display_month, 1);
    let offset = (first_day + 3).rem_euclid(7) as usize; // Monday-first; 1970-01-01 was Thursday.
    let month_days = days_in_month(state.display_year, state.display_month) as usize;
    let selected = shown_fields(state.draft_ms, timeline, state.dated);
    let before = state.draft_ms;
    egui::Grid::new("replay-calendar-grid")
        .spacing([4.0, 3.0])
        .show(ui, |ui| {
            for day in 0..7 {
                let weekday = datetime::weekday_initial(day);
                ui.add_sized(
                    [43.0, 22.0],
                    egui::Label::new(
                        RichText::new(weekday)
                            .size(11.0)
                            .color(theme::text_secondary()),
                    ),
                );
            }
            ui.end_row();
            for slot in 0..(offset + month_days).div_ceil(7) * 7 {
                if slot >= offset && slot - offset < month_days {
                    let day = (slot - offset + 1) as i64;
                    let (candidate, enabled) = day_choice(
                        (state.display_year, state.display_month, day),
                        (selected.3, selected.4),
                        timeline,
                        (lo, hi),
                        state.dated,
                    );
                    let active = selected.0 == state.display_year
                        && selected.1 == state.display_month
                        && selected.2 == day;
                    let button = egui::Button::new(
                        RichText::new(day.to_string()).size(12.0).color(if active {
                            Color32::WHITE
                        } else {
                            theme::text_primary()
                        }),
                    )
                    .fill(if active {
                        theme::REPLAY
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(7.0);
                    if ui
                        .add_enabled(enabled, button.min_size(Vec2::new(43.0, 29.0)))
                        .clicked()
                    {
                        state.draft_ms = candidate.clamp(lo, hi);
                    }
                } else {
                    ui.allocate_space(Vec2::new(43.0, 29.0));
                }
                if slot % 7 == 6 {
                    ui.end_row();
                }
            }
        });
    if state.draft_ms != before {
        follow_pick(state, timeline);
    }
}

/// Turns the calendar to the picked bar where its date is in a later month than the one clicked:
/// a week a holiday opens at the end of May is dated in June.
fn follow_pick(state: &mut ReplayDateSheetState, timeline: &[i64]) {
    let (year, month, ..) = shown_fields(state.draft_ms, timeline, state.dated);
    if month_index(year, month) > month_index(state.display_year, state.display_month) {
        (state.display_year, state.display_month) = (year, month);
    }
}

/// The instant a click on a day picks, and whether the chart has that day. `clock` is the hour and
/// minute kept from the draft, which a daily chart has no use for.
fn day_choice(
    (year, month, day): (i64, i64, i64),
    (hour, minute): (i64, i64),
    timeline: &[i64],
    (lo, hi): (i64, i64),
    dated: Option<Calendar>,
) -> (i64, bool) {
    if let Some(calendar) = dated {
        // Dates, not instants: a provider may stamp a day at its own midnight, not UTC's. A bar
        // is picked from its stamp's day on, as in "Go to", so a holiday Monday picks the week it
        // opens. A day with no bar picks the one before (a replay starts no later than asked).
        // The newest bar can be picked by the date it shows, which may be later than its stamp.
        let date = days_from_civil(year, month, day);
        let stamped = |t: i64| calendar.grid.trading_day(t);
        let bar = timeline.iter().rev().find(|t| stamped(**t) <= date);
        let enabled = (stamped(lo)..=day_of(calendar, hi)).contains(&date);
        return (bar.copied().unwrap_or(lo), enabled);
    }
    let enabled =
        from_local(year, month, day, 23, 59) >= lo && from_local(year, month, day, 0, 0) <= hi;
    (from_local(year, month, day, hour, minute), enabled)
}

/// The hour or the minute. Esc out of one being typed leaves the number, not the sheet. Returns
/// whether it changed.
fn clock_number(ui: &mut egui::Ui, value: &mut i64, last: i64) -> bool {
    let response = ui.add(
        egui::DragValue::new(value)
            .range(0..=last)
            .custom_formatter(|v, _| format!("{:02}", v as i64)),
    );
    crate::ui::kit::focus::left_by_escape(&response);
    response.changed()
}

fn time_picker(ui: &mut egui::Ui, state: &mut ReplayDateSheetState, lo: i64, hi: i64) {
    let (year, month, day, mut hour, mut minute, _) = local_fields(state.draft_ms, None);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tr!("Time"))
                .size(12.0)
                .color(theme::text_secondary()),
        );
        ui.add_space(8.0);
        let changed_hour = clock_number(ui, &mut hour, 23);
        ui.label(RichText::new(":").strong());
        let changed_minute = clock_number(ui, &mut minute, 59);
        if changed_hour || changed_minute {
            state.draft_ms = from_local(year, month, day, hour, minute).clamp(lo, hi);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(tr!("Chart time zone"))
                    .size(11.0)
                    .color(theme::text_tertiary()),
            );
        });
    });
}

fn month_index(year: i64, month: i64) -> i64 {
    year * 12 + month - 1
}

fn shift_month(state: &mut ReplayDateSheetState, delta: i64) {
    let index = month_index(state.display_year, state.display_month) + delta;
    state.display_year = index.div_euclid(12);
    state.display_month = index.rem_euclid(12) + 1;
}

fn snap_preview(ui: &mut egui::Ui, draft_ms: i64, timeline: &[i64], dated: Option<Calendar>) {
    let Some(bar) = snap_to(timeline, draft_ms) else {
        return;
    };
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        scope_icon(ui);
        let local_bar = local_ms(bar, dated);
        let date = date_text(local_bar);
        let text = match dated {
            Some(_) => tr!("Snaps to the bar on {date}", date = date),
            None => tr!(
                "Snaps to the bar at {date} {time}",
                date = date,
                time = time_text(local_bar)
            ),
        };
        ui.label(RichText::new(text).small().weak());
    });
}

fn buttons(
    ui: &mut egui::Ui,
    result: &mut Option<ReplayDateSheetResult>,
    draft_ms: i64,
    has_range: bool,
) {
    // A row of its own height: a bare right-to-left layout takes all the height it is offered.
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        Vec2::new(width, 28.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if kit::sheet_button(ui, tr!("Start Replay"), true, has_range).clicked() {
                *result = Some(ReplayDateSheetResult::Start(draft_ms));
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                *result = Some(ReplayDateSheetResult::Cancel);
            }
        },
    );
}

// MARK: Helpers

/// A small scope glyph, matching the bar's "Choose a new starting point" affordance.
fn scope_icon(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let center = rect.center();
    let color = theme::REPLAY;
    let stroke = Stroke::new(1.2, color);
    let painter = ui.painter();
    painter.circle_stroke(center, 5.0, stroke);
    painter.circle_filled(center, 1.4, color);
    for (from, to) in [
        (Vec2::new(0.0, -7.5), Vec2::new(0.0, -3.5)),
        (Vec2::new(0.0, 3.5), Vec2::new(0.0, 7.5)),
        (Vec2::new(-7.5, 0.0), Vec2::new(-3.5, 0.0)),
        (Vec2::new(7.5, 0.0), Vec2::new(3.5, 0.0)),
    ] {
        painter.line_segment([center + from, center + to], Stroke::new(1.2, color));
    }
}

/// Split a UTC epoch-millisecond instant into calendar fields.
fn split_utc(epoch_ms: i64) -> (i64, i64, i64, i64, i64, i64) {
    let seconds = epoch_ms.div_euclid(1_000);
    let (year, month, day) = civil_from_days(seconds.div_euclid(86_400));
    let rest = seconds.rem_euclid(86_400);
    (year, month, day, rest / 3_600, rest % 3_600 / 60, rest % 60)
}

fn local_ms(epoch_ms: i64, dated: Option<Calendar>) -> i64 {
    dated.map_or_else(
        || moment_local_ms(epoch_ms),
        |calendar| bar_local_ms(epoch_ms, calendar),
    )
}

/// The day, counted from 1970, a bar of a dated calendar is picked by.
fn day_of(calendar: Calendar, epoch_ms: i64) -> i64 {
    bar_local_ms(epoch_ms, calendar).div_euclid(86_400_000)
}

fn local_fields(epoch_ms: i64, dated: Option<Calendar>) -> (i64, i64, i64, i64, i64, i64) {
    split_utc(local_ms(epoch_ms, dated))
}

/// What the sheet's calendar shows for `draft_ms`. A dated chart shows the date of the bar a
/// replay would start on: the draft may be any moment (the middle of the chart, a preset), and
/// only a bar's stamp has a bar's date.
fn shown_fields(
    draft_ms: i64,
    timeline: &[i64],
    dated: Option<Calendar>,
) -> (i64, i64, i64, i64, i64, i64) {
    let bar = dated.and_then(|_| snap_to(timeline, draft_ms));
    local_fields(bar.unwrap_or(draft_ms), dated)
}

fn from_local(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    let local_ms = from_utc(year, month, day, hour, minute);
    utc_from_local_ms(local_ms, effective_offset_secs)
}

/// Build a UTC epoch-millisecond instant from calendar fields (seconds forced to zero).
fn from_utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
    (days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60) * 1_000
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days_from_civil(next_year, next_month, 1) - days_from_civil(year, month, 1)
}

/// The `[min, max]` span the chart covers, if it has any bars.
fn range_of(timeline: &[i64]) -> Option<(i64, i64)> {
    Some((*timeline.iter().min()?, *timeline.iter().max()?))
}

/// The bar a given instant falls on: the latest bar whose open time is at or before it.
fn snap_to(timeline: &[i64], ms: i64) -> Option<i64> {
    let index = timeline
        .partition_point(|time| *time <= ms)
        .checked_sub(1)?;
    timeline.get(index).copied()
}

fn random_unit() -> f64 {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    (RandomState::new().build_hasher().finish() as f64) / (u64::MAX as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::Timeframe;
    use degenview_market_core::market::bucket::Grid;

    fn daily(grid: Grid) -> Calendar {
        Calendar {
            grid,
            timeframe: Timeframe::DAY_1,
        }
    }

    #[test]
    fn the_calendar_turns_to_a_picked_bar_dated_in_the_next_month() {
        // The week stamped Monday 31 May 2027, Memorial Day, is dated Tuesday 1 June.
        let memorial_day = 1_811_721_600_000;
        let mut state = ReplayDateSheetState {
            draft_ms: memorial_day,
            display_year: 2027,
            display_month: 5,
            dated: Some(Calendar {
                grid: Grid::UsEquities,
                timeframe: Timeframe::WEEK_1,
            }),
            ..Default::default()
        };
        follow_pick(&mut state, &[memorial_day]);
        assert_eq!((state.display_year, state.display_month), (2027, 6));
    }

    #[test]
    fn a_click_on_a_day_picks_that_days_daily_bar() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        // 2024-03-04, 05 and 06, 00:00 UTC.
        let days = [1_709_510_400_000, 1_709_596_800_000, 1_709_683_200_000];
        for zone in [ChartTimezone::NewYork, ChartTimezone::Frankfurt] {
            with_timezone(zone, || {
                let choice = day_choice(
                    (2024, 3, 5),
                    (0, 0),
                    &days,
                    (days[0], days[2]),
                    Some(daily(Grid::Utc)),
                );
                assert_eq!(choice, (days[1], true), "{zone:?}");
            });
        }
        // Alpaca stamps a day at New York midnight, 05:00 UTC here.
        let stamped = days.map(|day| day + 5 * 3_600_000);
        for (date, bar) in (4..).zip(stamped) {
            let choice = day_choice(
                (2024, 3, date),
                (0, 0),
                &stamped,
                (stamped[0], stamped[2]),
                Some(daily(Grid::UsEquities)),
            );
            assert_eq!(choice, (bar, true), "March {date}");
        }
        // A stock's week stamped on Labor Day, Monday 7 September 2026, shows Tuesday's date. Both
        // days pick it, as they do in "Go to", also while it is the newest week.
        let week = 7 * 86_400_000;
        let labor_day = 1_788_753_600_000;
        let weeks = [labor_day - week, labor_day];
        let weekly = Some(Calendar {
            grid: Grid::UsEquities,
            timeframe: Timeframe::WEEK_1,
        });
        for (date, bar) in [(4, weeks[0]), (7, weeks[1]), (8, weeks[1])] {
            let choice = day_choice(
                (2026, 9, date),
                (0, 0),
                &weeks,
                (weeks[0], weeks[1]),
                weekly,
            );
            assert_eq!(choice, (bar, true), "September {date}");
        }
    }

    #[test]
    fn the_sheet_opens_on_the_date_of_the_bar_it_starts_on() {
        // Friday 30 October and Monday 2 November 2026: the middle of the two is a Saturday,
        // which a replay starts on the Friday.
        let friday = 1_793_318_400_000;
        let days = [friday, friday + 3 * 86_400_000];
        let stock = Some(daily(Grid::UsEquities));
        let mut state = ReplayDateSheetState::default();
        state.open(&days, stock);
        assert_eq!((state.display_year, state.display_month), (2026, 10));
        let (year, month, day, ..) = shown_fields(state.draft_ms, &days, stock);
        assert_eq!((year, month, day), (2026, 10, 30));
    }

    #[test]
    fn the_sheet_reads_and_writes_the_charts_zone() {
        use crate::model::timezone::{ChartTimezone, with_timezone};
        with_timezone(ChartTimezone::Frankfurt, || {
            // 2023-11-14 22:13 UTC is 23:13 in Berlin in winter.
            let ms = 1_700_000_000_000 - 20_000;
            assert_eq!(local_fields(ms, None), (2023, 11, 14, 23, 13, 0));
            assert_eq!(from_local(2023, 11, 14, 23, 13), ms);
        });
    }

    #[test]
    fn escape_out_of_a_number_is_not_the_sheets_too() {
        let mut value = 12;
        assert!(!crate::ui::kit::focus::testing::tab_then_escape(|ui| {
            clock_number(ui, &mut value, 23);
        }));
    }

    #[test]
    fn utc_fields_round_trip() {
        let ms = 1_700_000_000_000; // 2023-11-14 22:13:20 UTC
        assert_eq!(split_utc(ms), (2023, 11, 14, 22, 13, 20));
        // Seconds are dropped on the way back in.
        assert_eq!(from_utc(2023, 11, 14, 22, 13), 1_699_999_980_000);
    }

    #[test]
    fn month_lengths_follow_the_leap_year() {
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2024, 12), 31);
        assert_eq!(days_in_month(2024, 11), 30);
    }

    #[test]
    fn snap_lands_on_the_bar_at_or_before() {
        let timeline = vec![1_000, 1_100, 1_200, 1_300, 1_400];
        assert_eq!(snap_to(&timeline, 1_150), Some(1_100));
        assert_eq!(snap_to(&timeline, 1_200), Some(1_200));
        assert_eq!(snap_to(&timeline, 999), None);
        assert_eq!(snap_to(&timeline, 1_500), Some(1_400));
    }

    #[test]
    fn range_and_open_seed() {
        assert_eq!(range_of(&[]), None);
        assert_eq!(range_of(&[3_000, 1_000, 2_000]), Some((1_000, 3_000)));
        let mut state = ReplayDateSheetState::default();
        assert!(!state.is_open());
        state.open(&[1_000, 2_000, 3_000], None);
        assert!(state.is_open());
        assert_eq!(state.draft_ms, 2_000);
    }

    #[test]
    fn calendar_month_navigation_crosses_year_boundaries() {
        let mut state = ReplayDateSheetState {
            display_year: 2026,
            display_month: 1,
            ..Default::default()
        };
        shift_month(&mut state, -1);
        assert_eq!((state.display_year, state.display_month), (2025, 12));
        shift_month(&mut state, 2);
        assert_eq!((state.display_year, state.display_month), (2026, 2));
    }

    /// The sheet is as tall as its content, not the window (a centred row inside a modal fills
    /// the height it is given).
    #[test]
    fn the_sheet_is_no_taller_than_its_content() {
        use crate::ui::render_tests::Screen;
        let timeline: Vec<i64> = (0..400)
            .map(|i| 1_700_000_000_000 + i * 3_600_000)
            .collect();
        let mut state = ReplayDateSheetState::default();
        state.open(&timeline, None);
        let mut screen = Screen::new(Vec2::new(900.0, 1_400.0));
        let mut last = None;
        for _ in 0..3 {
            last = Some(screen.run(vec![], |ui| {
                show(ui.ctx(), &mut state, &timeline);
            }));
        }
        let rect = screen
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("start-replay")))
            .expect("the sheet is on screen");
        assert!(
            rect.height() < 700.0,
            "sheet is {} tall on a 1400pt screen",
            rect.height()
        );
        screen.save("replay-date-sheet", last.unwrap());
    }
    /// The sheet in the pseudo-locale, in both themes: its words come through `tr!`, so none shows
    /// without brackets, and the longer text fits the sheet: no label is cut. The month heading is a date, which
    /// the formatter writes and the pseudo-locale leaves alone. With
    /// `DEGENVIEW_GALLERY_DIR` set the pictures are written out to look at.
    #[test]
    fn the_sheet_draws_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme};
        let _theme = RestoreDefaultTheme;
        let timeline: Vec<i64> = (0..400)
            .map(|bar| 1_700_000_000_000 + bar * 3_600_000)
            .collect();
        with_locale(Locale::PSEUDO, || {
            for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
                let mut screen = Screen::new(egui::vec2(520.0, 700.0));
                theme::apply(&screen.ctx, app_theme);
                let mut state = ReplayDateSheetState::default();
                state.open(&timeline, None);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        show(ui.ctx(), &mut state, &timeline);
                    }));
                }
                let last = last.expect("a frame");
                let shown = Screen::words(&last);
                for word in [
                    tr!("Start Replay"),
                    tr!("Start of data"),
                    tr!("Random"),
                    tr!("Time"),
                    tr!("Chart time zone"),
                    tr!("Cancel"),
                ] {
                    assert!(word.starts_with('['), "{word} is not in the pseudo-locale");
                    assert!(
                        shown.iter().any(|text| text == word),
                        "{name}: {word} is not drawn: {shown:?}"
                    );
                }
                assert!(
                    shown.iter().any(|text| text.contains(&datetime::month_year(
                        state.display_year,
                        state.display_month
                    ))),
                    "{name}: the month heading is not drawn: {shown:?}"
                );
                assert_eq!(
                    Screen::truncated_text(&last),
                    Vec::<String>::new(),
                    "{name}: a label was cut"
                );
                assert!(state.is_open(), "{name}: nothing was clicked");
                if gallery_dir().is_some() {
                    screen.save(&format!("replay-date-sheet-pseudo-{name}"), last);
                }
            }
        });
    }
}
