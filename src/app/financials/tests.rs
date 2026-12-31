use super::*;
use crate::service::watchlist_quotes::{Config, QuoteProvider, SIDEBAR_LEASE_MS, Supply};
use degenview_market::error::ProviderError;
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market_core::{DataSource, Listing};
use std::time::Duration;

struct NoNetwork;

impl QuoteProvider for NoNetwork {
    fn supply(&self, _: degenview_market_core::Listing) -> Supply {
        Supply::Polled
    }

    fn quotes(&self, _: Listing, _: &[QuoteRequest]) -> Result<Outcome, ProviderError> {
        Ok(Outcome::default())
    }

    fn batch_size(&self, _: Listing) -> usize {
        usize::MAX
    }

    fn resolve_chain(&self, _: DataSource, _: &str) -> Option<String> {
        None
    }
}

#[test]
fn the_window_asks_to_draw_again_well_inside_its_quote_lease() {
    let coordinator = WatchlistQuoteCoordinator::with_provider(
        WatchlistQuoteBook::default(),
        Arc::new(|| {}),
        Arc::new(NoNetwork),
        Config::default(),
    );
    let stock = InstrumentId::new(DataSource::Alpaca, "AAPL");
    let ctx = egui::Context::default();
    let frame = || {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            follow_quote(ui.ctx(), &coordinator, &stock);
        });
        output.textures_delta.clear();
        output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    // The first frames of a context are repainted at once whatever is asked.
    frame();
    frame();
    let delay = frame();
    assert!(coordinator.has_subscriptions());
    assert!(
        delay < Duration::from_millis(SIDEBAR_LEASE_MS as u64 / 2),
        "{delay:?}"
    );
    coordinator.release(QUOTE_OWNER);
}
