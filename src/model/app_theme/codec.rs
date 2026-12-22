//! The app theme file: the JSON a theme is exported to and imported from.
//!
//! ```json
//! {
//!   "format": "degenview-app-theme",
//!   "version": 1,
//!   "name": "My Nord",
//!   "base": "builtin.nord",
//!   "colors": { "background": "#2E3440", "textPrimary": "#ECEFF4", … }
//! }
//! ```
//!
//! An export is complete: every colour of the theme, so it looks the same whatever a later version
//! does to the built-in it started from. On import the colours that match the base are dropped.
//! The file is never trusted: it is read only up to [`MAX_FILE_BYTES`], and every value is
//! checked. A colour that cannot be read is skipped and reported, not guessed.

use super::{AppBuiltIn, AppColor, CustomTheme, NewAppTheme};
use crate::i18n::tr;
use crate::model::editor_theme::{Rgba, clean_name};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const FORMAT: &str = "degenview-app-theme";
pub const VERSION: u32 = 1;
/// Larger files are refused unread. A theme is a few kilobytes.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

/// The theme as a file: pretty-printed JSON with every colour.
pub fn export(theme: &CustomTheme) -> String {
    let palette = theme.colors();
    let colors: Map<String, Value> = AppColor::ALL
        .into_iter()
        .map(|key| (key.key().to_owned(), palette.get(key).to_hex().into()))
        .collect();
    let file = json!({
        "format": FORMAT,
        "version": VERSION,
        "name": theme.name,
        "base": theme.base_theme().id(),
        "colors": colors,
    });
    let mut text = serde_json::to_string_pretty(&file).expect("a theme file serialises");
    text.push('\n');
    text
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImportError {
    TooLarge,
    NotJson,
    NotAThemeFile,
    UnsupportedVersion(u64),
    MissingName,
    BadName(String),
    UnknownBase(String),
}

impl ImportError {
    pub fn message(&self) -> String {
        match self {
            Self::TooLarge => tr!(
                "That file is larger than {kilobytes} KB, which no theme is.",
                kilobytes = MAX_FILE_BYTES / 1024
            ),
            Self::NotJson => tr!("That file is not valid JSON.").to_owned(),
            Self::NotAThemeFile => tr!("That file is not a DegenView app theme.").to_owned(),
            Self::UnsupportedVersion(version) => tr!(
                "That theme is version {version}; this version of DegenView reads version {current}. Update DegenView to import it.",
                version = version,
                current = VERSION
            ),
            Self::MissingName => tr!("That theme has no name.").to_owned(),
            Self::BadName(why) => tr!("That theme's name cannot be used: {why}", why = why),
            Self::UnknownBase(base) => tr!(
                "That theme starts from \"{base}\", which this version does not have.",
                base = base
            ),
        }
    }
}

/// What an import read: the theme, and what was left out and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    pub theme: NewAppTheme,
    /// One line for each value that was skipped.
    pub skipped: Vec<String>,
}

/// Reads a theme file. See the module docs for what is checked.
pub fn import(text: &str) -> Result<Imported, ImportError> {
    if text.len() > MAX_FILE_BYTES {
        return Err(ImportError::TooLarge);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| ImportError::NotJson)?;
    let file = value.as_object().ok_or(ImportError::NotAThemeFile)?;
    if file.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(ImportError::NotAThemeFile);
    }
    match file.get("version").and_then(Value::as_u64) {
        Some(version) if version == u64::from(VERSION) => {}
        Some(version) => return Err(ImportError::UnsupportedVersion(version)),
        None => return Err(ImportError::NotAThemeFile),
    }
    let name = file
        .get("name")
        .and_then(Value::as_str)
        .ok_or(ImportError::MissingName)?;
    let name = clean_name(name).map_err(|error| ImportError::BadName(error.message()))?;
    let base_text = file.get("base").and_then(Value::as_str).unwrap_or_default();
    let base = AppBuiltIn::from_id(base_text)
        .ok_or_else(|| ImportError::UnknownBase(base_text.chars().take(60).collect()))?;

    let mut skipped = Vec::new();
    let mut overrides = BTreeMap::new();
    match file.get("colors") {
        None => {}
        Some(Value::Object(entries)) => {
            for (key, value) in entries {
                let shown: String = key.chars().take(60).collect();
                let Some(color_key) = AppColor::from_key(key) else {
                    skipped.push(tr!(
                        "\"{key}\" is not a colour this version has.",
                        key = shown
                    ));
                    continue;
                };
                let Some(color) = value.as_str().and_then(Rgba::parse) else {
                    skipped.push(tr!(
                        "\"{key}\" is not a colour (#RRGGBB or #RRGGBBAA).",
                        key = shown
                    ));
                    continue;
                };
                let color = color_key.fit(color);
                if color != base.color(color_key) {
                    overrides.insert(key.clone(), color.to_hex());
                }
            }
        }
        Some(_) => skipped.push(tr!(
            "\"{section}\" is not an object, so none of it was read.",
            section = "colors"
        )),
    }
    Ok(Imported {
        theme: NewAppTheme {
            name,
            base,
            overrides,
        },
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::app_theme::{AppThemeBook, AppThemeRef, CustomTheme};

    #[test]
    fn an_export_imports_as_the_same_theme() {
        let mut book = AppThemeBook::default();
        let nord = AppThemeRef::BuiltIn(AppBuiltIn::Nord);
        let id = book.create(2_000, "My Nord", nord, 1).expect("made");
        book.set_color(id, AppColor::Up, Rgba::hex(0x00FF00), 2)
            .expect("set");
        let theme = book.get(id).unwrap();
        let read = import(&export(theme)).expect("read");
        assert!(read.skipped.is_empty());
        assert_eq!(read.theme.base, AppBuiltIn::Nord);
        assert_eq!(read.theme.overrides, theme.overrides);
    }

    #[test]
    fn only_what_is_drawn_over_something_else_may_be_see_through() {
        let text = format!(
            r##"{{"format":"{FORMAT}","version":1,"name":"Glass","base":"builtin.dark",
            "colors":{{"background":"#10203000","chartGrid":"#10203040"}}}}"##
        );
        let theme = import(&text).expect("read").theme;
        assert_eq!(theme.overrides["background"], "#102030");
        assert_eq!(theme.overrides["chartGrid"], "#10203040");

        // A row another version or a hand wrote is worn the same way.
        let row: CustomTheme = serde_json::from_str(
            r##"{"id":2000,"name":"Glass","overrides":{"background":"#10203000"}}"##,
        )
        .expect("read");
        assert_eq!(row.colors().get(AppColor::Background), Rgba::hex(0x102030));
        // No built-in relies on a see-through colour where one is refused.
        for base in AppBuiltIn::ALL {
            for key in AppColor::ALL {
                assert_eq!(
                    key.fit(base.color(key)),
                    base.color(key),
                    "{base:?} {key:?}"
                );
            }
        }
    }

    #[test]
    fn a_bad_file_is_refused_and_a_bad_colour_skipped() {
        assert_eq!(import("nope"), Err(ImportError::NotJson));
        assert_eq!(import("{}"), Err(ImportError::NotAThemeFile));
        assert_eq!(
            import(&" ".repeat(MAX_FILE_BYTES + 1)),
            Err(ImportError::TooLarge)
        );
        let file = |rest: &str| format!(r#"{{"format":"{FORMAT}",{rest}}}"#);
        assert_eq!(
            import(&file(r#""version":9"#)),
            Err(ImportError::UnsupportedVersion(9))
        );
        assert_eq!(
            import(&file(r#""version":1,"name":"A","base":"builtin.sepia""#)),
            Err(ImportError::UnknownBase("builtin.sepia".into()))
        );
        let read = import(&file(
            r#""version":1,"name":"A","base":"builtin.dark","colors":{"up":"red","glow":"x"}"#,
        ))
        .expect("read");
        assert_eq!(read.skipped.len(), 2);
        assert!(read.theme.overrides.is_empty());
    }
}
