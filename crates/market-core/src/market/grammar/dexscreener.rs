//! DEXScreener's ids are pool addresses: case-sensitive, never reformatted.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    fn is_opaque(&self, _id: &str) -> bool {
        true
    }
}
