//! A user's series are named `CODE` or `CODE.FIELD`, in capitals. Neither is a pair.

use super::SymbolGrammar;

pub(super) struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.to_ascii_uppercase()
    }

    fn base_asset(&self, symbol: &str) -> String {
        symbol.to_ascii_uppercase()
    }

    fn split_pair<'a>(&self, _symbol: &'a str) -> Option<(&'a str, &'static str)> {
        None
    }
}
