//! The Financials window: one, for whichever stock was last asked about.

use crate::clock::now_ms;
use crate::host::fundamentals::FundamentalsHost;
use crate::i18n::tr;
use crate::model::chart::events::new_york;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::ui::fundamentals::financials::{self, FinancialsState, Input, Place};
use degenview_fundamentals::{Part, Priority};
use degenview_market_core::InstrumentId;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The quote-demand owner of this window, clear of the tabs', sidebars' and alerts'.
const QUOTE_OWNER: u64 = 1 << 59;

/// How often the open window draws, as a workspace does. Nothing else wakes it for a quote (the
/// coordinator asks the root window), and its quote lease lapses unless it keeps drawing.
const FRAME_EVERY: Duration = Duration::from_millis(250);

/// Asks for `instrument`'s quote while the window draws, and for its next frame.
fn follow_quote(
    ctx: &egui::Context,
    coordinator: &WatchlistQuoteCoordinator,
    instrument: &InstrumentId,
) {
    // Leased: the demand lapses by itself once the window stops drawing.
    coordinator.set_sidebar_demand(QUOTE_OWNER, vec![instrument.clone()], true);
    ctx.request_repaint_after(FRAME_EVERY);
}

/// Where the window gets what it shows.
#[derive(Clone)]
pub(super) struct Sources {
    pub fundamentals: FundamentalsHost,
    pub quotes: WatchlistQuoteBook,
    pub coordinator: WatchlistQuoteCoordinator,
}

#[derive(Default)]
struct Shown {
    instrument: Option<InstrumentId>,
    view: FinancialsState,
}

/// A cheap handle; clones are the same window.
#[derive(Clone, Default)]
pub(super) struct FinancialsWindow {
    shown: Arc<Mutex<Shown>>,
}

fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-financials")
}

impl FinancialsWindow {
    /// Shows `instrument`'s financials, bringing the window forward if it is already open. With
    /// no `place` the window stays on the page it was on.
    pub(super) fn open(&self, ctx: &egui::Context, instrument: InstrumentId, place: Option<Place>) {
        let mut shown = lock(&self.shown);
        if shown.instrument.as_ref() != Some(&instrument) {
            shown.view.reset();
            shown.instrument = Some(instrument);
        }
        if let Some(place) = place {
            shown.view.go(place);
        }
        drop(shown);
        ctx.send_viewport_cmd_to(viewport_id(), egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Keeps the window up while a stock is chosen.
    pub(super) fn sync_viewport(&self, ctx: &egui::Context, sources: Option<Sources>) {
        let (Some(sources), Some(symbol)) = (
            sources,
            lock(&self.shown)
                .instrument
                .as_ref()
                .map(|instrument| instrument.symbol.clone()),
        ) else {
            return;
        };
        let builder = crate::ui::window::chrome::branded(
            egui::ViewportBuilder::default()
                .with_title(tr!("{symbol} financials", symbol = symbol))
                .with_inner_size([920.0, 700.0])
                .with_min_inner_size([financials::MIN_WIDTH, 480.0]),
        );
        let window = self.clone();
        ctx.show_viewport_deferred(viewport_id(), builder, move |ui, _class| {
            crate::native_bridge::repaint_title_bars();
            window.show(ui, &sources);
        });
    }

    fn show(&self, ui: &mut egui::Ui, sources: &Sources) {
        let mut shown = lock(&self.shown);
        if ui.input(|input| input.viewport().close_requested()) {
            shown.instrument = None;
            return;
        }
        let Shown { instrument, view } = &mut *shown;
        let Some(instrument) = instrument else {
            return;
        };
        let snapshot = sources.fundamentals.view(
            ui.ctx(),
            instrument,
            &[Part::Actions, Part::Filings, Part::Facts],
            Priority::Interactive,
        );
        follow_quote(ui.ctx(), &sources.coordinator, instrument);
        let price = sources
            .quotes
            .get(instrument)
            .and_then(|quote| quote.shown().last)
            .map(|last| (last, "USD"));
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(crate::ui::theme::chrome())
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ui, |ui| {
                if let Some(snapshot) = &snapshot {
                    let input = Input {
                        symbol: &instrument.symbol,
                        snapshot,
                        price,
                        today: new_york(now_ms()).0,
                    };
                    financials::show(ui, view, &input);
                }
            });
    }
}

#[cfg(test)]
mod tests;
