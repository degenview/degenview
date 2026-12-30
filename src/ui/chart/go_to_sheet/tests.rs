use super::*;
use crate::i18n::{Locale, with_locale};
use crate::model::timezone::{ChartTimezone, with_timezone};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{AppTheme, RestoreDefaultTheme};

fn sheet(tab: Tab, daily: bool) -> GoToSheet {
    let mut sheet = GoToSheet {
        tab,
        ..Default::default()
    };
    sheet.open(daily, None);
    sheet
}

fn fields(day: &str, time: &str) -> Fields {
    Fields {
        day: day.into(),
        time: time.into(),
    }
}

#[test]
fn a_time_is_read_in_the_charts_zone_and_a_daily_chart_by_date_alone() {
    with_timezone(ChartTimezone::Frankfurt, || {
        // 2023-11-14 23:13 in Berlin is 22:13 UTC.
        let typed = fields("2023-11-14", "23:13");
        assert_eq!(typed.moment(false), Some(Moment::At(1_699_999_980_000)));
        assert_eq!(typed.moment(true), Some(Moment::on(2023, 11, 14)));
    });
    for (day, time) in [
        ("", "00:00"),
        ("2023-13-01", "00:00"),
        ("14.11.2023", "00:00"),
    ] {
        assert_eq!(fields(day, time).moment(true), None, "{day}");
    }
    assert_eq!(fields("2023-11-14", "25:00").moment(false), None);
    assert_eq!(fields("2023-11-14", "").moment(false), None);
}

#[test]
fn a_range_must_start_before_it_ends() {
    let mut state = sheet(Tab::Range, true);
    state.from = fields("2024-03-01", "");
    state.to = fields("2024-03-31", "");
    assert_eq!(
        state.target(),
        Ok(GoTo::Range {
            from: Moment::on(2024, 3, 1),
            to: Moment::on(2024, 3, 31),
        })
    );
    state.to = fields("2024-02-01", "");
    assert!(state.target().is_err());
}

#[test]
fn a_day_picked_on_the_calendar_is_written_and_a_range_then_asks_for_its_end() {
    let day = |day| Day {
        year: 2024,
        month: 3,
        day,
    };
    let mut state = sheet(Tab::Range, true);
    state.pick(day(5));
    assert_eq!(state.from.day, "2024-03-05");
    assert_eq!(state.editing, Row::To);
    state.pick(day(9));
    assert_eq!(state.to.day, "2024-03-09");
    assert_eq!(state.editing, Row::To);
}

#[test]
fn what_was_typed_is_still_there_at_the_next_opening() {
    let mut state = sheet(Tab::Date, false);
    state.date = fields("2020-03-12", "14:30");
    state.open(false, None);
    assert_eq!(state.date, fields("2020-03-12", "14:30"));
    assert_eq!(state.shown, (2020, 3));
}

/// Each state of the sheet in the pseudo-locale and both themes: its words come through `tr!` and
/// none is cut. With `DEGENVIEW_GALLERY_DIR` set the pictures are written out to look at.
#[test]
fn the_sheet_draws_in_every_state() {
    let _theme = RestoreDefaultTheme;
    for (locale, language) in [(Locale::ENGLISH, "en"), (Locale::PSEUDO, "pseudo")] {
        with_locale(locale, || {
            for (name, tab, daily, progress) in [
                ("date", Tab::Date, false, Progress::Idle),
                ("daily", Tab::Date, true, Progress::Idle),
                ("range", Tab::Range, false, Progress::Idle),
                ("loading", Tab::Date, false, Progress::Loading),
                ("failed", Tab::Range, false, Progress::Idle),
            ] {
                for (theme_name, app_theme) in
                    [("dark", AppTheme::Dark), ("light", AppTheme::Light)]
                {
                    let mut screen = Screen::new(vec2(520.0, 760.0));
                    theme::apply(&screen.ctx, app_theme);
                    let mut state = sheet(tab, daily);
                    state.date = fields("2024-03-12", "14:30");
                    state.from = fields("2024-02-01", "00:00");
                    state.to = fields("2024-03-12", "23:59");
                    state.follow_typed();
                    let progress = if name == "failed" {
                        Progress::Failed(
                            state.target().expect("a range"),
                            tr!("Older history could not be loaded. Try again."),
                        )
                    } else {
                        progress
                    };
                    let mut last = None;
                    for _ in 0..4 {
                        last = Some(screen.run(Vec::new(), |ui| {
                            assert_eq!(show(ui.ctx(), &mut state, progress), None);
                        }));
                    }
                    let last = last.expect("a frame");
                    let shown = Screen::words(&last);
                    for word in [tr!("Go to"), tr!("Cancel"), tr!("Today")] {
                        assert!(
                            shown.iter().any(|text| text == word),
                            "{name}: {word} is not drawn: {shown:?}"
                        );
                    }
                    assert_eq!(
                        Screen::truncated_text(&last),
                        Vec::<String>::new(),
                        "{language} {name}: a label was cut"
                    );
                    if gallery_dir().is_some() {
                        screen.save(&format!("go-to-{name}-{language}-{theme_name}"), last);
                    }
                }
            }
        });
    }
}

#[test]
fn a_click_outside_the_sheet_closes_it_and_one_inside_does_not() {
    let _default = RestoreDefaultTheme;
    for progress in [Progress::Idle, Progress::Loading] {
        let mut screen = Screen::new(vec2(520.0, 760.0));
        let mut state = sheet(Tab::Date, false);
        let click = |screen: &mut Screen, state: &mut GoToSheet, at: egui::Pos2| {
            let mut answers = Vec::new();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![],
                vec![],
                vec![egui::Event::PointerMoved(at)],
                vec![button(true)],
                vec![button(false)],
            ] {
                screen.run(events, |ui| {
                    answers.extend(show(ui.ctx(), state, progress));
                });
            }
            answers
        };
        // The bare middle of the sheet's own margin, then the dimmed corner of the window.
        assert_eq!(
            click(&mut screen, &mut state, egui::pos2(100.0, 380.0)),
            Vec::new(),
            "{progress:?}: inside"
        );
        assert_eq!(
            click(&mut screen, &mut state, egui::pos2(8.0, 8.0)),
            vec![Answer::Close],
            "{progress:?}: outside"
        );
    }
}

#[test]
fn the_range_starts_as_what_the_chart_shows() {
    let mut state = sheet(Tab::Range, false);
    state.from = fields("2020-03-12", "14:30");
    let day = |text: &str| parse_date_text(text, 0).expect("a date");
    state.open(
        false,
        Some((day("2024-02-01 09:30"), day("2024-03-05 16:00:45"))),
    );
    assert_eq!(state.from, fields("2024-02-01", "09:30"));
    // A bar of a few seconds is asked for by the second it opened.
    assert_eq!(state.to, fields("2024-03-05", "16:00:45"));
}

#[test]
fn return_goes_without_a_field_being_picked() {
    let _default = RestoreDefaultTheme;
    let mut screen = Screen::new(vec2(520.0, 760.0));
    let mut state = sheet(Tab::Date, false);
    let target = state.target().expect("today");
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut answers = Vec::new();
    for events in [vec![], vec![], vec![enter]] {
        screen.run(events, |ui| {
            answers.extend(show(ui.ctx(), &mut state, Progress::Idle));
        });
    }
    assert_eq!(answers, vec![Answer::Go(target)]);
}
