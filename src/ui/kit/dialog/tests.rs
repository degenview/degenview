use super::*;
use crate::ui::kit;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput};

const ID: &str = "dialog-under-test";

fn spec<'a>() -> Dialog<'a> {
    Dialog::new(
        Icon::Trash,
        kit::RED,
        "Remove all indicators?",
        "4 indicators will be removed from this chart. Saved scripts are kept, and you can undo it.",
        "Remove All",
    )
}

fn destructive<'a>() -> Dialog<'a> {
    Dialog {
        destructive: true,
        ..spec()
    }
}

/// A dialog on a throwaway context, driven frame by frame.
struct Rig {
    ctx: egui::Context,
    time: f64,
}

impl Rig {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<Event>, dialog: Option<&Dialog>) -> Option<Outcome> {
        self.time += 0.1;
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut outcome = None;
        let mut output = self.ctx.run_ui(raw, |ui| {
            if let Some(dialog) = dialog {
                outcome = show(ui.ctx(), Id::unique(ID), dialog, |_| {});
            }
        });
        output.textures_delta.clear();
        outcome
    }

    /// Runs a few frames so layout and focus settle and the dialog takes an answer.
    fn settle(&mut self, dialog: &Dialog) {
        for _ in 0..7 {
            self.frame(Vec::new(), Some(dialog));
        }
    }

    fn rect(&self, name: &str) -> Rect {
        self.ctx
            .read_response(Id::unique(ID).with(name))
            .unwrap_or_else(|| panic!("{name} was drawn"))
            .rect
    }

    fn focused(&self, name: &str) -> bool {
        self.ctx
            .memory(|memory| memory.has_focus(Id::unique(ID).with(name)))
    }

    fn key(&mut self, key: Key, dialog: &Dialog) -> Option<Outcome> {
        let event = |pressed| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let first = self.frame(vec![event(true)], Some(dialog));
        let second = self.frame(vec![event(false)], Some(dialog));
        first.or(second)
    }

    fn click(&mut self, at: Pos2, dialog: &Dialog) -> Option<Outcome> {
        self.frame(vec![Event::PointerMoved(at)], Some(dialog));
        let mut outcome = None;
        for pressed in [true, false] {
            let event = Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            outcome = outcome.or(self.frame(vec![event], Some(dialog)));
        }
        outcome
    }
}

#[test]
fn a_destructive_dialog_starts_on_cancel_so_enter_destroys_nothing() {
    let mut rig = Rig::new();
    let dialog = destructive();
    rig.settle(&dialog);
    assert!(rig.focused("dismiss"));
    assert_eq!(rig.key(Key::Enter, &dialog), Some(Outcome::Dismissed));
}

#[test]
fn tab_moves_to_the_action_and_enter_then_confirms() {
    let mut rig = Rig::new();
    let dialog = destructive();
    rig.settle(&dialog);
    for _ in 0..4 {
        if rig.focused("accept") {
            break;
        }
        rig.key(Key::Tab, &dialog);
    }
    assert!(rig.focused("accept"), "Tab reaches the action");
    assert_eq!(rig.key(Key::Enter, &dialog), Some(Outcome::Accepted));
}

#[test]
fn a_dialog_that_is_not_destructive_starts_on_its_action_and_a_cautious_one_on_nothing() {
    let mut rig = Rig::new();
    let plain = spec();
    rig.settle(&plain);
    assert!(rig.focused("accept"));
    assert_eq!(rig.key(Key::Enter, &plain), Some(Outcome::Accepted));

    let mut careful = Rig::new();
    let cautious = Dialog {
        cautious: true,
        ..spec()
    };
    careful.settle(&cautious);
    assert!(!careful.focused("dismiss") && !careful.focused("accept"));
    assert_eq!(
        careful.key(Key::Enter, &cautious),
        None,
        "Enter does nothing yet"
    );
    // Tab goes left to right: Cancel, then the action.
    careful.key(Key::Tab, &cautious);
    assert!(careful.focused("dismiss"));
    careful.key(Key::Tab, &cautious);
    assert_eq!(careful.key(Key::Enter, &cautious), Some(Outcome::Accepted));
}

#[test]
fn escape_and_the_close_button_dismiss() {
    let dialog = destructive();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    assert_eq!(rig.key(Key::Escape, &dialog), Some(Outcome::Dismissed));

    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("close").center();
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Dismissed));
}

#[test]
fn clicking_the_action_accepts_and_a_disabled_action_does_not() {
    let dialog = destructive();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("accept").center();
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Accepted));

    let disabled = Dialog {
        accept_enabled: false,
        ..destructive()
    };
    let mut rig = Rig::new();
    rig.settle(&disabled);
    let at = rig.rect("accept").center();
    assert_eq!(rig.click(at, &disabled), None, "a disabled button is inert");
}

/// The first click of a double click opened the dialog; the second one lands on a button of it. No
/// dialog is answered by that, nor by going on clicking, and each is by a click after a pause.
#[test]
fn the_click_that_opened_a_dialog_never_answers_it_however_often_it_is_repeated() {
    let plain = Dialog {
        leading: Some("Don't Save"),
        ..spec()
    };
    let cautious = Dialog {
        cautious: true,
        ..spec()
    };
    for (dialog, name, answer) in [
        (&destructive(), "accept", Outcome::Accepted),
        (&plain, "accept", Outcome::Accepted),
        (&plain, "leading", Outcome::Leading),
        (&cautious, "accept", Outcome::Accepted),
    ] {
        let mut rig = Rig::new();
        rig.settle(dialog);
        let at = rig.rect(name).center();
        for _ in 0..3 {
            rig.frame(Vec::new(), None);
        }
        for click in 0..5 {
            assert_eq!(rig.click(at, dialog), None, "click {click} on {name}");
        }
        // A press that began too early does not count when it is let go of later either.
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        rig.frame(vec![button(true)], Some(dialog));
        for _ in 0..10 {
            assert_eq!(rig.frame(Vec::new(), Some(dialog)), None);
        }
        assert_eq!(rig.frame(vec![button(false)], Some(dialog)), None);
        rig.settle(dialog);
        assert_eq!(rig.click(at, dialog), Some(answer), "{name}, deliberately");
    }
}

/// A question asked under the id of the one just answered, in the very next frame, is a new one.
#[test]
fn a_question_right_after_another_waits_for_itself() {
    let dialog = spec();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("accept").center();
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Accepted));
    assert_eq!(rig.click(at, &dialog), None, "the next one, unread");
    rig.settle(&dialog);
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Accepted));
}

/// The frame that opens a dialog can take long, and nobody has seen the dialog while it does.
#[test]
fn a_slow_opening_frame_is_not_time_to_read() {
    let dialog = spec();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("accept").center();
    for _ in 0..3 {
        rig.frame(Vec::new(), None);
    }
    rig.frame(Vec::new(), Some(&dialog));
    rig.time += 2.0;
    assert_eq!(rig.click(at, &dialog), None);
    rig.settle(&dialog);
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Accepted));
}

/// A press that began before the question was ready says nothing when it ends, however late that is:
/// a stalled window can draw nothing in between.
#[test]
fn a_press_from_before_the_wait_was_over_is_no_answer_when_it_ends() {
    let button = |pressed| Event::PointerButton {
        pos: Pos2::new(50.0, 50.0),
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let enter = |pressed| Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    for [down, up] in [[button(true), button(false)], [enter(true), enter(false)]] {
        let ctx = egui::Context::default();
        let ready = |time: f64, events: Vec<Event>| {
            let raw = RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut ready = false;
            let mut output = ctx.run_ui(raw, |ui| {
                ready = takes_answers(ui.ctx(), Id::unique(ID));
            });
            output.textures_delta.clear();
            ready
        };
        ready(0.0, Vec::new());
        ready(0.1, Vec::new());
        assert!(!ready(0.2, vec![down.clone()]));
        assert!(!ready(2.0, vec![up]), "{down:?} ends");
        assert!(ready(2.5, Vec::new()), "left alone since {down:?}");
    }
}

/// A click that came too early does nothing, so Return still answers from where the dialog starts.
#[test]
fn a_click_that_came_too_early_leaves_the_focus_where_the_dialog_starts() {
    for (dialog, starts_on, answer) in [
        (destructive(), "dismiss", Outcome::Dismissed),
        (spec(), "accept", Outcome::Accepted),
    ] {
        let mut rig = Rig::new();
        rig.settle(&dialog);
        let at = rig.rect("accept").center();
        for _ in 0..3 {
            rig.frame(Vec::new(), None);
        }
        rig.frame(Vec::new(), Some(&dialog));
        assert_eq!(rig.click(at, &dialog), None);
        rig.settle(&dialog);
        assert!(rig.focused(starts_on), "still on {starts_on}");
        assert_eq!(rig.key(Key::Enter, &dialog), Some(answer));
    }
}

/// A window closed with a dialog up and opened again counts its frames from zero: the dialog in it is
/// a new one, which waits and starts on its button.
#[test]
fn a_dialog_in_a_window_opened_again_is_a_new_one() {
    use egui::ViewportId;
    let dialog = spec();
    let child = ViewportId::from_hash_of("settings");
    let accept = Id::unique(ID).with("accept");
    let ctx = egui::Context::default();
    // A dialog stands at the same place in every window of one size.
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("accept").center();
    let mut time = 0.0;
    let mut frame = |window: ViewportId, events: Vec<Event>, is_open: bool| {
        time += 0.1;
        let raw = RawInput {
            viewport_id: window,
            viewports: std::iter::once((window, egui::ViewportInfo::default())).collect(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let (mut outcome, mut number, mut is_focused) = (None, 0, false);
        let mut output = ctx.run_ui(raw, |ui| {
            number = ui.ctx().cumulative_frame_nr();
            if is_open {
                outcome = show(ui.ctx(), Id::unique(ID), &dialog, |_| {});
            }
            is_focused = ui.memory(|memory| memory.has_focus(accept));
        });
        output.textures_delta.clear();
        (outcome, number, is_focused)
    };
    for _ in 0..40 {
        frame(child, Vec::new(), true);
    }
    // The child window is gone, then opened again.
    frame(ViewportId::ROOT, Vec::new(), false);
    assert!(frame(child, Vec::new(), false).1 < 5, "it counts anew");
    frame(child, vec![Event::PointerMoved(at)], true);
    for pressed in [true, false] {
        let event = Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(frame(child, vec![event], true).0, None, "unread");
    }
    for _ in 0..8 {
        frame(child, Vec::new(), true);
    }
    // Once more, with nothing pressed.
    frame(ViewportId::ROOT, Vec::new(), false);
    frame(child, Vec::new(), false);
    let focused = [0; 3].map(|_| frame(child, Vec::new(), true).2);
    assert_eq!(focused, [false, true, true], "it starts on its action");
}

/// The same dialog open in two windows of the app, which count their frames apart: each waits for
/// itself and keeps its own focus, and neither keeps the other from being answered.
#[test]
fn a_dialog_waits_in_each_window_by_itself() {
    use egui::ViewportId;
    let dialog = spec();
    // Neither is the root window: egui forgets the others when that is drawn without them.
    let windows = ["first window", "second window"].map(ViewportId::from_hash_of);
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut frame = |window: ViewportId, events: Vec<Event>| {
        time += 0.05;
        let raw = RawInput {
            viewport_id: window,
            viewports: windows
                .iter()
                .map(|window| (*window, egui::ViewportInfo::default()))
                .collect(),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut outcome = None;
        let mut output = ctx.run_ui(raw, |ui| {
            outcome = show(ui.ctx(), Id::unique(ID), &dialog, |_| {});
        });
        output.textures_delta.clear();
        outcome
    };
    let key = |key, modifiers, pressed| Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    };
    let enter = |pressed| vec![key(Key::Enter, Modifiers::NONE, pressed)];
    let click = |frame: &mut dyn FnMut(ViewportId, Vec<Event>) -> Option<Outcome>,
                 window: ViewportId,
                 at: Pos2| {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(window, vec![Event::PointerMoved(at)]);
        let pressed = frame(window, vec![button(true)]);
        pressed.or(frame(window, vec![button(false)]))
    };
    // Both drawn in turn, as the app draws its windows, for long enough to be read.
    let read = |frame: &mut dyn FnMut(ViewportId, Vec<Event>) -> Option<Outcome>| {
        for _ in 0..20 {
            for window in windows {
                assert_eq!(frame(window, Vec::new()), None);
            }
        }
    };
    // A dialog stands at the same place in every window of one size.
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("accept").center();
    // The first window has had it open for long.
    for _ in 0..40 {
        frame(windows[0], Vec::new());
    }
    // It opens in the second: the wait of the first is not its own.
    frame(windows[1], Vec::new());
    frame(windows[1], Vec::new());
    assert_eq!(click(&mut frame, windows[1], at), None, "too soon there");
    // Return answers from the button each starts on.
    read(&mut frame);
    for window in windows {
        let answer = frame(window, enter(true));
        assert_eq!(answer, Some(Outcome::Accepted), "{window:?}");
        frame(window, enter(false));
    }
    // And from the one the keyboard moved to, however the windows take turns.
    read(&mut frame);
    for pressed in [true, false] {
        for window in windows {
            frame(window, vec![key(Key::Tab, Modifiers::SHIFT, pressed)]);
        }
    }
    for window in windows {
        frame(window, Vec::new());
        frame(window, Vec::new());
    }
    for window in windows {
        let answer = frame(window, enter(true));
        assert_eq!(answer, Some(Outcome::Dismissed), "{window:?}");
        frame(window, enter(false));
    }
    read(&mut frame);
    for window in windows {
        assert_eq!(
            click(&mut frame, window, at),
            Some(Outcome::Accepted),
            "{window:?}"
        );
    }
}

/// Saying no needs no wait.
#[test]
fn a_dialog_can_be_dismissed_at_once() {
    let dialog = destructive();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let at = rig.rect("dismiss").center();
    for _ in 0..3 {
        rig.frame(Vec::new(), None);
    }
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Dismissed));
}

/// Most dialogs open from a button they do not cover: the second click of a double click is outside.
#[test]
fn a_click_outside_dismisses_but_not_the_one_that_opened_the_dialog() {
    let dialog = destructive();
    let mut rig = Rig::new();
    let outside = Pos2::new(20.0, 20.0);
    rig.frame(Vec::new(), Some(&dialog));
    for _ in 0..3 {
        assert_eq!(rig.click(outside, &dialog), None);
    }
    rig.settle(&dialog);
    assert_eq!(rig.click(outside, &dialog), Some(Outcome::Dismissed));
}

#[test]
fn a_leading_button_is_on_the_left_and_answers_for_itself() {
    let dialog = Dialog {
        leading: Some("Don't Save"),
        accept: "Save",
        ..spec()
    };
    let mut rig = Rig::new();
    rig.settle(&dialog);
    let (leading, cancel, accept) = (rig.rect("leading"), rig.rect("dismiss"), rig.rect("accept"));
    assert!(leading.right() < cancel.left() && cancel.right() < accept.left());
    let at = leading.center();
    assert_eq!(rig.click(at, &dialog), Some(Outcome::Leading));
}

#[test]
fn a_notice_has_one_button_and_enter_dismisses_it() {
    let dialog = Dialog {
        dismiss: "",
        ..Dialog::new(
            Icon::Triangle,
            theme::ORANGE,
            "Already in Watchlist",
            "It is here.",
            "OK",
        )
    };
    let mut rig = Rig::new();
    rig.settle(&dialog);
    assert!(
        rig.ctx
            .read_response(Id::unique(ID).with("dismiss"))
            .is_none()
    );
    assert_eq!(rig.key(Key::Enter, &dialog), Some(Outcome::Accepted));
}

#[test]
fn reopening_a_dialog_asks_for_the_focus_again() {
    let dialog = destructive();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    rig.key(Key::Tab, &dialog);
    for _ in 0..3 {
        rig.frame(Vec::new(), None);
    }
    rig.settle(&dialog);
    assert!(rig.focused("dismiss"), "it starts on Cancel again");
}

#[test]
fn a_return_that_opens_a_reopened_dialog_does_not_accept_it() {
    let dialog = spec();
    let mut rig = Rig::new();
    rig.settle(&dialog);
    assert_eq!(rig.key(Key::Escape, &dialog), Some(Outcome::Dismissed));
    for _ in 0..3 {
        rig.frame(Vec::new(), None);
    }
    // The key press that asks for the dialog arrives in the frame that first draws it again; egui
    // runs no sizing pass for a dialog it has already laid out once.
    let press = Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(rig.frame(vec![press.clone()], Some(&dialog)), None);
    // Held down, it repeats, and still answers nothing.
    for _ in 0..10 {
        assert_eq!(rig.frame(vec![press.clone()], Some(&dialog)), None);
    }
    let Event::Key { key, .. } = press else {
        unreachable!()
    };
    let release = Event::Key {
        key,
        physical_key: Some(key),
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(rig.frame(vec![release], Some(&dialog)), None);
    for _ in 0..6 {
        assert_eq!(rig.frame(Vec::new(), Some(&dialog)), None);
    }
    assert!(
        rig.focused("accept"),
        "the focus lands after the opening frame"
    );
    assert_eq!(rig.key(Key::Enter, &dialog), Some(Outcome::Accepted));
}

#[test]
fn a_return_held_since_before_the_dialog_does_not_accept_it() {
    let dialog = spec();
    let mut rig = Rig::new();
    let press = || Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    // Down before the dialog is there, as in the field whose Return asks for it; egui marks each
    // further press of a key still down as a repeat.
    rig.frame(vec![press()], None);
    for _ in 0..6 {
        assert_eq!(rig.frame(vec![press()], Some(&dialog)), None);
    }
    // Released and pressed again, it answers.
    assert_eq!(rig.key(Key::Enter, &dialog), None, "still the held press");
    rig.settle(&dialog);
    assert_eq!(rig.key(Key::Enter, &dialog), Some(Outcome::Accepted));
}

/// A dialog in the pseudo-locale: the longer title, message and buttons still fit and wrap inside
/// it, and its own words (Cancel, Close) went through `tr!`.
#[test]
fn a_dialog_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, tr, with_locale};
    use crate::ui::render_tests::{Screen, gallery_dir};
    let _restore = theme::RestoreDefaultTheme;
    let themes: &[(&str, theme::AppTheme)] = if gallery_dir().is_some() {
        &[
            ("dark", theme::AppTheme::Dark),
            ("light", theme::AppTheme::Light),
        ]
    } else {
        &[("dark", theme::AppTheme::Dark)]
    };
    with_locale(Locale::PSEUDO, || {
        let dialog = Dialog {
            destructive: true,
            ..Dialog::new(
                Icon::Trash,
                kit::RED,
                tr!("Remove all indicators?"),
                tr!("The chart leaves this tab. You can add it again from the symbol search."),
                tr!("Remove All"),
            )
        };
        for (name, app_theme) in themes {
            let mut screen = Screen::new(vec2(560.0, 300.0));
            theme::apply(&screen.ctx, *app_theme);
            let mut last = None;
            for _ in 0..5 {
                last = Some(screen.run(Vec::new(), |ui| {
                    show(ui.ctx(), Id::unique(ID), &dialog, |_| {});
                }));
            }
            let frame = last.expect("ran");
            let texts = Screen::words(&frame);
            for word in [
                tr!("Cancel"),
                tr!("Remove All"),
                tr!("Remove all indicators?"),
            ] {
                assert!(
                    texts.iter().any(|text| text == word),
                    "{name}: no {word:?} in {texts:?}"
                );
            }
            assert_eq!(
                Screen::untranslated(&texts, &[]),
                Vec::<&str>::new(),
                "{name}: text that did not go through tr!"
            );
            assert_eq!(
                Screen::truncated_text(&frame),
                Vec::<String>::new(),
                "{name}: a label was cut"
            );
            screen.save(&format!("dialog-pseudo-{name}"), frame);
            theme::apply(&screen.ctx, theme::AppTheme::Dark);
        }
    });
}

/// Pictures of the dialogs: destructive short and long, an action that asks a question, a notice,
/// a disabled action and the three-button save prompt, in both themes.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_dialogs() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let _restore = theme::RestoreDefaultTheme;
    let cases: Vec<(&str, Dialog)> = vec![
        (
            "remove-indicators",
            Dialog {
                message: "4 indicators, the 2 compared symbols included, will be removed from this chart. Saved scripts are kept, and you can undo it.",
                ..destructive()
            },
        ),
        (
            "short",
            Dialog {
                title: "Delete this alert?",
                message: "The BTCUSD alert is removed. Its trigger history is kept.",
                accept: "Delete",
                ..destructive()
            },
        ),
        (
            "long",
            Dialog {
                title: "Turn off approvals?",
                message: "Any program that holds a credential will be able to place and change paper orders and edit your charts without asking. This is only safe if you trust every client you have connected, and you can turn approvals back on at any time.",
                accept: "Turn Off",
                icon: Icon::LockFill,
                ..destructive()
            },
        ),
        (
            "question",
            Dialog {
                icon: Icon::Cycle,
                tint: theme::ORANGE,
                title: "Restart to finish updating?",
                message: "DegenView 0.6.0 is ready. DegenView will close and reopen.",
                accept: "Restart Now",
                dismiss: "Later",
                ..spec()
            },
        ),
        (
            "notice",
            Dialog {
                icon: Icon::Triangle,
                tint: theme::ORANGE,
                title: "Already in Watchlist",
                message: "\u{201c}BTC\u{201d} is already in this watchlist.",
                accept: "OK",
                dismiss: "",
                ..spec()
            },
        ),
        (
            "save",
            Dialog {
                icon: Icon::Clipboard,
                tint: theme::ORANGE,
                title: "Save changes to \u{201c}Morning\u{201d}?",
                message: "Your changes are lost if you don't save them.",
                accept: "Save",
                leading: Some("Don't Save"),
                ..spec()
            },
        ),
        (
            "disabled",
            Dialog {
                title: "Delete iCloud data?",
                message: "Type DELETE to confirm.",
                accept: "Delete Everything",
                accept_enabled: false,
                ..destructive()
            },
        ),
    ];
    for (name, dialog) in &cases {
        for light in [false, true] {
            let mut screen = Screen::new(vec2(560.0, 300.0));
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            let mut last = None;
            for _ in 0..5 {
                last = Some(screen.run(Vec::new(), |ui| {
                    theme::sync(ui.ctx());
                    show(ui.ctx(), Id::unique(ID), dialog, |_| {});
                }));
            }
            screen.save(
                &format!("dialog-{name}-{}", if light { "light" } else { "dark" }),
                last.expect("ran"),
            );
        }
    }
}
