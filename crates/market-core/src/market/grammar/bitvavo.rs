//! Bitvavo writes `BASE-QUOTE`; a bare asset is quoted in EUR.

use super::{SymbolGrammar, dashed, joined};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "EUR")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker, &[])
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
