//! A data source's logo, the same artwork the Swift app ships in its asset catalog, bundled into
//! the binary so it draws without a network round trip.

use degenview_market_core::DataSource;
use eframe::egui::{self, Color32, ImageSource, Rect, Shape, Ui, Vec2};

fn source(source: DataSource) -> ImageSource<'static> {
    match source {
        DataSource::Binance => egui::include_image!("../../../assets/source_logos/binance.svg"),
        DataSource::Coinbase => egui::include_image!("../../../assets/source_logos/coinbase.svg"),
        DataSource::Okx => egui::include_image!("../../../assets/source_logos/okx.svg"),
        DataSource::Kraken => egui::include_image!("../../../assets/source_logos/kraken.svg"),
        DataSource::Bybit => egui::include_image!("../../../assets/source_logos/bybit.svg"),
        DataSource::Bitget => egui::include_image!("../../../assets/source_logos/bitget.svg"),
        DataSource::KuCoin => egui::include_image!("../../../assets/source_logos/kucoin.svg"),
        DataSource::BingX => egui::include_image!("../../../assets/source_logos/bingx.svg"),
        DataSource::Gate => egui::include_image!("../../../assets/source_logos/gateio.svg"),
        DataSource::Mexc => egui::include_image!("../../../assets/source_logos/mexc.svg"),
        DataSource::Bitvavo => egui::include_image!("../../../assets/source_logos/bitvavo.svg"),
        DataSource::Bitstamp => egui::include_image!("../../../assets/source_logos/bitstamp.svg"),
        DataSource::Bitpanda => egui::include_image!("../../../assets/source_logos/bitpanda.svg"),
        DataSource::Robinhood => {
            egui::include_image!("../../../assets/source_logos/robinhood.svg")
        }
        DataSource::Hyperliquid => {
            egui::include_image!("../../../assets/source_logos/hyperliquid.svg")
        }
        DataSource::CoinGecko => egui::include_image!("../../../assets/source_logos/coingecko.png"),
        DataSource::DexScreener => {
            egui::include_image!("../../../assets/source_logos/dexscreener.png")
        }
        DataSource::Alpaca => egui::include_image!("../../../assets/source_logos/alpaca.png"),
        DataSource::Yahoo => egui::include_image!("../../../assets/source_logos/yahoo.svg"),
        DataSource::Ibkr => egui::include_image!("../../../assets/source_logos/ibkr.svg"),
        DataSource::Oanda => egui::include_image!("../../../assets/source_logos/oanda.svg"),
        DataSource::Tiingo => egui::include_image!("../../../assets/source_logos/tiingo.svg"),
        DataSource::TwelveData => {
            egui::include_image!("../../../assets/source_logos/twelvedata.svg")
        }
        DataSource::Tonghuashun => {
            egui::include_image!("../../../assets/source_logos/tonghuashun.png")
        }
        DataSource::DxFeed => egui::include_image!("../../../assets/source_logos/dxfeed.svg"),
        DataSource::Biquote => egui::include_image!("../../../assets/source_logos/biquote.svg"),
        DataSource::MetaTrader => {
            egui::include_image!("../../../assets/source_logos/metatrader.svg")
        }
        DataSource::Deriv => egui::include_image!("../../../assets/source_logos/deriv.svg"),
        DataSource::Vci => egui::include_image!("../../../assets/source_logos/vci.svg"),
        DataSource::Moex => egui::include_image!("../../../assets/source_logos/moex.svg"),
        // Crypto market caps are CoinMarketCap's website data.
        DataSource::CryptoCap => {
            egui::include_image!("../../../assets/source_logos/coinmarketcap.svg")
        }
        // No provider's: the app's own mark.
        DataSource::Formula => egui::include_image!("../../../assets/source_logos/formula.svg"),
        DataSource::Polymarket => {
            egui::include_image!("../../../assets/source_logos/polymarket.png")
        }
        DataSource::Kalshi => egui::include_image!("../../../assets/source_logos/kalshi.png"),
        DataSource::CoinMarketCap => {
            egui::include_image!("../../../assets/source_logos/coinmarketcap.svg")
        }
        DataSource::Custom => egui::include_image!("../../../assets/source_logos/custom.svg"),
    }
}

/// Whether the artwork is a disc, not a rounded square. A disc is clipped and ringed as a circle:
/// the 22% corner of a square logo would cut a disc's edge and leave the ring's corners showing
/// around it.
pub fn is_round(data_source: DataSource) -> bool {
    matches!(
        data_source,
        DataSource::Binance | DataSource::Coinbase | DataSource::CoinMarketCap
    )
}

/// How far the logo's corners are rounded on a `size` side: half of it for a disc, else the Swift
/// `SourceLogoView`'s 22%.
fn corner_radius(data_source: DataSource, size: f32) -> f32 {
    if is_round(data_source) {
        size / 2.0
    } else {
        size * 0.22
    }
}

/// The logo as an image.
pub fn image(data_source: DataSource, size: f32) -> egui::Image<'static> {
    egui::Image::new(source(data_source))
        .fit_to_exact_size(Vec2::splat(size))
        .corner_radius(corner_radius(data_source, size))
}

/// The ring that sets a logo off from what is behind it: `fill`, one point wider than the logo's
/// `rect` on every side, in the logo's own shape.
pub fn ring(data_source: DataSource, rect: Rect, fill: Color32) -> Shape {
    let rect = rect.expand(1.0);
    if is_round(data_source) {
        Shape::circle_filled(rect.center(), rect.width() / 2.0, fill)
    } else {
        Shape::rect_filled(rect, rect.width() * 0.3, fill)
    }
}

/// Paints the logo into `rect`.
pub fn paint(ui: &Ui, data_source: DataSource, rect: Rect) {
    image(data_source, rect.width().min(rect.height())).paint_at(ui, rect);
}

/// Allocates a `size` square and draws the logo in it.
pub fn show(ui: &mut Ui, data_source: DataSource, size: f32) -> egui::Response {
    ui.add(image(data_source, size))
        .on_hover_text(data_source.display_name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;
    use eframe::egui::{pos2, vec2};

    #[test]
    fn a_disc_logo_is_ringed_and_clipped_as_a_circle() {
        let rect = Rect::from_min_size(pos2(4.0, 4.0), vec2(20.0, 20.0));
        for source in [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::CoinMarketCap,
        ] {
            assert!(is_round(source), "{source:?}");
            assert_eq!(corner_radius(source, 20.0), 10.0, "{source:?}");
            let Shape::Circle(ring) = ring(source, rect, Color32::BLACK) else {
                panic!("{source:?}: a disc is ringed with a circle");
            };
            assert_eq!(ring.center, rect.center());
            assert_eq!(ring.radius, 11.0);
        }
    }

    #[test]
    fn a_square_logo_keeps_its_rounded_corner_and_ring() {
        let rect = Rect::from_min_size(pos2(4.0, 4.0), vec2(20.0, 20.0));
        for source in [DataSource::Kraken, DataSource::Okx, DataSource::Alpaca] {
            assert!(!is_round(source), "{source:?}");
            assert!(
                (corner_radius(source, 20.0) - 4.4).abs() < 1e-4,
                "{source:?}"
            );
            assert!(matches!(ring(source, rect, Color32::BLACK), Shape::Rect(_)));
        }
    }
    #[test]
    #[ignore = "writes pictures to DEGENVIEW_GALLERY_DIR"]
    fn source_logo_gallery() {
        let sources = [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::Okx,
            DataSource::Kraken,
            DataSource::Bybit,
            DataSource::Gate,
            DataSource::Mexc,
            DataSource::Bitvavo,
            DataSource::CoinGecko,
            DataSource::DexScreener,
            DataSource::Alpaca,
            DataSource::Yahoo,
            DataSource::Ibkr,
            DataSource::Oanda,
            DataSource::Polymarket,
            DataSource::Kalshi,
            DataSource::CoinMarketCap,
            DataSource::TwelveData,
            DataSource::DxFeed,
        ];
        let mut screen = Screen::new(vec2(944.0, 280.0));
        egui_extras::install_image_loaders(&screen.ctx);
        let mut last = None;
        for _ in 0..4 {
            last = Some(screen.run(Vec::new(), |ui| {
                ui.painter()
                    .rect_filled(ui.max_rect(), 0.0, crate::ui::kit::window());
                for (i, source) in sources.into_iter().enumerate() {
                    let x = 12.0 + i as f32 * 48.0;
                    paint(
                        ui,
                        source,
                        Rect::from_min_size(pos2(x, 10.0), vec2(40.0, 40.0)),
                    );
                    let icon = Rect::from_min_size(pos2(x, 70.0), vec2(36.0, 36.0));
                    crate::ui::kit::monogram_with(ui, icon, "BTC", 0.4, None);
                    crate::ui::kit::source_badge(ui, icon, source);
                    let icon = Rect::from_min_size(pos2(x, 140.0), vec2(22.0, 22.0));
                    crate::ui::kit::monogram_with(ui, icon, "BTC", 0.4, None);
                    crate::ui::kit::source_badge(ui, icon, source);
                }
            }));
        }
        screen.save("source-logos", last.expect("a frame"));
    }
}
