//! DEXScreener's ids are pool addresses: case-sensitive, never reformatted.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.trim().to_owned()
    }
}
