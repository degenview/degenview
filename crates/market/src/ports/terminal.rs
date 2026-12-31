//! The user's MetaTrader 5 terminal, read and never written. It stamps with its broker's server
//! clock; the host moves every time to UTC before it crosses this port.

use degenview_market_core::{Kline, Timeframe};
use std::sync::Arc;

/// One of the terminal's symbols.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalSymbol {
    /// The broker's name, `EURUSD.r`: what every other call takes.
    pub name: String,
    pub description: String,
    /// Where it sits in the terminal's tree, `Forex\Majors\EURUSD`.
    pub path: String,
    /// The currency a pair's base is.
    pub base: String,
    /// The currency its prices are in.
    pub currency: String,
}

/// The last price of a symbol and when it was made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    pub price: f64,
    pub time_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Error {
    /// The user has not turned MetaTrader on, or this computer cannot run it.
    Off,
    /// No terminal is running and signed in.
    Closed,
    /// The terminal did not answer in time: it is downloading history, and answers nothing else
    /// until it is done.
    Busy,
    /// The terminal lists no symbol of that name.
    UnknownSymbol,
    /// The terminal has answered no candles of this symbol for long enough that none are coming:
    /// its broker has no history of it.
    NoHistory,
    /// The terminal refused, in words of its own.
    Failed(String),
}

pub trait Terminal: Send + Sync {
    /// Every symbol the broker offers. Kept by the host, so it answers with the terminal closed
    /// once it has been read.
    fn symbols(&self) -> Result<Arc<Vec<TerminalSymbol>>, Error>;

    /// The newest `count` bars of `period`, one of MetaTrader's own, oldest first: none while the
    /// terminal is still downloading them.
    fn newest(&self, symbol: &str, period: Timeframe, count: usize) -> Result<Vec<Kline>, Error>;

    /// The newest `count` bars of `period` that open before `before_ms`, oldest first: none where
    /// the history ends.
    fn before(
        &self,
        symbol: &str,
        period: Timeframe,
        before_ms: i64,
        count: usize,
    ) -> Result<Vec<Kline>, Error>;

    /// The last price, `None` for a symbol that has not ticked.
    fn tick(&self, symbol: &str) -> Result<Option<Tick>, Error>;

    /// Whether the symbol is one the user already watches, so that reading it changes nothing in
    /// the terminal.
    fn watches(&self, symbol: &str) -> bool;
}

/// The terminal of a computer that has none.
pub struct NoTerminal;

impl Terminal for NoTerminal {
    fn symbols(&self) -> Result<Arc<Vec<TerminalSymbol>>, Error> {
        Err(Error::Off)
    }

    fn newest(&self, _: &str, _: Timeframe, _: usize) -> Result<Vec<Kline>, Error> {
        Err(Error::Off)
    }

    fn before(&self, _: &str, _: Timeframe, _: i64, _: usize) -> Result<Vec<Kline>, Error> {
        Err(Error::Off)
    }

    fn tick(&self, _: &str) -> Result<Option<Tick>, Error> {
        Err(Error::Off)
    }

    fn watches(&self, _: &str) -> bool {
        false
    }
}
