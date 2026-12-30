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
        exact: None,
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
    let bar = |text: &str| BarTime {
        local_ms: day(text),
        epoch_ms: day(text),
    };
    state.open(
        false,
        Some((bar("2024-02-01 09:30"), bar("2024-03-05 16:00:45"))),
    );
    let typed = |fields: &Fields| (fields.day.clone(), fields.time.clone());
    assert_eq!(typed(&state.from), ("2024-02-01".into(), "09:30".into()));
    // A bar of a few seconds is asked for by the second it opened.
    assert_eq!(typed(&state.to), ("2024-03-05".into(), "16:00:45".into()));
}

#[test]
fn a_prefilled_bar_in_a_repeated_hour_is_asked_for_by_its_instant() {
    with_timezone(ChartTimezone::Frankfurt, || {
        // Clocks fall back on 2024-10-27: 02:10 comes twice, at 00:10 and at 01:10 UTC.
        let (first, second) = (1_729_987_800_000, 1_729_991_400_000);
        let bar = |epoch_ms| BarTime {
            local_ms: bar_local_ms(epoch_ms, None),
            epoch_ms,
        };
        let mut state = sheet(Tab::Range, false);
        state.open(false, Some((bar(first + 2_400_000), bar(second))));
        assert_eq!(
            state.target(),
            Ok(GoTo::Range {
                from: Moment::At(first + 2_400_000),
                to: Moment::At(second),
            })
        );
        // Typed over, it is read as the wall clock again.
        state.to.time = "09:30".into();
        assert_eq!(
            state.to.moment(false),
            fields("2024-10-27", "9:30").moment(false)
        );
        assert!(state.to.moment(false).is_some());
    });
}

#[test]
fn return_for_the_sheets_first_frame_is_not_its_answer() {
    let _default = RestoreDefaultTheme;
    let mut screen = Screen::new(vec2(520.0, 760.0));
    let mut state = sheet(Tab::Date, false);
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    screen.run(vec![enter], |ui| {
        assert_eq!(show(ui.ctx(), &mut state, Progress::Idle), None);
    });
}

#[test]
fn the_calendar_reaches_the_newest_bars_day_past_the_wall_clock() {
    let tomorrow = bar_local_ms(now_ms(), None) + DAY_MS;
    let mut state = GoToSheet {
        latest_ms: Some(tomorrow),
        ..Default::default()
    };
    state.open(true, None);
    assert_eq!(state.date.day, Fields::of(tomorrow, None).day);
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

#[test]
fn the_calendars_title_leads_to_months_and_years_and_back_to_the_days() {
    let _default = RestoreDefaultTheme;
    with_locale(Locale::ENGLISH, || {
        let mut screen = Screen::new(vec2(520.0, 760.0));
        let mut state = sheet(Tab::Date, true);
        state.date = fields("2024-03-12", "");
        state.follow_typed();
        let mut frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                show(ui.ctx(), &mut state, Progress::Idle);
            })
        };
        frame(&mut screen, Vec::new());
        let mut click = |screen: &mut Screen, word: &str| {
            let output = frame(screen, Vec::new());
            let at = Screen::position_of(&output, word)
                .unwrap_or_else(|| panic!("{word}: {:?}", Screen::words(&output)));
            let at = at + vec2(3.0, 3.0);
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(screen, vec![egui::Event::PointerMoved(at)]);
            frame(screen, vec![button(true)]);
            frame(screen, vec![button(false)]);
            Screen::words(&frame(screen, Vec::new()))
        };
        let has = |words: &[String], word: &str| words.iter().any(|shown| shown == word);
        assert!(has(&click(&mut screen, "March 2024"), "Dec"), "the months");
        assert!(has(&click(&mut screen, "2024"), "2020 – 2039"), "the years");
        assert!(
            has(&click(&mut screen, "2022"), "Dec"),
            "that year's months"
        );
        assert!(has(&click(&mut screen, "May"), "May 2022"), "its days");
    });
}
