use super::*;
use crate::model::watchlist::quote::WatchlistQuote;
use degenview_market::error::ProviderError;
use degenview_market::venue::quotes::{Outcome, QuoteRequest};
use degenview_market_core::Listing;

/// The provider of a test that is not about quotes. Its sources are polled ones, so no socket opens
/// for them, and [`never_polled`] sees to it that no poll comes. A source without prices would not
/// do: the engine writes "no market quote" over a quote the test put in the book.
pub(super) struct Unasked;

impl QuoteProvider for Unasked {
    fn supply(&self, _: Listing) -> Supply {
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

pub(super) fn never_polled() -> Config {
    Config {
        poll_interval_ms: i64::MAX,
        ..Config::default()
    }
}

/// A sidebar that shows a market asks for its quote, and a test's own quote for it has to stay.
#[test]
fn a_tests_quotes_are_never_replaced() {
    let (looked, passes) = mpsc::channel();
    let book = WatchlistQuoteBook::default();
    let coordinator =
        WatchlistQuoteCoordinator::new(book.clone(), Arc::new(move || _ = looked.send(())));
    let market = InstrumentId::new(DataSource::Yahoo, "TSLA");
    let quote = |last| WatchlistQuote {
        last: Some(last),
        ..WatchlistQuote::default()
    };
    book.apply([(market.key(), quote(361.42))].into());
    coordinator.set_demand(1, vec![market.clone()], true);
    // The loop reports another market's change at the end of a pass. The second pass to report one
    // began after the first, so after the market was asked for: it had its chance to poll.
    let mut changes = 0.0;
    for _ in 0..2 {
        crate::service::work_queue::wait_until("the loop never ran", || {
            changes += 1.0;
            book.apply([("another".to_owned(), quote(changes))].into());
            passes.try_recv().is_ok()
        });
    }
    assert!(coordinator.has_subscriptions());
    assert_eq!(book.get(&market), Some(quote(361.42)));
    assert!(
        lock(&coordinator.inner.engine)
            .stream_products(DataSource::Yahoo)
            .is_empty(),
        "no socket"
    );
}
