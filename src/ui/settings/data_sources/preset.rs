//! The parts the sheets of the presets (dxFeed, Twelve Data) draw alike.

use crate::i18n::tr;
use crate::model::custom::PresetMarket;
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::theme;
use eframe::egui;

fn market_label(market: PresetMarket) -> &'static str {
    match market {
        PresetMarket::UsStocks => tr!("US stocks"),
        PresetMarket::Forex => tr!("Forex"),
        PresetMarket::Futures => tr!("Futures"),
        PresetMarket::AroundTheClock => tr!("Around the clock"),
    }
}

/// A paragraph of explanation, in the secondary colour.
pub(super) fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

/// The name of the control under it.
pub(super) fn caption(ui: &mut egui::Ui, text: &str) {
    ui.label(kit::text(
        text,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_primary(),
    ));
}

/// The menu that picks what the symbols trade like.
pub(super) fn market_picker(ui: &mut egui::Ui, market: &mut PresetMarket) {
    let labels: Vec<String> = PresetMarket::ALL
        .iter()
        .map(|market| market_label(*market).to_owned())
        .collect();
    let at = PresetMarket::ALL
        .iter()
        .position(|held| held == market)
        .unwrap_or_default();
    if let Some(picked) = kit::menu_picker_fitted(ui, 160.0, &labels, at, true) {
        *market = PresetMarket::ALL[picked];
    }
}
