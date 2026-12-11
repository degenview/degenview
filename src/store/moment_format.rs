//! How the charts write dates and times (a chart's Settings ▸ Appearance ▸ Time axis), kept as one
//! `setting` for the whole app.

use super::Store;
use crate::model::MomentFormat;

pub const KEY: &str = "chart.dateTime";

impl Store {
    /// The saved format; the default when none was saved or the saved value cannot be decoded.
    pub fn moment_format(&self) -> MomentFormat {
        self.setting::<MomentFormat>(KEY).unwrap_or_default()
    }

    pub fn set_moment_format(&self, format: MomentFormat) -> rusqlite::Result<()> {
        self.set_setting(KEY, &format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DateFormat, TimeFormat};

    #[test]
    fn nothing_saved_is_the_default() {
        let store = Store::open_in_memory().expect("store");
        assert_eq!(store.moment_format(), MomentFormat::DEFAULT);
    }

    #[test]
    fn a_choice_is_read_back() {
        let store = Store::open_in_memory().expect("store");
        let chosen = MomentFormat {
            date: Some(DateFormat::DayMonthYearSlash),
            weekday: false,
            time: TimeFormat::Hour12,
        };
        store.set_moment_format(chosen).expect("save");
        assert_eq!(store.moment_format(), chosen);
    }

    #[test]
    fn an_unreadable_value_falls_back_to_the_default() {
        let store = Store::open_in_memory().expect("store");
        store.set_setting(KEY, &"stardate").expect("save");
        assert_eq!(store.moment_format(), MomentFormat::DEFAULT);
    }
}
