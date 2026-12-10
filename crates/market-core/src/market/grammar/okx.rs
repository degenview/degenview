//! OKX writes `BASE-QUOTE`; a bare asset is quoted in USDT.

use super::{SymbolGrammar, dashed, joined};

pub struct Grammar;

/// Listed here and ending like a quote, with no such pair listed (checked 2026-12-10).
const TOKENS_READING_AS_PAIRS: [&str; 1] = ["OKSOL"];

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "USDT")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    /// Checked against OKX's listing on 2026-12-08.
    fn extra_quotes(&self) -> &'static [&'static str] {
        &["TRY", "AED", "PLN", "SGD", "SOL"]
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker, &TOKENS_READING_AS_PAIRS)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }
}
