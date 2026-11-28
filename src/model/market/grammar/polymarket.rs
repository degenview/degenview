//! Polymarket's ids are the token ids of a market's YES outcome: case-sensitive, never
//! reformatted.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.trim().to_owned()
    }
}
