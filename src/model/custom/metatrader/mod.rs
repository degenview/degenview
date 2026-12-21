//! The MetaTrader 5 sheet: what a person chooses of a terminal (its symbols, its server clock, how
//! much history) and the source and series that comes to. Pure: the host stores it.

use degenview_data::mapping::Mapping;
use degenview_data::metatrader::{
    MetaTraderSettings, ServerClock, TerminalSymbol, code_for, definition,
};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{SymbolCode, SymbolDefinition};
use std::collections::{BTreeMap, BTreeSet};

/// The name of the source. The product's: not interface text.
pub const NAME: &str = "MetaTrader 5";

/// The most symbols one source reads: each is asked once a second.
pub const MAX_SYMBOLS: usize = 200;

/// What the server's clock is, as chosen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ClockChoice {
    /// What a live price fits.
    #[default]
    Detect,
    NewYorkClose,
    Europe,
    Utc,
    /// A rule typed, such as `us:+3` or `+5.5`.
    Other,
}

impl ClockChoice {
    pub const ALL: [ClockChoice; 5] = [
        ClockChoice::Detect,
        ClockChoice::NewYorkClose,
        ClockChoice::Europe,
        ClockChoice::Utc,
        ClockChoice::Other,
    ];
}

/// Why a form cannot be made into a source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MetaTraderProblem {
    NoSymbols,
    TooManySymbols,
    /// A broker's name no series code can be made of.
    Name(String),
    /// Two symbols that would be one series.
    Twice(String, String),
    /// No live price to tell the server clock by.
    NoClock,
    /// A typed clock that is not a rule.
    BadClock,
    History,
}

/// What is chosen in the sheet.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MetaTraderForm {
    /// The terminal's path, named only when more than one is running.
    pub terminal: String,
    /// The brokers' names of the symbols.
    pub picked: BTreeSet<String>,
    pub clock: ClockChoice,
    /// The rule typed for [`ClockChoice::Other`].
    pub offset: String,
    /// Bars of history, as typed; empty for all the terminal has.
    pub history: String,
    /// Traded volume where there is one, not the number of price changes.
    pub real_volume: bool,
}

impl MetaTraderForm {
    /// The form of a source that exists.
    pub fn of(settings: &MetaTraderSettings, aliases: &BTreeMap<String, SymbolCode>) -> Self {
        let clock = match settings.clock {
            ServerClock::NEW_YORK_CLOSE => ClockChoice::NewYorkClose,
            ServerClock::EUROPE => ClockChoice::Europe,
            ServerClock::UTC => ClockChoice::Utc,
            _ => ClockChoice::Other,
        };
        Self {
            terminal: settings.terminal.clone(),
            picked: aliases.keys().cloned().collect(),
            clock,
            offset: match clock {
                ClockChoice::Other => settings.clock.to_string(),
                _ => String::new(),
            },
            history: settings
                .history_bars
                .map_or_else(String::new, |bars| bars.to_string()),
            real_volume: settings.real_volume,
        }
    }

    /// The codes of the symbols picked.
    pub fn codes(&self) -> BTreeSet<SymbolCode> {
        self.picked
            .iter()
            .filter_map(|name| code_for(name))
            .collect()
    }

    fn server_clock(&self, detected: &[ServerClock]) -> Result<ServerClock, MetaTraderProblem> {
        match self.clock {
            ClockChoice::Detect => detected.first().copied().ok_or(MetaTraderProblem::NoClock),
            ClockChoice::NewYorkClose => Ok(ServerClock::NEW_YORK_CLOSE),
            ClockChoice::Europe => Ok(ServerClock::EUROPE),
            ClockChoice::Utc => Ok(ServerClock::UTC),
            ClockChoice::Other => {
                ServerClock::parse(self.offset.trim()).map_err(|_| MetaTraderProblem::BadClock)
            }
        }
    }

    fn history_bars(&self) -> Result<Option<u32>, MetaTraderProblem> {
        match self.history.trim() {
            "" => Ok(None),
            text => text
                .parse()
                .ok()
                .filter(|bars| *bars > 0)
                .map(Some)
                .ok_or(MetaTraderProblem::History),
        }
    }

    /// The source and series this comes to, for `id`. `symbols` and `detected` are what the
    /// terminal answered; `held` are the series of a source being changed, under the brokers'
    /// names, which are kept as they are.
    pub fn build(
        &self,
        id: &str,
        symbols: &[TerminalSymbol],
        detected: &[ServerClock],
        held: &BTreeMap<String, SymbolDefinition>,
    ) -> Result<(SourceDefinition, Vec<SymbolDefinition>), MetaTraderProblem> {
        match self.picked.len() {
            0 => return Err(MetaTraderProblem::NoSymbols),
            count if count > MAX_SYMBOLS => return Err(MetaTraderProblem::TooManySymbols),
            _ => {}
        }
        let clock = self.server_clock(detected)?;
        let history_bars = self.history_bars()?;
        let mut aliases: BTreeMap<String, SymbolCode> = BTreeMap::new();
        let mut series = Vec::new();
        for name in &self.picked {
            let unnamed = || MetaTraderProblem::Name(name.clone());
            let code = code_for(name).ok_or_else(unnamed)?;
            if let Some((other, _)) = aliases.iter().find(|(_, held)| **held == code) {
                return Err(MetaTraderProblem::Twice(other.clone(), name.clone()));
            }
            let definition = match held.get(name) {
                Some(held) => held.clone(),
                None => {
                    let symbol = symbols
                        .iter()
                        .find(|symbol| symbol.name == *name)
                        .ok_or_else(unnamed)?;
                    // The broker's own words: nothing to translate.
                    let description = format!("{NAME} · {}", symbol.path);
                    definition(code.clone(), id, symbol, description)
                }
            };
            aliases.insert(name.clone(), code);
            series.push(definition);
        }
        let source = SourceDefinition {
            id: id.to_owned(),
            name: NAME.to_owned(),
            enabled: true,
            connector: Connector::MetaTrader {
                terminal: MetaTraderSettings {
                    clock,
                    history_bars,
                    real_volume: self.real_volume,
                    terminal: self.terminal.clone(),
                },
            },
            mapping: Mapping::unused(),
            aliases,
        };
        Ok((source, series))
    }
}

/// A push source whose series the picked symbols take over: the bridge's, before the terminal was
/// read directly.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Replaced {
    pub id: String,
    pub name: String,
    /// Its series that are not among those picked, and go with it.
    pub left_behind: usize,
}

/// The push sources among `sources` that hold one of `codes`.
pub fn replaced<'a>(
    codes: &BTreeSet<SymbolCode>,
    sources: impl IntoIterator<Item = (&'a SourceDefinition, &'a [SymbolDefinition])>,
) -> Vec<Replaced> {
    sources
        .into_iter()
        .filter(|(source, series)| {
            matches!(source.connector, Connector::Push { .. })
                && series.iter().any(|series| codes.contains(&series.code))
        })
        .map(|(source, series)| Replaced {
            id: source.id.clone(),
            name: source.name.clone(),
            left_behind: series
                .iter()
                .filter(|series| !codes.contains(&series.code))
                .count(),
        })
        .collect()
}

#[cfg(test)]
mod tests;
