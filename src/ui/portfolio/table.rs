//! The pieces the portfolio tables share: gain and loss colours, the asset icon, the count line
//! and the empty state. Painting only; the sorting and filtering rules live next to each table so
//! they can be tested.

use crate::model::portfolio::PortfolioAsset;
use crate::model::portfolio::format::Tone;
use crate::ui::{kit, theme};
use degenview_market_core::DataSource;
use degenview_market_core::market::emblem;
use eframe::egui::{self, Color32, RichText, Sense, Vec2};

pub fn tone_color(tone: Tone) -> Color32 {
    match tone {
        Tone::Gain => theme::UP,
        Tone::Loss => theme::DOWN,
    }
}

/// `Some(color)` for a gain or loss; `None` leaves the text its normal colour.
pub fn tone_option(tone: Option<Tone>) -> Option<Color32> {
    tone.map(tone_color)
}

/// The Swift ticker slot: a cached logo when available, otherwise a stable two-letter monogram.
pub fn asset_icon(ui: &mut egui::Ui, asset: &PortfolioAsset, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_asset_icon(ui, rect, asset);
}

/// `asset_icon` into a rect the caller has already placed. The artwork is looked up by the
/// asset's own market id (a CoinGecko coin id, a DEX pair address, a Binance pair) with its
/// ticker as the base symbol, like Swift's `iconURL(ticker: marketSymbol, baseSymbol:)`.
pub fn paint_asset_icon(ui: &egui::Ui, rect: egui::Rect, asset: &PortfolioAsset) {
    let ticker = asset.display_ticker();
    let looked_up =
        !asset.source.is_prediction_market() && asset.source != DataSource::CoinMarketCap;
    if looked_up {
        let market = asset.market_symbol();
        if kit::cached_logo(
            ui,
            rect,
            asset.source,
            market,
            Some(&ticker),
            Color32::WHITE,
        ) {
            // A hairline keeps a dark logo (XRP) visible against a dark card. An emblem is
            // not one disc, so it takes none.
            if emblem::of(asset.source, market).is_none() {
                ui.painter().circle_stroke(
                    rect.center(),
                    rect.width() / 2.0 - 0.5,
                    egui::Stroke::new(1.0, theme::ink(34)),
                );
            }
            return;
        }
    }
    kit::monogram_with(ui, rect, &ticker, 0.42, None);
}

/// A centred empty state inside the table area.
pub fn empty_state(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.add_space(50.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).strong().size(15.0));
        ui.add_space(4.0);
        ui.label(RichText::new(detail).weak());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_map_to_the_gain_and_loss_colours() {
        assert_eq!(tone_option(Some(Tone::Gain)), Some(theme::UP));
        assert_eq!(tone_option(Some(Tone::Loss)), Some(theme::DOWN));
        assert_eq!(tone_option(None), None);
    }
}
