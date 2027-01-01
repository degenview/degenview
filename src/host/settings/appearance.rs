//! Settings ▸ Appearance: the app's themes, how tabs are titled, the language, the chart time zone
//! and what a day's change is measured from. Every choice but the themes, which save themselves, is
//! in force even when its save fails.

use crate::host::app_theme::AppThemeHost;
use crate::host::tab::title::TabTitleHost;
use crate::i18n::Preference;
use crate::model::tab::title::TabTitleStyle;
use crate::model::timezone::ChartTimezone;
use crate::model::watchlist::daily_change::DailyChange;
use crate::store::Store;

#[derive(Default)]
pub(super) struct AppearancePage {
    pub(super) themes: AppThemeHost,
    tab_titles: TabTitleHost,
    /// The language chosen in this run, which the next start puts in use. `None` until one is
    /// chosen: the saved choice is then the one in use.
    language: Option<Preference>,
}

impl AppearancePage {
    pub(super) fn new(themes: AppThemeHost, tab_titles: TabTitleHost) -> Self {
        Self {
            themes,
            tab_titles,
            language: None,
        }
    }

    pub(super) fn tab_title_style(&self) -> TabTitleStyle {
        self.tab_titles.style()
    }

    /// The language the next start uses.
    pub(super) fn language(&self) -> Preference {
        self.language.unwrap_or_else(crate::i18n::preference)
    }

    pub(super) fn set_tab_title_style(&self, style: TabTitleStyle, store: &Store) {
        let _ = self.tab_titles.set(Some(store), style);
    }

    /// Taken as the choice even when the save fails, so the card offers the restart for what was
    /// picked.
    pub(super) fn set_language(&mut self, preference: Preference, store: &Store) {
        self.language = Some(preference);
        let _ = crate::host::language::save(store, preference);
    }

    pub(super) fn set_chart_timezone(&self, tz: ChartTimezone, store: &Store) {
        crate::model::timezone::set_active_timezone(tz);
        let _ = store.set_chart_timezone(tz);
    }

    pub(super) fn set_daily_change(&self, choice: DailyChange, store: &Store) {
        crate::model::watchlist::daily_change::set_active(choice);
        let _ = store.set_daily_change(choice);
    }
}
