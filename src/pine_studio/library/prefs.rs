//! What the Pine editor remembers of its layout. The keys are those of the Pine Studio tab it
//! replaced (`pineStudio.*`), so the script last open there opens in the editor.

use crate::store::SharedStore;
use serde::{Deserialize, Serialize};

/// The layout the Pine Studio tab saved, read on the editor's first use.
const KEY: &str = "pineStudio.layout";

/// The tabs of the console under the code.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleTab {
    #[default]
    Problems,
    Logs,
    Profile,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LayoutPrefs {
    pub console_open: bool,
    pub console_tab: ConsoleTab,
    /// 0 means the default height.
    pub console_height: f32,
    pub selected_script_id: Option<String>,
    /// The debug panel under the editor is shown.
    pub debug_open: bool,
    /// 0 means the default height.
    pub debug_height: f32,
    /// The width of the debug panel's second column; 0 means the default.
    pub debug_side_width: f32,
    /// Which sections of the debug panel's second column are open (see `debug::Section`).
    pub debug_sections: u8,
    /// The assistant's panel under the editor is shown.
    pub ai_open: bool,
    /// 0 means the default height.
    pub ai_height: f32,
}

impl Default for LayoutPrefs {
    fn default() -> Self {
        Self {
            console_open: false,
            console_tab: ConsoleTab::Problems,
            console_height: 0.0,
            selected_script_id: None,
            debug_open: false,
            debug_height: 0.0,
            debug_side_width: 0.0,
            debug_sections: 0b0111,
            ai_open: false,
            ai_height: 0.0,
        }
    }
}

impl LayoutPrefs {
    /// What the Pine Studio tab left; the editor saves its own in the panel's row.
    pub fn load_studio(store: &SharedStore) -> Self {
        store
            .lock()
            .ok()
            .and_then(|store| store.setting(KEY))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_row_the_studio_tab_saved_still_names_its_script() {
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        assert_eq!(LayoutPrefs::load_studio(&store), LayoutPrefs::default());
        store
            .lock()
            .unwrap()
            .set_setting(
                KEY,
                &serde_json::json!({
                    "chartVisible": false,
                    "chartPosition": "bottom",
                    "drawerOpen": true,
                    "drawerTab": "inputs",
                    "selectedScriptId": "abc",
                }),
            )
            .unwrap();
        let prefs = LayoutPrefs::load_studio(&store);
        assert_eq!(prefs.selected_script_id.as_deref(), Some("abc"));
        assert!(!prefs.console_open);
    }
}
