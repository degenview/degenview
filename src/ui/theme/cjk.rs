//! The fonts that draw Han characters.
//!
//! egui draws from the fonts it is given and neither Inter nor egui's own fonts have a Han, kana or
//! Hangul character. Three things need one, whatever the others do:
//!
//! * A Chinese interface. Its font is a file of the system, never bundled (a font with the
//!   characters a catalog needs is megabytes), and is read only when the language in use needs it:
//!   the files are 20 MB and more.
//! * The language picker, which lists every language by its own name in every language. A bundled
//!   subset holding just the Han characters of those names serves it ([`language_names_font`]).
//! * Text a person or a provider wrote, in any interface language: a watchlist or script name, a
//!   label, a Japanese or Korean market. That is `han_fallback`, which asks for a face here only
//!   when a character shows up that nothing has.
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
#[derive(Clone)]
pub(super) struct Face {
    pub(super) path: PathBuf,
    pub(super) index: u32,
}

/// The regional form of Han characters a face draws. One character is shaped differently in each,
/// and a language names the form it wants, not only a file.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Region {
    /// Mainland China, Singapore: Chinese's default script in CLDR.
    Simplified,
    /// Taiwan, Hong Kong, Macau.
    Traditional,
    Japanese,
    Korean,
}

impl Region {
    /// Every region, as the order the fonts of one that has none are looked for in.
    pub(super) const ALL: [Region; 4] = [
        Region::Simplified,
        Region::Traditional,
        Region::Japanese,
        Region::Korean,
    ];
}

/// The faces macOS ships for each region, a file and the face in it. Hiragino Sans GB covers kana
/// too; only Apple SD Gothic Neo has Hangul.
const MACOS: [(Region, &[(&str, u32)]); 4] = [
    (
        Region::Simplified,
        &[
            ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
            ("/System/Library/Fonts/STHeiti Light.ttc", 0),
        ],
    ),
    // `STHeiti Light.ttc` holds Heiti TC at 0 and Heiti SC at 1.
    (
        Region::Traditional,
        &[("/System/Library/Fonts/STHeiti Light.ttc", 0)],
    ),
    (
        Region::Japanese,
        &[
            ("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0),
            ("/System/Library/Fonts/ヒラギノ丸ゴ ProN W4.ttc", 0),
        ],
    ),
    (
        Region::Korean,
        &[
            ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
            ("/System/Library/Fonts/Supplemental/AppleGothic.ttf", 0),
        ],
    ),
];

/// Arial Unicode, which macOS ships and which draws Han, kana and Hangul alike: the last resort of
/// every region, in the glyph forms of none in particular.
const MACOS_UNIVERSAL: (&str, u32) = ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0);

/// The faces Windows ships, in the system's font folder: Microsoft YaHei and the older Simplified
/// ones, JhengHei and MingLiU, Yu Gothic, Meiryo and MS Gothic, Malgun Gothic and Gulim.
const WINDOWS: [(Region, &[(&str, u32)]); 4] = [
    (
        Region::Simplified,
        &[("msyh.ttc", 0), ("simsun.ttc", 0), ("simhei.ttf", 0)],
    ),
    (Region::Traditional, &[("msjh.ttc", 0), ("mingliu.ttc", 0)]),
    (
        Region::Japanese,
        &[("YuGothR.ttc", 0), ("meiryo.ttc", 0), ("msgothic.ttc", 0)],
    ),
    (Region::Korean, &[("malgun.ttf", 0), ("gulim.ttc", 0)]),
];

/// The languages fontconfig is asked for, per region. Simplified takes the other Chinese ones as a
/// second choice: a machine with only Droid Sans Fallback declares `zh-tw` and not `zh-cn`.
fn fontconfig_languages(region: Region) -> &'static [&'static str] {
    match region {
        Region::Simplified => &["zh-cn", "zh-sg", "cmn", "zh-tw", "zh-hk"],
        Region::Traditional => &["zh-tw", "zh-hk", "zh-mo"],
        Region::Japanese => &["ja"],
        Region::Korean => &["ko"],
    }
}

/// The faces that draw `region`, best first: fontconfig's pick on Linux, then the ones macOS and
/// Windows ship (every platform's list is tried; the files that are not there are skipped when read).
pub(super) fn faces_for(region: Region) -> Vec<Face> {
    let table = |all: &'static [(Region, &[(&str, u32)])]| {
        all.iter()
            .find(|(candidate, _)| *candidate == region)
            .map_or(&[][..], |(_, faces)| *faces)
    };
    let macos = table(&MACOS)
        .iter()
        .copied()
        .chain(Some(MACOS_UNIVERSAL))
        .map(|(path, index)| Face {
            path: PathBuf::from(path),
            index,
        });
    let windows = std::env::var_os("WINDIR")
        .map(|root| PathBuf::from(root).join("Fonts"))
        .into_iter()
        .flat_map(|folder| {
            table(&WINDOWS).iter().map(move |(name, index)| Face {
                path: folder.join(name),
                index: *index,
            })
        });
    fontconfig(fontconfig_languages(region))
        .into_iter()
        .chain(macos)
        .chain(windows)
        .collect()
}

/// The faces `locale` can be drawn with, best first. Empty for a language Inter covers.
fn faces(locale: Locale) -> Vec<Face> {
    match locale.tag() {
        "zh" => faces_for(Region::Simplified),
        "zh-Hant" => faces_for(Region::Traditional),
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
        let bytes = std::sync::Arc::new(std::fs::read(&face.path).ok()?);
        font_data(bytes, face.index, reference)
    })
}

/// The face at `index` of the font file `bytes`, moved onto the baseline of `reference`.
pub(super) fn font_data(
    bytes: std::sync::Arc<Vec<u8>>,
    index: u32,
    reference: &[u8],
) -> Option<egui::FontData> {
    let offset = baseline_offset(&bytes, index, reference)?;
    Some(shifted(egui::FontData::from_blob(bytes, index), offset))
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
