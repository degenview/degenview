//! Bybit writes base and quote together, `BTCUSDT`, with Binance's quotes and no perpetual suffix.
//! A bare asset is quoted in USDT.

use super::joined::{quoted_in_usdt, requoted_pair, split_binance_pair};
use super::{SymbolGrammar, head_of};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn canonical(&self, symbol: &str) -> String {
        quoted_in_usdt(&symbol.trim().to_uppercase().replace(['/', '-'], ""))
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.trim().to_uppercase();
        let head = head_of(&upper);
        split_binance_pair(head)
            .map(|(base, _)| base)
            .unwrap_or(head)
            .to_owned()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        split_binance_pair(&symbol.trim().to_uppercase()).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_binance_pair(symbol)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}{quote}"))
    }

    fn requoted_pair<'a>(&self, symbol: &'a str) -> Option<&'a str> {
        requoted_pair(symbol)
    }
}
