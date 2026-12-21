//! What a MetaTrader 5 terminal's data means: its server clock, its symbol names and its bars.
//! Reading the terminal is the host's (docs/custom-data.md, MetaTrader 5).
//!
//! A source of this kind keeps the broker's name of each series in
//! [`SourceDefinition::aliases`](crate::source::SourceDefinition::aliases): `EURUSD.r` for
//! `MT5_EURUSD_R`.

mod clock;
mod symbols;
#[cfg(test)]
mod tests;

pub use clock::{ClockError, ServerClock, detect};
pub use symbols::{Group, TerminalSymbol, code_for, definition, group_of};

use degenview_data_core::{Observation, Values};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MetaTraderSettings {
    /// What the broker's server time is, which the terminal does not say.
    pub clock: ServerClock,
    /// The most bars of history read for a series; all the terminal has when absent.
    #[serde(default)]
    pub history_bars: Option<u32>,
    /// Send traded volume where the terminal has it, not the number of price changes, which is
    /// all a currency pair has.
    #[serde(default)]
    pub real_volume: bool,
    /// The path of the `terminal64.exe` to read; empty for the only one running.
    #[serde(default)]
    pub terminal: String,
}

/// One minute bar as the terminal gives it: the open time in server seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalBar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub tick_volume: u64,
    pub real_volume: u64,
}

impl MetaTraderSettings {
    /// The bar as an observation of a candle series, its time moved to UTC. `traded` says the
    /// symbol has traded volume at all: one without it, as in forex, keeps its tick volume even
    /// where traded volume is asked for.
    pub fn observation(&self, bar: &TerminalBar, traded: bool) -> Observation {
        let volume = if self.real_volume && traded {
            bar.real_volume
        } else {
            bar.tick_volume
        };
        Observation::at(
            self.clock.to_utc(bar.time).saturating_mul(1_000),
            Values::Bar {
                open: bar.open,
                high: bar.high,
                low: bar.low,
                close: bar.close,
                volume: Some(volume as f64),
            },
        )
    }
}
