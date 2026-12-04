//! Yahoo Finance's ids are stock tickers as Yahoo writes them, `AAPL` and `BRK-B`, filed and
//! requested in capitals.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.to_uppercase()
    }
}
