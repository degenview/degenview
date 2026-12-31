//! Market artwork: a coin, company or prediction-market picture in a circle.

use crate::ui::kit::{self, BOLD};
use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::grammar::biquote::Class;
use eframe::egui::{self, Color32, CornerRadius, Rect, Ui};

/// A coin, company or market logo in a circle; a hue-seeded monogram until (or unless) the
/// shared icon cache resolves one.
pub(in crate::ui) fn ticker_icon(
    ui: &Ui,
    rect: Rect,
    symbol: &str,
    source: DataSource,
    market: &str,
) {
    let lookup = supports_ticker_icon_lookup(source);
    if lookup && kit::cached_logo(ui, rect, source, market, Some(symbol), Color32::WHITE) {
        return;
    }
    monogram(ui, rect, symbol);
}

/// Whether the icon cache is asked about this source's markets. Every source is named, so a new
/// one cannot be left out unnoticed.
fn supports_ticker_icon_lookup(source: DataSource) -> bool {
    match source {
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Pionex
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::Hyperliquid
        | DataSource::CoinGecko
        | DataSource::DexScreener
        | DataSource::Alpaca
        | DataSource::Yahoo
        | DataSource::Ibkr
        | DataSource::Vci
        | DataSource::Moex
        // Pairs, metals and indices are drawn as emblems; their coins have artwork, and so do
        // biquote's and Twelve Data's shares.
        | DataSource::Biquote
        | DataSource::TwelveData
        | DataSource::DxFeed
        | DataSource::MetaTrader
        | DataSource::CryptoCap
        // Emblems put together from its code.
        | DataSource::Deriv
        | DataSource::Oanda
        | DataSource::Tiingo => true,
        // A prediction market brings its own artwork, a formula trades no one asset, and a name of
        // the user's own is no ticker to look up, and must not be sent to an icon service.
        DataSource::Polymarket
        | DataSource::Kalshi
        | DataSource::CoinMarketCap
        | DataSource::Formula
        | DataSource::Custom => false,
    }
}

/// A hue-seeded circle with the symbol's first two letters, a touch larger than the kit's.
fn monogram(ui: &Ui, rect: Rect, symbol: &str) {
    kit::monogram_with(ui, rect, symbol, 0.42, Some(BOLD));
}

/// A prediction market's own artwork in a circle, a monogram until (or unless) it loads.
pub(in crate::ui) fn prediction_icon(ui: &Ui, rect: Rect, symbol: &str, url: Option<&str>) {
    if let Some(url) = url {
        let image = egui::Image::new(url.to_owned())
            .fit_to_exact_size(rect.size())
            .corner_radius(CornerRadius::same((rect.width() / 2.0) as u8))
            .show_loading_spinner(false);
        if image
            .load_for_size(ui.ctx(), rect.size())
            .is_ok_and(|poll| poll.is_ready())
        {
            image.paint_at(ui, rect);
            return;
        }
    }
    monogram(ui, rect, symbol);
}

/// A result's artwork. Crypto pairs share one lookup per base asset, keyed as its Binance USDT
/// market, so ETH/BTC and ETH/EUR draw the same logo as ETH/USDT without a request each.
pub(crate) fn result_icon(ui: &Ui, rect: Rect, result: &SearchResult) {
    if result.source.is_prediction_market() {
        let artwork = result
            .event
            .as_ref()
            .and_then(|event| event.image_url.as_deref());
        prediction_icon(ui, rect, &result.symbol, artwork);
        return;
    }
    let base = base_symbol(result);
    if shares_a_coins_artwork(result.source, &result.full_symbol) {
        let coin = result
            .source
            .multiple_of(&result.full_symbol)
            .unwrap_or_else(|| base.clone());
        ticker_icon(ui, rect, &base, DataSource::Binance, &format!("{coin}USDT"));
    } else {
        ticker_icon(ui, rect, &base, result.source, &result.full_symbol);
    }
}

/// Whether `symbol` is a coin's market, whose artwork every market of that coin shares.
fn shares_a_coins_artwork(source: DataSource, symbol: &str) -> bool {
    match source {
        DataSource::Binance
        | DataSource::Coinbase
        | DataSource::Okx
        | DataSource::Kraken
        | DataSource::Bybit
        | DataSource::Bitget
        | DataSource::KuCoin
        | DataSource::BingX
        | DataSource::Gate
        | DataSource::Mexc
        | DataSource::Pionex
        | DataSource::Bitvavo
        | DataSource::Bitstamp
        | DataSource::Bitpanda
        | DataSource::Robinhood
        | DataSource::Hyperliquid
        | DataSource::CoinGecko => {
            !source.is_builder_market(symbol) && !source.may_be_traditional(symbol)
        }
        _ => source.market_class(symbol) == Some(Class::Crypto),
    }
}

/// The ticker without a trading pair or company name: "BTC/USDT" → "BTC".
fn base_symbol(result: &SearchResult) -> String {
    result.base_asset()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_perpetual_that_may_be_a_stock_keeps_its_own_artwork() {
        for source in [DataSource::Binance, DataSource::Bybit, DataSource::Bitget] {
            assert!(shares_a_coins_artwork(source, "CATUSDT"), "{source:?}");
            assert!(!shares_a_coins_artwork(source, "CATUSDT.P"), "{source:?}");
        }
    }

    #[test]
    fn biquote_markets_are_looked_up_and_its_coins_share_their_coins_artwork() {
        assert!(supports_ticker_icon_lookup(DataSource::Biquote));
        // Their pairs and indices are drawn through the same call.
        assert!(supports_ticker_icon_lookup(DataSource::Oanda));
        assert!(supports_ticker_icon_lookup(DataSource::Tiingo));
        let shared = |symbol| shares_a_coins_artwork(DataSource::Biquote, symbol);
        assert!(shared("BTCUSD"));
        assert!(!shared("AAPL"));
        assert!(!shared("EURUSD"));
    }
}
