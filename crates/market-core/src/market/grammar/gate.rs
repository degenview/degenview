//! Gate.io writes `BASE_QUOTE`; a bare asset is quoted in USDT.

use super::{SymbolGrammar, joined};

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        let id = symbol.to_uppercase().replace(['/', '-', ' '], "_");
        if id.contains('_') {
            id
        } else {
            format!("{id}_USDT")
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.to_uppercase();
        let (base, quote) = upper.split_once('_')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ', '_']))
            .then(|| quote.to_owned())
    }

    /// Checked against Gate.io's listing on 2026-12-08.
    fn extra_quotes(&self) -> &'static [&'static str] {
        &["RLUSD", "GUSD", "USD1"]
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker)
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}_{quote}"))
    }
}
