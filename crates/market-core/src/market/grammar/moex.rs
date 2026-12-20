//! The Moscow Exchange writes a share by its ticker, in capitals (`SBER`, `GAZP`, `SBERP`): the
//! id the exchange's `securities/{id}` takes. Tickers are Latin letters and digits.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }
}
