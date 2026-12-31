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
    let coordinator = WatchlistQuoteCoordinator::live(book.clone(), Arc::new(|| {}));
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

/// A price alert reads the book's trade time: a busy market's row has a recent one from its
/// trades, and a market that did not trade shows its last price without one.
#[test]
#[ignore = "needs the network"]
fn live_bitstamp_rows_have_a_trade_time_only_where_something_traded() {
    let [busy, quiet] =
        ["BTCUSD", "BTCEURCV"].map(|id| InstrumentId::new(DataSource::Bitstamp, id));
    let book = WatchlistQuoteBook::default();
    let coordinator = WatchlistQuoteCoordinator::live(book.clone(), Arc::new(|| {}));
    coordinator.set_demand(1 << 57, vec![busy.clone(), quiet.clone()], true);

    // Several polls, with the socket's trades between them.
    std::thread::sleep(Duration::from_secs(35));

    let row = book.get(&busy).expect("a busy row");
    println!("{row:?}");
    let age = crate::clock::now_ms() - row.timestamp_ms.expect("it traded");
    assert!(age < 45_000, "{age} ms");
    assert!(row.change.is_some() && row.volume.is_some(), "{row:?}");

    let row = book.get(&quiet).expect("a quiet row");
    println!("{row:?}");
    assert!(row.last.is_some());
    assert_eq!(row.freshness, Freshness::Live);
    assert_eq!(row.timestamp_ms, None, "no trade, no time");
}
