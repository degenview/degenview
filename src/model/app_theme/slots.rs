//! Which theme is worn in a light appearance and which in a dark one.
//!
//! The appearance itself (System, Light or Dark) is the `appTheme` setting, as before themes, so
//! an older build still follows it.

use super::{AppBuiltIn, AppThemeBook};
use crate::model::editor_theme::ThemeId;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

/// The `setting` key the two choices are stored under.
pub const SLOTS_KEY: &str = "app.themeSlots";

const CUSTOM_PREFIX: &str = "custom.";

/// A theme, built in or a person's.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AppThemeRef {
    BuiltIn(AppBuiltIn),
    Custom(ThemeId),
}

impl AppThemeRef {
    /// The text stored: `builtin.nord`, `custom.1730000000000`.
    pub fn as_text(self) -> String {
        match self {
            Self::BuiltIn(theme) => theme.id().to_owned(),
            Self::Custom(id) => format!("{CUSTOM_PREFIX}{id}"),
        }
    }

    pub fn from_text(text: &str) -> Option<Self> {
        AppBuiltIn::from_id(text).map(Self::BuiltIn).or_else(|| {
            text.strip_prefix(CUSTOM_PREFIX)
                .and_then(|id| id.parse().ok())
                .map(Self::Custom)
        })
    }
}

impl Serialize for AppThemeRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_text())
    }
}

/// The theme in each appearance. A slot left unset, or naming a theme that is not here (deleted,
/// or still on its way from iCloud), wears the built-in Light or Dark. It is not rewritten for
/// that: the theme may yet arrive.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(from = "BTreeMap<String, serde_json::Value>")]
pub struct AppThemeSlots {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<AppThemeRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<AppThemeRef>,
    /// What this version does not know, a slot naming a newer one's theme included.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl From<BTreeMap<String, serde_json::Value>> for AppThemeSlots {
    fn from(mut stored: BTreeMap<String, serde_json::Value>) -> Self {
        let mut slot = |key: &str| {
            let theme = stored.get(key)?.as_str().and_then(AppThemeRef::from_text)?;
            stored.remove(key);
            Some(theme)
        };
        Self {
            light: slot("light"),
            dark: slot("dark"),
            extra: stored,
        }
    }
}

impl AppThemeSlots {
    /// The theme the `light` (or dark) slot wears, out of what `book` holds.
    pub fn worn(&self, light: bool, book: &AppThemeBook) -> AppThemeRef {
        let chosen = if light { self.light } else { self.dark };
        chosen
            .filter(|theme| match theme {
                AppThemeRef::BuiltIn(built_in) => built_in.is_light() == light,
                AppThemeRef::Custom(id) => {
                    book.get(*id).is_some_and(|theme| theme.is_light() == light)
                }
            })
            .unwrap_or(AppThemeRef::BuiltIn(if light {
                AppBuiltIn::Light
            } else {
                AppBuiltIn::Dark
            }))
    }

    pub fn set(&mut self, light: bool, theme: AppThemeRef) {
        if light {
            self.light = Some(theme);
            self.extra.remove("light");
        } else {
            self.dark = Some(theme);
            self.extra.remove("dark");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_that_names_nothing_usable_wears_its_built_in() {
        let mut book = AppThemeBook::default();
        let dark = AppThemeRef::BuiltIn(AppBuiltIn::Dark);
        let night = book.create(2_000, "Night", dark, 1).expect("made");
        let mut slots = AppThemeSlots::default();
        assert_eq!(slots.worn(false, &book), dark);
        slots.set(false, AppThemeRef::Custom(night));
        assert_eq!(slots.worn(false, &book), AppThemeRef::Custom(night));
        // A dark theme cannot fill the light slot, and a missing one falls back by slot.
        slots.set(true, AppThemeRef::Custom(night));
        assert_eq!(
            slots.worn(true, &book),
            AppThemeRef::BuiltIn(AppBuiltIn::Light)
        );
        book.delete(night).expect("deleted");
        assert_eq!(slots.worn(false, &book), dark);
    }

    #[test]
    fn slots_round_trip_and_unknown_values_are_unset() {
        let mut slots = AppThemeSlots::default();
        slots.set(true, AppThemeRef::BuiltIn(AppBuiltIn::SolarizedLight));
        slots.set(false, AppThemeRef::Custom(2_000));
        let text = serde_json::to_string(&slots).expect("written");
        assert_eq!(
            serde_json::from_str::<AppThemeSlots>(&text).expect("read"),
            slots
        );
        let mut odd: AppThemeSlots =
            serde_json::from_str(r#"{"light":"builtin.sepia","dark":7,"sepia":1}"#).expect("read");
        assert_eq!((odd.light, odd.dark), (None, None));
        assert!(odd.extra.contains_key("sepia"));
        // Picking a dark theme leaves the newer light one where it was.
        odd.set(false, AppThemeRef::Custom(2_000));
        let written = serde_json::to_string(&odd).expect("written");
        assert!(written.contains(r#""light":"builtin.sepia""#), "{written}");
        assert_eq!(written.matches("\"dark\"").count(), 1, "{written}");
    }
}
