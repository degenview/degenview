//! How the script settings popover lays its inputs out, kept as one `setting` for the whole app and
//! on this computer only: how dense reads well depends on the screen.

use super::Store;

pub const KEY: &str = "scriptSettings.compact";

impl Store {
    /// Whether inputs are listed in compact rows; off until chosen.
    pub fn script_inputs_compact(&self) -> bool {
        self.setting(KEY).unwrap_or(false)
    }

    pub fn set_script_inputs_compact(&self, compact: bool) -> rusqlite::Result<()> {
        self.set_setting(KEY, &compact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_is_off_until_made_and_then_read_back() {
        let store = Store::open_in_memory().expect("store");
        assert!(!store.script_inputs_compact());
        store.set_script_inputs_compact(true).expect("save");
        assert!(store.script_inputs_compact());
        store.set_script_inputs_compact(false).expect("save");
        assert!(!store.script_inputs_compact());
    }
}
