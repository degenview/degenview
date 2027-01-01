//! How the breakpoints stand in the text on screen: which text their lines are those of, where the
//! script can stop in it, and what became of each breakpoint against that.

use super::marks::BreakpointMark;
use super::state::{ScriptDebugState, StoredBreakpoint};
use degenview_pine::debug::{
    BreakpointState, BreakpointStatus, LineResolution, SourceMap, compile_breakpoints,
};

#[derive(Default)]
pub struct ScriptLines {
    /// The text the breakpoints' lines are those of.
    text: Option<String>,
    /// The statements of the last text that compiled.
    map: Option<SourceMap>,
    statuses: Vec<BreakpointStatus>,
    /// The breakpoints `statuses` is of; `None` when the map has changed since.
    checked: Option<Vec<StoredBreakpoint>>,
}

impl ScriptLines {
    /// The editor's text this frame. Returns the one before it when it has changed.
    pub fn observe(&mut self, text: &str) -> Option<String> {
        if self.text.as_deref() == Some(text) {
            return None;
        }
        self.text.replace(text.to_owned())
    }

    /// Keeps the map of a text that compiles; of one that does not there is none, and the last good
    /// one stays until the next.
    pub fn set_map(&mut self, map: Option<SourceMap>) {
        if map.is_some() {
            self.map = map;
            self.checked = None;
        }
    }

    pub fn has_map(&self) -> bool {
        self.map.is_some()
    }

    /// Why the script cannot stop on `line`, when the compiled text has no code there.
    pub fn refusal(&self, line: usize) -> Option<String> {
        match self.map.as_ref()?.resolve_line(line) {
            LineResolution::NotExecutable(reason) => Some(reason.describe().to_string()),
            LineResolution::Executable { .. } => None,
        }
    }

    /// Checks the breakpoints against the map, if either has changed since they were last checked.
    pub fn check(&mut self, state: &ScriptDebugState) {
        if self.checked.as_ref() == Some(&state.breakpoints) {
            return;
        }
        self.statuses = self
            .map
            .as_ref()
            .map_or_else(Vec::new, |map| compile_breakpoints(&state.specs(), map).1);
        self.checked = Some(state.breakpoints.clone());
    }

    /// What became of the breakpoint `id` when it was last checked.
    pub fn status(&self, id: u64) -> Option<&BreakpointState> {
        self.statuses
            .iter()
            .find(|status| status.id == id)
            .map(|status| &status.state)
    }

    /// The markers of the breakpoints that still have a line.
    pub fn marks(&self, state: &ScriptDebugState) -> Vec<BreakpointMark> {
        state
            .breakpoints
            .iter()
            .filter(|stored| !stored.unresolved)
            .map(|stored| BreakpointMark {
                line: stored.spec.line,
                kind: stored.kind(),
                enabled: stored.spec.enabled,
                unverified: !matches!(
                    self.status(stored.spec.id),
                    Some(BreakpointState::Verified { .. })
                ),
            })
            .collect()
    }
}
