//! What the field holds and which timeframe it points at. Pure: no drawing.

use degenview_market_core::{TimeUnit, Timeframe, TimeframeParseError};
use eframe::egui::{Pos2, Rect};

/// The field's text, read as a timeframe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Typed {
    Empty,
    Valid(Timeframe),
    Invalid(TimeframeParseError),
}

impl Typed {
    pub(super) fn read(query: &str) -> Self {
        if query.trim().is_empty() {
            return Self::Empty;
        }
        match Timeframe::parse(query) {
            Ok(timeframe) => Self::Valid(timeframe),
            Err(error) => Self::Invalid(error),
        }
    }
}

/// What the open picker remembers between frames.
#[derive(Clone, Debug, Default)]
pub(super) struct State {
    pub(super) query: String,
    /// A chip the arrow keys moved to; typing takes the choice back to what the text says.
    pub(super) moved: Option<Timeframe>,
    /// The field has been given the keyboard once; after that it keeps it or loses it as the
    /// person decides.
    pub(super) focused_once: bool,
    /// The chip whose right-click menu is open, and where the menu was asked for.
    pub(super) menu: Option<(Timeframe, Pos2)>,
    /// The sidebar is open and the chips can be removed. Closed each time the picker opens.
    pub(super) customize: bool,
    pub(super) form: Form,
    /// Where the picker's button was when it opened. The popover hangs from here, not from the
    /// button: the button moves when a star adds or takes away a timeframe button before it.
    pub(super) anchor: Option<Rect>,
}

/// What the sidebar's "New timeframe" form holds.
#[derive(Clone, Debug)]
pub(super) struct Form {
    /// Digits only.
    pub(super) count: String,
    pub(super) unit: TimeUnit,
    pub(super) favorite: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            count: String::new(),
            unit: TimeUnit::Minute,
            favorite: true,
        }
    }
}

impl Form {
    /// Keeps the digits of what was typed and takes a unit letter as the unit: `22m` is 22 and
    /// minutes, `3h` 3 and hours (`m` minutes, `M` months, as in the field above).
    pub(super) fn type_in(&mut self) {
        let mut digits = String::new();
        for character in self.count.chars() {
            match character {
                '0'..='9' => digits.push(character),
                's' | 'S' => self.unit = TimeUnit::Second,
                'm' => self.unit = TimeUnit::Minute,
                'h' | 'H' => self.unit = TimeUnit::Hour,
                'd' | 'D' => self.unit = TimeUnit::Day,
                'w' | 'W' => self.unit = TimeUnit::Week,
                'M' => self.unit = TimeUnit::Month,
                _ => {}
            }
        }
        digits.truncate(4);
        self.count = digits;
    }

    /// The timeframe the form describes; `None` while no number is typed.
    pub(super) fn timeframe(&self) -> Option<Result<Timeframe, TimeframeParseError>> {
        if self.count.is_empty() {
            return None;
        }
        // Too long for u16 is out of range for any unit.
        let count = self.count.parse().unwrap_or(u16::MAX);
        Some(Timeframe::new(count, self.unit))
    }
}

impl State {
    /// The timeframe Return would chart: where the arrows left off, else what is typed, else the
    /// current one. Nothing while the text is no timeframe.
    pub(super) fn highlighted(&self, current: Timeframe) -> Option<Timeframe> {
        if let Some(moved) = self.moved {
            return Some(moved);
        }
        match Typed::read(&self.query) {
            Typed::Empty => Some(current),
            Typed::Valid(timeframe) => Some(timeframe),
            Typed::Invalid(_) => None,
        }
    }
}
