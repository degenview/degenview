use crate::model::watchlist::chart_price::ChartObservation;
use crate::model::watchlist::quote::WatchlistQuote;
use degenview_market_core::InstrumentId;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Latest quotes by `InstrumentId::key()`. Nothing here is persisted. A cheap handle:
/// clones share the same quotes, so the coordinator writes and the UI reads.
#[derive(Clone, Default)]
pub struct WatchlistQuoteBook {
    inner: Arc<Inner>,
}

/// How long a workspace's charts count after it last said what they hold. A tab that is not on
/// screen stops updating (unless a script alert watches it) and so stops saying: what its charts
/// held then is no longer the market's price, however fresh it would still read by its own age,
/// and the row's own quote is newer.
const CHART_SEEN_MS: i64 = 3_000;

/// What one workspace's charts hold, by instrument key, and when it last said so.
struct Published {
    seen_ms: AtomicI64,
    held: HashMap<String, ChartObservation>,
}

#[derive(Default)]
struct Inner {
    quotes: RwLock<HashMap<String, WatchlistQuote>>,
    /// The time each price is known to be no older than, by instrument key. Apart from the quotes,
    /// so that the same price given again is no change.
    received: RwLock<HashMap<String, i64>>,
    /// When each market was last asked for without getting a price, by instrument key.
    unanswered: RwLock<HashMap<String, i64>>,
    /// What each workspace's charts hold, by workspace: a row reads it from whichever window it
    /// is drawn in.
    charted: RwLock<HashMap<u64, Published>>,
    revision: AtomicU64,
}

impl WatchlistQuoteBook {
    pub fn get(&self, instrument: &InstrumentId) -> Option<WatchlistQuote> {
        self.get_by_key(&instrument.key())
    }

    pub fn get_by_key(&self, key: &str) -> Option<WatchlistQuote> {
        self.inner.quotes.read().ok()?.get(key).cloned()
    }

    /// The time the price of `instrument` is known to be no older than: when its provider was asked
    /// for it, or when its socket's tick arrived. A quote's label is of when it was last judged:
    /// whoever acts on a price judges it again by this, as nothing judges one while the feed is held
    /// up or the computer sleeps.
    pub fn received_ms(&self, instrument: &InstrumentId) -> Option<i64> {
        let received = self.inner.received.read().ok()?;
        received.get(&instrument.key()).copied()
    }

    /// Notes how old prices may be ([`Self::received_ms`]). Called after [`Self::apply`], so a price
    /// is never taken for newer than it is.
    pub fn note_received(&self, prices: impl IntoIterator<Item = (String, i64)>) {
        if let Ok(mut received) = self.inner.received.write() {
            received.extend(prices);
        }
    }

    /// When `instrument` was last asked for without getting a price, whatever the reason.
    pub fn unanswered_ms(&self, instrument: &InstrumentId) -> Option<i64> {
        let unanswered = self.inner.unanswered.read().ok()?;
        unanswered.get(&instrument.key()).copied()
    }

    pub fn note_unanswered(&self, asked: impl IntoIterator<Item = (String, i64)>) {
        if let Ok(mut unanswered) = self.inner.unanswered.write() {
            unanswered.extend(asked);
        }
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
            .filter(|published| now_ms - published.seen_ms.load(Ordering::Relaxed) <= CHART_SEEN_MS)
            .filter_map(|published| published.held.get(&key))
            .filter(|observed| observed.is_present(market, now_ms))
            .max_by_key(|observed| observed.provided_ms);
        Some(match newest {
            Some(observed) => quote.at_chart_price(market, observed.price, observed.provided_ms),
            None => quote,
        })
    }

    /// Says what the charts of `workspace` hold at `now_ms`. Called every frame the workspace
    /// updates, so a reading unchanged takes no write lock.
    pub fn observe_charts(
        &self,
        workspace: u64,
        observed: HashMap<String, ChartObservation>,
        now_ms: i64,
    ) {
        if let Ok(charted) = self.inner.charted.read()
            && charted
                .get(&workspace)
                .map_or(observed.is_empty(), |published| published.held == observed)
        {
            if let Some(published) = charted.get(&workspace) {
                published.seen_ms.store(now_ms, Ordering::Relaxed);
            }
            return;
        }
        let Ok(mut charted) = self.inner.charted.write() else {
            return;
        };
        if observed.is_empty() {
            charted.remove(&workspace);
        } else {
            charted.insert(
                workspace,
                Published {
                    seen_ms: AtomicI64::new(now_ms),
                    held: observed,
                },
            );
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
        for times in [&self.inner.received, &self.inner.unanswered] {
            if let Ok(mut times) = times.write() {
                for key in keys {
                    times.remove(key);
                }
            }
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
        book.observe_charts(1, reading(10.0), 0);
        let revision = book.revision();
        book.observe_charts(1, reading(10.0), 0);
        assert_eq!(book.revision(), revision);
        book.observe_charts(1, reading(11.0), 0);
        assert_eq!(book.revision(), revision + 1);
        book.observe_charts(1, HashMap::new(), 0);
        assert_eq!(book.revision(), revision + 2);
        book.observe_charts(1, HashMap::new(), 0);
        assert_eq!(book.revision(), revision + 2);
    }

    #[test]
    fn a_price_given_again_is_newer_without_being_a_change() {
        let book = WatchlistQuoteBook::default();
        let id = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        assert_eq!(book.received_ms(&id), None);
        for at_ms in [1_000, 6_000] {
            book.apply(HashMap::from([(id.key(), quote(1.0))]));
            book.note_received([(id.key(), at_ms)]);
            assert_eq!(book.received_ms(&id), Some(at_ms));
        }
        assert_eq!(book.revision(), 1);
        book.remove(&[id.key()]);
        assert_eq!(book.received_ms(&id), None);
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
