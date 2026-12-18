//! The built-in fonts: that the file is the one the licence notes describe, that the licence texts and
//! READMEs that the SIL OFL requires to travel with it are there and say the right things, that they are
//! shipped in every kind of download, and that the font draws as the editor needs.

use crate::i18n::Locale;
use crate::model::editor_theme::{BUNDLED_FONT, SYSTEM_FONT};
use crate::ui::editor_appearance::{EDITOR_FAMILY, EditorFont};
use crate::ui::theme;
use eframe::egui;
use sha2::{Digest, Sha256};

const FONT: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMonoNL-Regular.ttf");
const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter-Regular.ttf");
const NOTO: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSymbols2-subset.ttf");
const NOTO_SC: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-language-names.otf");
// Shipped in every build, so the hash test can check it on the desktop too, not only on Android.
const NOTO_SC_UI: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-ui.otf");
const NOTO_SC_LICENCE: &str = include_str!("../../../assets/fonts/OFL-NotoSansSC.txt");
const DEVANAGARI: &[u8] = include_bytes!("../../../assets/fonts/NotoSansDevanagari-Regular.ttf");
const DEVANAGARI_LICENCE: &str = include_str!("../../../assets/fonts/OFL-NotoSansDevanagari.txt");
const JETBRAINS_LICENCE: &str = include_str!("../../../assets/fonts/OFL-JetBrainsMono.txt");
const INTER_LICENCE: &str = include_str!("../../../assets/fonts/OFL-Inter.txt");
const NOTO_LICENCE: &str = include_str!("../../../assets/fonts/OFL-NotoSansSymbols2.txt");
const FONTS_README: &str = include_str!("../../../assets/fonts/README.md");
const ROOT_README: &str = include_str!("../../../README.md");
const LICENSING: &str = include_str!("../../../docs/licensing.md");
const BUNDLE_SCRIPT: &str = include_str!("../../../tools/bundle.sh");
const FLATPAK: &str = include_str!("../../../packaging/flatpak/es.nico.degenview.yml");
const RELEASE: &str = include_str!("../../../.github/workflows/release.yml");

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn the_font_is_the_file_the_readme_describes() {
    let line = FONTS_README
        .lines()
        .find(|line| line.starts_with("sha256 "))
        .expect("the README states the file's hash");
    assert!(line.contains("JetBrainsMonoNL-Regular.ttf"), "{line}");
    assert!(
        line.contains(&sha256(FONT)),
        "the committed font is not the one the README hashes: {} vs {line}",
        sha256(FONT)
    );
    assert!(FONTS_README.contains("208,576 bytes"));
    assert_eq!(FONT.len(), 208_576);
    // A TrueType font, and not one with a layout (GSUB) table: no ligatures to switch.
    assert_eq!(&FONT[..4], &[0, 1, 0, 0]);
    assert!(
        !FONT.windows(4).any(|tag| tag == b"GSUB"),
        "this is the NL build: it has no substitution table"
    );
}

#[test]
fn the_ui_font_is_the_file_the_readme_describes() {
    let line = FONTS_README
        .lines()
        .find(|line| line.starts_with("sha256 ") && line.contains("Inter-Regular.ttf"))
        .expect("the README states Inter's hash");
    assert!(line.contains(&sha256(INTER)), "{} vs {line}", sha256(INTER));
    assert!(FONTS_README.contains("411,640 bytes"));
    assert_eq!(INTER.len(), 411_640);
    assert_eq!(&INTER[..4], &[0, 1, 0, 0], "a static TrueType font");
}

#[test]
fn the_language_names_font_is_the_file_the_readme_describes() {
    let line = FONTS_README
        .lines()
        .find(|line| line.starts_with("sha256 ") && line.contains("NotoSansSC-language-names.otf"))
        .expect("the README states the subset's hash");
    assert!(
        line.contains(&sha256(NOTO_SC)),
        "{} vs {line}",
        sha256(NOTO_SC)
    );
    assert!(FONTS_README.contains("4,752 bytes"));
    assert_eq!(NOTO_SC.len(), 4_752);
}

/// The Android UI font is the file the README describes. Its glyph coverage is checked by
/// `--text-file` when it is generated: a subset that lost a character the catalog writes shows that
/// message as tofu on a phone. The file ships in every build, so check its hash here on the desktop
/// too — a corrupted subset should fail the normal test suite, not only an Android test run.
#[test]
fn the_android_ui_font_is_the_file_the_readme_describes() {
    let line = FONTS_README
        .lines()
        .find(|line| line.starts_with("sha256 ") && line.contains("NotoSansSC-ui.otf"))
        .expect("the README states the UI subset's hash");
    assert!(
        line.contains(&sha256(NOTO_SC_UI)),
        "{} vs {line}",
        sha256(NOTO_SC_UI)
    );
    assert_eq!(NOTO_SC_UI.len(), 1_569_580);
}

#[test]
fn the_devanagari_font_is_the_file_the_readme_describes() {
    let line = FONTS_README
        .lines()
        .find(|line| line.starts_with("sha256 ") && line.contains("NotoSansDevanagari"))
        .expect("the README states the file's hash");
    assert!(
        line.contains(&sha256(DEVANAGARI)),
        "{} vs {line}",
        sha256(DEVANAGARI)
    );
    assert!(FONTS_README.contains("184,228 bytes"));
    assert_eq!(DEVANAGARI.len(), 184_228);
}

#[test]
fn the_licence_texts_are_the_ofl_with_the_right_copyright() {
    for (text, holder) in [
        (
            JETBRAINS_LICENCE,
            "Copyright 2020 The JetBrains Mono Project Authors",
        ),
        (NOTO_LICENCE, "Copyright 2022 The Noto Project Authors"),
        (NOTO_SC_LICENCE, "Copyright 2014-2021 Adobe"),
        (
            DEVANAGARI_LICENCE,
            "Copyright 2022 The Noto Project Authors",
        ),
        (
            INTER_LICENCE,
            "Copyright (c) 2016 The Inter Project Authors",
        ),
    ] {
        let first = text.lines().next().unwrap();
        assert!(first.starts_with(holder), "{first}");
        assert!(
            !first.contains("Reserved Font Name"),
            "the READMEs say there is none: {first}"
        );
        // Upstreams wrap their preamble differently, so the sentence is read across lines.
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains("SIL Open Font License, Version 1.1"));
        assert!(text.contains("SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007"));
        assert!(
            text.contains("PERMISSION & CONDITIONS") || text.contains("PERMISSION AND CONDITIONS")
        );
        assert!(text.contains("DISCLAIMER"));
    }
    assert!(JETBRAINS_LICENCE.contains("https://github.com/JetBrains/JetBrainsMono"));
}

#[test]
fn the_readmes_name_the_fonts_their_licence_and_their_files() {
    for readme in [FONTS_README, LICENSING] {
        for needed in [
            "JetBrains Mono",
            "Noto Sans Symbols 2",
            "Inter",
            "SIL Open Font License",
            "OFL-JetBrainsMono.txt",
            "OFL-NotoSansSymbols2.txt",
            "OFL-Inter.txt",
            "Noto Sans SC",
            "OFL-NotoSansSC.txt",
            "Noto Sans Devanagari",
            "OFL-NotoSansDevanagari.txt",
            "The Inter Project Authors",
            "The JetBrains Mono Project Authors",
            "The Noto Project Authors",
        ] {
            assert!(readme.contains(needed), "a README does not say {needed:?}");
        }
    }
    for needed in [
        "2.304",
        "NL",
        "ligatures",
        "unmodified",
        "Reserved Font Name",
    ] {
        assert!(FONTS_README.contains(needed), "fonts README: {needed:?}");
    }
    // And the licence stays GPL for the program itself, with the fonts' notes one link away.
    assert!(ROOT_README.contains("GPL-3.0-only"));
    assert!(ROOT_README.contains("docs/licensing.md"));
    assert!(LICENSING.contains("GPL-3.0-only"));
}

#[test]
fn every_file_the_readmes_point_at_exists() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in [
        "assets/fonts/JetBrainsMonoNL-Regular.ttf",
        "assets/fonts/NotoSansSymbols2-subset.ttf",
        "assets/fonts/Inter-Regular.ttf",
        "assets/fonts/NotoSansSC-language-names.otf",
        "assets/fonts/OFL-NotoSansSC.txt",
        "assets/fonts/NotoSansDevanagari-Regular.ttf",
        "assets/fonts/OFL-NotoSansDevanagari.txt",
        "assets/fonts/OFL-Inter.txt",
        "assets/fonts/OFL-JetBrainsMono.txt",
        "assets/fonts/OFL-NotoSansSymbols2.txt",
        "assets/fonts/README.md",
        "docs/licensing.md",
    ] {
        assert!(root.join(file).is_file(), "{file}");
    }
    assert!(
        !root.join("assets/fonts/OFL.txt").exists(),
        "renamed, not duplicated"
    );
    assert!(NOTO.len() > 50_000);
}

#[test]
fn the_licence_texts_ship_with_every_kind_of_download() {
    for (what, text) in [
        ("the macOS bundle script", BUNDLE_SCRIPT),
        ("the Flatpak manifest", FLATPAK),
        ("the release workflow", RELEASE),
    ] {
        assert!(
            text.contains("OFL-JetBrainsMono.txt"),
            "{what}: JetBrains Mono's licence"
        );
        assert!(
            text.contains("OFL-NotoSansSymbols2.txt"),
            "{what}: Noto's licence"
        );
        assert!(text.contains("OFL-Inter.txt"), "{what}: Inter's licence");
        assert!(
            text.contains("OFL-NotoSansSC.txt"),
            "{what}: Noto Sans SC's licence"
        );
        assert!(
            text.contains("OFL-NotoSansDevanagari.txt"),
            "{what}: Noto Sans Devanagari's licence"
        );
    }
    assert!(BUNDLE_SCRIPT.contains("Contents/Resources/Licenses"));
    assert!(FLATPAK.contains("/app/share/licenses/es.nico.degenview"));
    // Linux and Windows archives both.
    assert_eq!(RELEASE.matches("OFL-JetBrainsMono.txt").count(), 2);
    assert_eq!(RELEASE.matches("OFL-Inter.txt").count(), 2);
    assert_eq!(RELEASE.matches("OFL-NotoSansSC.txt").count(), 2);
    assert_eq!(RELEASE.matches("OFL-NotoSansDevanagari.txt").count(), 2);
}

#[test]
fn the_ui_text_is_set_in_inter_on_every_platform() {
    let ctx = context();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let inter = egui::FontId::new(40.0, egui::FontFamily::Proportional);
        let (a, i) = ui.fonts_mut(|f| (f.glyph_width(&inter, 'a'), f.glyph_width(&inter, 'i')));
        // Proportional: 'i' is far narrower than 'a'; Inter's 'a' is ~0.55 em.
        assert!(i < a * 0.6, "{i} vs {a}");
        assert!(
            (a / 40.0 - 0.55).abs() < 0.05,
            "Inter's 'a' is 0.55 em: {}",
            a / 40.0
        );
    })
    .textures_delta
    .clear();
}

/// A context with the app's fonts, and one frame run so that they exist.
fn context() -> egui::Context {
    let ctx = egui::Context::default();
    theme::install_offscreen(&ctx);
    ctx.run_ui(egui::RawInput::default(), |_| {})
        .textures_delta
        .clear();
    ctx
}

#[test]
fn the_default_editor_font_is_the_bundled_one_in_a_fresh_context() {
    let ctx = context();
    let font = EditorFont::default().code(&ctx);
    assert_eq!(
        font.family,
        egui::FontFamily::Name(EDITOR_FAMILY.into()),
        "the editor draws in its own family, which holds JetBrains Mono"
    );
    assert_eq!(BUNDLED_FONT, "JetBrains Mono");
    assert_ne!(SYSTEM_FONT, BUNDLED_FONT);
}

#[test]
fn the_bundled_font_is_monospaced_and_draws_no_ligatures() {
    let ctx = context();
    let size = 20.0;
    let font = EditorFont::default().at(&ctx, size);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let advance = |c: char| ui.fonts_mut(|fonts| fonts.glyph_width(&font, c));
        let widths: Vec<f32> = ['i', 'W', '0', ' ', 'm', '.', '=', '>']
            .map(advance)
            .to_vec();
        for width in &widths {
            assert!(
                (width - widths[0]).abs() < 0.01,
                "every character has one width: {widths:?}"
            );
        }
        // JetBrains Mono is 600 units per 1000: 12 points at 20.
        assert!((widths[0] - 12.0).abs() < 0.2, "{widths:?}");
        // "=>" is two characters wide: nothing substituted a ligature glyph for them.
        let job = egui::text::LayoutJob::simple_singleline(
            "=> == != <= >= ->".to_owned(),
            font.clone(),
            egui::Color32::WHITE,
        );
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let count = "=> == != <= >= ->".chars().count() as f32;
        assert!(
            (galley.size().x - count * widths[0]).abs() < 0.5,
            "{} vs {}",
            galley.size().x,
            count * widths[0]
        );
    })
    .textures_delta
    .clear();
}

#[test]
fn what_the_bundled_font_lacks_falls_back_to_the_rest_of_the_chain() {
    let ctx = context();
    let font = EditorFont::default().at(&ctx, 14.0);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        // These draw (from this font or from one later in the chain), never as tofu squares.
        let tofu = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '\u{10FFFF}'));
        for symbol in ['▲', '★', '✔', '⚠'] {
            let width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, symbol));
            assert!(width > 0.0 && (width - tofu).abs() > 0.01, "{symbol} draws");
        }
    })
    .textures_delta
    .clear();
}

/// Devanagari is only right shaped: the vowel sign I is written after its consonant and drawn
/// before it, and a virama joins two consonants into one form.
#[test]
fn devanagari_is_shaped_not_set_letter_by_letter() {
    let ctx = context();
    let font = egui::FontId::new(40.0, egui::FontFamily::Proportional);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let layout = |text: &str| {
            ui.fonts_mut(|fonts| {
                fonts.layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE)
            })
        };
        // "कि" is क then ि: the sign's glyph (drawn first) takes the left side.
        let ki = layout("कि");
        let glyphs = &ki.rows[0].row.glyphs;
        let sign_first = glyphs[0].uv_rect.size.x > 0.0 && glyphs[0].pos.x < glyphs[1].pos.x;
        assert!(sign_first, "{glyphs:?}");
        assert!(
            glyphs[0].advance_width < layout("क").size().x * 0.8,
            "the first glyph is the narrow vowel sign, not the consonant: {glyphs:?}"
        );
        // "क्ष" is one conjunct, narrower than its two consonants side by side.
        assert!(layout("क्ष").size().x < layout("कष").size().x * 0.85);
    })
    .textures_delta
    .clear();
}

/// The language picker lists every language by its own name, in an English interface too, which
/// reads no Chinese font from the system. A new language whose name fails here needs its characters
/// added to the bundled subset (`assets/fonts/README.md`).
#[test]
fn every_language_s_own_name_draws_whatever_the_interface_language() {
    let ctx = context();
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        for locale in Locale::all() {
            let name = locale.native_name();
            assert!(theme::covers(&ctx, &family, name), "{name} in {family:?}");
        }
    }
}

/// At 1x egui's grid-fitting makes Inter a pixel taller (and heavier) than the font draws, which
/// reads as stretched text next to a 2x screen.
#[test]
fn the_ui_font_is_not_hinted() {
    assert_eq!(theme::bundled_ui_font().tweak.hinting, Some(false));
}
