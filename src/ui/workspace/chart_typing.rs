//! What typing on the chart opens, as on TradingView: a number or a comma starts the interval box
//! ([`super::interval_jump`]), any other character the symbol search. This only reads the input;
//! the workspace says when nothing else has the keyboard, and opens what was asked for.

use eframe::egui::{Event, Modifiers};

/// What was typed, by what it opens.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Typed {
    /// For the interval box: the digits, or nothing for a comma.
    Interval(String),
    /// For the symbol search's box.
    Symbol(String),
}

impl Typed {
    /// What the first character typed opens. A number does not start with `0`, so that one is
    /// searched for. TradingView keeps `/` and `.` for other things, and a space starts no search.
    fn start(text: &str) -> Option<Self> {
        match text.chars().next()? {
            ',' if text == "," => Some(Self::Interval(String::new())),
            '1'..='9' if is_number(text) => Some(Self::Interval(text.to_owned())),
            '/' | '.' => None,
            first if first.is_whitespace() || first.is_control() => None,
            _ => Some(Self::Symbol(text.to_owned())),
        }
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// Takes what was typed out of `events`, so that nothing else sees it. A chord's character is not
/// typing. Shift is no chord here: it types capitals and symbols, and on an AZERTY keyboard the
/// digits are the shifted keys. Everything the frame holds for the same box is taken, so that two
/// keys struck within one frame are not half lost.
pub fn take(events: &mut Vec<Event>, modifiers: Modifiers) -> Option<Typed> {
    if modifiers.command || modifiers.ctrl || modifiers.alt {
        return None;
    }
    let mut typed: Option<Typed> = None;
    events.retain(|event| {
        let Event::Text(text) = event else {
            return true;
        };
        let taken = match &mut typed {
            None => {
                typed = Typed::start(text);
                return typed.is_none();
            }
            Some(Typed::Interval(seed)) => is_number(text).then_some(seed),
            Some(Typed::Symbol(seed)) => (!text.chars().any(char::is_control)).then_some(seed),
        };
        match taken {
            Some(seed) => {
                seed.push_str(text);
                false
            }
            None => true,
        }
    });
    typed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(typed: &[&str], modifiers: Modifiers) -> (Option<Typed>, usize) {
        let mut events: Vec<Event> = typed
            .iter()
            .map(|text| Event::Text((*text).to_owned()))
            .collect();
        let read = take(&mut events, modifiers);
        (read, events.len())
    }

    fn interval(seed: &str) -> Option<Typed> {
        Some(Typed::Interval(seed.to_owned()))
    }

    fn symbol(seed: &str) -> Option<Typed> {
        Some(Typed::Symbol(seed.to_owned()))
    }

    #[test]
    fn a_digit_or_a_comma_is_for_the_interval_box() {
        assert_eq!(read(&["5"], Modifiers::NONE), (interval("5"), 0));
        assert_eq!(read(&[","], Modifiers::NONE), (interval(""), 0));
        // Its letter is left for the box's field.
        assert_eq!(read(&["5", "h"], Modifiers::NONE), (interval("5"), 1));
    }

    #[test]
    fn a_letter_a_symbol_or_a_zero_is_for_the_symbol_search() {
        for typed in ["e", "D", "é", "я", "-", "(", "%", "0"] {
            assert_eq!(read(&[typed], Modifiers::NONE), (symbol(typed), 0));
        }
    }

    #[test]
    fn space_slash_and_period_start_nothing() {
        for typed in [" ", "/", ".", ""] {
            assert_eq!(read(&[typed], Modifiers::NONE), (None, 1), "{typed:?}");
        }
    }

    #[test]
    fn a_character_held_with_a_chord_modifier_is_a_shortcut_not_typing() {
        for modifiers in [Modifiers::COMMAND, Modifiers::CTRL, Modifiers::ALT] {
            assert_eq!(read(&["5"], modifiers), (None, 1));
            assert_eq!(read(&["e"], modifiers), (None, 1));
        }
    }

    #[test]
    fn shift_is_typing() {
        assert_eq!(read(&["E"], Modifiers::SHIFT), (symbol("E"), 0));
        // As on an AZERTY keyboard, where the digits are the shifted keys.
        assert_eq!(read(&["5"], Modifiers::SHIFT), (interval("5"), 0));
    }

    #[test]
    fn what_is_struck_within_one_frame_is_all_taken() {
        assert_eq!(read(&["1", "0"], Modifiers::NONE), (interval("10"), 0));
        assert_eq!(
            read(&["b", "r", "k", ".", "b"], Modifiers::NONE),
            (symbol("brk.b"), 0)
        );
    }
}
