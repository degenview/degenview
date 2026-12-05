use super::*;
use crate::model::changelog::{Change, Group};
use crate::ui::render_tests::Screen;
use eframe::egui::collapsing_header::CollapsingState;
use eframe::egui::{Event, Modifiers, PointerButton, Vec2, pos2};
use std::sync::Arc;
use std::time::Duration;

const INSTALLED: &str = "0.6.0-rc.32";

fn change(text: &str) -> Change {
    Change::english(text)
}

fn group(version: &str, new: &[&str], fixed: &[&str]) -> Group {
    Group {
        version: version.to_owned(),
        date: Some((2026, 11, 20)),
        new: new.iter().map(|text| change(text)).collect(),
        fixed: fixed.iter().map(|text| change(text)).collect(),
    }
}

fn notes() -> ReleaseNotes {
    ReleaseNotes {
        groups: vec![group(
            "0.6.0-rc.33",
            &[
                "The toolbar now ends with the Watchlist button.",
                "Updating shows what is new and fixed before it installs.",
            ],
            &[
                "Alpaca stock charts on the free plan no longer hit a data error.",
                &long_entry(),
            ],
        )],
        ..ReleaseNotes::default()
    }
}

fn long_entry() -> String {
    "Pine scripts no longer misread a loop counter's value from the previous bar when the loop runs a different number of times on each bar, which showed up as indicators that drew a stale level after a symbol switch with `request.security` in use.".to_owned()
}

fn available(installable: bool, notes: ReleaseNotes) -> UpdateView {
    available_with(installable, Some(notes))
}

fn available_with(installable: bool, notes: Option<ReleaseNotes>) -> UpdateView {
    UpdateView {
        phase: Phase::Available {
            version: "0.6.0-rc.33".to_owned(),
            url: "https://example.test/release".to_owned(),
            installable,
            note: (!installable).then(|| {
                "Not published by the release workflow, so it needs a manual download.".to_owned()
            }),
            notes: notes.map(Arc::new),
        },
        checking: false,
        checked_ago: Some(Duration::ZERO),
    }
}

fn key(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn click(at: egui::Pos2) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        })
        .into()
}

/// A few frames so the sheet settles, then one with `events`; what that frame answered.
fn answer(view: &UpdateView, events: Vec<Event>) -> Option<Outcome> {
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    for _ in 0..3 {
        screen.run(vec![], |ui| {
            show(ui.ctx(), view, INSTALLED);
        });
    }
    let mut outcome = None;
    screen.run(events, |ui| outcome = show(ui.ctx(), view, INSTALLED));
    outcome
}

#[test]
fn nothing_is_drawn_unless_an_update_is_on_offer() {
    let ctx = egui::Context::default();
    for phase in [
        Phase::Unchecked,
        Phase::Checking,
        Phase::UpToDate,
        Phase::CheckFailed("offline".to_owned()),
    ] {
        let view = UpdateView {
            phase,
            checking: false,
            checked_ago: None,
        };
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert_eq!(show(ui.ctx(), &view, INSTALLED), None);
        });
        output.textures_delta.clear();
    }
}

#[test]
fn return_updates_and_escape_or_a_click_outside_cancels() {
    let view = available(true, notes());
    assert_eq!(answer(&view, vec![]), None);
    assert_eq!(answer(&view, vec![key(Key::Enter)]), Some(Outcome::Update));
    assert_eq!(answer(&view, vec![key(Key::Escape)]), Some(Outcome::Cancel));
    assert_eq!(
        answer(&view, click(pos2(8.0, 8.0))),
        Some(Outcome::Cancel),
        "the dimmed area around the sheet"
    );
}

#[test]
fn a_release_that_cannot_install_offers_its_page_instead_of_an_update() {
    let view = available(false, notes());
    assert_eq!(
        answer(&view, vec![key(Key::Enter)]),
        Some(Outcome::ViewRelease)
    );
    assert_eq!(answer(&view, vec![key(Key::Escape)]), Some(Outcome::Cancel));
}

#[test]
fn a_sheet_with_a_great_many_changes_stays_within_its_cap() {
    let flood = ReleaseNotes {
        groups: vec![Group {
            new: (0..60)
                .map(|n| change(&format!("Change number {n}.")))
                .collect(),
            fixed: (0..60).map(|_| change(&long_entry())).collect(),
            ..group("0.6.0-rc.33", &[], &[])
        }],
        ..ReleaseNotes::default()
    };
    let heights = |view: &UpdateView| {
        let mut screen = Screen::new(Vec2::new(700.0, 900.0));
        for _ in 0..4 {
            screen.run(vec![], |ui| {
                show(ui.ctx(), view, INSTALLED);
            });
        }
        screen
            .ctx
            .memory(|memory| memory.area_rect(Id::unique("update-review")))
            .expect("the sheet is on screen")
            .height()
    };
    let tall = heights(&available(true, flood));
    let short = heights(&available(true, ReleaseNotes::default()));
    assert!(
        tall > short && tall < short + MAX_LIST + 1.0,
        "{tall} vs {short}"
    );
}

/// The smallest windows the app opens: a Pine Studio tab window and the Settings window.
const SMALLEST_WINDOWS: [Vec2; 2] = [Vec2::new(620.0, 420.0), Vec2::new(520.0, 480.0)];

/// The sheet's rectangle once it settled in a window of `size`, after `wheeled` frames.
fn settled_rect(size: Vec2, view: &UpdateView) -> egui::Rect {
    let mut screen = Screen::new(size);
    for _ in 0..6 {
        screen.run(vec![], |ui| {
            show(ui.ctx(), view, INSTALLED);
        });
    }
    screen
        .ctx
        .memory(|memory| memory.area_rect(Id::unique("update-review")))
        .expect("the sheet is on screen")
}

#[test]
fn the_whole_sheet_fits_the_smallest_windows_whatever_the_list_holds() {
    let manual_note = "Not published by the release workflow, so it needs a manual download, and this build cannot say more than that without wrapping.";
    let mut manual = available(false, flood());
    if let Phase::Available { note, .. } = &mut manual.phase {
        *note = Some(manual_note.to_owned());
    }
    for size in SMALLEST_WINDOWS {
        for (name, view) in [
            ("installable", available(true, flood())),
            ("manual", manual.clone()),
            ("empty", available(true, ReleaseNotes::default())),
        ] {
            let rect = settled_rect(size, &view);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(
                screen.contains_rect(rect),
                "{name} in {size:?}: the sheet {rect:?} leaves the window"
            );
        }
    }
}

#[test]
fn the_sheet_is_wide_when_the_window_has_room_and_fits_when_it_has_not() {
    assert_eq!(sheet_width(2000.0), WIDTH);
    assert_eq!(sheet_width(WIDTH + 2.0 * EDGE_MARGIN), WIDTH);
    assert_eq!(sheet_width(520.0), 520.0 - 2.0 * EDGE_MARGIN);
    assert_eq!(sheet_width(300.0), MIN_WIDTH);
    for window in [520.0, 620.0, 700.0, 900.0] {
        let rect = settled_rect(Vec2::new(window, 760.0), &available(true, flood()));
        assert!(
            (rect.width() - sheet_width(window)).abs() < 3.0,
            "{window}: {rect:?}"
        );
    }
}

#[test]
fn the_list_gets_what_the_window_leaves_and_never_less_than_its_floor() {
    assert_eq!(list_height(2000.0, 200.0), MAX_LIST);
    assert_eq!(list_height(500.0, 230.0), 500.0 - 230.0 - 2.0 * EDGE_MARGIN);
    assert_eq!(list_height(300.0, 280.0), MIN_LIST);
}

fn flood() -> ReleaseNotes {
    let mut groups = vec![Group {
        new: (1..=14)
            .map(|n| change(&format!("A new thing, number {n}.")))
            .collect(),
        fixed: (1..=8).map(|_| change(&long_entry())).collect(),
        ..group("0.6.0-rc.40", &[], &[])
    }];
    groups.extend((30..40).rev().map(|n| {
        group(
            &format!("0.6.0-rc.{n}"),
            &["Something new."],
            &["Something fixed."],
        )
    }));
    ReleaseNotes {
        groups,
        ..ReleaseNotes::default()
    }
}

/// A turn of the mouse wheel over the list, `delta` points (negative scrolls down).
fn wheel(delta: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(pos2(310.0, 400.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, delta),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Unknown,
        },
    ]
}

/// Frames of the sheet over `view`, the last of them after the notes were wheeled by each of
/// `wheels` and the scrolling settled.
fn scrolled(screen: &mut Screen, view: &UpdateView, wheels: &[f32]) -> egui::FullOutput {
    let mut frames = vec![vec![]; 3];
    frames.extend(wheels.iter().map(|&delta| wheel(delta)));
    frames.extend(vec![vec![]; 20]);
    let mut last = None;
    for events in frames {
        last = Some(screen.run(events, |ui| {
            show(ui.ctx(), view, INSTALLED);
        }));
    }
    last.expect("ran")
}

/// How many edge fades a frame painted over the list.
fn fades(output: &egui::FullOutput) -> usize {
    output
        .shapes
        .iter()
        .filter(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => mesh.vertices.len() == kit::scroll::FADE_VERTICES,
            _ => false,
        })
        .count()
}

#[test]
fn the_list_fades_where_more_lies_beyond_the_visible_part() {
    let size = Vec2::new(700.0, 760.0);
    let view = available(true, flood());
    let top = scrolled(&mut Screen::new(size), &view, &[]);
    assert_eq!(fades(&top), 1, "only the bottom while at the top");
    let middle = scrolled(&mut Screen::new(size), &view, &[-150.0]);
    assert_eq!(fades(&middle), 2, "both ends part-way down");
    let end = scrolled(&mut Screen::new(size), &view, &[-5000.0]);
    assert_eq!(fades(&end), 1, "only the top once the end is reached");

    let short = available(true, notes());
    assert_eq!(fades(&scrolled(&mut Screen::new(size), &short, &[])), 0);
    let none = available(true, ReleaseNotes::default());
    assert_eq!(fades(&scrolled(&mut Screen::new(size), &none, &[])), 0);
}

/// The text of every label a frame painted.
fn texts(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_sheet_says_what_it_could_not_list() {
    let size = Vec2::new(700.0, 760.0);
    let older = ReleaseNotes {
        older_omitted: true,
        ..flood()
    };
    let drawn = texts(&scrolled(
        &mut Screen::new(size),
        &available(true, older),
        &[-5000.0],
    ));
    assert!(
        drawn
            .iter()
            .any(|text| text == "Older versions are not listed here."),
        "{drawn:?}"
    );
    let plain = texts(&scrolled(
        &mut Screen::new(size),
        &available(true, notes()),
        &[],
    ));
    assert!(plain.iter().all(|text| !text.contains("Older versions")));

    // Without notes the sheet says so, and still offers the update.
    let none = available_with(true, None);
    let drawn = texts(&scrolled(&mut Screen::new(size), &none, &[]));
    assert!(
        drawn
            .iter()
            .any(|text| text == "The release notes could not be loaded."),
        "{drawn:?}"
    );
    assert_eq!(answer(&none, vec![key(Key::Enter)]), Some(Outcome::Update));

    // A version that changed nothing a person would notice says so.
    let quiet = ReleaseNotes {
        groups: vec![group("0.6.0-rc.33", &[], &[])],
        ..ReleaseNotes::default()
    };
    let drawn = texts(&scrolled(
        &mut Screen::new(size),
        &available(true, quiet),
        &[],
    ));
    assert!(
        drawn
            .iter()
            .any(|text| text == "No changes you would notice."),
        "{drawn:?}"
    );
}

/// The sheet in the pseudo-locale, installable and not: its own words went through `tr!` (the
/// notes and the reason a release cannot install are data) and none is cut.
#[test]
fn the_sheet_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    let size = Vec2::new(700.0, 760.0);
    with_locale(Locale::PSEUDO, || {
        for installable in [true, false] {
            let view = available(installable, notes());
            let mut screen = Screen::new(size);
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(vec![], |ui| {
                    show(ui.ctx(), &view, INSTALLED);
                }));
            }
            let frame = last.expect("a frame");
            let words = Screen::words(&frame);
            let notes = notes();
            // Code is drawn without the backticks that mark it.
            let data: Vec<String> = notes.groups[0]
                .new
                .iter()
                .chain(&notes.groups[0].fixed)
                .map(|change| change.text(Locale::ENGLISH).replace('`', ""))
                .chain(["Not published by the release workflow".to_owned()])
                .chain(["0.6.0-rc.33".to_owned()])
                .collect();
            let data: Vec<&str> = data.iter().map(String::as_str).collect();
            assert_eq!(
                Screen::untranslated(&words, &data),
                Vec::<&str>::new(),
                "installable {installable}: text that did not go through tr!"
            );
            assert_eq!(
                Screen::truncated_text(&frame),
                Vec::<String>::new(),
                "installable {installable}: a label was cut"
            );
        }
    });
}

#[test]
fn updating_from_the_sheet_starts_the_install_and_closes_it() {
    let host = UpdateHost::at_phase(&Phase::Available {
        version: "9.9.9".to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    });
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    for events in [vec![], vec![], vec![], vec![key(Key::Enter)]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
    }
    assert!(!host.review_open_in(root));
    assert!(matches!(host.view().phase, Phase::Installing(_)));
}

#[test]
fn a_return_from_before_the_sheet_opened_does_not_confirm_it() {
    let host = UpdateHost::at_phase(&Phase::Available {
        version: "9.9.9".to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    });
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    // The opening frame carries the key that asked for the sheet.
    for events in [vec![key(Key::Enter)], vec![], vec![], vec![]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
        assert!(
            matches!(host.view().phase, Phase::Available { .. }),
            "nothing installs until a Return on a later frame"
        );
    }
    assert!(host.review_open_in(root), "the sheet is still waiting");
    screen.run(vec![key(Key::Enter)], |ui| {
        show_review(ui.ctx(), &host, &host.view());
    });
    assert!(matches!(host.view().phase, Phase::Installing(_)));
}

#[test]
fn a_return_that_reopens_a_dismissed_sheet_does_not_confirm_it() {
    let host = UpdateHost::at_phase(&Phase::Available {
        version: "9.9.9".to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    });
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    for events in [vec![], vec![], vec![], vec![key(Key::Escape)]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
    }
    assert!(!host.review_open_in(root), "Escape closed it");
    // A frame without the sheet: it is a new one when it comes back.
    screen.run(vec![], |ui| {
        show_review(ui.ctx(), &host, &host.view());
    });

    // The key press that clicks the tab mark arrives in the frame that draws the sheet again.
    // egui runs no sizing pass for a sheet it has laid out before, so nothing else keeps that
    // press away from the focused button.
    host.review(root);
    for events in [vec![key(Key::Enter)], vec![], vec![], vec![]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
        assert!(
            matches!(host.view().phase, Phase::Available { .. }),
            "nothing installs until a Return on a later frame"
        );
    }
    assert!(host.review_open_in(root), "the sheet is still waiting");
    screen.run(vec![key(Key::Enter)], |ui| {
        show_review(ui.ctx(), &host, &host.view());
    });
    assert!(matches!(host.view().phase, Phase::Installing(_)));
}

#[test]
fn an_offer_replaced_since_the_sheet_drew_keeps_the_sheet_open_and_installs_nothing() {
    let host = UpdateHost::at_phase(&Phase::Available {
        version: "9.9.9".to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    });
    // What the sheet drew was an older offer than the host holds now.
    let stale = UpdateView {
        phase: Phase::Available {
            version: "9.9.8".to_owned(),
            url: "https://example.test/old".to_owned(),
            installable: true,
            note: None,
            notes: Some(Arc::new(notes())),
        },
        ..host.view()
    };
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    for events in [vec![], vec![], vec![], vec![key(Key::Enter)]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &stale);
        });
    }
    assert!(host.review_open_in(root));
    assert!(matches!(host.view().phase, Phase::Available { .. }));
}

fn offer(version: &str) -> Phase {
    Phase::Available {
        version: version.to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    }
}

#[test]
fn an_offer_that_replaces_the_one_on_screen_is_not_confirmed_in_its_first_frame() {
    let host = UpdateHost::at_phase(&offer("9.9.9"));
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    for _ in 0..4 {
        screen.run(vec![], |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
    }
    // A check puts 9.9.10 on offer; the Return that was meant for 9.9.9 lands in the first frame
    // that shows it.
    host.stand_at(&offer("9.9.10"));
    screen.run(vec![key(Key::Enter)], |ui| {
        show_review(ui.ctx(), &host, &host.view());
    });
    assert!(
        matches!(host.view().phase, Phase::Available { ref version, .. } if version == "9.9.10"),
        "nothing installs"
    );
    assert!(host.review_open_in(root), "the sheet stays open");

    screen.run(vec![key(Key::Enter)], |ui| {
        show_review(ui.ctx(), &host, &host.view());
    });
    assert!(matches!(host.view().phase, Phase::Installing(_)));
}

#[test]
fn cancelling_closes_the_sheet_and_leaves_the_update_on_offer() {
    let host = UpdateHost::at_phase(&Phase::Available {
        version: "9.9.9".to_owned(),
        url: "https://example.test/release".to_owned(),
        installable: true,
        note: None,
        notes: Some(Arc::new(notes())),
    });
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let root = egui::ViewportId::ROOT;
    host.review(root);
    for events in [vec![], vec![], vec![key(Key::Escape)]] {
        screen.run(events, |ui| {
            show_review(ui.ctx(), &host, &host.view());
        });
    }
    assert!(!host.review_open_in(root));
    assert!(matches!(host.view().phase, Phase::Available { .. }));
}

/// Where the first label reading `text` was painted.
fn text_at(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.visual_bounding_rect().center())
            }
            _ => None,
        })
}

fn is_open(screen: &Screen, version: &str) -> bool {
    CollapsingState::load_with_default_open(&screen.ctx, state_id("0.6.0-rc.33", version), false)
        .is_open()
}

/// Frames of the sheet, the last with `events`.
fn frames(screen: &mut Screen, view: &UpdateView, count: usize) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..count {
        last = Some(screen.run(vec![], |ui| {
            show(ui.ctx(), view, INSTALLED);
        }));
    }
    last.expect("ran")
}

fn three_versions() -> UpdateView {
    available(
        true,
        ReleaseNotes {
            groups: vec![
                group("0.6.0-rc.33", &["Newest thing."], &["Newest fix."]),
                group("0.6.0-rc.32", &["Middle thing."], &[]),
                group("0.6.0-rc.31", &[], &["Oldest fix."]),
            ],
            ..ReleaseNotes::default()
        },
    )
}

#[test]
fn the_newest_version_is_open_and_the_others_show_only_what_they_hold() {
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let drawn = texts(&frames(&mut screen, &three_versions(), 6));
    for shown in ["Newest thing.", "Newest fix.", "0.6.0-rc.32", "0.6.0-rc.31"] {
        assert!(drawn.iter().any(|text| text == shown), "{shown}: {drawn:?}");
    }
    for folded in ["Middle thing.", "Oldest fix."] {
        assert!(
            drawn.iter().all(|text| text != folded),
            "{folded}: {drawn:?}"
        );
    }
    // A folded version still says what it holds.
    assert!(drawn.iter().any(|text| text == "1 new"), "{drawn:?}");
    assert!(drawn.iter().any(|text| text == "1 fixed"), "{drawn:?}");
    assert!(drawn.iter().any(|text| text == "Nov 20, 2026"), "{drawn:?}");
    assert!(
        drawn.iter().any(|text| text == "3 new versions"),
        "{drawn:?}"
    );
}

#[test]
fn a_version_opens_and_closes_from_the_keyboard_without_installing() {
    let view = three_versions();
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    frames(&mut screen, &view, 6);
    let row = row_id("0.6.0-rc.33", "0.6.0-rc.32");
    screen.ctx.memory_mut(|memory| memory.request_focus(row));
    frames(&mut screen, &view, 2);
    assert!(!is_open(&screen, "0.6.0-rc.32"));

    let mut outcome = None;
    screen.run(vec![key(Key::Enter)], |ui| {
        outcome = show(ui.ctx(), &view, INSTALLED)
    });
    assert_eq!(outcome, None, "Return on a version is not Update");
    let drawn = texts(&frames(&mut screen, &view, 20));
    assert!(is_open(&screen, "0.6.0-rc.32"));
    assert!(
        drawn.iter().any(|text| text == "Middle thing."),
        "{drawn:?}"
    );

    screen.run(vec![key(Key::Space)], |ui| {
        outcome = show(ui.ctx(), &view, INSTALLED)
    });
    assert_eq!(outcome, None);
    let drawn = texts(&frames(&mut screen, &view, 20));
    assert!(!is_open(&screen, "0.6.0-rc.32"));
    assert!(
        drawn.iter().all(|text| text != "Middle thing."),
        "{drawn:?}"
    );
}

#[test]
fn a_click_on_a_version_toggles_it() {
    let view = three_versions();
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let shown = frames(&mut screen, &view, 6);
    let at = text_at(&shown, "0.6.0-rc.31").expect("the row is drawn");
    for pressed in [true, false] {
        screen.run(
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            |ui| {
                show(ui.ctx(), &view, INSTALLED);
            },
        );
    }
    frames(&mut screen, &view, 20);
    assert!(is_open(&screen, "0.6.0-rc.31"));
}

#[test]
fn expand_all_opens_every_version_and_then_closes_them() {
    let view = three_versions();
    let mut screen = Screen::new(Vec2::new(700.0, 760.0));
    let click = |screen: &mut Screen, label: &str| {
        let shown = frames(screen, &view, 4);
        let at = text_at(&shown, label).unwrap_or_else(|| panic!("{label}"));
        for pressed in [true, false] {
            screen.run(
                vec![
                    Event::PointerMoved(at),
                    Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                |ui| {
                    show(ui.ctx(), &view, INSTALLED);
                },
            );
        }
        frames(screen, &view, 20)
    };
    let drawn = texts(&click(&mut screen, "Expand all"));
    for shown in [
        "Newest thing.",
        "Middle thing.",
        "Oldest fix.",
        "Collapse all",
    ] {
        assert!(drawn.iter().any(|text| text == shown), "{shown}: {drawn:?}");
    }
    let drawn = texts(&click(&mut screen, "Collapse all"));
    for hidden in ["Newest thing.", "Middle thing.", "Oldest fix."] {
        assert!(
            drawn.iter().all(|text| text != hidden),
            "{hidden}: {drawn:?}"
        );
    }
    assert!(drawn.iter().any(|text| text == "Expand all"));
}

#[test]
fn one_version_has_no_toolbar_and_a_change_reads_in_the_language_of_the_app() {
    use crate::i18n::{Locale, with_locale};
    let german = Locale::from_tag("de").expect("German");
    let drawn = texts(&frames(
        &mut Screen::new(Vec2::new(700.0, 760.0)),
        &available(true, notes()),
        6,
    ));
    assert!(drawn.iter().all(|text| text != "Expand all"), "{drawn:?}");
    assert!(
        drawn.iter().all(|text| !text.contains("new version")),
        "{drawn:?}"
    );

    let translated = ReleaseNotes {
        groups: vec![Group {
            new: vec![serde_change("Ranks.", german, "Rangliste.")],
            ..group("0.6.0-rc.33", &[], &[])
        }],
        ..ReleaseNotes::default()
    };
    with_locale(german, || {
        let drawn = texts(&frames(
            &mut Screen::new(Vec2::new(700.0, 760.0)),
            &available(true, translated),
            6,
        ));
        assert!(drawn.iter().any(|text| text == "Rangliste."), "{drawn:?}");
    });
}

/// A change written in English and in `locale`.
fn serde_change(english: &str, locale: crate::i18n::Locale, text: &str) -> Change {
    let file = serde_json::json!({"versions": [{"version": "0.6.0", "date": "2026-11-20",
        "changes": [{"kind": "new", "rank": 5,
                     "text": {"en": english, locale.tag(): text}}]}]});
    let v = |text: &str| crate::model::changelog::Version::parse(text).expect("version");
    let notes =
        ReleaseNotes::read(file.to_string().as_bytes(), &v("0.5.0"), &v("0.6.0")).expect("notes");
    notes.groups[0].new[0].clone()
}

#[test]
fn code_in_a_change_is_set_apart_and_stray_backticks_are_left_alone() {
    let job = with_code("Use `request.security` here.", 13.0, Color32::WHITE);
    assert_eq!(job.text, "Use request.security here.");
    assert_eq!(job.sections.len(), 3);
    assert_ne!(
        job.sections[1].format.font_id.family,
        job.sections[0].format.font_id.family
    );
    let stray = with_code("One ` only", 13.0, Color32::WHITE);
    assert_eq!(stray.text, "One ` only");
    assert_eq!(stray.sections.len(), 1);
    assert_eq!(with_code("", 13.0, Color32::WHITE).sections.len(), 0);
}

/// The sheet as pictures, in both themes: an update with several versions (the newest open, then
/// all open, then a long scrolling list), one that cannot install itself, one with nothing listed
/// and one whose notes could not be loaded. Run by hand:
/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib update_sheet_gallery -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn update_sheet_gallery() {
    let _restore = theme::RestoreDefaultTheme;
    let long_note = "Not published by the release workflow, so it needs a manual download, and this build cannot say more than that without wrapping.";
    let mut manual = available(false, flood());
    if let Phase::Available { note, .. } = &mut manual.phase {
        *note = Some(long_note.to_owned());
    }
    let quiet = ReleaseNotes {
        groups: vec![group("0.6.0-rc.33", &[], &[])],
        older_omitted: true,
    };
    let roomy = Vec2::new(620.0, 700.0);
    // Each picture: its name, what the sheet shows, the window, how far the list was wheeled
    // first, how many times Tab moved the focus before it, and whether every version was opened.
    let cases = [
        (
            "one-version",
            available(true, notes()),
            roomy,
            0.0,
            0,
            false,
        ),
        ("versions", three_versions(), roomy, 0.0, 0, false),
        ("versions-all-open", three_versions(), roomy, 0.0, 0, true),
        ("manual", available(false, notes()), roomy, 0.0, 0, false),
        (
            "quiet-older-omitted",
            available(true, quiet),
            roomy,
            0.0,
            0,
            false,
        ),
        (
            "unavailable",
            available_with(true, None),
            roomy,
            0.0,
            0,
            false,
        ),
        ("many", available(true, flood()), roomy, 0.0, 0, false),
        (
            "many-all-open",
            available(true, flood()),
            roomy,
            -300.0,
            0,
            true,
        ),
        (
            "many-all-open-end",
            available(true, flood()),
            roomy,
            -9000.0,
            0,
            true,
        ),
        ("keyboard-first-row", three_versions(), roomy, 0.0, 3, false),
        (
            "keyboard-update",
            available(true, notes()),
            roomy,
            0.0,
            4,
            false,
        ),
        (
            "small",
            available(true, flood()),
            SMALLEST_WINDOWS[0],
            0.0,
            0,
            false,
        ),
        ("small-manual", manual, SMALLEST_WINDOWS[1], 0.0, 0, false),
    ];
    for light in [false, true] {
        for (name, view, size, wheeled, tabs, all_open) in &cases {
            let mut screen = Screen::new(*size);
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            if *all_open
                && let Phase::Available {
                    notes: Some(notes), ..
                } = &view.phase
            {
                for group in &notes.groups {
                    let mut state = CollapsingState::load_with_default_open(
                        &screen.ctx,
                        state_id("0.6.0-rc.33", &group.version),
                        false,
                    );
                    state.set_open(true);
                    state.store(&screen.ctx);
                }
            }
            let mut last = None;
            let frames = (0..5)
                .map(|_| vec![])
                .chain((0..*tabs).map(|_| vec![key(Key::Tab)]))
                .chain([wheel(*wheeled)].into_iter().filter(|_| *wheeled != 0.0))
                .chain((0..20).map(|_| vec![]));
            for events in frames {
                last = Some(screen.run(events, |ui| {
                    theme::sync(ui.ctx());
                    ui.painter()
                        .rect_filled(ui.max_rect(), 0.0, theme::background());
                    show(ui.ctx(), view, INSTALLED);
                }));
            }
            let theme = if light { "light" } else { "dark" };
            screen.save(&format!("update-sheet-{name}-{theme}"), last.expect("ran"));
        }
    }
}
