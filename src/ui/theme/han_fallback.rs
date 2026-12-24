//! Fonts for Han, kana and Hangul text in any interface language.
//!
//! The interface's own fonts have none of these characters, and a system font for them is 20 MB or
//! more, so none is read until a character that needs one is about to be drawn: a watchlist or script
//! name, a label, a note, a Japanese or Korean market, under an English or German interface. egui asks
//! a [`egui::FontProvider`] once per character that no installed font has; this one finds the face
//! (`cjk::faces_for`), reads its file once for the whole run and appends it to the family's fallback
//! chain. A Chinese interface installs its font at start (`cjk::system_font`), and this provider
//! then only serves what that font lacks (kana and Hangul).
//!
//! The regional form of a Han character is the system's: the first of the system's languages that is
//! Chinese, Japanese or Korean decides (Simplified when none is). Kana ask for the Japanese faces first
//! and Hangul for the Korean ones, so text in either is drawn by the font made for it. A face is only
//! used for a character it has, so a missing Korean face does not leave Hangul in a Chinese font's
//! tofu: the next face that has the character is taken.

use super::INTER;
use super::cjk::{self, Face, Region};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, OnceLock};

/// The provider to install on a context: `Context::set_font_providers`.
pub(super) fn provider() -> Arc<dyn egui::FontProvider> {
    Arc::new(HanFallback)
}

struct HanFallback;

impl egui::FontProvider for HanFallback {
    fn font_for(&self, request: &egui::FallbackRequest<'_>) -> Option<egui::FontInsert> {
        let character = request.cluster.chars().next()?;
        let script = Script::of(character)?;
        let found = lock(&LIBRARY).find(character, script.regions(system_region()), INTER)?;
        Some(egui::FontInsert::new(
            &found.name,
            found.data,
            vec![egui::InsertFontFamily {
                family: request.family.clone(),
                priority: egui::FontPriority::Lowest,
            }],
        ))
    }
}

/// What kind of CJK text a character belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Script {
    Han,
    Kana,
    Hangul,
}

impl Script {
    /// The script of `c`, `None` for a character that is not CJK (the provider is asked about Arabic
    /// and Thai too, and has no face for them).
    fn of(c: char) -> Option<Script> {
        match u32::from(c) {
            // Jamo, compatibility jamo, extended jamo, syllables, halfwidth jamo.
            0x1100..=0x11FF
            | 0x3130..=0x318F
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7FF
            | 0xFFA0..=0xFFDC => Some(Script::Hangul),
            // Hiragana, Katakana, Katakana Phonetic Extensions, halfwidth katakana, Kana Supplement.
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F | 0x1B000..=0x1B16F => {
                Some(Script::Kana)
            }
            // Radicals, CJK symbols and punctuation, Bopomofo, strokes, enclosed and compatibility
            // forms, the unified ideographs and their extensions, fullwidth forms.
            0x2E80..=0x303F
            | 0x3100..=0x312F
            | 0x3190..=0x31EF
            | 0x3200..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x323AF => Some(Script::Han),
            _ => None,
        }
    }

    /// The regions whose faces are tried for this script, the one it is written in first and then every
    /// other, so that a character no face of its own region has is drawn by any that does.
    fn regions(self, system: Region) -> [Region; 4] {
        let first = match self {
            Script::Han => system,
            Script::Kana => Region::Japanese,
            Script::Hangul => Region::Korean,
        };
        let mut order = [first; 4];
        let rest = std::iter::once(system).chain(Region::ALL);
        let mut next = 1;
        for region in rest {
            if !order[..next].contains(&region) {
                order[next] = region;
                next += 1;
            }
        }
        order
    }
}

/// The region the system's languages write Han in: the first that is Chinese, Japanese or Korean.
/// Simplified when none is: CLDR's default script for Chinese, and the one most Han text is in.
fn region_of_languages<S: AsRef<str>>(languages: &[S]) -> Region {
    languages
        .iter()
        .find_map(|tag| region_of_tag(tag.as_ref()))
        .unwrap_or(Region::Simplified)
}

/// The region a BCP 47 tag writes Han in, `None` for a language that does not use it. Chinese is
/// Traditional for a `Hant` script, or without a script for Taiwan, Hong Kong and Macau.
fn region_of_tag(tag: &str) -> Option<Region> {
    let mut parts = tag.split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    let (mut script, mut country) = (None, None);
    for part in parts {
        if part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            script = Some(part.to_ascii_lowercase());
        } else if part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()) {
            country = Some(part.to_ascii_uppercase());
        }
    }
    let traditional = match script.as_deref() {
        Some("hant") => true,
        Some("hans") => false,
        _ => matches!(country.as_deref(), Some("TW" | "HK" | "MO")),
    };
    match language.as_str() {
        "ja" => Some(Region::Japanese),
        "ko" => Some(Region::Korean),
        "zh" | "cmn" | "wuu" => Some(if traditional {
            Region::Traditional
        } else {
            Region::Simplified
        }),
        // Cantonese is written in Traditional characters unless a script says otherwise.
        "yue" => Some(if script.as_deref() == Some("hans") {
            Region::Simplified
        } else {
            Region::Traditional
        }),
        _ => None,
    }
}

/// The system's region, asked of the system once.
fn system_region() -> Region {
    static REGION: OnceLock<Region> = OnceLock::new();
    *REGION.get_or_init(|| region_of_languages(&crate::service::system::language::preferred()))
}

/// What is known of the machine's CJK faces, for the whole run: a context made again (a font change
/// in the editor, a snapshot) asks the provider about the same characters again, and the files are
/// not read twice.
static LIBRARY: LazyLock<std::sync::Mutex<Library>> = LazyLock::new(Default::default);

/// A face found for a character.
struct Found {
    /// Names the face (file and index): installing it twice is a no-op.
    name: String,
    data: egui::FontData,
}

#[derive(Default)]
struct Library {
    /// The faces of each region, as `cjk::faces_for` listed them (on Linux that asks fontconfig).
    regions: HashMap<Region, Vec<Face>>,
    /// The font files read so far, `None` for one that is not there or could not be read. A
    /// collection shared by two regions is read once.
    files: HashMap<PathBuf, Option<Arc<Vec<u8>>>>,
}

impl Library {
    /// The first face of `regions`, in order, that has `c`, on `reference`'s baseline.
    fn find(&mut self, c: char, regions: [Region; 4], reference: &[u8]) -> Option<Found> {
        for region in regions {
            let faces = self
                .regions
                .entry(region)
                .or_insert_with(|| cjk::faces_for(region))
                .clone();
            for face in faces {
                let Some(bytes) = self
                    .files
                    .entry(face.path.clone())
                    .or_insert_with(|| std::fs::read(&face.path).ok().map(Arc::new))
                    .clone()
                else {
                    continue;
                };
                if !has_glyph(&bytes, face.index, c) {
                    continue;
                }
                let Some(data) = cjk::font_data(bytes, face.index, reference) else {
                    continue;
                };
                return Some(Found {
                    name: format!("cjk-fallback:{}#{}", face.path.display(), face.index),
                    data,
                });
            }
        }
        None
    }
}

/// Whether the face at `index` of `bytes` has a glyph for `c`.
fn has_glyph(bytes: &[u8], index: u32, c: char) -> bool {
    ttf_parser::Face::parse(bytes, index).is_ok_and(|face| face.glyph_index(c).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_cjk_characters_ask_for_a_face() {
        for han in ['均', '线', '測', '々', '、', '︰', '　', '𠀀', '１'] {
            assert_eq!(Script::of(han), Some(Script::Han), "{han}");
        }
        for kana in ['あ', 'ア', 'ｱ', 'ー', 'ㇰ'] {
            assert_eq!(Script::of(kana), Some(Script::Kana), "{kana}");
        }
        for hangul in ['한', 'ㅎ', 'ᄒ', 'ﾡ'] {
            assert_eq!(Script::of(hangul), Some(Script::Hangul), "{hangul}");
        }
        for other in ['a', 'é', 'я', 'ع', 'ก', 'अ', '▲', '€', '\n'] {
            assert_eq!(Script::of(other), None, "{other}");
        }
    }

    #[test]
    fn a_script_tries_the_region_it_is_written_in_first_and_then_every_other_once() {
        for system in Region::ALL {
            for (script, first) in [
                (Script::Han, system),
                (Script::Kana, Region::Japanese),
                (Script::Hangul, Region::Korean),
            ] {
                let order = script.regions(system);
                assert_eq!(order[0], first);
                let mut sorted = order.to_vec();
                sorted.sort_by_key(|region| Region::ALL.iter().position(|r| r == region));
                sorted.dedup();
                assert_eq!(sorted, Region::ALL, "{script:?} on {system:?}: {order:?}");
            }
        }
        // A Japanese system writes Han as Japanese, and falls back to the system's region second.
        assert_eq!(
            Script::Hangul.regions(Region::Japanese),
            [
                Region::Korean,
                Region::Japanese,
                Region::Simplified,
                Region::Traditional
            ]
        );
    }

    #[test]
    fn the_first_east_asian_language_of_the_system_decides_the_form() {
        let region = |tags: &[&str]| region_of_languages(tags);
        assert_eq!(region(&["en-US", "ja-JP", "zh-TW"]), Region::Japanese);
        assert_eq!(region(&["de-DE", "ko-KR"]), Region::Korean);
        assert_eq!(region(&["zh-Hant-TW"]), Region::Traditional);
        assert_eq!(region(&["zh_TW"]), Region::Traditional);
        assert_eq!(region(&["zh-HK"]), Region::Traditional);
        assert_eq!(region(&["zh-MO"]), Region::Traditional);
        assert_eq!(region(&["zh-Hant"]), Region::Traditional);
        assert_eq!(region(&["zh-Hans-HK"]), Region::Simplified);
        assert_eq!(region(&["zh-Hant-CN"]), Region::Traditional);
        assert_eq!(region(&["zh-CN"]), Region::Simplified);
        assert_eq!(region(&["zh"]), Region::Simplified);
        assert_eq!(region(&["yue-HK"]), Region::Traditional);
        assert_eq!(region(&["yue-Hans-CN"]), Region::Simplified);
        // None of them uses Han: the default.
        assert_eq!(region(&["en-US", "es-419"]), Region::Simplified);
        assert_eq!(region(&[]), Region::Simplified);
        assert_eq!(region(&["", "-"]), Region::Simplified);
    }

    /// The Japanese face's Han and kana and the Korean face's Hangul on a Mac, through egui: a
    /// context with no CJK font of its own draws them once the provider is installed, and does not
    /// without it.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_context_draws_han_kana_and_hangul_only_once_the_provider_is_installed() {
        if !std::path::Path::new("/System/Library/Fonts/AppleSDGothicNeo.ttc").exists() {
            return;
        }
        let draws = |text: &str, with_provider: bool| {
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            fonts
                .font_data
                .insert("inter".into(), super::super::bundled_ui_font());
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "inter".into());
            ctx.set_fonts(fonts);
            ctx.set_font_providers(if with_provider {
                vec![provider()]
            } else {
                Vec::new()
            });
            let mut output = ctx.run_ui(Default::default(), |_| {});
            output.textures_delta.clear();
            let font = egui::FontId::proportional(14.0);
            ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, text))
        };
        for text in ["均線測試", "均线测试", "ひらがなカタカナ", "한국어"] {
            assert!(!draws(text, false), "{text} without the provider");
            assert!(draws(text, true), "{text} with the provider");
        }
        assert!(!draws("𒀀", true), "a character no face has stays a box");
    }

    #[test]
    fn a_face_that_is_not_there_is_skipped() {
        let mut library = Library::default();
        library.regions.insert(
            Region::Simplified,
            vec![Face {
                path: PathBuf::from("/nowhere/NoFont.ttc"),
                index: 0,
            }],
        );
        let only_simplified = [Region::Simplified; 4];
        assert!(library.find('均', only_simplified, INTER).is_none());
        assert_eq!(library.files.len(), 1, "the miss is remembered");
    }

    #[test]
    fn a_face_without_the_character_is_passed_over_for_one_with_it() {
        // Inter has no Han: it is the face "without", and itself the one with 'a'.
        assert!(has_glyph(INTER, 0, 'a'));
        assert!(!has_glyph(INTER, 0, '均'));
        assert!(!has_glyph(INTER, 7, 'a'), "no such face");
        assert!(!has_glyph(b"not a font", 0, 'a'));
    }
}
