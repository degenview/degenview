//! Gate.io writes `BASE_QUOTE`; a bare asset is quoted in USDT.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn canonical(&self, symbol: &str) -> String {
        let id = symbol.trim().to_uppercase().replace(['/', '-', ' '], "_");
        if id.contains('_') {
            id
        } else {
            format!("{id}_USDT")
        }
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.trim().to_uppercase();
        let (base, quote) = upper.split_once('_')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ', '_']))
            .then(|| quote.to_owned())
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}_{quote}"))
    }
}
