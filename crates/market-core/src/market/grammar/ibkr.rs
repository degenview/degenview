//! Interactive Brokers' ids are the tickers of US shares and funds, `AAPL`, in capitals. TWS writes
//! a share class with a space (`BRK B`); an id has none, so the class follows a dot (`BRK.B`, as
//! TradingView writes it) and the venue turns the dot back into the space it asks TWS with.
//! A CME Group future is `ES1!` or `ESZ2026` ([`cme`](crate::market::cme)).

use super::SymbolGrammar;
use crate::market::cme;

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
        // A future's is its root: `ES` of `ES1!` and `ESZ2026`.
        cme::parse(symbol).map_or_else(
            || super::stock_ticker_of(symbol),
            |(product, _)| product.root.to_owned(),
        )
    }
}
