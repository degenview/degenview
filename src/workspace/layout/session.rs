//! A tab's relation to the layout library: the layout it has open, what was last saved, the
//! prompts and alerts of saving and opening, and the autosave debounce. `layout` and `autosave`
//! act on it; the rest of the workspace asks it the open layout's name and notes drawing edits.

use super::autosave::AutosaveState;
use crate::model::LayoutSnapshot;
use crate::model::drawings::market::MarketDrawings;
use crate::store::frame_cache::ChangeStamp;
use crate::ui::workspace::layout_prompts::{NamePrompt, PendingLayout};
use std::collections::HashMap;

#[derive(Default)]
pub(in crate::workspace) struct LayoutSession {
    /// The layout's fingerprint as last saved or opened; `None` until the tab has one.
    pub(super) baseline: Option<LayoutSnapshot>,
    /// The open layout's row as this tab last saw it: the common ancestor when its charts were
    /// changed elsewhere. It differs from `baseline` where the tab was opened onto another market
    /// than the row holds. `None` on a tab with no saved layout.
    pub(super) stored: Option<LayoutSnapshot>,
    /// Each chart's own drawings as of the last save or open: what unsaved ones differ from, and
    /// the common ancestor when the stored layout was changed elsewhere (`merge_stored_layout`).
    pub(super) saved_drawings: HashMap<u64, MarketDrawings>,
    /// The database state when the stored layout was last merged in (`follow_stored_layout`).
    pub(super) seen_stamp: Option<ChangeStamp>,
    pub(super) active_view_id: Option<u64>,
    pub(super) active_view_name: Option<String>,
    /// The name prompt that is open, if any, and the text in it.
    pub(super) prompt: Option<NamePrompt>,
    pub(super) prompt_name: String,
    pub(super) prompt_focus: bool,
    /// A layout switch or reset waiting for the "save changes?" answer.
    pub(super) pending: Option<PendingLayout>,
    /// The user explicitly asked for a fresh unnamed layout ("New layout"), so picking the next
    /// asset on an empty tab stays unnamed instead of reloading the last saved layout.
    pub(super) start_blank: bool,
    /// Why the last layout operation failed, until the alert is dismissed.
    pub(super) error: Option<String>,
    pub(super) autosave: AutosaveState,
}

impl LayoutSession {
    /// The saved layout this tab has open, if any.
    pub(in crate::workspace) fn active_view_id(&self) -> Option<u64> {
        self.active_view_id
    }

    /// The open layout's name; `None` on a tab with no saved layout ("Unnamed").
    pub(in crate::workspace) fn active_view_name(&self) -> Option<&str> {
        self.active_view_name.as_deref()
    }

    /// The tab has saved layout `id`, called `name`, open.
    pub(in crate::workspace) fn set_active_view(&mut self, id: u64, name: String) {
        self.active_view_id = Some(id);
        self.active_view_name = Some(name);
    }

    /// Restores the tab's persisted "New layout" choice.
    pub(in crate::workspace) fn set_start_blank(&mut self, blank: bool) {
        self.start_blank = blank;
    }

    /// Something the user did could not be saved: the alert says what.
    pub(in crate::workspace) fn report(&mut self, error: String) {
        self.error = Some(error);
    }

    /// A name prompt is up, which takes the keyboard.
    pub(in crate::workspace) fn is_prompting(&self) -> bool {
        self.prompt.is_some()
    }

    /// The last autosave did not reach disk.
    pub(in crate::workspace) fn autosave_failed(&self) -> bool {
        self.autosave.failed
    }
}
