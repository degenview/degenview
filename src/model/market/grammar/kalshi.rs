//! Kalshi's ids are `SERIES/MARKET`: case-sensitive, never reformatted.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.trim().to_owned()
    }
}

/// The series and the market an id names, `None` for text that holds no `/`.
pub fn split(symbol: &str) -> Option<(&str, &str)> {
    symbol.split_once('/')
}
