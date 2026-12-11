//! The fonts that draw Han characters.
//!
//! egui draws from the fonts it is given and has no system fallback, and neither Inter nor egui's own
//! fonts have a Han character. Two things need one, whatever the other does:
//!
//! * A Chinese interface. Its font is a file of the system, never bundled (a font with the
//!   characters a catalog needs is megabytes), and is read only when the language in use needs it:
//!   the files are 20 MB and more.
//! * The language picker, which lists every language by its own name in every language. A bundled
//!   subset holding just the Han characters of those names serves it ([`language_names_font`]).
//!
//! `zh` is Simplified Chinese (CLDR's default script for the language; Traditional is `zh-Hant`).
//!
//! One Han character is drawn differently in each region that writes it, and a font collection holds
//! one face per region, so a language names the face it wants, not only the file.

use super::baseline::{baseline_offset, shifted};
use crate::i18n::Locale;
use eframe::egui;
use std::path::PathBuf;

/// A face of a font file: a font collection (`.ttc`) holds several, one per regional form.
struct Face {
    path: PathBuf,
    index: u32,
}

/// Simplified Chinese fonts macOS ships: Hiragino Sans GB, then STHeiti.
const SIMPLIFIED_MACOS: &[(&str, u32)] = &[
    ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
    ("/System/Library/Fonts/STHeiti Light.ttc", 0),
];

/// Microsoft YaHei, Windows's Simplified Chinese UI font, and the older ones, in the system's font
/// folder.
const SIMPLIFIED_WINDOWS: &[(&str, u32)] = &[("msyh.ttc", 0), ("simsun.ttc", 0), ("simhei.ttf", 0)];

/// The faces `locale` can be drawn with, best first. Empty for a language Inter covers.
fn faces(locale: Locale) -> Vec<Face> {
    match locale.tag() {
        "zh" => {
            let windows = std::env::var_os("WINDIR")
                .map(|root| PathBuf::from(root).join("Fonts"))
                .into_iter()
                .flat_map(|folder| {
                    SIMPLIFIED_WINDOWS.iter().map(move |(name, index)| Face {
                        path: folder.join(name),
                        index: *index,
                    })
                });
            let macos = SIMPLIFIED_MACOS.iter().map(|(path, index)| Face {
                path: PathBuf::from(path),
                index: *index,
            });
            fontconfig(&["zh-cn", "zh-sg", "cmn", "zh-tw", "zh-hk"])
                .into_iter()
                .chain(macos)
                .chain(windows)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The font the system's fontconfig ranks first among those that cover `languages` (`fc-match -s`),
/// on the platforms that have it. Linux distributions each put Noto Sans CJK, WenQuanYi or Droid in
/// another directory and file name (and the Flatpak sandbox shows the host's under
/// `/run/host/fonts`); fontconfig is what knows which is installed, so no path is guessed.
///
/// The first match for a language is not always a font with its characters: with Droid Sans
/// Fallback alone, `:lang=zh-cn` ranks DejaVu Sans first, because Droid declares `zh-tw` and not
/// `zh-cn`. So the ranked list is read and the first font that declares the first language of
/// `languages` is taken; if none does, the first that declares any of the others.
fn fontconfig(languages: &[&str]) -> Option<Face> {
    if !cfg!(all(unix, not(target_os = "macos"))) {
        return None;
    }
    let output = std::process::Command::new("fc-match")
        .args([
            "-s",
            "--format",
            "%{file}\t%{index}\t%{lang}\n",
            &format!(":lang={}", languages.first()?),
        ])
        .output()
        .ok()?;
    parse_fontconfig_ranking(&String::from_utf8(output.stdout).ok()?, languages)
}

/// The first font of fontconfig's ranking, lines of `file`, `index` and `lang` (the languages it
/// declares, joined by `|`), that declares `languages[0]`, else the first that declares any of the
/// rest. The index of a variable font's named instance carries the instance in its high 16 bits
/// and the face in the low ones.
fn parse_fontconfig_ranking(output: &str, languages: &[&str]) -> Option<Face> {
    let fonts: Vec<(&str, &str, Vec<&str>)> = output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some((
                fields.next()?,
                fields.next()?,
                fields.next()?.split('|').collect(),
            ))
        })
        .collect();
    let declares = |wanted: &[&str]| {
        fonts
            .iter()
            .find(|(_, _, langs)| wanted.iter().any(|lang| langs.contains(lang)))
    };
    let (path, index, _) =
        declares(languages.get(..1)?).or_else(|| declares(languages.get(1..)?))?;
    Some(Face {
        path: PathBuf::from(path),
        index: index.trim().parse::<u32>().ok()? & 0xFFFF,
    })
}

/// The first of `locale`'s fonts the machine has, `None` when the language needs none or no file
/// is there (its Han characters then show as the missing-glyph box). `reference` is the font the
/// interface's text is set in (Inter): the Han font is shifted to share its baseline.
pub(super) fn system_font(locale: Locale, reference: &[u8]) -> Option<egui::FontData> {
    faces(locale).into_iter().find_map(|face| {
        let bytes = std::fs::read(&face.path).ok()?;
        let offset = baseline_offset(&bytes, face.index, reference)?;
        let mut data = shifted(egui::FontData::from_owned(bytes), offset);
        data.index = face.index;
        Some(data)
    })
}

/// Noto Sans SC cut down to the Han characters of the languages' own names (`assets/fonts`, SIL OFL
/// 1.1; how to regenerate it is in `assets/fonts/README.md`). It follows the system's font in the
/// chain, so a Chinese interface draws all its text in one face.
const LANGUAGE_NAMES: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-language-names.otf");

/// The bundled font for the languages' own names, on the baseline of `reference` like
/// [`system_font`]'s.
pub(super) fn language_names_font(reference: &[u8]) -> egui::FontData {
    let offset = baseline_offset(LANGUAGE_NAMES, 0, reference).unwrap_or_default();
    shifted(egui::FontData::from_static(LANGUAGE_NAMES), offset)
}

/// Noto Sans SC regular, subset to GB2312 and to every character the Chinese catalog writes
/// (`assets/fonts`, SIL OFL 1.1; where it comes from and how to regenerate it is in
/// `assets/fonts/README.md`). A desktop reads the system's Chinese font instead; Android has no
/// path to read, so this one ships and is the `han` entry of the font chain there.
#[cfg(target_os = "android")]
pub(super) const UI_HAN: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-ui.otf");

/// [`UI_HAN`] on the baseline of `reference`, the way [`system_font`] places the system's font.
#[cfg(target_os = "android")]
pub(super) fn bundled_han_font(reference: &[u8]) -> egui::FontData {
    let offset = baseline_offset(UI_HAN, 0, reference).unwrap_or_default();
    shifted(egui::FontData::from_static(UI_HAN), offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");

    #[test]
    fn only_a_language_with_han_characters_asks_for_a_font() {
        assert!(faces(Locale::ENGLISH).is_empty());
        assert!(faces(Locale::PSEUDO).is_empty());
        assert!(system_font(Locale::ENGLISH, INTER).is_none());
    }

    #[test]
    fn simplified_chinese_tries_every_platform_and_each_path_is_absolute() {
        let tried = faces(Locale::from_tag("zh").expect("Chinese is offered"));
        assert!(tried.iter().all(|face| face.path.is_absolute()));
        assert!(
            tried
                .iter()
                .any(|face| face.path.ends_with("Hiragino Sans GB.ttc")),
            "macOS has a font to try"
        );
    }

    const HAN: &[&str] = &["zh-cn", "zh-sg", "cmn", "zh-tw", "zh-hk"];

    #[test]
    fn fontconfig_names_the_file_and_the_face_of_the_first_font_with_the_language() {
        let ranking = "/fonts/DejaVuSans.ttf\t0\ten|es|fr\n\
                       /fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc\t262146\tja|zh-cn|zh-tw\n\
                       /fonts/Other.ttf\t0\tzh-cn\n";
        let face = parse_fontconfig_ranking(ranking, HAN).expect("a font with zh-cn");
        assert_eq!(
            face.path,
            PathBuf::from("/fonts/google-noto-sans-cjk-vf-fonts/NotoSansCJK-VF.ttc")
        );
        // A named instance of a variable font: the face is in the low 16 bits.
        assert_eq!(face.index, 2);
    }

    #[test]
    fn a_font_that_declares_another_chinese_language_serves_when_none_declares_the_first() {
        // Droid Sans Fallback declares `zh-tw` but not `zh-cn`, and ranks below DejaVu Sans.
        let ranking = "/fonts/DejaVuSans.ttf\t0\ten|es\n\
                       /fonts/DroidSansFallbackFull.ttf\t0\tja|zh-tw|cmn\n";
        let face = parse_fontconfig_ranking(ranking, HAN).expect("Droid covers Chinese");
        assert_eq!(face.path, PathBuf::from("/fonts/DroidSansFallbackFull.ttf"));
        assert_eq!(face.index, 0);
    }

    #[test]
    fn a_ranking_with_no_chinese_font_gives_none() {
        assert!(parse_fontconfig_ranking("/fonts/DejaVuSans.ttf\t0\ten|es\n", HAN).is_none());
        assert!(parse_fontconfig_ranking("", HAN).is_none());
        assert!(parse_fontconfig_ranking("/fonts/x.ttf\tnot a number\tzh-cn\n", HAN).is_none());
        assert!(parse_fontconfig_ranking("/fonts/x.ttf\t0\n", HAN).is_none());
    }

    #[test]
    fn the_language_names_font_has_the_tables_its_baseline_is_read_from() {
        assert!(baseline_offset(LANGUAGE_NAMES, 0, INTER).is_some());
    }

    /// The Hiragino collection on a Mac: its half-em line gap puts the characters 0.23 em too high
    /// until they are moved.
    #[cfg(target_os = "macos")]
    #[test]
    fn hiragino_sits_lower_than_its_own_metrics_place_it() {
        let Ok(bytes) = std::fs::read("/System/Library/Fonts/Hiragino Sans GB.ttc") else {
            return;
        };
        let shift = baseline_offset(&bytes, 0, INTER).expect("the collection has face 0");
        assert!((0.2..0.27).contains(&shift), "{shift}");
    }
}
