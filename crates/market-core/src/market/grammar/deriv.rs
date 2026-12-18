//! Deriv names a synthetic index by a code whose case matters: `R_75`, `1HZ100V`, `stpRNG`.
//! Nothing is folded, split or completed, so a symbol is its own id. The index's title
//! (`Volatility 75 Index`) is in [`crate::market::deriv`].

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn folds_case(&self) -> bool {
        false
    }

    fn display(&self, symbol: &str) -> String {
        symbol.to_owned()
    }

    /// The code is the whole name: `R_75` is no pair of `R` and `75`.
    fn base_asset(&self, symbol: &str) -> String {
        symbol.to_owned()
    }
}
