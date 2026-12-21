//! The interval quick input, TradingView's "Change interval": type a digit anywhere on the chart
//! and a small box opens with it already in the field; Return charts what it says (`5` is five
//! minutes, `2h`, `1D`, `1W`), Esc or a click away closes it. The box lives as long as its field
//! has the keyboard: whatever else takes it (the symbol search, a sheet, another tab) ends the
//! box, which would otherwise sit there deaf to typing and still answer Return. A view only: the
//! workspace owns the state and applies the pick.

use crate::i18n::tr;
use crate::model::labels;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::timeframe_picker::warning;
use crate::ui::kit::{self, MEDIUM, REGULAR, size};
use crate::ui::theme;
use degenview_market_core::{Listing, Timeframe, TimeframeParseError};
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
    /// chord's character is not typing); anything else typed stays for the rest of the app. Shift
    /// is no chord here: a shifted digit key types a symbol (`%`, which is no digit), while on an
    /// AZERTY keyboard the digits are the shifted keys and must open the box all the same.
    /// Every digit of the frame is taken, so that two keys struck within one frame are not half lost.
    pub fn take_seed(events: &mut Vec<Event>, modifiers: Modifiers) -> Option<String> {
        if modifiers.command || modifiers.ctrl || modifiers.alt {
            return None;
        }
        let mut seed = String::new();
        events.retain(|event| match event {
            Event::Text(text) if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => {
                seed.push_str(text);
                false
            }
            _ => true,
        });
        (!seed.is_empty()).then_some(seed)
    }

    /// Takes this frame's Esc and says whether the box was open to take it. Ask before anything
    /// else of the frame reads keys: egui takes the focus off the field on the very press of Esc,
    /// so the chart under the box (a selected drawing, an armed tool, a draft) would otherwise
    /// answer the same press that was meant to close the box.
    pub fn take_escape(ctx: &egui::Context) -> bool {
        ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    }

    /// One frame of the box. `current` is what the tab is on, for the line under an empty field,
    /// and `sources` the markets a pick would reach, for the line that warns of one that cannot
    /// draw the timeframe typed.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        current: Timeframe,
        sources: &[Listing],
    ) -> Option<Outcome> {
        let field_id = Id::unique("interval-jump-field");
        if !self.focus && !ctx.memory(|memory| memory.has_focus(field_id)) {
            return Some(Outcome::Close);
        }
        let enter = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        let typed = Typed::read(&self.query);
        let mut outcome = None;
        if enter {
            outcome = match typed {
                Typed::Valid(timeframe) => Some(Outcome::Chart(timeframe)),
                // Nothing typed and Return: the box has nothing to say, so it goes.
                Typed::Empty => Some(Outcome::Close),
                // A refusal stays up with its reason.
                Typed::Invalid(_) => None,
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
                    let (line, warning) = match Typed::read(&self.query) {
                        Typed::Empty => (tr!("{timeframe} now", timeframe = current), None),
                        Typed::Valid(timeframe) => (
                            labels::timeframe_description(timeframe),
                            warning::cannot_chart(sources, timeframe),
                        ),
                        Typed::Invalid(error) => (error.to_string(), None),
                    };
                    for line in std::iter::once(line).chain(warning) {
                        ui.add(
                            egui::Label::new(kit::text(
                                &line,
                                size::CAPTION,
                                REGULAR,
                                theme::text_secondary(),
                            ))
                            .wrap(),
                        );
                    }
                });
            });
        let (pressed, held, position) = ctx.input(|input| {
            let pointer = &input.pointer;
            (
                pointer.any_pressed(),
                pointer.any_down() || pointer.any_released(),
                pointer.interact_pos(),
            )
        });
        if outcome.is_none()
            && let Some(position) = position
        {
            if !area.response.rect.contains(position) {
                // A click anywhere else puts the box away.
                if pressed {
                    outcome = Some(Outcome::Close);
                }
            } else if held && !ctx.memory(|memory| memory.has_focus(field_id)) {
                // A press on the box itself takes the keyboard off the field: give it back.
                self.focus = true;
            }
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
    fn a_digit_held_with_a_chord_modifier_is_a_shortcut_not_typing() {
        for modifiers in [Modifiers::COMMAND, Modifiers::CTRL, Modifiers::ALT] {
            let mut events = vec![text("5")];
            assert_eq!(IntervalJump::take_seed(&mut events, modifiers), None);
            assert_eq!(events.len(), 1);
        }
    }

    #[test]
    fn a_digit_typed_with_shift_opens_it_as_on_an_azerty_keyboard() {
        let mut events = vec![text("5")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::SHIFT),
            Some("5".to_owned())
        );
        // On a QWERTY keyboard the same key types a symbol, which is left alone.
        let mut events = vec![text("%")];
        assert_eq!(IntervalJump::take_seed(&mut events, Modifiers::SHIFT), None);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn digits_struck_within_one_frame_are_all_taken() {
        let mut events = vec![text("1"), text("5")];
        assert_eq!(
            IntervalJump::take_seed(&mut events, Modifiers::NONE),
            Some("15".to_owned())
        );
        assert!(events.is_empty());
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
