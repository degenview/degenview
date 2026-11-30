//! The lists the timeframe picker (`kit::timeframe_picker`) keeps, each one `setting` holding
//! labels and shared by every chart tab and Pine Studio: the pinned custom timeframes (the
//! presets are always listed and are never pinned) and the favorites, which the bars show as
//! buttons.

use super::Store;
use degenview_market_core::Timeframe;

/// Where the pinned list is kept (`sync::record::policy` lists both as portable settings).
pub const PINNED_KEY: &str = "timeframePicker.pinned";
/// Where the favorites are kept.
pub const FAVORITES_KEY: &str = "timeframePicker.favorites";

impl Store {
    /// The pinned timeframes in the order they were pinned. A label this build cannot read, a
    /// preset and a repeat are dropped.
    pub fn pinned_timeframes(&self) -> Vec<Timeframe> {
        let mut pinned = self.timeframe_list(PINNED_KEY);
        pinned.retain(|timeframe| !Timeframe::PRESETS.contains(timeframe));
        pinned
    }

    /// Pins `timeframe`; a preset or one already pinned changes nothing.
    pub fn pin_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        let mut pinned = self.pinned_timeframes();
        if Timeframe::PRESETS.contains(&timeframe) || pinned.contains(&timeframe) {
            return Ok(());
        }
        pinned.push(timeframe);
        self.set_timeframe_list(PINNED_KEY, &pinned)
    }

    /// Removes `timeframe` from the pinned ones, and from the favorites: its chip goes with the
    /// pin, so its button does too.
    pub fn unpin_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        self.remove_from_timeframe_list(PINNED_KEY, timeframe)?;
        self.remove_from_timeframe_list(FAVORITES_KEY, timeframe)
    }

    /// The favorite timeframes, shortest first.
    pub fn favorite_timeframes(&self) -> Vec<Timeframe> {
        let mut favorites = self.timeframe_list(FAVORITES_KEY);
        favorites.sort();
        favorites
    }

    /// Makes `timeframe` a favorite, or takes it out of them.
    pub fn toggle_favorite_timeframe(&self, timeframe: Timeframe) -> rusqlite::Result<()> {
        let mut favorites = self.favorite_timeframes();
        if favorites.contains(&timeframe) {
            favorites.retain(|saved| *saved != timeframe);
        } else {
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
        store.pin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
        store.pin_timeframe(custom(2, TimeUnit::Day)).unwrap();
        assert_eq!(
            store.setting::<Vec<String>>(PINNED_KEY),
            Some(vec!["22m".to_owned(), "2D".to_owned()])
        );
        assert_eq!(
            store.pinned_timeframes(),
            [custom(22, TimeUnit::Minute), custom(2, TimeUnit::Day)]
        );
    }

    #[test]
    fn presets_and_repeats_are_not_pinned() {
        let store = Store::open_in_memory().expect("open");
        store.pin_timeframe(Timeframe::HOUR_1).unwrap();
        store.pin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
        store.pin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(22, TimeUnit::Minute)]);
    }

    #[test]
    fn unpinning_removes_only_that_timeframe() {
        let store = Store::open_in_memory().expect("open");
        store.pin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
        store.pin_timeframe(custom(3, TimeUnit::Hour)).unwrap();
        store.unpin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(3, TimeUnit::Hour)]);
        store.unpin_timeframe(custom(9, TimeUnit::Hour)).unwrap();
        assert_eq!(store.pinned_timeframes(), [custom(3, TimeUnit::Hour)]);
    }

    #[test]
    fn a_label_that_does_not_parse_is_dropped_on_load() {
        let store = Store::open_in_memory().expect("open");
        store
            .set_setting(
                PINNED_KEY,
                &["22m", "60s", "1h", "nonsense", "22m", "3h"].map(str::to_owned),
            )
            .unwrap();
        assert_eq!(
            store.pinned_timeframes(),
            [custom(22, TimeUnit::Minute), custom(3, TimeUnit::Hour)]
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
        store.pin_timeframe(custom(22, TimeUnit::Minute)).unwrap();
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
        store.pin_timeframe(pinned).unwrap();
        store.toggle_favorite_timeframe(pinned).unwrap();
        store.toggle_favorite_timeframe(Timeframe::HOUR_4).unwrap();
        store.unpin_timeframe(pinned).unwrap();
        assert!(store.pinned_timeframes().is_empty());
        assert_eq!(store.favorite_timeframes(), [Timeframe::HOUR_4]);
    }
}
