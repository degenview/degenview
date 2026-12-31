//! The lists the timeframe picker (`kit::timeframe_picker`) keeps, each one `setting` holding
//! labels and shared by every chart tab and the Pine editor: the custom timeframes the person added
//! (`pinned`), the presets they removed (`hidden`) and the favorites, which the bars show as
//! buttons. A favorite is always listed in the picker.

use super::Store;
use degenview_market_core::Timeframe;

/// Where the custom list is kept (`sync::record::policy` lists all three as portable settings).
pub const PINNED_KEY: &str = "timeframePicker.pinned";
/// Where the favorites are kept.
pub const FAVORITES_KEY: &str = "timeframePicker.favorites";
/// Where the removed presets are kept.
pub const HIDDEN_KEY: &str = "timeframePicker.hidden";

/// A change to the picker's lists.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeframeEdit {
    /// List it: add a custom timeframe, or bring a removed preset back.
    Keep(Timeframe),
    /// Take it out of the picker and off the bar.
    Remove(Timeframe),
    /// Star or unstar it; a star also lists it.
    ToggleFavorite(Timeframe),
    /// Bring every removed preset back. Custom ones stay.
    RestoreDefaults,
}

impl Store {
    pub fn edit_timeframes(&self, edit: TimeframeEdit) -> rusqlite::Result<()> {
        match edit {
            TimeframeEdit::Keep(timeframe) => self.keep_timeframe(timeframe),
            TimeframeEdit::Remove(timeframe) => self.remove_timeframe(timeframe),
            TimeframeEdit::ToggleFavorite(timeframe) => self.toggle_favorite_timeframe(timeframe),
            TimeframeEdit::RestoreDefaults => self.set_timeframe_list(HIDDEN_KEY, &[]),
        }
    }

    /// The custom timeframes in the order they were added. A label this build cannot read, a
    /// preset and a repeat are dropped.
    pub fn pinned_timeframes(&self) -> Vec<Timeframe> {
        let mut pinned = self.timeframe_list(PINNED_KEY);
        pinned.retain(|timeframe| !Timeframe::PRESETS.contains(timeframe));
        pinned
    }

    /// The presets the person removed.
    pub fn hidden_timeframes(&self) -> Vec<Timeframe> {
        let mut hidden = self.timeframe_list(HIDDEN_KEY);
        hidden.retain(|timeframe| Timeframe::PRESETS.contains(timeframe));
        hidden
    }

    fn keep_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        if Timeframe::PRESETS.contains(&timeframe) {
            return self.remove_from_timeframe_list(HIDDEN_KEY, timeframe);
        }
        let mut pinned = self.pinned_timeframes();
        if pinned.contains(&timeframe) {
            return Ok(());
        }
        pinned.push(timeframe);
        self.set_timeframe_list(PINNED_KEY, &pinned)
    }

    /// A preset is remembered as hidden, a custom one forgotten; its star goes with it.
    fn remove_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        if Timeframe::PRESETS.contains(&timeframe) {
            let mut hidden = self.hidden_timeframes();
            if !hidden.contains(&timeframe) {
                hidden.push(timeframe);
                self.set_timeframe_list(HIDDEN_KEY, &hidden)?;
            }
        } else {
            self.remove_from_timeframe_list(PINNED_KEY, timeframe)?;
        }
        self.remove_from_timeframe_list(FAVORITES_KEY, timeframe)
    }

    /// The favorite timeframes, shortest first.
    pub fn favorite_timeframes(&self) -> Vec<Timeframe> {
        let mut favorites = self.timeframe_list(FAVORITES_KEY);
        favorites.sort();
        favorites
    }

    fn toggle_favorite_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        let mut favorites = self.favorite_timeframes();
        if favorites.contains(&timeframe) {
            favorites.retain(|saved| *saved != timeframe);
        } else {
            self.keep_timeframe(timeframe)?;
            favorites.push(timeframe);
        }
        self.set_timeframe_list(FAVORITES_KEY, &favorites)
    }

    /// The list under `key` as saved, without repeats and labels this build cannot read.
    fn timeframe_list(&self, key: &str) -> Vec<Timeframe> {
        let labels = self.setting::<Vec<String>>(key).unwrap_or_default();
        let mut list: Vec<Timeframe> = Vec::new();
        for timeframe in labels
            .iter()
            .filter_map(|label| Timeframe::parse(label).ok())
        {
            if !list.contains(&timeframe) {
                list.push(timeframe);
            }
        }
        list
    }

    /// Writes nothing when `timeframe` is not in the list.
    fn remove_from_timeframe_list(&self, key: &str, timeframe: Timeframe) -> rusqlite::Result<()> {
        let mut list = self.timeframe_list(key);
        let before = list.len();
        list.retain(|saved| *saved != timeframe);
        if list.len() == before {
            return Ok(());
        }
        self.set_timeframe_list(key, &list)
    }

    fn set_timeframe_list(&self, key: &str, list: &[Timeframe]) -> rusqlite::Result<()> {
        let labels: Vec<String> = list.iter().map(|timeframe| timeframe.label()).collect();
        self.set_setting(key, &labels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::TimeUnit;

    fn custom(count: u16, unit: TimeUnit) -> Timeframe {
        Timeframe::new(count, unit).expect("in range")
    }

    #[test]
    fn a_pinned_timeframe_is_kept_by_its_label() {
        let store = Store::open_in_memory().expect("open");
        assert!(store.pinned_timeframes().is_empty());
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(22, TimeUnit::Minute)))
            .unwrap();
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(5, TimeUnit::Day)))
            .unwrap();
        assert_eq!(
            store.setting::<Vec<String>>(PINNED_KEY),
            Some(vec!["22m".to_owned(), "5D".to_owned()])
        );
        assert_eq!(
            store.pinned_timeframes(),
            [custom(22, TimeUnit::Minute), custom(5, TimeUnit::Day)]
        );
    }

    #[test]
    fn presets_and_repeats_are_not_pinned() {
        let store = Store::open_in_memory().expect("open");
        store
            .edit_timeframes(TimeframeEdit::Keep(Timeframe::HOUR_1))
            .unwrap();
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(22, TimeUnit::Minute)))
            .unwrap();
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(22, TimeUnit::Minute)))
            .unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(22, TimeUnit::Minute)]);
    }

    #[test]
    fn unpinning_removes_only_that_timeframe() {
        let store = Store::open_in_memory().expect("open");
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(22, TimeUnit::Minute)))
            .unwrap();
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(7, TimeUnit::Hour)))
            .unwrap();
        store
            .edit_timeframes(TimeframeEdit::Remove(custom(22, TimeUnit::Minute)))
            .unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(7, TimeUnit::Hour)]);
        store
            .edit_timeframes(TimeframeEdit::Remove(custom(9, TimeUnit::Hour)))
            .unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(7, TimeUnit::Hour)]);
    }

    #[test]
    fn a_label_that_does_not_parse_is_dropped_on_load() {
        let store = Store::open_in_memory().expect("open");
        store
            .set_setting(
                PINNED_KEY,
                &["22m", "60s", "1h", "nonsense", "22m", "7h"].map(str::to_owned),
            )
            .unwrap();
        assert_eq!(
            store.pinned_timeframes(),
            [custom(22, TimeUnit::Minute), custom(7, TimeUnit::Hour)]
        );
    }

    #[test]
    fn the_cached_read_follows_a_write() {
        let store = Store::open_in_memory().expect("open");
        let first = store.pinned_timeframes_cached();
        assert!(first.is_empty());
        assert!(std::sync::Arc::ptr_eq(
            &first,
            &store.pinned_timeframes_cached()
        ));
        store
            .edit_timeframes(TimeframeEdit::Keep(custom(22, TimeUnit::Minute)))
            .unwrap();
        assert_eq!(
            *store.pinned_timeframes_cached(),
            [custom(22, TimeUnit::Minute)]
        );
    }

    #[test]
    fn favorites_toggle_and_read_shortest_first() {
        let store = Store::open_in_memory().expect("open");
        assert!(store.favorite_timeframes().is_empty());
        store.toggle_favorite_timeframe(Timeframe::HOUR_1).unwrap();
        store
            .toggle_favorite_timeframe(Timeframe::MINUTE_15)
            .unwrap();
        assert_eq!(
            store.favorite_timeframes(),
            [Timeframe::MINUTE_15, Timeframe::HOUR_1]
        );
        store.toggle_favorite_timeframe(Timeframe::HOUR_1).unwrap();
        assert_eq!(store.favorite_timeframes(), [Timeframe::MINUTE_15]);
    }

    #[test]
    fn unpinning_a_favorite_takes_it_out_of_the_favorites_too() {
        let store = Store::open_in_memory().expect("open");
        let pinned = custom(22, TimeUnit::Minute);
        store.edit_timeframes(TimeframeEdit::Keep(pinned)).unwrap();
        store.toggle_favorite_timeframe(pinned).unwrap();
        store.toggle_favorite_timeframe(Timeframe::HOUR_4).unwrap();
        store
            .edit_timeframes(TimeframeEdit::Remove(pinned))
            .unwrap();
        assert!(store.pinned_timeframes().is_empty());
        assert_eq!(store.favorite_timeframes(), [Timeframe::HOUR_4]);
    }

    #[test]
    fn a_removed_preset_stays_removed_until_it_is_kept_starred_or_restored() {
        let store = Store::open_in_memory().expect("open");
        let remove = |timeframe| {
            store
                .edit_timeframes(TimeframeEdit::Remove(timeframe))
                .unwrap();
        };
        store.toggle_favorite_timeframe(Timeframe::HOUR_4).unwrap();
        remove(Timeframe::HOUR_4);
        assert_eq!(store.hidden_timeframes(), [Timeframe::HOUR_4]);
        assert!(store.favorite_timeframes().is_empty());
        store
            .edit_timeframes(TimeframeEdit::Keep(Timeframe::HOUR_4))
            .unwrap();
        assert!(store.hidden_timeframes().is_empty());
        remove(Timeframe::HOUR_4);
        store.toggle_favorite_timeframe(Timeframe::HOUR_4).unwrap();
        assert!(store.hidden_timeframes().is_empty());
        remove(Timeframe::MINUTE_1);
        remove(Timeframe::DAY_1);
        store
            .edit_timeframes(TimeframeEdit::RestoreDefaults)
            .unwrap();
        assert!(store.hidden_timeframes().is_empty());
    }

    #[test]
    fn starring_a_custom_timeframe_adds_it() {
        let store = Store::open_in_memory().expect("open");
        let added = custom(22, TimeUnit::Minute);
        store
            .edit_timeframes(TimeframeEdit::ToggleFavorite(added))
            .unwrap();
        assert_eq!(store.pinned_timeframes(), [added]);
        assert_eq!(store.favorite_timeframes(), [added]);
        store
            .edit_timeframes(TimeframeEdit::ToggleFavorite(added))
            .unwrap();
        assert_eq!(
            store.pinned_timeframes(),
            [added],
            "unstarring keeps it listed"
        );
    }
}
