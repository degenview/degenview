//! What the picker says about a market in words: the Description column, the pair under the
//! symbol and the line under the preview's ticker.

use degenview_market::venue::search::SearchResult;
use degenview_market_core::DataSource;
use degenview_market_core::market::asset_name::AssetNames;
use degenview_market_core::market::grammar::biquote::Class;

/// The Description column: what the market trades. A pool or a forex pair is named on both
/// sides, since neither side is a given; a prediction market says which event it belongs to.
pub fn column(result: &SearchResult, names: &AssetNames) -> String {
    if result.source.is_prediction_market() {
        return event_title(result).to_owned();
    }
    if matches!(
        result.source,
        DataSource::DexScreener | DataSource::Biquote | DataSource::MetaTrader
    ) || result.source.is_forex()
        || result.source.market_class(&result.full_symbol) == Some(Class::Forex)
    {
        both(names)
    } else {
        names.base.clone().unwrap_or_default()
    }
}

/// The line under the symbol: the pair (`BTC / USDT`) of a market that is one.
pub fn pair_line(result: &SearchResult) -> String {
    if result.source.is_prediction_market() {
        return event_title(result).to_owned();
    }
    if matches!(
        result.source,
        DataSource::Alpaca
            | DataSource::Yahoo
            | DataSource::Ibkr
            | DataSource::CoinGecko
            | DataSource::CoinMarketCap
    ) {
        return String::new();
    }
    result.quote_asset().map_or_else(String::new, |quote| {
        format!("{} / {quote}", result.base_asset())
    })
}

/// The line under the preview's ticker: `Bitcoin / Tether`, or the company or coin alone; the
/// pair while no name is known.
pub fn headline(result: &SearchResult, names: &AssetNames) -> String {
    let named = match result.source {
        DataSource::Polymarket | DataSource::Kalshi => String::new(),
        _ => both(names),
    };
    if named.is_empty() {
        pair_line(result)
    } else {
        named
    }
}

/// `Bitcoin / Tether`, or the base's name alone when only it is known.
fn both(names: &AssetNames) -> String {
    match (&names.base, &names.quote) {
        (Some(base), Some(quote)) => format!("{base} / {quote}"),
        (Some(base), None) => base.clone(),
        _ => String::new(),
    }
}

/// The event a prediction choice belongs to, when the choice is not the event itself.
fn event_title(result: &SearchResult) -> &str {
    result
        .event
        .as_ref()
        .map(|event| event.title.as_str())
        .filter(|title| !title.is_empty() && *title != result.symbol)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(base: Option<&str>, quote: Option<&str>) -> AssetNames {
        AssetNames::new(base, quote)
    }

    #[test]
    fn a_row_says_what_it_trades_and_in_which_pair() {
        let pair = SearchResult::new(DataSource::Binance, "BTCUSDT", "BTCUSDT").pair("BTC", "USDT");
        let named = names(Some("Bitcoin"), Some("Tether"));
        assert_eq!(column(&pair, &named), "Bitcoin");
        assert_eq!(pair_line(&pair), "BTC / USDT");
        assert_eq!(headline(&pair, &named), "Bitcoin / Tether");
        assert_eq!(headline(&pair, &AssetNames::default()), "BTC / USDT");

        let pool =
            SearchResult::new(DataSource::DexScreener, "BTC/USDC", "0x1").pair("BTC", "USDC");
        assert_eq!(
            column(&pool, &names(Some("Bitcoin"), Some("USD Coin"))),
            "Bitcoin / USD Coin"
        );

        let stock = SearchResult::new(DataSource::Alpaca, "AAPL — Apple Inc.", "AAPL");
        assert_eq!(
            column(&stock, &names(Some("Apple Inc."), None)),
            "Apple Inc."
        );
        assert_eq!(pair_line(&stock), "");

        // A pick remembered before pairs were stored still reads its pair from the symbol.
        let old = SearchResult::new(DataSource::Coinbase, "BTC-USD", "BTC-USD");
        assert_eq!(pair_line(&old), "BTC / USD");
    }
}
