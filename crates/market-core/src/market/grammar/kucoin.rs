//! KuCoin writes `BASE-QUOTE`; a bare asset is quoted in USDT.

use super::{SymbolGrammar, dashed, joined};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "USDT")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    /// Checked against KuCoin's listing on 2026-12-08.
    fn extra_quotes(&self) -> &'static [&'static str] {
        &["USD1", "USDG", "DOGE", "KCS", "TRX"]
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
