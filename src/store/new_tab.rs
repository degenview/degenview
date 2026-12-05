//! Whether the animated line behind a blank tab is paused (the button in the page's top right
//! corner), kept as one `setting`. It stays on this computer: what the animation costs depends on
//! the machine's graphics.

use super::Store;

pub const KEY: &str = "newTab.animationPaused";

impl Store {
    /// Plays unless a pause was saved.
    pub fn new_tab_animation_paused(&self) -> bool {
        self.setting::<bool>(KEY).unwrap_or(false)
    }

    pub fn set_new_tab_animation_paused(&self, paused: bool) -> rusqlite::Result<()> {
        self.set_setting(KEY, &paused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_plays_until_paused_and_the_choice_is_read_back() {
        let store = Store::open_in_memory().expect("store");
        assert!(!store.new_tab_animation_paused());
        assert!(!*store.new_tab_animation_paused_cached());
        store.set_new_tab_animation_paused(true).expect("save");
        assert!(*store.new_tab_animation_paused_cached());
        store.set_new_tab_animation_paused(false).expect("save");
        assert!(!*store.new_tab_animation_paused_cached());
    }
}
