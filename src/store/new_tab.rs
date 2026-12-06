//! Whether the animated line behind a blank tab is paused (the button in the page's top right
//! corner), kept as one `setting`. It stays on this computer: what the animation costs depends on
//! the machine's graphics.

use super::Store;

pub const KEY: &str = "newTab.animationPaused";

impl Store {
    /// Plays unless a pause was chosen. Read every frame: the database only after a write.
    pub fn new_tab_animation_paused(&self) -> bool {
        self.pending_setting(KEY).unwrap_or_else(|| {
            *self.cached_new_tab_animation_paused(|| self.setting(KEY).unwrap_or(false))
        })
    }

    /// Takes effect at once and is saved behind the window's back: a click must not wait for the
    /// database.
    pub fn set_new_tab_animation_paused(&self, paused: bool) -> rusqlite::Result<()> {
        self.set_setting_deferred(KEY, &paused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_plays_until_paused_and_the_choice_is_read_back() {
        let store = Store::open_in_memory().expect("store");
        assert!(!store.new_tab_animation_paused());
        assert!(!store.new_tab_animation_paused());
        store.set_new_tab_animation_paused(true).expect("save");
        assert!(store.new_tab_animation_paused());
        store.set_new_tab_animation_paused(false).expect("save");
        assert!(!store.new_tab_animation_paused());
    }

    /// Another connection (the alert service, sync, a second process) may hold the write lock.
    #[test]
    fn a_locked_database_neither_stalls_nor_undoes_the_choice() {
        let dir = std::env::temp_dir().join(format!("degenview-pause-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("degenview.sqlite");
        let store = Store::open(&path).expect("store");
        // Read once, so the saved value is cached from before the write.
        assert!(!store.new_tab_animation_paused());
        let other = rusqlite::Connection::open(&path).expect("second connection");
        other.execute_batch("BEGIN IMMEDIATE").expect("lock");

        let clicked = std::time::Instant::now();
        store.set_new_tab_animation_paused(true).expect("click");
        assert!(store.new_tab_animation_paused(), "applies at once");
        assert!(
            clicked.elapsed() < std::time::Duration::from_secs(1),
            "waited {:?} for the lock",
            clicked.elapsed()
        );

        // Changed again while the first write still waits: the last choice is the one saved.
        store.set_new_tab_animation_paused(false).expect("play");
        store.set_new_tab_animation_paused(true).expect("pause");

        // Long enough for the writer to be waiting on the lock.
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(store.pending_setting::<bool>(KEY), Some(true));
        other.execute_batch("COMMIT").expect("unlock");
        let reopened = Store::open(&path).expect("reopen");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !reopened.setting::<bool>(KEY).unwrap_or(false)
            || store.pending_setting::<bool>(KEY).is_some()
        {
            assert!(std::time::Instant::now() < deadline, "never saved");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            store.new_tab_animation_paused(),
            "read back from the database"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
