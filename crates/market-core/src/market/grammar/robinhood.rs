//! Robinhood writes `BASE-QUOTE`, and every market it lists is quoted in US dollars.

use super::{SymbolGrammar, dashed, joined};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "USD")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    /// No listed token's name ends like a quote (checked 2026-12-18).
    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker, &[])
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
