//! The clock of a MetaTrader 5 broker's server, which its terminal stamps every bar with and does
//! not name (docs/metatrader.md). Reading the terminal is the host's.

mod clock;
#[cfg(test)]
mod tests;

pub use clock::{ClockError, ServerClock, detect};
