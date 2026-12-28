//! Interactive Brokers' ids are the tickers of US shares and funds, `AAPL`, in capitals. TWS writes
//! a share class with a space (`BRK B`); an id has none, so the class follows a dot (`BRK.B`, as
//! TradingView writes it) and the venue turns the dot back into the space it asks TWS with.
//! A CME Group future is `ES1!` or `ESZ2026` ([`cme`](crate::market::cme)).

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

    /// A future's is its whole id (`ZM1!`), as `ZM=F` is on Yahoo: its root alone is a share's
    /// ticker, and would take that company's logo and name its alerts.
    fn base_asset(&self, symbol: &str) -> String {
        super::stock_ticker_of(symbol)
    }
}
