//! MEXC writes base and quote together, `BTCUSDT`, with quotes of its own (`USD1`, `USDE`). A bare
//! asset is quoted in USDT.

use super::joined::split_mexc_pair;
use super::{SymbolGrammar, head_of};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn canonical(&self, symbol: &str) -> String {
        let upper = symbol
            .trim()
            .to_uppercase()
            .replace(['/', '-', '_', ' '], "");
        if split_mexc_pair(&upper).is_some() {
            upper
        } else {
            format!("{upper}USDT")
        }
    }

    fn base_asset(&self, symbol: &str) -> String {
        let upper = symbol.trim().to_uppercase();
        let head = head_of(&upper);
        split_mexc_pair(head)
            .map(|(base, _)| base)
            .unwrap_or(head)
            .to_owned()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        split_mexc_pair(&symbol.trim().to_uppercase()).map(|(_, quote)| quote.to_owned())
    }

    fn split_pair<'a>(&self, symbol: &'a str) -> Option<(&'a str, &'static str)> {
        split_mexc_pair(symbol)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}{quote}"))
    }
}
