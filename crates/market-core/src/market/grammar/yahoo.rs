//! Yahoo Finance's ids are stock tickers as Yahoo writes them, `AAPL` and `BRK-B`, and option
//! contracts as `AAPL261218C00200000`, filed and requested in capitals.

use super::SymbolGrammar;
use crate::market::option;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol.to_uppercase()
    }

    fn base_asset(&self, symbol: &str) -> String {
        super::stock_ticker_of(symbol)
    }

    /// An option is shown with the logo of what it is on.
    fn multiple_of(&self, id: &str) -> Option<String> {
        option::parse(id).map(|contract| contract.root)
    }
}
