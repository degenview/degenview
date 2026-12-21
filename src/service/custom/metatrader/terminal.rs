//! The terminal itself, over its local pipe. The only code that names the `metatrader5` crate, and
//! it asks for nothing but data: the crate can also sign in, start the terminal and place orders,
//! none of which is done (`layout_tests.rs` holds it to that).

use super::{Terminal, TerminalState};
use degenview_data::metatrader::{TerminalBar, TerminalError, TerminalSymbol};
use metatrader5::client::{Client, ClientError};
use metatrader5::constants::Timeframe;
use metatrader5::pipe::PipeTransport;
use metatrader5::terminals::find_running_terminals;
use metatrader5::types::MqlRates;
use std::time::Duration;

/// The longest the terminal is waited for, connecting or answering. Its first answer after it
/// starts takes the better part of twenty seconds.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

struct Mt5(Client<PipeTransport>);

/// Connects to the running terminal at `path`, or to the only one when `path` is empty. The pipe's
/// server is checked to be that terminal, run by this user.
pub fn connect(path: &str) -> Result<Box<dyn Terminal>, TerminalError> {
    let running =
        find_running_terminals().map_err(|error| TerminalError::Lost(error.to_string()))?;
    let chosen = if path.is_empty() {
        match running.as_slice() {
            [] => return Err(TerminalError::NotRunning),
            [only] => only,
            several => {
                let paths = several.iter().map(|one| one.exe_path.clone()).collect();
                return Err(TerminalError::Several(paths));
            }
        }
    } else {
        running
            .iter()
            .find(|one| one.exe_path.eq_ignore_ascii_case(path))
            .ok_or(TerminalError::NotRunning)?
    };
    let mut client = Client::connect_to_terminal(&chosen.exe_path, ANSWER_WITHIN).map_err(
        |error| match error {
            // A terminal that has started opens its pipe only once it has loaded.
            ClientError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
                TerminalError::NotReady
            }
            other => said(other),
        },
    )?;
    client.handshake().map_err(said)?;
    Ok(Box::new(Mt5(client)))
}

fn said(error: ClientError) -> TerminalError {
    match error {
        ClientError::Refused { .. } => TerminalError::Refused(error.to_string()),
        other => TerminalError::Lost(other.to_string()),
    }
}

fn bars(rates: Result<Vec<MqlRates>, ClientError>) -> Result<Vec<TerminalBar>, TerminalError> {
    Ok(rates
        .map_err(said)?
        .into_iter()
        .map(|rate| TerminalBar {
            time: rate.time,
            open: rate.open,
            high: rate.high,
            low: rate.low,
            close: rate.close,
            tick_volume: rate.tick_volume,
            real_volume: rate.real_volume,
        })
        .collect())
}

impl Terminal for Mt5 {
    fn state(&mut self) -> Result<TerminalState, TerminalError> {
        let info = self.0.terminal_info().map_err(said)?;
        Ok(TerminalState {
            connected: info.connected,
            max_bars: info.maxbars,
        })
    }

    fn symbols(&mut self) -> Result<Vec<TerminalSymbol>, TerminalError> {
        Ok(self
            .0
            .symbols_get()
            .map_err(said)?
            .into_iter()
            .map(|symbol| TerminalSymbol {
                tick_size: if symbol.trade_tick_size > 0.0 {
                    symbol.trade_tick_size
                } else {
                    symbol.point
                },
                name: symbol.name,
                description: symbol.description,
                path: symbol.path,
                digits: symbol.digits,
                currency: symbol.currency_profit,
                in_market_watch: symbol.visible,
            })
            .collect())
    }

    fn select(&mut self, name: &str) -> Result<bool, TerminalError> {
        match self.0.symbol_select(name, true).map_err(said) {
            Ok(()) => Ok(true),
            Err(TerminalError::Refused(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn last_tick(&mut self, name: &str) -> Result<Option<i64>, TerminalError> {
        match self.0.symbol_info_tick(name).map_err(said) {
            Ok(tick) => Ok(Some(tick.time).filter(|time| *time > 0)),
            Err(TerminalError::Refused(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn newest(&mut self, name: &str, count: u32) -> Result<Vec<TerminalBar>, TerminalError> {
        bars(self.0.copy_rates_from_pos(name, Timeframe::M1, 0, count))
    }

    fn before(
        &mut self,
        name: &str,
        time: i64,
        count: u32,
    ) -> Result<Vec<TerminalBar>, TerminalError> {
        bars(self.0.copy_rates_from(name, Timeframe::M1, time - 1, count))
    }

    fn between(
        &mut self,
        name: &str,
        from: i64,
        until: i64,
    ) -> Result<Vec<TerminalBar>, TerminalError> {
        bars(self.0.copy_rates_range(name, Timeframe::M1, from, until))
    }
}
