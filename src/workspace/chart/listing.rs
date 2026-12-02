//! What the workspace's stock charts are listed as (company and exchange), for their headers.
//!
//! The asset list is a download, so a frame only asks the book: a ticker not held yet is fetched on
//! a worker, and the header shows the ticker alone until the answer comes. An answer lasts the
//! session (a company does not change name under a chart); a failure (no key yet, no network) is
//! asked again after `RETRY`.

use super::super::*;
use crate::service::notify::Notify;
use crate::service::work_queue::{self, PendingMap};
use degenview_market::error::ProviderError;
use degenview_market::venue::search::StockListing;
use std::collections::HashMap;

/// How long a failed lookup is left alone.
const RETRY: Duration = Duration::from_secs(300);
/// Lookups under way at once; they share one download, so more would only queue.
const AT_ONCE: usize = 4;

type Answer = Result<Option<StockListing>, ProviderError>;

enum Held {
    Listed(Option<StockListing>),
    Failed(Instant),
}

pub(in crate::workspace) struct StockListings {
    held: HashMap<String, Held>,
    pending: PendingMap<String, Answer>,
    fetch: fn(&str) -> Answer,
}

impl Default for StockListings {
    fn default() -> Self {
        Self::fetching(crate::service::stock_listing)
    }
}

impl StockListings {
    fn fetching(fetch: fn(&str) -> Answer) -> Self {
        Self {
            held: HashMap::new(),
            pending: PendingMap::new(AT_ONCE),
            fetch,
        }
    }

    /// What `ticker` is listed as, once it is known; starts the lookup the first time it is asked.
    fn get(&mut self, ticker: &str, notify: Option<Notify>) -> Option<StockListing> {
        self.settle();
        let key = ticker.to_uppercase();
        match self.held.get(&key) {
            Some(Held::Listed(listing)) => return listing.clone(),
            Some(Held::Failed(at)) if at.elapsed() < RETRY => return None,
            _ => {}
        }
        let fetch = self.fetch;
        let asked = key.clone();
        self.pending.start_with(&key, || {
            work_queue::start_for(DataSource::Alpaca, notify, move || fetch(&asked))
        });
        None
    }

    /// Takes in the lookups that ended.
    fn settle(&mut self) {
        for (ticker, answer) in self.pending.take_ended() {
            let held = match answer {
                Some(Ok(listing)) => Held::Listed(listing),
                Some(Err(_)) | None => Held::Failed(Instant::now()),
            };
            self.held.insert(ticker, held);
        }
    }
}

impl ChartWorkspace {
    /// Gives every Alpaca stock chart what its market is listed as, once known.
    pub(in crate::workspace) fn sync_stock_listings(&mut self, ctx: &egui::Context) {
        for chart in &mut self.charts {
            let listing = (chart.is_market() && chart.source == DataSource::Alpaca)
                .then(|| self.listings.get(&chart.symbol, Some(ctx.into())))
                .flatten();
            chart.chart.set_listing(listing);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn apple(_: &str) -> Answer {
        Ok(Some(StockListing {
            company: "Apple Inc.".to_owned(),
            exchange: Some("NASDAQ".to_owned()),
        }))
    }

    fn no_key(_: &str) -> Answer {
        Err(ProviderError::new(
            DataSource::Alpaca,
            degenview_market::error::ErrorKind::MissingKey,
        ))
    }

    fn ask(book: &mut StockListings, ticker: &str) -> Option<StockListing> {
        for _ in 0..200 {
            if let Some(listing) = book.get(ticker, None) {
                return Some(listing);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn a_ticker_is_looked_up_once_and_then_held_in_any_case() {
        let mut book = StockListings::fetching(apple);
        assert!(
            book.get("aapl", None).is_none(),
            "the first ask only starts it"
        );
        let listing = ask(&mut book, "AAPL").expect("listed");
        assert_eq!(listing.company, "Apple Inc.");
        assert_eq!(
            book.get("aapl", None),
            Some(listing),
            "held, not asked again"
        );
        assert!(!book.pending.contains(&"AAPL".to_owned()));
    }

    #[test]
    fn a_failure_is_left_alone_until_the_retry() {
        let mut book = StockListings::fetching(no_key);
        assert!(ask(&mut book, "AAPL").is_none());
        assert!(matches!(book.held.get("AAPL"), Some(Held::Failed(_))));
        assert!(book.get("AAPL", None).is_none());
        assert!(
            !book.pending.contains(&"AAPL".to_owned()),
            "no new lookup yet"
        );
        book.held
            .insert("AAPL".to_owned(), Held::Failed(Instant::now() - RETRY));
        book.get("AAPL", None);
        assert!(book.pending.contains(&"AAPL".to_owned()), "asked again");
    }
}
