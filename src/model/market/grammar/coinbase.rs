//! Coinbase writes `BASE-QUOTE`; a bare asset is quoted in USD.

use super::{SymbolGrammar, dashed};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn canonical(&self, symbol: &str) -> String {
        dashed::canonical(symbol, "USD")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
