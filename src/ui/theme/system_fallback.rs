//! Fonts for every other writing system: Arabic, Hebrew, Thai, Tamil, Bengali and the rest.
//!
//! The interface's own fonts cover Latin, Cyrillic, Greek and Devanagari, and Han, kana and Hangul
//! have their own lookup (`han_fallback`). For any other character the operating system knows which
//! installed font draws it (CoreText, DirectWrite, fontconfig), and egui ships that lookup as
//! `egui_system_font_provider`. Nothing is bundled: a machine without a font for a script still
//! shows boxes, which on macOS and Windows does not happen for the scripts they list as languages.
//!
//! The one thing added here is the baseline: a system font has its own line metrics, so it is moved
//! onto Inter's, as every other fallback font is.
//!
//! egui lays text out left to right by runs of one font and has no bidirectional algorithm, so text
//! of a right-to-left script is shaped right within a word, and its words stay in the order typed.

use super::INTER;
use super::baseline::{baseline_offset, shifted};
use eframe::egui;
use egui_system_font_provider::SystemFontProvider;
use std::sync::{Arc, LazyLock};

/// One for the whole run: it lists the installed fonts, on a thread of its own, the first time.
static PROVIDER: LazyLock<Arc<SystemBaseline>> =
    LazyLock::new(|| Arc::new(SystemBaseline(SystemFontProvider::new())));

/// The provider to install after `han_fallback`'s: `Context::set_font_providers`.
pub(super) fn provider() -> Arc<dyn egui::FontProvider> {
    PROVIDER.clone()
}

struct SystemBaseline(SystemFontProvider);

impl egui::FontProvider for SystemBaseline {
    fn font_for(&self, request: &egui::FallbackRequest<'_>) -> Option<egui::FontInsert> {
        let mut found = self.0.font_for(request)?;
        let offset = baseline_offset(found.data.bytes(), found.data.index, INTER);
        found.data = shifted(found.data, offset.unwrap_or_default());
        Some(found)
    }
}

/// On a Mac, which ships a font for each of the scripts tried.
#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_context_draws_other_scripts_only_with_the_system_s_fonts() {
        let draws = |text: &str, with_provider: bool| {
            let ctx = egui::Context::default();
            super::super::install_fonts(&ctx);
            if !with_provider {
                ctx.set_font_providers(Vec::new());
            }
            let mut output = ctx.run_ui(Default::default(), |_| {});
            output.textures_delta.clear();
            let font = egui::FontId::proportional(14.0);
            ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, text))
        };
        for text in ["السعر", "قیمت", "מחיר", "ราคา", "விலை", "দাম"]
        {
            assert!(!draws(text, false), "{text} without the provider");
            assert!(draws(text, true), "{text} with the provider");
        }
    }
}
