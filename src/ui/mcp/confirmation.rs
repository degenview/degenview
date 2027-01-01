//! The question an MCP client's high-impact request raises: "Allow “Claude” to delete a price
//! alert?" with what it would change, a countdown, and Allow Once / Deny.
//!
//! A pure view over the open questions: it returns the user's answer and never touches the
//! server or the book itself. It is a modal alert, drawn by the focused window, so it cannot be
//! missed and cannot be answered by accident from another window. Escape or a click outside is
//! a No: the safe answer is the one that needs no aim. A button must be chosen on purpose
//! (Tab to it, or click): Return alone does nothing.

use crate::i18n::tr;
use crate::mcp::confirm::PendingView;
use crate::ui::icons::Icon;
use crate::ui::kit;
use eframe::egui::{self, Id};
use std::time::Duration;

/// What the user chose for the question on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allow(u64),
    Deny(u64),
}

/// "1:42" for 102 seconds.
fn countdown(left: Duration) -> String {
    let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub fn title(view: &PendingView) -> String {
    view.summary.operation.question(&view.client_name)
}

/// What the dialog says under the title: the target, a consequence, and how long it waits.
pub fn message(view: &PendingView, waiting: usize) -> String {
    let mut lines = Vec::new();
    if !view.summary.target.is_empty() {
        lines.push(view.summary.target.clone());
    }
    if let Some(note) = &view.summary.note {
        lines.push(note.clone());
    }
    lines.push(String::new());
    if waiting > 1 {
        lines.push(tr!(
            "1 of {waiting} waiting. Expires in {time}.",
            waiting = waiting,
            time = countdown(view.expires_in)
        ));
    } else {
        lines.push(tr!("Expires in {time}.", time = countdown(view.expires_in)));
    }
    lines.join("\n")
}

/// Shows the oldest open question, if there is one. `None` until the user answers it.
pub fn show(ctx: &egui::Context, pending: &[PendingView]) -> Option<Answer> {
    let view = pending.first()?;
    // The countdown moves, so the dialog repaints itself once a second while it is up.
    ctx.request_repaint_after(Duration::from_secs(1));
    let outcome = kit::alert(
        ctx,
        // By question: when one is answered or runs out, the next takes its place at once, and neither
        // the click nor the focus meant for the first may answer it.
        Id::unique("mcp-confirmation").with(view.id),
        &kit::Alert {
            icon: Icon::LockFill,
            tint: kit::ORANGE,
            title: &title(view),
            message: &message(view, pending.len()),
            accept: tr!("Allow Once"),
            dismiss: tr!("Deny"),
            // A stray Enter must not let a tool call through.
            cautious: true,
        },
    )?;
    Some(match outcome {
        kit::ConfirmOutcome::Confirmed => Answer::Allow(view.id),
        kit::ConfirmOutcome::Cancelled => Answer::Deny(view.id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};
    use crate::mcp::confirm::{Operation, Summary};
    use eframe::egui::{Pos2, Rect, vec2};

    fn view(id: u64, operation: Operation, target: &str) -> PendingView {
        PendingView {
            id,
            client_name: "Claude Desktop".into(),
            in_app: false,
            summary: Summary::new(operation, target).with_note("Its trigger history is kept."),
            expires_in: Duration::from_secs(102),
        }
    }

    #[test]
    fn the_title_and_message_say_who_what_and_how_long() {
        let v = view(
            1,
            Operation::DeleteAlert,
            "BTC/USDT crosses above 70000 USD",
        );
        assert_eq!(title(&v), "Allow “Claude Desktop” to delete a price alert?");
        assert_eq!(
            message(&v, 1),
            "BTC/USDT crosses above 70000 USD\nIts trigger history is kept.\n\nExpires in 1:42."
        );
        assert!(message(&v, 3).ends_with("1 of 3 waiting. Expires in 1:42."));
        assert_eq!(
            countdown(Duration::from_millis(100)),
            "0:01",
            "never shows 0:00 early"
        );
        assert_eq!(countdown(Duration::ZERO), "0:00");
    }

    #[test]
    fn the_question_and_the_notification_follow_the_language() {
        let v = view(1, Operation::DeleteAlert, "BTC/USDT");
        let (heading, body, text) = with_locale(Locale::PSEUDO, || {
            (title(&v), v.summary.line(), message(&v, 2))
        });
        assert!(
            heading.starts_with('[') && heading.contains("Claude Desktop"),
            "{heading}"
        );
        assert!(body.starts_with('[') && body.contains("BTC/USDT"), "{body}");
        assert!(
            text.lines()
                .last()
                .is_some_and(|line| line.starts_with('[')),
            "{text}"
        );
        // The client is told the same English line in every language.
        assert_eq!(
            with_locale(Locale::PSEUDO, || v.summary.client_line()),
            "Delete a price alert"
        );
    }

    /// Runs the dialog over frames, pressing `keys` in turn; returns the answer it gave.
    fn answer_after(pending: &[PendingView], keys: &[egui::Key]) -> Option<Answer> {
        let ctx = egui::Context::default();
        let mut answer = None;
        let mut run = |events: Vec<egui::Event>, time: f64| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(700.0, 700.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                let _ = ui;
                if let Some(given) = show(ui.ctx(), pending) {
                    answer = Some(given);
                }
            });
            output.textures_delta.clear();
        };
        // Open for long enough to be read.
        for step in 0..8 {
            run(Vec::new(), f64::from(step) * 0.1);
        }
        for (index, key) in keys.iter().enumerate() {
            let press = |pressed| egui::Event::Key {
                key: *key,
                physical_key: Some(*key),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let time = 0.8 + index as f64 * 0.2;
            run(vec![press(true)], time);
            run(vec![press(false)], time + 0.1);
        }
        answer
    }

    #[test]
    fn nothing_is_shown_or_answered_without_a_question() {
        assert_eq!(answer_after(&[], &[]), None);
        assert_eq!(
            answer_after(&[], &[egui::Key::Escape, egui::Key::Enter]),
            None
        );
    }

    #[test]
    fn an_open_question_stays_open_until_it_is_answered_on_purpose() {
        let open = [view(7, Operation::DeleteAlert, "BTC/USDT")];
        assert_eq!(answer_after(&open, &[]), None);
        // Return alone must not answer anything: no button has focus yet.
        assert_eq!(answer_after(&open, &[egui::Key::Enter]), None);
    }

    #[test]
    fn escape_is_a_no_and_a_chosen_button_is_a_yes() {
        let open = [
            view(7, Operation::DeleteAlert, "BTC/USDT"),
            view(8, Operation::RemoveChart, "ETH/USDT"),
        ];
        assert_eq!(
            answer_after(&open, &[egui::Key::Escape]),
            Some(Answer::Deny(7))
        );
        // Tab moves left to right: Deny, then Allow Once; Return presses the focused one. Only the
        // oldest question is on screen, so the answer is for that one.
        assert_eq!(
            answer_after(&open, &[egui::Key::Tab, egui::Key::Enter]),
            Some(Answer::Deny(7))
        );
        assert_eq!(
            answer_after(&open, &[egui::Key::Tab, egui::Key::Tab, egui::Key::Enter]),
            Some(Answer::Allow(7))
        );
    }

    /// The next question stands where the last one did, its buttons under the pointer: a click meant
    /// for the one before never answers it, whether that one was answered or ran out.
    #[test]
    fn a_question_that_takes_the_place_of_another_is_not_answered_by_a_click_meant_for_that_one() {
        use crate::ui::render_tests::Clicker;
        let first = [view(7, Operation::DeleteAlert, "BTC/USDT")];
        let next = [view(8, Operation::DeleteAlert, "BTC/USDT")];
        for is_answered in [true, false] {
            let mut clicker = Clicker::new(vec2(700.0, 700.0));
            let mut answers = Vec::new();
            let mut ask = |clicker: &mut Clicker, pending: &[PendingView], events, count| {
                for _ in 0..count {
                    clicker.frame(Vec::clone(&events), &mut |ui| {
                        answers.extend(show(ui.ctx(), pending));
                    });
                }
                answers.clone()
            };
            ask(&mut clicker, &first, Vec::new(), 8);
            let at = clicker.rects_of("Allow Once")[0].center();
            let click = |pressed| {
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            let mut expected = Vec::new();
            if is_answered {
                ask(&mut clicker, &first, click(true), 1);
                expected.push(Answer::Allow(7));
                assert_eq!(ask(&mut clicker, &first, click(false), 1), expected);
            }
            ask(&mut clicker, &next, Vec::new(), 2);
            assert!(clicker.rects_of("Allow Once")[0].contains(at));
            ask(&mut clicker, &next, click(true), 1);
            assert_eq!(ask(&mut clicker, &next, click(false), 1), expected);
            // Read, it is answered.
            ask(&mut clicker, &next, Vec::new(), 8);
            ask(&mut clicker, &next, click(true), 1);
            expected.push(Answer::Allow(8));
            assert_eq!(ask(&mut clicker, &next, click(false), 1), expected);
        }
    }
}
