//! A custom app theme, and the rules for the collection of them.
//!
//! As with editor themes, inheritance is one level deep: a custom theme is a built-in (its `base`,
//! which also says whether it is light or dark) plus the colours it overrides, kept as text under
//! each colour's key so a newer version's colour is carried along untouched.

use super::{AppBuiltIn, AppColor, AppPalette, AppThemeRef};
use crate::model::editor_theme::contrast::contrast_ratio;
use crate::model::editor_theme::{Rgba, ThemeError, ThemeId, clean_name};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Below this against what it sits on, text cannot be seen at all: the app would have no way
/// back, so the theme is worn with text that can.
pub const MIN_TEXT_CONTRAST: f32 = 1.5;
pub const MAX_THEMES: usize = 200;
/// The schema of a stored theme.
pub const FORMAT_VERSION: u32 = 1;

fn default_base() -> String {
    AppBuiltIn::Dark.id().to_owned()
}

fn current_version() -> u32 {
    FORMAT_VERSION
}

/// Colour overrides as they are stored: anything that is not an object of texts is none.
fn tolerant<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_object()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default())
}

/// A theme a person made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTheme {
    pub id: ThemeId,
    pub name: String,
    /// The id of the built-in theme it starts from. One this version does not know reads as Dark.
    #[serde(default = "default_base")]
    pub base: String,
    /// Colour key to colour text, for the colours that differ from the base's.
    #[serde(default, deserialize_with = "tolerant")]
    pub overrides: BTreeMap<String, String>,
    #[serde(default = "current_version")]
    pub version: u32,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// Fields a newer version wrote, written back as they were.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl CustomTheme {
    pub fn base_theme(&self) -> AppBuiltIn {
        AppBuiltIn::from_id(&self.base).unwrap_or(AppBuiltIn::Dark)
    }

    pub fn is_light(&self) -> bool {
        self.base_theme().is_light()
    }

    /// The theme's colours as chosen: the base's, with each readable override laid over it.
    pub fn colors(&self) -> AppPalette {
        let mut palette = self.base_theme().palette();
        for (key, text) in &self.overrides {
            if let (Some(key), Some(color)) = (AppColor::from_key(key), Rgba::parse(text)) {
                palette.set(key, key.fit(color));
            }
        }
        palette
    }

    /// Whether some chosen text could not be seen, so [`Self::palette`] uses another.
    pub fn text_is_unreadable(&self) -> bool {
        let colors = self.colors();
        TEXT.into_iter()
            .any(|key| !readable(&colors, colors.get(key)))
    }

    /// The colours to wear: [`Self::colors`], with text that can be seen whatever was chosen, so
    /// the settings that undo a choice can always be read.
    pub fn palette(&self) -> AppPalette {
        let mut palette = self.colors();
        if !readable(&palette, palette.get(AppColor::TextPrimary)) {
            // The mid grey is for a light surface beside a dark one, where neither end is seen on
            // both.
            let candidates = [
                self.base_theme().color(AppColor::TextPrimary),
                Rgba::hex(0xFFFFFF),
                Rgba::hex(0x1D1D1F),
                Rgba::hex(0x808080),
            ];
            let substitute = candidates
                .into_iter()
                .find(|text| readable(&palette, *text))
                .unwrap_or_else(|| {
                    candidates
                        .into_iter()
                        .max_by(|a, b| {
                            text_contrast(&palette, *a).total_cmp(&text_contrast(&palette, *b))
                        })
                        .unwrap_or(candidates[0])
                });
            palette.set(AppColor::TextPrimary, substitute);
        }
        let primary = palette.get(AppColor::TextPrimary);
        for key in TEXT {
            if !readable(&palette, palette.get(key)) {
                palette.set(key, primary);
            }
        }
        palette
    }

    /// Whether `key` differs from the base's colour.
    pub fn is_overridden(&self, key: AppColor) -> bool {
        self.colors().get(key) != self.base_theme().color(key)
    }

    /// How many colours differ from the base's.
    pub fn override_count(&self) -> usize {
        AppColor::ALL
            .into_iter()
            .filter(|key| self.is_overridden(*key))
            .count()
    }
}

/// The text a theme cannot make unseeable.
const TEXT: [AppColor; 3] = [
    AppColor::TextPrimary,
    AppColor::TextSecondary,
    AppColor::TextTertiary,
];

fn readable(palette: &AppPalette, text: Rgba) -> bool {
    text_contrast(palette, text) >= MIN_TEXT_CONTRAST
}

/// The lower of `text`'s contrasts against the surfaces the app's text is mostly on.
fn text_contrast(palette: &AppPalette, text: Rgba) -> f32 {
    [AppColor::Background, AppColor::Floating]
        .into_iter()
        .map(|behind| contrast_ratio(text, palette.get(behind)))
        .fold(f32::INFINITY, f32::min)
}

/// What a theme file holds, ready to become a theme.
#[derive(Clone, Debug, PartialEq)]
pub struct NewAppTheme {
    pub name: String,
    pub base: AppBuiltIn,
    pub overrides: BTreeMap<String, String>,
}

/// The custom themes, in the order they were made, and every rule about changing them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppThemeBook {
    themes: Vec<CustomTheme>,
}

impl AppThemeBook {
    pub fn new(themes: Vec<CustomTheme>) -> Self {
        Self { themes }
    }

    pub fn saved(&self) -> &[CustomTheme] {
        &self.themes
    }

    pub fn get(&self, id: ThemeId) -> Option<&CustomTheme> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    fn get_mut(&mut self, id: ThemeId) -> Result<&mut CustomTheme, ThemeError> {
        self.themes
            .iter_mut()
            .find(|theme| theme.id == id)
            .ok_or(ThemeError::Missing)
    }

    /// Whether `name` is a built-in's or another theme's (ignoring case).
    fn name_taken(&self, name: &str, except: Option<ThemeId>) -> bool {
        let lowered = name.to_lowercase();
        AppBuiltIn::ALL
            .iter()
            .any(|theme| theme.name().to_lowercase() == lowered)
            || self
                .themes
                .iter()
                .any(|theme| Some(theme.id) != except && theme.name.to_lowercase() == lowered)
    }

    /// `raw` as a name for a theme (`except` is the theme being renamed, whose own name is free):
    /// the cleaned name, or why it cannot be used.
    pub fn check_name(&self, raw: &str, except: Option<ThemeId>) -> Result<String, ThemeError> {
        let name = clean_name(raw)?;
        if self.name_taken(&name, except) {
            return Err(ThemeError::DuplicateName);
        }
        Ok(name)
    }

    /// `base`, or `base 2`, `base 3`… the first that is free. A name already at the length limit
    /// loses its end to make room for the number.
    pub fn free_name(&self, base: &str) -> String {
        let base = base.trim();
        if !self.name_taken(base, None) {
            return base.to_owned();
        }
        (2..)
            .map(|number| {
                let suffix = format!(" {number}");
                let room = crate::model::editor_theme::MAX_NAME_CHARS
                    .saturating_sub(suffix.chars().count());
                let head: String = base.chars().take(room).collect();
                format!("{}{suffix}", head.trim_end())
            })
            .find(|name| !self.name_taken(name, None))
            .expect("some number is free")
    }

    fn push(
        &mut self,
        id: ThemeId,
        name: String,
        base: AppBuiltIn,
        overrides: BTreeMap<String, String>,
        now_ms: i64,
    ) -> Result<ThemeId, ThemeError> {
        if self.themes.len() >= MAX_THEMES {
            return Err(ThemeError::TooMany);
        }
        self.themes.push(CustomTheme {
            id,
            name,
            base: base.id().to_owned(),
            overrides,
            version: FORMAT_VERSION,
            created_at: now_ms,
            updated_at: now_ms,
            extra: BTreeMap::new(),
        });
        Ok(id)
    }

    /// A theme named `name` that starts as `source` looks. A custom source is flattened: the new
    /// theme takes its base and its overrides.
    pub fn create(
        &mut self,
        id: ThemeId,
        name: &str,
        source: AppThemeRef,
        now_ms: i64,
    ) -> Result<ThemeId, ThemeError> {
        let name = self.check_name(name, None)?;
        let (base, overrides) = match source {
            AppThemeRef::BuiltIn(theme) => (theme, BTreeMap::new()),
            AppThemeRef::Custom(from) => {
                let theme = self.get(from).ok_or(ThemeError::Missing)?;
                (theme.base_theme(), theme.overrides.clone())
            }
        };
        self.push(id, name, base, overrides, now_ms)
    }

    /// A copy of a built-in or custom theme named `<name> copy` (numbered when taken).
    pub fn duplicate(
        &mut self,
        id: ThemeId,
        source: AppThemeRef,
        now_ms: i64,
    ) -> Result<ThemeId, ThemeError> {
        let name = match source {
            AppThemeRef::BuiltIn(theme) => theme.name().to_owned(),
            AppThemeRef::Custom(from) => self.get(from).ok_or(ThemeError::Missing)?.name.clone(),
        };
        let name = self.free_name(&format!("{name} copy"));
        self.create(id, &name, source, now_ms)
    }

    /// A theme from a file's contents, under `new.name` or the first free name like it.
    pub fn import(
        &mut self,
        id: ThemeId,
        new: NewAppTheme,
        now_ms: i64,
    ) -> Result<ThemeId, ThemeError> {
        let name = self.free_name(&clean_name(&new.name)?);
        self.push(id, name, new.base, new.overrides, now_ms)
    }

    pub fn rename(&mut self, id: ThemeId, name: &str, now_ms: i64) -> Result<(), ThemeError> {
        let name = clean_name(name)?;
        self.get_mut(id)?;
        if self.name_taken(&name, Some(id)) {
            return Err(ThemeError::DuplicateName);
        }
        let theme = self.get_mut(id)?;
        theme.name = name;
        theme.updated_at = now_ms;
        Ok(())
    }

    pub fn delete(&mut self, id: ThemeId) -> Result<(), ThemeError> {
        self.get_mut(id)?;
        self.themes.retain(|theme| theme.id != id);
        Ok(())
    }

    /// Sets a colour. A colour equal to the base's is no override.
    pub fn set_color(
        &mut self,
        id: ThemeId,
        key: AppColor,
        color: Rgba,
        now_ms: i64,
    ) -> Result<(), ThemeError> {
        let theme = self.get_mut(id)?;
        let color = key.fit(color);
        if color == theme.base_theme().color(key) {
            theme.overrides.remove(key.key());
        } else {
            theme.overrides.insert(key.key().to_owned(), color.to_hex());
        }
        theme.updated_at = now_ms;
        Ok(())
    }

    /// Gives `keys` back the base's colours.
    pub fn reset_colors(
        &mut self,
        id: ThemeId,
        keys: &[AppColor],
        now_ms: i64,
    ) -> Result<(), ThemeError> {
        let theme = self.get_mut(id)?;
        for key in keys {
            theme.overrides.remove(key.key());
        }
        theme.updated_at = now_ms;
        Ok(())
    }

    /// Every colour back to the base's.
    pub fn reset_all(&mut self, id: ThemeId, now_ms: i64) -> Result<(), ThemeError> {
        let theme = self.get_mut(id)?;
        theme.overrides.clear();
        theme.updated_at = now_ms;
        Ok(())
    }

    /// Puts a theme back as it was, for "Reset Changes".
    pub fn restore(&mut self, previous: CustomTheme) -> Result<(), ThemeError> {
        let theme = self.get_mut(previous.id)?;
        *theme = previous;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: AppThemeRef = AppThemeRef::BuiltIn(AppBuiltIn::Dark);

    fn book() -> (AppThemeBook, ThemeId) {
        let mut book = AppThemeBook::default();
        let id = book.create(2_000, "Mine", DARK, 1).expect("made");
        (book, id)
    }

    #[test]
    fn names_are_unique_and_never_a_built_ins() {
        let (mut book, _) = book();
        for taken in ["mine", "Nord", "dark"] {
            assert_eq!(
                book.create(2_001, taken, DARK, 1),
                Err(ThemeError::DuplicateName),
                "{taken}"
            );
        }
        let copy = book.duplicate(2_002, DARK, 1).expect("copied");
        let again = book.duplicate(2_003, DARK, 1).expect("copied again");
        assert_ne!(book.get(copy).unwrap().name, book.get(again).unwrap().name);
    }

    #[test]
    fn a_copy_of_a_custom_theme_takes_its_colours_and_points_at_no_custom_theme() {
        let (mut book, id) = book();
        let pink = Rgba::hex(0xFF00AA);
        book.set_color(id, AppColor::Up, pink, 2).expect("set");
        let copy = book
            .duplicate(2_001, AppThemeRef::Custom(id), 3)
            .expect("copied");
        book.delete(id).expect("deleted");
        let copy = book.get(copy).expect("still there");
        assert_eq!(copy.colors().get(AppColor::Up), pink);
        assert_eq!(copy.base_theme(), AppBuiltIn::Dark);
    }

    #[test]
    fn setting_the_bases_colour_overrides_nothing() {
        let (mut book, id) = book();
        let base = AppBuiltIn::Dark.color(AppColor::Up);
        book.set_color(id, AppColor::Up, Rgba::hex(0x123456), 2)
            .expect("set");
        assert_eq!(book.get(id).unwrap().override_count(), 1);
        book.set_color(id, AppColor::Up, base, 3).expect("set");
        assert!(book.get(id).unwrap().overrides.is_empty());
    }

    #[test]
    fn text_that_cannot_be_seen_is_never_worn() {
        let (mut book, id) = book();
        for color in [
            AppColor::TextPrimary,
            AppColor::Background,
            AppColor::Floating,
        ] {
            book.set_color(id, color, Rgba::hex(0x808080), 2)
                .expect("set");
        }
        let theme = book.get(id).unwrap();
        assert!(theme.text_is_unreadable());
        let worn = theme.palette();
        assert!(
            text_contrast(&worn, worn.get(AppColor::TextPrimary)) >= MIN_TEXT_CONTRAST,
            "{worn:?}"
        );
        // The choice itself is kept.
        assert_eq!(
            theme.colors().get(AppColor::TextPrimary),
            Rgba::hex(0x808080)
        );
    }

    #[test]
    fn all_text_stays_readable_beside_any_window_colour() {
        for base in AppBuiltIn::ALL {
            // No built-in needs the fallback.
            let mut book = AppThemeBook::default();
            let id = book
                .create(2_000, "Plain", AppThemeRef::BuiltIn(base), 1)
                .expect("made");
            let plain = book.get(id).expect("there").clone();
            assert!(!plain.text_is_unreadable(), "{base:?}");
            for surface in [AppColor::Background, AppColor::Floating] {
                for color in [0x000000, 0x808080, 0xFFFFFF] {
                    let mut theme = plain.clone();
                    theme
                        .overrides
                        .insert(surface.key().into(), Rgba::hex(color).to_hex());
                    let worn = theme.palette();
                    for key in TEXT {
                        assert!(
                            readable(&worn, worn.get(key)),
                            "{base:?} {surface:?} {color:06X} {key:?} {:?}",
                            worn.get(key)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn what_a_newer_version_wrote_is_kept() {
        let text = r##"{"id":2000,"name":"Later","base":"builtin.sepia",
            "overrides":{"sparkle":"#FFFFFF","up":"nonsense"},"glow":3}"##;
        let theme: CustomTheme = serde_json::from_str(text).expect("read");
        assert_eq!(theme.base_theme(), AppBuiltIn::Dark);
        assert_eq!(theme.colors(), AppBuiltIn::Dark.palette());
        let written = serde_json::to_value(&theme).expect("written");
        assert_eq!(written["glow"], 3);
        assert_eq!(written["overrides"]["sparkle"], "#FFFFFF");
        assert_eq!(written["base"], "builtin.sepia");
    }
}
