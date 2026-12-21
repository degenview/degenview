use crate::model::watchlist::chart_price::ChartObservation;
use crate::model::watchlist::quote::WatchlistQuote;
use degenview_market_core::InstrumentId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Latest quotes by `InstrumentId::key()`. Nothing here is persisted. A cheap handle:
/// clones share the same quotes, so the coordinator writes and the UI reads.
#[derive(Clone, Default)]
pub struct WatchlistQuoteBook {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    quotes: RwLock<HashMap<String, WatchlistQuote>>,
    /// What each workspace's charts hold, by workspace and instrument key: a row reads it from
    /// whichever window it is drawn in.
    charted: RwLock<HashMap<u64, HashMap<String, ChartObservation>>>,
    revision: AtomicU64,
}

impl WatchlistQuoteBook {
    pub fn get(&self, instrument: &InstrumentId) -> Option<WatchlistQuote> {
        self.get_by_key(&instrument.key())
    }

    pub fn get_by_key(&self, key: &str) -> Option<WatchlistQuote> {
        self.inner.quotes.read().ok()?.get(key).cloned()
    }

    /// The quote a watchlist row shows: the book's, at the price a chart of the market shows
    /// while one, in any window, has it current (see [`ChartObservation::is_present`] and
    /// [`WatchlistQuote::at_chart_price`]). The quote in the book, which alerts and the MCP read,
    /// is not changed.
    pub fn get_at_chart(&self, instrument: &InstrumentId, now_ms: i64) -> Option<WatchlistQuote> {
        let key = instrument.key();
        let quote = self.get_by_key(&key)?;
        let Ok(charted) = self.inner.charted.read() else {
            return Some(quote);
        };
        let market = (instrument.symbol.as_str(), instrument.source);
        // Of several charts of one market, the one answered last.
        let newest = charted
            .values()
            .filter_map(|held| held.get(&key))
            .filter(|observed| observed.is_present(market, now_ms))
            .max_by_key(|observed| observed.provided_ms);
        Some(match newest {
            Some(observed) => quote.at_chart_price(market, observed.price, observed.provided_ms),
            None => quote,
        })
    }

    /// Replaces what the charts of `workspace` hold. Called every frame, so it takes the write
    /// lock only when something changed.
    pub fn observe_charts(&self, workspace: u64, observed: HashMap<String, ChartObservation>) {
        if let Ok(charted) = self.inner.charted.read()
            && charted
                .get(&workspace)
                .map_or(observed.is_empty(), |held| *held == observed)
        {
            return;
        }
        let Ok(mut charted) = self.inner.charted.write() else {
            return;
        };
        if observed.is_empty() {
            charted.remove(&workspace);
        } else {
            charted.insert(workspace, observed);
        }
        // A row or a tab showing a chart's price changed with it: sorted lists re-sort and every
        // window repaints, as for a new quote.
        self.inner.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Bumps whenever any quote changes, so a sorted list knows when to re-sort.
    pub fn revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Acquire)
    }

    /// Forgets quotes nobody asks for any more. Returns whether any was held.
    pub fn remove(&self, keys: &[String]) -> bool {
        let Ok(mut quotes) = self.inner.quotes.write() else {
            return false;
        };
        let before = quotes.len();
        for key in keys {
            quotes.remove(key);
        }
        let changed = quotes.len() != before;
        if changed {
            self.inner.revision.fetch_add(1, Ordering::AcqRel);
        }
        changed
    }

    /// Replaces quotes for the given keys; an unchanged quote does not count as a change.
    /// Returns whether anything changed.
    pub fn apply(&self, updates: HashMap<String, WatchlistQuote>) -> bool {
        let Ok(mut quotes) = self.inner.quotes.write() else {
            return false;
        };
        let mut changed = false;
        for (key, quote) in updates {
            if quotes.get(&key) != Some(&quote) {
                quotes.insert(key, quote);
                changed = true;
            }
        }
        if changed {
            self.inner.revision.fetch_add(1, Ordering::AcqRel);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::watchlist::quote::Freshness;
    use degenview_market_core::DataSource;

    fn quote(last: f64) -> WatchlistQuote {
        WatchlistQuote {
            last: Some(last),
            freshness: Freshness::Live,
            ..WatchlistQuote::default()
        }
    }

    #[test]
    fn clones_share_quotes_and_unchanged_writes_do_not_bump_the_revision() {
        let book = WatchlistQuoteBook::default();
        let reader = book.clone();
        let id = InstrumentId::new(DataSource::Binance, "btcusdt");
        assert!(reader.get(&id).is_none());

        let update = || HashMap::from([(id.key(), quote(1.0))]);
        assert!(book.apply(update()));
        assert_eq!(reader.get(&id).and_then(|quote| quote.last), Some(1.0));
        assert_eq!(reader.revision(), 1);

        assert!(!book.apply(update()), "same quote again is not a change");
        assert_eq!(reader.revision(), 1);

        assert!(book.apply(HashMap::from([(id.key(), quote(2.0))])));
        assert_eq!(reader.revision(), 2);
    }

    /// A chart's price moves a row or a tab as a quote does, so every window repaints and sorted
    /// lists re-sort; the same reading again changes nothing.
    #[test]
    fn a_chart_reading_bumps_the_revision_only_when_it_changes() {
        use crate::model::watchlist::chart_price::ChartObservation;
        use degenview_market_core::market::session::SessionMode;
        let book = WatchlistQuoteBook::default();
        let reading = |price| {
            HashMap::from([(
                "k".to_owned(),
                ChartObservation {
                    price,
                    provided_ms: 1,
                    bar_close_ms: 1,
                    poll_ms: 1,
                    session: SessionMode::Regular,
                },
            )])
        };
        book.observe_charts(1, reading(10.0));
        let revision = book.revision();
        book.observe_charts(1, reading(10.0));
        assert_eq!(book.revision(), revision);
        book.observe_charts(1, reading(11.0));
        assert_eq!(book.revision(), revision + 1);
        book.observe_charts(1, HashMap::new());
        assert_eq!(book.revision(), revision + 2);
        book.observe_charts(1, HashMap::new());
        assert_eq!(book.revision(), revision + 2);
    }

    #[test]
    fn removing_forgets_quotes_and_bumps_the_revision_only_when_one_was_held() {
        let book = WatchlistQuoteBook::default();
        let id = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        book.apply(HashMap::from([(id.key(), quote(1.0))]));
        let revision = book.revision();
        assert!(!book.remove(&["BINANCE:ETHUSDT".to_owned()]));
        assert_eq!(book.revision(), revision);
        assert!(book.remove(&[id.key()]));
        assert!(book.get(&id).is_none());
        assert_eq!(book.revision(), revision + 1);
    }

    #[test]
    fn lookup_is_case_insensitive_where_the_provider_is() {
        let book = WatchlistQuoteBook::default();
        book.apply(HashMap::from([(
            InstrumentId::new(DataSource::Binance, "BTCUSDT").key(),
            quote(5.0),
        )]));
        assert!(
            book.get(&InstrumentId::new(DataSource::Binance, "btcusdt"))
                .is_some()
        );
    }
}
