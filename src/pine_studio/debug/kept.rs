//! The open script's breakpoints and watches, and the row of the store that holds every script's.
//!
//! They are read through [`Kept::state`] and changed through [`Kept::change`], which writes what it
//! changed, so no change to a script's is left unsaved.

use super::state::{DebugStates, KEY, ScriptDebugState};
use crate::store::SharedStore;

pub struct Kept {
    shared: SharedStore,
    states: DebugStates,
    script: Option<String>,
    state: ScriptDebugState,
}

impl Kept {
    pub fn load(shared: &SharedStore) -> Self {
        let states = shared
            .lock()
            .ok()
            .and_then(|store| store.setting::<DebugStates>(KEY))
            .unwrap_or_default();
        Self {
            shared: shared.clone(),
            states,
            script: None,
            state: ScriptDebugState::default(),
        }
    }

    pub fn state(&self) -> &ScriptDebugState {
        &self.state
    }

    /// Turns to the script `id`. Returns false when it is the open one already.
    pub fn open(&mut self, id: &str) -> bool {
        if self.script.as_deref() == Some(id) {
            return false;
        }
        self.state = self.states.get(id);
        self.script = Some(id.to_owned());
        true
    }

    /// Forgets a deleted script's. Returns whether it was the open one.
    pub fn forget(&mut self, id: &str) -> bool {
        self.states.forget(id);
        self.write();
        let open = self.script.as_deref() == Some(id);
        if open {
            self.script = None;
            self.state = ScriptDebugState::default();
        }
        open
    }

    /// Changes the open script's, and saves them if that changed anything.
    pub fn change<R>(&mut self, change: impl FnOnce(&mut ScriptDebugState) -> R) -> R {
        let before = self.state.clone();
        let result = change(&mut self.state);
        if self.state != before
            && let Some(id) = &self.script
        {
            self.states.set(id, self.state.clone());
            self.write();
        }
        result
    }

    fn write(&self) {
        if let Ok(store) = self.shared.lock() {
            let _ = store.set_setting(KEY, &self.states);
        }
    }
}
