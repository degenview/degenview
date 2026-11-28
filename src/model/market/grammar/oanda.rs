//! Oanda writes `BASE_QUOTE` (`EUR_USD`, `XAU_USD`) in capitals. Its ids are filed upper-case.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        let upper = symbol.trim().to_uppercase();
        let (base, quote) = upper.split_once('_')?;
        (!base.is_empty() && !quote.is_empty() && !quote.contains(['-', '/', ' ', '_']))
            .then(|| quote.to_owned())
    }
}
