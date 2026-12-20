//! The interval quick input, TradingView's "Change interval": type a digit anywhere on the chart
//! and a small box opens with it already in the field; Return charts what it says (`5` is five
//! minutes, `2h`, `1D`, `1W`), Esc or a click away closes it. A view only: the workspace owns the
//! state and applies the pick.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, MEDIUM, REGULAR, size};
use crate::ui::theme;
use degenview_market_core::{Timeframe, TimeframeParseError};
use eframe::egui::{self, Event, Id, Key, Modifiers};

const WIDTH: f32 = 300.0;
/// From the top of the screen: high enough to leave the chart in view.
const TOP: f32 = 90.0;

/// What the box holds while it is open.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IntervalJump {
    query: String,
    /// The field still has to be given the keyboard.
    focus: bool,
}

/// What the person did with the box.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Chart(Timeframe),
    Close,
}

/// The text a timeframe is read from, read as one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Typed {
    Empty,
    Valid(Timeframe),
    Invalid(TimeframeParseError),
}

impl Typed {
    fn read(query: &str) -> Self {
        if query.trim().is_empty() {
            return Self::Empty;
        }
        match Timeframe::parse(query) {
            Ok(timeframe) => Self::Valid(timeframe),
            Err(error) => Self::Invalid(error),
        }
    }
}

impl IntervalJump {
    /// Opens with `seed` in the field.
    pub fn new(seed: String) -> Self {
        Self {
            query: seed,
            focus: true,
        }
    }

    /// The digits the person typed with nothing taking the keyboard, taken out of `events` so that
    /// nothing else sees them. Only digits start the box (a letter alone is no timeframe, and a
    /// chord's character is not typing); anything else typed stays for the rest of the app.
    pub fn take_seed(events: &mut Vec<Event>, modifiers: Modifiers) -> Option<String> {
        if modifiers.command || modifiers.ctrl || modifiers.alt || modifiers.shift {
            return None;
        }
        let mut seed = String::new();
        events.retain(|event| match event {
            Event::Text(text)
                if seed.is_empty()
                    && !text.is_empty()
                    && text.chars().all(|c| c.is_ascii_digit()) =>
            {
                seed.push_str(text);
                false
            }
            _ => true,
        });
        (!seed.is_empty()).then_some(seed)
    }

    /// One frame of the box. `current` is what the tab is on, for the line under an empty field.
    pub fn show(&mut self, ctx: &egui::Context, current: Timeframe) -> Option<Outcome> {
        let field_id = Id::unique("interval-jump-field");
        let (enter, escape) = ctx.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::Enter),
                input.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let typed = Typed::read(&self.query);
        let mut outcome = escape.then_some(Outcome::Close);
        if enter {
            outcome = match typed {
                Typed::Valid(timeframe) => Some(Outcome::Chart(timeframe)),
                // Nothing typed and Return: the box has nothing to say, so it goes.
                Typed::Empty => Some(Outcome::Close),
                // A refusal stays up with its reason.
                Typed::Invalid(_) => outcome,
            };
        }
        let area = egui::Area::new(Id::unique("interval-jump"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, TOP))
            .show(ctx, |ui| {
                kit::menu_frame().show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.label(kit::text(
                        tr!("Change interval"),
                        size::SUBHEADLINE,
                        MEDIUM,
                        theme::text_secondary(),
                    ));
                    ui.add_space(8.0);
                    let focused = ui.memory(|memory| memory.has_focus(field_id));
                    kit::field_frame(focused).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            icons::inline(ui, Icon::Clock, 13.0, theme::text_secondary());
                            let width = ui.available_width();
                            let response = kit::plain_field(
                                ui,
                                field_id,
                                &mut self.query,
                                tr!("22m, 3h, 2D"),
                                size::BODY,
                                REGULAR,
                                width,
                            );
                            if std::mem::take(&mut self.focus) {
                                response.request_focus();
                                // Typed ahead: the caret goes after the digit, not over it.
                                if let Some(mut state) = egui::TextEdit::load_state(ctx, field_id) {
                                    let end = egui::text::CCursor::new(self.query.chars().count());
                                    state
                                        .cursor
                                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                                    state.store(ctx, field_id);
                                }
                            }
                        });
                    });
                    ui.add_space(6.0);
                    let line = match Typed::read(&self.query) {
                        Typed::Empty => tr!("{timeframe} now", timeframe = current),
                        Typed::Valid(timeframe) => labels::timeframe_description(timeframe),
                        Typed::Invalid(error) => error.to_string(),
                    };
                    ui.label(kit::text(
                        &line,
                        size::CAPTION,
                        REGULAR,
                        theme::text_secondary(),
                    ));
                });
            });
        // A click anywhere else puts the box away.
        if outcome.is_none()
            && ctx.input(|input| input.pointer.any_pressed())
            && let Some(position) = ctx.input(|input| input.pointer.interact_pos())
            && !area.response.rect.contains(position)
        {
            outcome = Some(Outcome::Close);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Event {
        Event::Text(value.to_owned())
    }

    #[test]
    fn a_typed_digit_opens_the_box_and_is_taken_from_the_input() {
        let mut events = vec![text("5"), Event::Text("x".into())];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::NONE),
            Some("5".to_owned())
        );
        assert_eq!(events, vec![Event::Text("x".into())]);
    }

    #[test]
    fn letters_and_symbols_do_not_open_it() {
        for typed in ["h", "D", "+", "5m", ""] {
            let mut events = vec![text(typed)];
            assert_eq!(IntervalJump::take_seed(&mut events, Modifiers::NONE), None);
            assert_eq!(events.len(), 1, "{typed:?} must stay for the others");
        }
    }

    #[test]
    fn a_digit_held_with_a_modifier_is_a_shortcut_not_typing() {
        for modifiers in [
            Modifiers::COMMAND,
            Modifiers::CTRL,
            Modifiers::ALT,
            Modifiers::SHIFT,
        ] {
            let mut events = vec![text("5")];
            assert_eq!(IntervalJump::take_seed(&mut events, modifiers), None);
            assert_eq!(events.len(), 1);
        }
    }

    #[test]
    fn the_field_reads_a_timeframe_as_the_picker_does() {
        assert_eq!(Typed::read("  "), Typed::Empty);
        assert_eq!(
            Typed::read("5"),
            Typed::Valid(Timeframe::parse("5m").unwrap())
        );
        assert_eq!(Typed::read("1D"), Typed::Valid(Timeframe::DAY_1));
        assert!(matches!(Typed::read("0"), Typed::Invalid(_)));
        assert!(matches!(Typed::read("5x"), Typed::Invalid(_)));
    }
}
