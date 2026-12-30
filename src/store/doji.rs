//! Doji's settings and chats, kept on this Mac (`sync::record::policy`: they say what the
//! assistant may do here and hold the user's own questions).

use super::Store;
use crate::model::doji::{DojiPrefs, HISTORY_KEY, PREFS_KEY, WINDOW_KEY, WindowPrefs};
use degenview_doji::history::History;

impl Store {
    pub fn doji_prefs(&self) -> DojiPrefs {
        let mut prefs: DojiPrefs = self.setting(PREFS_KEY).unwrap_or_default();
        // Having read it for either source is having read it.
        prefs.disclosed |= std::mem::take(&mut prefs.claude_disclosed);
        prefs
    }

    pub fn set_doji_prefs(&self, prefs: &DojiPrefs) -> rusqlite::Result<()> {
        self.set_setting(PREFS_KEY, prefs)
    }

    pub fn doji_window(&self) -> WindowPrefs {
        self.setting(WINDOW_KEY).unwrap_or_default()
    }

    pub fn set_doji_window(&self, window: &WindowPrefs) -> rusqlite::Result<()> {
        self.set_setting(WINDOW_KEY, window)
    }

    /// The saved chats. What cannot be read is an empty history, never an error.
    pub fn doji_history(&self) -> History {
        self.setting::<String>(HISTORY_KEY)
            .map(|json| History::load(&json))
            .unwrap_or_default()
    }

    pub fn set_doji_history(&self, history: &History) -> rusqlite::Result<()> {
        self.set_setting(HISTORY_KEY, &history.save())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_doji::chat::{Conversation, Message, Mode};

    fn store() -> Store {
        Store::open_in_memory().expect("store")
    }

    #[test]
    fn the_assistant_may_act_until_the_user_says_otherwise() {
        let store = store();
        assert_eq!(store.doji_prefs().mode, Mode::Act);
        assert!(!store.doji_prefs().disclosed);
        store
            .set_doji_prefs(&DojiPrefs {
                mode: Mode::Ask,
                disclosed: true,
                ..DojiPrefs::default()
            })
            .unwrap();
        assert_eq!(store.doji_prefs().mode, Mode::Ask);
        assert!(store.doji_prefs().disclosed);
    }

    #[test]
    fn prefs_a_newer_build_wrote_keep_what_this_one_reads() {
        let store = store();
        store
            .set_setting(PREFS_KEY, &serde_json::json!({"mode": "act", "future": 1}))
            .unwrap();
        assert_eq!(store.doji_prefs().mode, Mode::Act);
        // A mode this build does not know is the safe one.
        store
            .set_setting(PREFS_KEY, &serde_json::json!({"mode": "autopilot"}))
            .unwrap();
        assert_eq!(store.doji_prefs(), DojiPrefs::default());
    }

    #[test]
    fn what_was_read_for_claude_code_alone_is_not_asked_again() {
        let store = store();
        store
            .set_setting(PREFS_KEY, &serde_json::json!({"claudeDisclosed": true}))
            .unwrap();
        assert!(store.doji_prefs().disclosed);
    }

    #[test]
    fn the_window_is_closed_in_the_corner_until_it_is_moved() {
        let store = store();
        assert_eq!(store.doji_window(), WindowPrefs::default());
        assert!(!store.doji_window().open);
        let moved = WindowPrefs {
            open: true,
            x: 0.25,
            y: 0.5,
            width: 420.0,
            height: 500.0,
            ..WindowPrefs::default()
        };
        store.set_doji_window(&moved).unwrap();
        assert_eq!(store.doji_window(), moved);
    }

    #[test]
    fn chats_are_saved_and_read_back() {
        let store = store();
        assert!(store.doji_history().chats().is_empty());
        let mut history = History::default();
        history.put(
            "a",
            &Conversation {
                messages: vec![Message::user("hello"), Message::assistant("hi", &[])],
            },
            10,
        );
        store.set_doji_history(&history).unwrap();
        let back = store.doji_history();
        assert_eq!(back.chats().len(), 1);
        assert_eq!(back.get("a").unwrap().title, "hello");
    }

    #[test]
    fn a_damaged_history_is_an_empty_one() {
        let store = store();
        store.set_setting(HISTORY_KEY, &"{not json").unwrap();
        assert!(store.doji_history().chats().is_empty());
        store.set_setting(HISTORY_KEY, &42).unwrap();
        assert!(store.doji_history().chats().is_empty());
    }

    #[test]
    fn none_of_it_leaves_this_mac() {
        use crate::sync::record::policy::{SettingPolicy, setting_policy};
        for key in [PREFS_KEY, HISTORY_KEY, WINDOW_KEY] {
            assert_eq!(setting_policy(key), SettingPolicy::Local, "{key}");
        }
    }
}
