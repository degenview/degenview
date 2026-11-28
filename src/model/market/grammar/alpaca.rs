//! Alpaca's ids are stock tickers, `AAPL`, filed and requested in capitals.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.trim().to_uppercase()
    }
}
