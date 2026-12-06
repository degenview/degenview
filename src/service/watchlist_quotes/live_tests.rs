//! The watchlist quote service against the real providers. Run with
//! `cargo test -p degenview --lib watchlist_quotes::live_tests -- --ignored --nocapture`.

use super::provider::{LiveProvider, QuoteProvider};
use super::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::model::watchlist::quote::Freshness;
use degenview_market::venue::quotes::QuoteRequest;
use degenview_market_core::{DataSource, InstrumentId};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A chart's countdown reads the book: a biquote market is `Live` only while biquote says it is
/// open, whether the price came from a poll or from the socket's ticks.
#[test]
#[ignore = "needs the network"]
fn live_biquote_quotes_read_live_only_for_the_markets_it_says_are_open() {
    let ids = ["BTCUSD", "EURUSD", "XAUUSD", "US500", "AAPL", "USDTRY_HKN"];
    let asked: Vec<_> = ids
        .map(|id| QuoteRequest::plain(DataSource::Biquote, id))
        .into();
    let answered = LiveProvider::app()
        .quotes(DataSource::Biquote.into(), &asked)
        .expect("quotes")
        .quotes;
    let markets: Vec<_> = ids
        .map(|id| InstrumentId::new(DataSource::Biquote, id))
        .into();

    let book = WatchlistQuoteBook::default();
    let coordinator = WatchlistQuoteCoordinator::new(book.clone(), Arc::new(|| {}));
    // The way a chart's countdown asks.
    coordinator.set_sidebar_demand(1 << 57, markets.clone(), true);

    // Long enough for the first poll, and for the socket's first ticks to come after it.
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut checked = 0;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_secs(2));
        // Asked again each round, as the chart does every frame.
        coordinator.set_sidebar_demand(1 << 57, markets.clone(), true);
        checked = 0;
        for (id, market) in ids.iter().zip(&markets) {
            let Some(quote) = book.get(market) else {
                continue;
            };
            let open = !answered[*id].market_closed;
            println!("{id}: open {open}, book {:?}", quote.freshness);
            assert_eq!(
                quote.freshness == Freshness::Live,
                open,
                "{id}: {:?}",
                quote.freshness
            );
            checked += 1;
        }
    }
    assert_eq!(checked, ids.len(), "every market was answered");
}
