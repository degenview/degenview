//! Settings ▸ MetaTrader 5 (Windows only): whether the terminal on this computer is read, which
//! one, the broker's clock and which volume to show. Every control saves as it is changed.

use crate::i18n::{tr, tr_n};
use crate::service::metatrader::{Fault, Settings, Status};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::settings::window::{section, status_message};
use crate::ui::theme;
use degenview_data::metatrader::ServerClock;
use eframe::egui;

/// What the page asks the host to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MetaTraderAction {
    Save(Settings),
}

pub struct MetaTraderInput {
    pub settings: Settings,
    pub status: Status,
}

/// The clocks offered beside the automatic one.
fn clocks() -> [ServerClock; 5] {
    let fixed = |text| ServerClock::parse(text).unwrap_or(ServerClock::UTC);
    [
        ServerClock::NEW_YORK_CLOSE,
        ServerClock::EUROPE,
        ServerClock::UTC,
        fixed("+2"),
        fixed("+3"),
    ]
}

/// A clock in words.
fn clock_name(clock: ServerClock) -> String {
    if clock == ServerClock::NEW_YORK_CLOSE {
        tr!("GMT+2/+3, US summer").to_owned()
    } else if clock == ServerClock::EUROPE {
        tr!("GMT+2/+3, EU summer").to_owned()
    } else if clock == ServerClock::UTC {
        "UTC".to_owned()
    } else {
        clock.to_string()
    }
}

/// How the terminal's state reads.
enum Tone {
    /// Connected and reading.
    Working,
    /// Off, or not there yet: nothing to fix.
    Waiting,
    Problem,
}

/// What the terminal's state reads as.
fn state_of(settings: &Settings, status: &Status) -> (String, Tone) {
    if !settings.enabled {
        return (tr!("Off").to_owned(), Tone::Waiting);
    }
    match &status.fault {
        Some(Fault::Unsupported) => (
            tr!("MetaTrader 5 runs on Windows only").to_owned(),
            Tone::Problem,
        ),
        Some(Fault::NotRunning) => (
            tr!("Open MetaTrader 5 and sign in to see its prices").to_owned(),
            Tone::Problem,
        ),
        Some(Fault::NotReady) => (
            tr!("MetaTrader 5 is still starting").to_owned(),
            Tone::Waiting,
        ),
        Some(Fault::Offline) => (
            tr!("Connected, but the terminal is not signed in to its broker").to_owned(),
            Tone::Problem,
        ),
        Some(Fault::Busy) => (
            tr!("MetaTrader 5 is busy downloading history").to_owned(),
            Tone::Waiting,
        ),
        Some(Fault::Several(_)) => (
            tr!("Several terminals are running: choose one").to_owned(),
            Tone::Problem,
        ),
        Some(Fault::Failed(error)) => (
            tr!("MetaTrader 5 did not answer: {error}", error = error),
            Tone::Problem,
        ),
        None if !status.connected => (tr!("Connecting").to_owned(), Tone::Waiting),
        None if !status.online => (
            tr!("Connected, but the terminal is not signed in to its broker").to_owned(),
            Tone::Problem,
        ),
        None => (
            tr_n!(
                status.symbols,
                "Connected: {count} symbol",
                "Connected: {count} symbols"
            ),
            Tone::Working,
        ),
    }
}

/// The switch that turns the terminal on, which the Setup Assistant draws too. Returns the new
/// choice when it was changed.
pub(in crate::ui) fn enable(ui: &mut egui::Ui, enabled: bool) -> Option<bool> {
    let mut wanted = enabled;
    card::card(
        ui,
        Icon::BarChart,
        tr!("Read MetaTrader 5"),
        Some(tr!(
            "Charts and prices of your broker's symbols, from the terminal running on this computer."
        )),
        |ui| {
            card::switch(ui, &mut wanted);
        },
    );
    (wanted != enabled).then_some(wanted)
}

pub(in crate::ui) fn enable_trading(ui: &mut egui::Ui, enabled: bool) -> Option<bool> {
    let mut wanted = enabled;
    card::card(
        ui,
        Icon::BarChart,
        tr!("Trade from MetaTrader 5 charts"),
        Some(trading_description()),
        |ui| {
            card::switch(ui, &mut wanted);
        },
    );
    (wanted != enabled).then_some(wanted)
}

pub(in crate::ui) fn trading_description() -> &'static str {
    tr!(
        "Use your signed-in MetaTrader 5 account to place market orders. The terminal must allow external trading. DegenView charges no fee."
    )
}

/// Draws the page. Emits a save when a control changes.
pub fn body(ui: &mut egui::Ui, input: &MetaTraderInput, actions: &mut Vec<MetaTraderAction>) {
    let MetaTraderInput { settings, status } = input;
    let mut wanted = settings.clone();
    section(ui, tr!("Terminal"), None, |ui| {
        if let Some(enabled) = enable(ui, settings.enabled) {
            wanted.enabled = enabled;
        }
        if !wanted.enabled {
            wanted.trading = false;
        } else if cfg!(windows) {
            ui.add_space(8.0);
            if let Some(trading) = enable_trading(ui, settings.trading) {
                wanted.trading = trading;
            }
        }
        ui.add_space(12.0);
        match state_of(settings, status) {
            (words, Tone::Working) => status_message(ui, &words, false),
            (words, Tone::Problem) => status_message(ui, &words, true),
            // No tick: nothing has succeeded.
            (words, Tone::Waiting) => {
                ui.add(
                    egui::Label::new(kit::text(
                        words,
                        kit::size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            }
        }

        let paths = match &status.fault {
            Some(Fault::Several(paths)) => paths.clone(),
            _ if !settings.terminal.is_empty() => vec![settings.terminal.clone()],
            _ => Vec::new(),
        };
        if settings.enabled && !paths.is_empty() {
            ui.add_space(12.0);
            // The first choice is whichever terminal is running.
            let labels: Vec<String> = std::iter::once(tr!("The one running").to_owned())
                .chain(paths.iter().cloned())
                .collect();
            let selected = paths
                .iter()
                .position(|path| *path == settings.terminal)
                .map_or(0, |index| index + 1);
            let width = kit::fitted_picker_width(ui, 160.0, &labels);
            card::card_reserving(ui, Icon::Layers, tr!("Which terminal"), None, width, |ui| {
                if let Some(picked) = kit::menu_picker_fitted(ui, 160.0, &labels, selected, true) {
                    wanted.terminal = picked
                        .checked_sub(1)
                        .and_then(|index| paths.get(index).cloned())
                        .unwrap_or_default();
                }
            });
        }
    });

    if cfg!(windows) {
        ui.add_space(22.0);
        section(ui, tr!("Trading"), None, |ui| {
            card::card(
                ui,
                Icon::Shield,
                tr!("Confirm trade actions"),
                Some(tr!(
                    "When off, market and pending orders, position closes, and changes to a position's stop loss or take profit are sent after validation without a final confirmation."
                )),
                |ui| {
                    ui.add_enabled_ui(wanted.trading, |ui| {
                        card::switch(ui, &mut wanted.confirm_position_actions);
                    });
                },
            );
        });
    }

    ui.add_space(22.0);
    section(ui, tr!("Data"), None, |ui| {
        let automatic = match status.clock {
            Some(clock) if settings.clock.is_none() && status.checked => {
                tr!("Automatic: {clock}", clock = clock_name(clock))
            }
            _ => tr!("Automatic").to_owned(),
        };
        let labels: Vec<String> = std::iter::once(automatic)
            .chain(clocks().into_iter().map(clock_name))
            .collect();
        let selected = settings
            .clock
            .and_then(|chosen| clocks().into_iter().position(|clock| clock == chosen))
            .map_or(0, |index| index + 1);
        let width = kit::fitted_picker_width(ui, 120.0, &labels);
        card::card_reserving(
            ui,
            Icon::GaugeHigh,
            tr!("Broker clock"),
            Some(tr!(
                "MetaTrader stamps its bars with the broker's own time. Change it only if candles show at the wrong hour."
            )),
            width,
            |ui| {
                if let Some(picked) = kit::menu_picker_fitted(ui, 120.0, &labels, selected, true) {
                    wanted.clock = picked.checked_sub(1).map(|index| clocks()[index]);
                }
            },
        );
        if settings.enabled && status.connected && !status.checked {
            ui.add_space(8.0);
            status_message(
                ui,
                tr!("The broker's clock could not be found yet, so candle times may be off"),
                true,
            );
        }
        ui.add_space(12.0);
        card::card(
            ui,
            Icon::Layers,
            tr!("Traded volume"),
            Some(tr!(
                "Where the broker reports it. Otherwise, and for currencies, volume is the number of price changes."
            )),
            |ui| {
                card::switch(ui, &mut wanted.real_volume);
            },
        );
        ui.add_space(12.0);
        card::card(
            ui,
            Icon::BarChart,
            tr!("Show trade history"),
            Some(tr!(
                "Mark MetaTrader 5 entries and exits from the last 30 days on charts."
            )),
            |ui| {
                ui.add_enabled_ui(cfg!(windows) && wanted.enabled, |ui| {
                    card::switch(ui, &mut wanted.show_trade_history);
                });
            },
        );
    });
    section(ui, tr!("Advanced"), None, |ui| {
        card::card(
            ui,
            Icon::BarChart,
            tr!("Show recent candles first"),
            Some(tr!(
                "A chart shows its newest candles at once, then loads the rest. MetaTrader may answer nothing else while it downloads them."
            )),
            |ui| {
                card::switch(ui, &mut wanted.newest_first);
            },
        );
        ui.add_space(12.0);
        card::card(
            ui,
            Icon::Layers,
            tr!("Keep candles on this computer"),
            Some(tr!(
                "A chart you opened before shows at once, also while MetaTrader is busy or closed. Settings ▸ Storage removes them."
            )),
            |ui| {
                card::switch(ui, &mut wanted.keep_candles);
            },
        );
    });

    if wanted != *settings {
        actions.push(MetaTraderAction::Save(wanted));
    }
}
