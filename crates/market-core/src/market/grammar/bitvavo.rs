//! Bitvavo writes `BASE-QUOTE`; a bare asset is quoted in EUR.

use super::{SymbolGrammar, dashed, joined};
use crate::exchange::Exchange;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        dashed::id(symbol, "EUR")
    }

    fn quote_asset(&self, symbol: &str) -> Option<String> {
        dashed::quote_asset(symbol)
    }

    fn joined_pair(&self, ticker: &str) -> Option<String> {
        joined::written_apart(self, ticker, &[])
    }

    fn pair_symbol(&self, base: &str, quote: &str) -> Option<String> {
        Some(format!("{base}-{quote}"))
    }

    /// `LUNA-EUR` is Luna Classic's, `LUNC`, and `LUNA2-EUR` the new Terra's, `LUNA`.
    fn multiple_of(&self, id: &str) -> Option<String> {
        let base = self.base_asset(id);
        let coin = Exchange::Bitvavo.coin_of(&base);
        (coin != base).then(|| coin.to_owned())
    }
}
