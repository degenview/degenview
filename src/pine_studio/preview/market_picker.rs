//! The market the preview tries the script on, chosen in the app's symbol picker, so whatever a
//! chart takes a script on can be tested: a formula of markets too.

use super::{PreviewMarket, PreviewState};
use crate::ui::chart::symbol_picker::ScriptPick;
use degenview_market_core::DataSource;
use eframe::egui;

impl PreviewState {
    /// Opens the picker, searching for the market on the preview.
    pub(in crate::pine_studio) fn open_market_picker(&mut self) {
        self.market_picker
            .open_for_script(&self.market.ticker, Some(self.market.source));
    }

    pub(in crate::pine_studio) fn picking_market(&self) -> bool {
        self.market_picker.is_open()
    }

    /// Draws the picker while it is open and takes its pick. Returns the provider whose keys it
    /// asked to set.
    pub(in crate::pine_studio) fn market_picker(
        &mut self,
        ctx: &egui::Context,
    ) -> Option<DataSource> {
        match self.market_picker.show_for_script(ctx)? {
            ScriptPick::Market(instrument) => {
                self.select_market(PreviewMarket {
                    ticker: instrument.symbol,
                    source: instrument.source,
                });
                ctx.request_repaint();
                None
            }
            ScriptPick::Settings(source) => Some(source),
        }
    }
}
