//! Persistence for the app's themes: the custom themes in the `app_theme` document table, the
//! theme in each appearance under `app.themeSlots`, and the appearance under `appTheme`.
//!
//! As with the editor's themes, one row this version cannot decode never hides the others, but the
//! table is then not rewritten.

use crate::model::app_theme::{
    AppTheme, AppThemeBook, AppThemeSlots, CustomTheme, SLOTS_KEY, THEME_KEY,
};
use crate::store::{Document, Store};

const TABLE: &str = "app_theme";

impl Document for CustomTheme {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

/// What the store held, as far as it could be read.
pub struct Loaded {
    pub book: AppThemeBook,
    pub slots: AppThemeSlots,
    pub mode: AppTheme,
    /// Why the themes cannot be saved, when a row could not be read. They still work.
    pub themes_unwritable: Option<String>,
}

impl Store {
    pub fn replace_app_themes(&self, themes: &[CustomTheme]) -> rusqlite::Result<()> {
        self.replace_documents(TABLE, themes)
    }

    pub fn set_app_theme_slots(&self, slots: &AppThemeSlots) -> rusqlite::Result<()> {
        self.set_setting(SLOTS_KEY, slots)
    }

    /// Everything the app's look is made of.
    pub fn load_app_themes(&self) -> Loaded {
        let (themes, themes_unwritable) = match self.documents_strict(TABLE) {
            Ok(themes) => (themes, None),
            Err(error) => (
                self.documents(TABLE),
                Some(crate::i18n::tr!(
                    "A saved theme could not be read ({error}), so changes to themes are not saved.",
                    error = error
                )),
            ),
        };
        Loaded {
            book: AppThemeBook::new(themes),
            slots: self.setting(SLOTS_KEY).unwrap_or_default(),
            mode: self.setting(THEME_KEY).unwrap_or_default(),
            themes_unwritable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::app_theme::{AppBuiltIn, AppThemeRef};

    #[test]
    fn themes_slots_and_appearance_round_trip() {
        let store = Store::open_in_memory().expect("open");
        let mut book = AppThemeBook::default();
        let nord = AppThemeRef::BuiltIn(AppBuiltIn::Nord);
        let id = book.create(2_000, "Mine", nord, 1).expect("made");
        store.replace_app_themes(book.saved()).expect("saved");
        let mut slots = AppThemeSlots::default();
        slots.set(false, AppThemeRef::Custom(id));
        store.set_app_theme_slots(&slots).expect("saved");
        store
            .set_setting(THEME_KEY, &AppTheme::System)
            .expect("saved");

        let loaded = store.load_app_themes();
        assert_eq!(loaded.book, book);
        assert_eq!(loaded.slots, slots);
        assert_eq!(loaded.mode, AppTheme::System);
        assert!(loaded.themes_unwritable.is_none());
    }

    #[test]
    fn a_row_this_version_cannot_read_stops_saving_but_hides_no_other() {
        let store = Store::open_in_memory().expect("open");
        store
            .raw_connection()
            .execute_batch(
                r#"INSERT INTO app_theme (id, position, payload) VALUES
                   ('2000', 0, '{"id":2000,"name":"Good"}'),
                   ('2001', 1, '{"name":7}')"#,
            )
            .expect("planted");
        let loaded = store.load_app_themes();
        assert_eq!(loaded.book.saved().len(), 1);
        assert!(loaded.themes_unwritable.is_some());
    }
}
