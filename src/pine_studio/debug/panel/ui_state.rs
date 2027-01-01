//! What the panel's own controls hold: text being typed, rows that are open, a popover. Nothing here
//! is the debugger's.

use std::collections::HashSet;

use crate::i18n::tr;
use crate::pine_studio::debug::BreakpointEdit;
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

impl BreakpointEditor {
    fn of(stored: &StoredBreakpoint, logpoint: bool) -> Self {
        let spec = &stored.spec;
        let (hit, count) = HitKind::of(spec.hit);
        Self {
            id: spec.id,
            condition: spec.condition.clone().unwrap_or_default(),
            hit,
            count: count.to_string(),
            is_logpoint: logpoint || spec.log_message.is_some(),
            message: spec.log_message.clone().unwrap_or_default(),
        }
    }

    /// What was changed since it was `before`. A count that is not a number yet is one, and a
    /// logpoint without a message yet is none.
    pub fn edits_since(&self, before: &Self) -> Vec<BreakpointEdit> {
        let mut edits = Vec::new();
        if self.condition != before.condition {
            edits.push(BreakpointEdit::Condition(self.condition.clone()));
        }
        if self.hit != before.hit || self.count != before.count {
            let count = self.count.trim().parse::<u64>().unwrap_or(1).max(1);
            edits.push(BreakpointEdit::Hit(self.hit.rule(count)));
        }
        if self.is_logpoint != before.is_logpoint || self.message != before.message {
            edits.push(BreakpointEdit::LogMessage(
                (self.is_logpoint && !self.message.is_empty()).then(|| self.message.clone()),
            ));
        }
        edits
    }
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

    /// Closes what edits a breakpoint or a watch: another script's have the same ids and places.
    pub fn stop_editing(&mut self) {
        self.editor = None;
        self.editing_watch = None;
    }

    /// The editor, if it is the one of the breakpoint `id`.
    pub fn editor_of(&mut self, id: u64) -> Option<&mut BreakpointEditor> {
        self.editor.as_mut().filter(|editor| editor.id == id)
    }

    /// Opens the editor for a breakpoint, or closes it if it is the one open.
    pub fn toggle_editor(&mut self, stored: &StoredBreakpoint) {
        if self.editor_of(stored.spec.id).is_some() {
            self.editor = None;
        } else {
            self.open_editor(stored, false);
        }
    }

    /// Opens the editor for a breakpoint; `logpoint` starts it as one that logs a message.
    pub fn open_editor(&mut self, stored: &StoredBreakpoint, logpoint: bool) {
        self.editor = Some(BreakpointEditor::of(stored, logpoint));
    }
}
