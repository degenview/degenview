//! What the panel's own controls hold: text being typed, rows that are open, a popover. Nothing here
//! is the debugger's.

use std::collections::HashSet;

use crate::i18n::tr;
use crate::pine_studio::debug::state::StoredBreakpoint;
use degenview_pine::debug::HitRule;

/// Which hit rule the breakpoint editor is composing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HitKind {
    #[default]
    Always,
    Equals,
    EveryNth,
    GreaterThan,
}

impl HitKind {
    pub const ALL: [Self; 4] = [
        Self::Always,
        Self::Equals,
        Self::EveryNth,
        Self::GreaterThan,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Always => tr!("Every time"),
            Self::Equals => tr!("On the hit number"),
            Self::EveryNth => tr!("Every nth hit"),
            Self::GreaterThan => tr!("After the nth hit"),
        }
    }

    pub fn of(rule: HitRule) -> (Self, u64) {
        match rule {
            HitRule::Always => (Self::Always, 1),
            HitRule::Equals(n) => (Self::Equals, n),
            HitRule::EveryNth(n) => (Self::EveryNth, n),
            HitRule::GreaterThan(n) => (Self::GreaterThan, n),
        }
    }

    pub fn rule(self, n: u64) -> HitRule {
        match self {
            Self::Always => HitRule::Always,
            Self::Equals => HitRule::Equals(n),
            Self::EveryNth => HitRule::EveryNth(n),
            Self::GreaterThan => HitRule::GreaterThan(n),
        }
    }
}

/// The breakpoint being edited in its popover.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakpointEditor {
    pub id: u64,
    pub condition: String,
    pub hit: HitKind,
    pub count: String,
    pub is_logpoint: bool,
    pub message: String,
}

/// The panel's own state.
#[derive(Default)]
pub struct PanelUi {
    pub filter: String,
    /// The rows of the variables and watches that are open, by their path of names, so they stay
    /// open from stop to stop.
    pub open_rows: HashSet<String>,
    pub watch_input: String,
    pub editing_watch: Option<(usize, String)>,
    pub console_input: String,
    pub bar_input: String,
    /// The variables row the keyboard is on, by its path of names.
    pub cursor: Option<String>,
    /// The index of the variables line the keyboard just moved to, until it is brought into view.
    pub reveal: Option<usize>,
    /// A scroll offset to apply to the variables list next frame, to bring the cursor into view.
    pub scroll_to: Option<f32>,
    pub editor: Option<BreakpointEditor>,
}

impl PanelUi {
    /// Opens the row `key`, or closes it. Returns whether it is open now.
    pub fn toggle_row(&mut self, key: String) -> bool {
        if self.open_rows.remove(&key) {
            return false;
        }
        self.open_rows.insert(key)
    }

    /// Opens the editor for a breakpoint, or closes it if it is the one open.
    pub fn toggle_editor(&mut self, stored: &StoredBreakpoint) {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.id == stored.spec.id)
        {
            self.editor = None;
        } else {
            self.open_editor(stored, false);
        }
    }

    /// Opens the editor for a breakpoint; `logpoint` starts it as one that logs a message.
    pub fn open_editor(&mut self, stored: &StoredBreakpoint, logpoint: bool) {
        let (hit, count) = HitKind::of(stored.spec.hit);
        self.editor = Some(BreakpointEditor {
            id: stored.spec.id,
            condition: stored.spec.condition.clone().unwrap_or_default(),
            hit,
            count: count.to_string(),
            is_logpoint: logpoint || stored.spec.log_message.is_some(),
            message: stored.spec.log_message.clone().unwrap_or_default(),
        });
    }
}
