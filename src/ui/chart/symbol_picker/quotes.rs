//! The price of the highlighted market. A workspace and the script pickers both ask for it here.

use super::SymbolPicker;
use crate::i18n::tr;
use crate::model::watchlist::quote::{Freshness, WatchlistQuote};
use crate::service;
use crate::service::watchlist_quotes::QuoteAccess;
use eframe::egui;
use std::time::Duration;

/// How often an open picker is drawn, well inside the lease on its demand.
const FRAME_EVERY: Duration = Duration::from_secs(1);

/// The preview of a market whose price is not asked for by resting on it.
fn unread_quote() -> WatchlistQuote {
    WatchlistQuote {
        freshness: Freshness::Unsupported,
        note: Some(tr!("Add it to see its price").to_owned()),
        ..WatchlistQuote::default()
    }
}

fn feed_id() -> egui::Id {
    egui::Id::unique("symbol-picker-quotes")
}

/// Gives the pickers that have no workspace to feed them (the Pine editor's, a script alert's) the
/// app's quote feed, wherever they are drawn.
pub fn install_quotes(ctx: &egui::Context, quotes: QuoteAccess) {
    ctx.data_mut(|data| data.insert_temp(feed_id(), quotes));
}

pub(super) fn installed(ctx: &egui::Context) -> Option<QuoteAccess> {
    ctx.data(|data| data.get_temp(feed_id()))
}

impl SymbolPicker {
    /// Asks `quotes` for the market under the highlight, the only one priced, and returns what is
    /// known of it. The demand lapses by itself once `owner`'s picker stops being drawn.
    pub(crate) fn highlighted_quote(
        &self,
        ctx: &egui::Context,
        quotes: &QuoteAccess,
        owner: u64,
    ) -> Option<WatchlistQuote> {
        let highlighted = self.highlighted();
        let glanced = highlighted
            .as_ref()
            .is_none_or(|market| service::glances_quote(market.source, &market.symbol));
        quotes.coordinator.set_sidebar_demand(
            owner,
            highlighted.iter().filter(|_| glanced).cloned().collect(),
            true,
        );
        ctx.request_repaint_after(FRAME_EVERY);
        highlighted
            .as_ref()
            .and_then(|market| quotes.book.get(market))
            // Another consumer's price shows; without one the panel says why there is none.
            .or_else(|| (!glanced).then(unread_quote))
    }
}
