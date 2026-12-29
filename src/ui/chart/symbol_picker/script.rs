//! The picker as a script's market choice: what Pine Studio tries a script on, and what a script
//! alert watches. Neither has a chart, a watchlist or a portfolio behind it, and both offer the
//! markets a chart takes a script on ([`DataSource::takes_indicators`]).

use super::{Env, Output, PickMode, SymbolPicker, quotes, search};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui;

/// What the picker asked its host for.
#[derive(Debug, PartialEq)]
pub enum ScriptPick {
    Market(InstrumentId),
    /// Open Settings where this provider's keys are set; the picker stays open.
    Settings(DataSource),
}

impl SymbolPicker {
    /// Opens the picker, searching for `current`, to choose the market a script runs on.
    pub(crate) fn open_for_script(&mut self, current: &str, source: Option<DataSource>) {
        self.open_for(current, source, PickMode::Script);
    }

    /// [`Self::show`] for a picker opened with [`Self::open_for_script`].
    pub(crate) fn show_for_script(&mut self, ctx: &egui::Context) -> Option<ScriptPick> {
        if self.wants_own_series() {
            self.set_own_series(search::own_series());
        }
        let quote = quotes::installed(ctx)
            .filter(|_| self.is_open())
            .and_then(|quotes| self.highlighted_quote(ctx, &quotes, self.script_quote_owner));
        let env = Env {
            on_tab: &[],
            quote: quote.as_ref(),
            replacing: None,
            overlaid: &[],
            can_overlay: false,
            cards_on_tab: &[],
            in_list: &[],
        };
        match self.show(ctx, &env)? {
            Output::Replace(result) => Some(ScriptPick::Market(InstrumentId::new(
                result.source,
                result.full_symbol,
            ))),
            Output::OpenAlpacaSettings => Some(ScriptPick::Settings(DataSource::Alpaca)),
            Output::OpenOandaSettings => Some(ScriptPick::Settings(DataSource::Oanda)),
            Output::OpenForexComSettings => Some(ScriptPick::Settings(DataSource::ForexCom)),
            Output::OpenTiingoSettings => Some(ScriptPick::Settings(DataSource::Tiingo)),
            Output::OpenBitpandaSettings => Some(ScriptPick::Settings(DataSource::Bitpanda)),
            Output::OpenTwelveDataSettings => Some(ScriptPick::Settings(DataSource::TwelveData)),
            // A script's market is only ever replaced.
            Output::Add(_)
            | Output::Overlay(_)
            | Output::AddCard(_)
            | Output::Watchlist(_)
            | Output::WatchlistCard(_) => None,
        }
    }
}
