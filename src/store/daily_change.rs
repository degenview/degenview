//! What a crypto market's daily change is measured against (Settings ▸ Appearance ▸ Watchlist),
//! kept as one `setting`.

use super::Store;
use crate::model::watchlist::daily_change::DailyChange;

pub const KEY: &str = "watchlist.dailyChange";

impl Store {
    /// The saved choice; the exchanges' rolling 24 hours when none was saved or when the saved
    /// value cannot be decoded.
    pub fn daily_change(&self) -> DailyChange {
        self.setting::<DailyChange>(KEY).unwrap_or_default()
    }

    pub fn set_daily_change(&self, choice: DailyChange) -> rusqlite::Result<()> {
        self.set_setting(KEY, &choice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_saved_is_the_rolling_24_hours() {
        let store = Store::open_in_memory().expect("store");
        assert_eq!(store.daily_change(), DailyChange::Rolling24h);
    }

    #[test]
    fn a_choice_is_read_back() {
        let store = Store::open_in_memory().expect("store");
        store
            .set_daily_change(DailyChange::UtcMidnight)
            .expect("save");
        assert_eq!(store.daily_change(), DailyChange::UtcMidnight);
        store
            .set_daily_change(DailyChange::Rolling24h)
            .expect("save");
        assert_eq!(store.daily_change(), DailyChange::Rolling24h);
    }

    #[test]
    fn an_unreadable_value_is_the_rolling_24_hours() {
        let store = Store::open_in_memory().expect("store");
        store.set_setting(KEY, &"mars_olympus").expect("save");
        assert_eq!(store.daily_change(), DailyChange::Rolling24h);
    }
}
