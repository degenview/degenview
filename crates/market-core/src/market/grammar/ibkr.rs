//! Interactive Brokers' ids are the tickers of US shares and funds, `AAPL`, in capitals. TWS writes
//! a share class with a space (`BRK B`); an id has none, so the class follows a dot (`BRK.B`, as
//! TradingView writes it) and the venue turns the dot back into the space it asks TWS with.

use super::SymbolGrammar;

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        symbol
            .to_uppercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(".")
    }

    fn display(&self, symbol: &str) -> String {
        self.id(symbol)
    }

    fn base_asset(&self, symbol: &str) -> String {
        super::stock_ticker_of(symbol)
    }
}
