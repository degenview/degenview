//! Polymarket's ids are the token ids of a market's YES outcome: case-sensitive, never
//! reformatted.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    /// A token id is a number some 77 digits long: the question is the market's name.
    fn is_opaque(&self, _id: &str) -> bool {
        true
    }
}
