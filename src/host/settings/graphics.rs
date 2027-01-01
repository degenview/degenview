//! The `graphics.prefs` setting: this machine's present mode, frame queue and preferred graphics API.
//! Local to the Mac (`sync::record::policy`): another Mac has another GPU and display.

use crate::graphics::prefs::{BackendChoice, GraphicsPrefs};
use crate::i18n::tr;
use crate::store::Store;
use crate::store::frame_cache::ChangeCached;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::graphics::{GraphicsAction, GraphicsInput, GraphicsState};

pub const KEY: &str = "graphics.prefs";

/// What is saved, or the defaults when nothing is or it cannot be read.
pub fn load(store: &Store) -> GraphicsPrefs {
    store.setting(KEY).unwrap_or_default()
}

pub fn save(store: &Store, prefs: GraphicsPrefs) -> Result<(), String> {
    store
        .set_setting(KEY, &prefs)
        .map_err(|error| error.to_string())
}

/// Settings ▸ Graphics: the saved choices, and what this launch runs on.
#[derive(Default)]
pub(super) struct GraphicsPage {
    /// The saved setting, read again only after a write.
    saved: ChangeCached<GraphicsPrefs>,
    prefs: GraphicsPrefs,
    /// The GPU and API this launch runs on, and the API choice it started with (set by the app).
    adapter: String,
    active_backend: String,
    started_with: BackendChoice,
}

impl GraphicsPage {
    pub(super) fn set_info(
        &mut self,
        adapter: String,
        active_backend: String,
        started_with: BackendChoice,
    ) {
        self.adapter = adapter;
        self.active_backend = active_backend;
        self.started_with = started_with;
    }

    pub(super) fn refresh(&mut self, store: &Store) {
        self.prefs = *self.saved.get(store.change_stamp(), || load(store));
    }

    pub(super) fn input(&self) -> GraphicsInput<'_> {
        GraphicsInput {
            prefs: self.prefs,
            adapter: &self.adapter,
            active_backend: &self.active_backend,
            started_with: self.started_with,
        }
    }

    /// Saves the choices. Returns them for the app, which applies the surface on its next frame;
    /// a failure to save is said on the page.
    pub(super) fn apply(
        &mut self,
        action: GraphicsAction,
        store: &Store,
        state: &mut GraphicsState,
    ) -> Option<GraphicsPrefs> {
        let GraphicsAction::Save(prefs) = action;
        if let Err(error) = save(store, prefs) {
            state.status = Some(StatusMessage::error(tr!(
                "Could not save the settings: {error}",
                error = error
            )));
            return None;
        }
        state.status = None;
        self.saved = ChangeCached::default();
        Some(prefs)
    }
}
