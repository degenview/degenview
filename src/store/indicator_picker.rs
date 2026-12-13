//! What the indicator picker keeps. Shared by every chart tab and Pine Studio: the favorite
//! built-in and bundled indicators, and what was used last, each one `setting` holding [`EntryKey`]
//! texts. Kept for each [`PickerPlace`] apart: the sidebar section it was left on.
//!
//! A saved script's star is not here: it is the script's own (`LocalScript::is_favorite`), which
//! travels with the script. Earlier builds kept `script:<id>` in the favorites too;
//! [`Store::adopt_script_favorites`] moves those onto their scripts.

use super::Store;
use super::scripts::ScriptStore;
use crate::model::indicators::catalog::EntryKey;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Where the favorites are kept (`sync::record::policy` lists it as a portable setting).
pub const FAVORITES_KEY: &str = "indicatorPicker.favorites";
/// Where the recently used ones are kept, newest first. It stays on this computer.
pub const RECENTS_KEY: &str = "indicatorPicker.recents";
/// How many recently used ones are remembered.
const RECENTS_MAX: usize = 24;

/// Where a picker is shown. The two list different sections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PickerPlace {
    Chart,
    Editor,
    /// Choosing the script a Screener tab runs.
    Screener,
}

impl PickerPlace {
    /// Where its last section is kept. It stays on this computer.
    fn section_key(self) -> &'static str {
        match self {
            Self::Chart => "indicatorPicker.chartSection",
            Self::Editor => "indicatorPicker.editorSection",
            Self::Screener => "indicatorPicker.screenerSection",
        }
    }
}

impl Store {
    /// The sidebar section `place`'s picker was left on; `None` before one was chosen, or for one
    /// this build does not have. The section's type is the picker's.
    pub fn picker_section<T: DeserializeOwned>(&self, place: PickerPlace) -> Option<T> {
        self.setting(place.section_key())
    }

    pub fn set_picker_section<T: Serialize>(
        &self,
        place: PickerPlace,
        section: &T,
    ) -> rusqlite::Result<()> {
        self.set_setting(place.section_key(), section)
    }

    /// The favorite built-in and bundled indicators, in the order they were starred.
    pub fn indicator_favorites(&self) -> Vec<EntryKey> {
        let mut favorites = self.indicator_list(FAVORITES_KEY);
        favorites.retain(|key| !matches!(key, EntryKey::Script(_)));
        favorites
    }

    /// Stars a built-in or bundled indicator, or takes its star away. A script's star is written
    /// to the script (`ScriptStore::set_favorite`), so one changes nothing here.
    pub fn toggle_indicator_favorite(&self, key: &EntryKey) -> rusqlite::Result<()> {
        if matches!(key, EntryKey::Script(_)) {
            return Ok(());
        }
        // Read at the moment of the change: another tab's picker may have starred something.
        let mut favorites = self.indicator_list(FAVORITES_KEY);
        if favorites.contains(key) {
            favorites.retain(|saved| saved != key);
        } else {
            favorites.push(key.clone());
        }
        self.set_indicator_list(FAVORITES_KEY, &favorites)
    }

    /// What was added to a chart or opened in Pine Studio, newest first.
    pub fn recent_indicators(&self) -> Vec<EntryKey> {
        self.indicator_list(RECENTS_KEY)
    }

    /// Puts `key` first among the recently used ones.
    pub fn record_recent_indicator(&self, key: &EntryKey) -> rusqlite::Result<()> {
        let mut recents = self.indicator_list(RECENTS_KEY);
        if recents.first() == Some(key) {
            return Ok(());
        }
        recents.retain(|saved| saved != key);
        recents.insert(0, key.clone());
        recents.truncate(RECENTS_MAX);
        self.set_indicator_list(RECENTS_KEY, &recents)
    }

    /// Moves the script stars an earlier build kept in the favorites setting onto the scripts
    /// themselves. A key whose script is not in the library (not synced here yet) stays for a
    /// later call.
    pub fn adopt_script_favorites(&self, scripts: &mut ScriptStore) -> rusqlite::Result<()> {
        let stored = self.indicator_list(FAVORITES_KEY);
        if !stored.iter().any(|key| matches!(key, EntryKey::Script(_))) {
            return Ok(());
        }
        let Ok(library) = scripts.all_scripts() else {
            return Ok(());
        };
        let mut kept = Vec::with_capacity(stored.len());
        for key in &stored {
            if let EntryKey::Script(id) = key
                && let Some(script) = library.iter().find(|script| script.id == *id)
                && (script.is_favorite || scripts.set_favorite(id, true).is_ok())
            {
                continue;
            }
            kept.push(key.clone());
        }
        if kept.len() == stored.len() {
            return Ok(());
        }
        self.set_indicator_list(FAVORITES_KEY, &kept)
    }

    /// The list under `key`, each named once under the key the catalog uses today (`native:rsi`
    /// is `bundled:rsi` now); a key this build no longer has is dropped.
    fn indicator_list(&self, key: &str) -> Vec<EntryKey> {
        let stored = self.setting::<Vec<String>>(key).unwrap_or_default();
        let mut list: Vec<EntryKey> = Vec::with_capacity(stored.len());
        for entry in stored.iter().filter_map(|stored| EntryKey::parse(stored)) {
            if !list.contains(&entry) {
                list.push(entry);
            }
        }
        list
    }

    fn set_indicator_list(&self, key: &str, list: &[EntryKey]) -> rusqlite::Result<()> {
        let stored: Vec<String> = list.iter().map(EntryKey::stored).collect();
        self.set_setting(key, &stored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuiltIn;
    use crate::model::pine::script::ScriptType;
    use std::path::PathBuf;

    fn bundled(id: &'static str) -> EntryKey {
        EntryKey::Bundled(id)
    }

    fn script(id: &str) -> EntryKey {
        EntryKey::Script(id.to_owned())
    }

    fn library() -> (PathBuf, ScriptStore) {
        let root = std::env::temp_dir().join(format!(
            "degenview-picker-stars-{}",
            ScriptStore::fresh_id()
        ));
        let scripts = ScriptStore::new(root.join("Scripts"), root.join("Metadata"));
        (root, scripts)
    }

    #[test]
    fn each_place_keeps_its_own_section_and_an_unknown_one_is_none() {
        let store = Store::open_in_memory().expect("open");
        let read = |place| store.picker_section::<String>(place);
        assert_eq!(read(PickerPlace::Chart), None);
        store
            .set_picker_section(PickerPlace::Chart, &"favorites")
            .unwrap();
        assert_eq!(read(PickerPlace::Chart).as_deref(), Some("favorites"));
        assert_eq!(read(PickerPlace::Editor), None);
        // A section a later build saved, as a type this build cannot read.
        assert_eq!(store.picker_section::<u8>(PickerPlace::Chart), None);
    }

    #[test]
    fn recents_are_newest_first_once_each_and_capped() {
        let store = Store::open_in_memory().expect("open");
        assert!(store.recent_indicators().is_empty());
        store.record_recent_indicator(&bundled("macd")).unwrap();
        store.record_recent_indicator(&script("a")).unwrap();
        store.record_recent_indicator(&bundled("macd")).unwrap();
        assert_eq!(
            store.recent_indicators(),
            [bundled("macd"), script("a")],
            "used again moves to the front"
        );
        for number in 0..RECENTS_MAX {
            store
                .record_recent_indicator(&script(&number.to_string()))
                .unwrap();
        }
        let recents = store.recent_indicators();
        assert_eq!(recents.len(), RECENTS_MAX);
        assert_eq!(recents[0], script(&(RECENTS_MAX - 1).to_string()));
        assert!(!recents.contains(&bundled("macd")), "the oldest fell off");
    }

    #[test]
    fn favorites_are_read_at_each_change_and_hold_no_scripts() {
        let store = Store::open_in_memory().expect("open");
        store
            .toggle_indicator_favorite(&EntryKey::Native(BuiltIn::Ema))
            .unwrap();
        // Another tab's picker stars a second one; neither overwrites the other.
        store.toggle_indicator_favorite(&bundled("macd")).unwrap();
        store.toggle_indicator_favorite(&script("a")).unwrap();
        assert_eq!(
            store.indicator_favorites(),
            [EntryKey::Native(BuiltIn::Ema), bundled("macd")]
        );
        store
            .toggle_indicator_favorite(&EntryKey::Native(BuiltIn::Ema))
            .unwrap();
        assert_eq!(store.indicator_favorites(), [bundled("macd")]);
    }

    #[test]
    fn a_key_that_moved_or_is_gone_is_read_as_it_is_now() {
        let store = Store::open_in_memory().expect("open");
        store
            .set_setting(
                FAVORITES_KEY,
                &vec!["native:rsi", "bundled:gone", "bundled:rsi", "nonsense"],
            )
            .unwrap();
        assert_eq!(store.indicator_favorites(), [bundled("rsi")]);
    }

    #[test]
    fn script_stars_move_onto_their_scripts_and_absent_ones_wait() {
        let store = Store::open_in_memory().expect("open");
        let (root, mut scripts) = library();
        let first = scripts
            .create("First", ScriptType::Indicator, None, true)
            .unwrap();
        let starred = scripts
            .create("Second", ScriptType::Indicator, None, true)
            .unwrap();
        scripts.set_favorite(&starred.id, true).unwrap();
        store
            .set_setting(
                FAVORITES_KEY,
                &vec![
                    "bundled:macd".to_owned(),
                    format!("script:{}", first.id),
                    format!("script:{}", starred.id),
                    "script:elsewhere".to_owned(),
                ],
            )
            .unwrap();

        store.adopt_script_favorites(&mut scripts).unwrap();

        assert!(scripts.script(&first.id).unwrap().unwrap().is_favorite);
        assert!(scripts.script(&starred.id).unwrap().unwrap().is_favorite);
        assert_eq!(
            store.setting::<Vec<String>>(FAVORITES_KEY),
            Some(vec![
                "bundled:macd".to_owned(),
                "script:elsewhere".to_owned()
            ])
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
