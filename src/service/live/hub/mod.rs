//! One socket per market: the candle feeds of every reader share the connections of a venue.
//!
//! A chart's workspace and the Pine alerts each ask for the candles of some markets at a base
//! interval (`LiveFeed::connect`), and a 1-minute chart and a 22-minute alert both need the
//! venue's 1-minute stream. The hub keeps, per `(listing, base interval)`, the connections that
//! carry the markets anyone asked for, once each, and hands every candle to each subscriber that
//! wants its market. A reader that asks for markets nobody carries opens a connection for just
//! those; the connections of the others are never touched, so they see no gap. A connection ends
//! when no subscriber wants any of its markets.

use super::LiveInbox;
use crate::service::notify::Notify;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// What one reader of a feed has asked for and received.
pub(super) struct Subscription {
    pub(super) inbox: Arc<LiveInbox>,
    /// The markets it wants, by [`DataSource::id_key`]: a venue spells one market several ways.
    wanted: HashSet<String>,
    disconnects: AtomicUsize,
    notify: Notify,
}

impl Subscription {
    pub(super) fn new(source: DataSource, symbols: &[VenueSymbol], notify: Notify) -> Arc<Self> {
        Arc::new(Self {
            inbox: Arc::default(),
            wanted: symbols
                .iter()
                .map(|symbol| source.id_key(symbol.as_str()))
                .collect(),
            disconnects: AtomicUsize::new(0),
            notify,
        })
    }

    /// Whether a connection broke since the last call, on a market this reader wants.
    pub(super) fn took_gap(&self) -> bool {
        self.disconnects.swap(0, Ordering::AcqRel) > 0
    }

    fn wants_any(&self, keys: &HashSet<String>) -> bool {
        !self.wanted.is_disjoint(keys)
    }
}

/// What stops the threads of one connection.
pub(super) struct LiveLink {
    stopped: AtomicBool,
}

impl LiveLink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            stopped: AtomicBool::new(false),
        })
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    pub(super) fn stopped(&self) -> &AtomicBool {
        &self.stopped
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

type Subscribers = Arc<Mutex<Vec<Arc<Subscription>>>>;

/// Where a connection's threads report: its candles and its breaks go to the group's subscribers.
pub(super) struct Sink {
    source: DataSource,
    subscribers: Subscribers,
    keys: HashSet<String>,
    pub(super) link: Arc<LiveLink>,
}

impl Sink {
    /// Hands candles to the subscribers that want their markets, waking each once.
    pub(super) fn deliver(&self, updates: Vec<(String, Kline)>) {
        let subscribers = lock(&self.subscribers).clone();
        let mut woken = vec![false; subscribers.len()];
        for (symbol, kline) in updates {
            let key = self.source.id_key(&symbol);
            for (index, subscriber) in subscribers.iter().enumerate() {
                if subscriber.wanted.contains(&key) {
                    subscriber.inbox.push(symbol.clone(), kline.clone());
                    woken[index] = true;
                }
            }
        }
        for (subscriber, woken) in subscribers.iter().zip(woken) {
            if woken {
                subscriber.notify.notify();
            }
        }
    }

    /// The socket went down (not because it was stopped): candles of its markets may be missing.
    pub(super) fn disconnected(&self) {
        if self.link.is_stopped() {
            return;
        }
        for subscriber in lock(&self.subscribers).iter() {
            if subscriber.wants_any(&self.keys) {
                subscriber.disconnects.fetch_add(1, Ordering::AcqRel);
                subscriber.notify.notify();
            }
        }
    }
}

struct Connection {
    keys: HashSet<String>,
    link: Arc<LiveLink>,
}

#[derive(Default)]
struct Group {
    subscribers: Subscribers,
    connections: Vec<Connection>,
}

/// What opens the sockets for some markets: it starts the threads of one connection, reporting
/// to `sink`, and says whether the venue can carry them.
pub(super) type Open<'a> = &'a dyn Fn(&[VenueSymbol], &Arc<Sink>) -> bool;

#[derive(Default)]
pub(super) struct Hub {
    groups: Mutex<std::collections::HashMap<(Listing, Timeframe), Group>>,
}

static HUB: LazyLock<Hub> = LazyLock::new(Hub::default);

pub(super) fn hub() -> &'static Hub {
    &HUB
}

impl Hub {
    /// A reader's interest in `symbols` of `listing` at `base`, with a connection for the markets
    /// nobody carries yet; `None` when the venue cannot carry them.
    pub(super) fn subscribe(
        &self,
        listing: Listing,
        base: Timeframe,
        symbols: &[VenueSymbol],
        notify: Notify,
        open: Open<'_>,
    ) -> Option<Arc<Subscription>> {
        let source = listing.source;
        let subscription = Subscription::new(source, symbols, notify);
        let mut groups = lock(&self.groups);
        let group = groups.entry((listing, base)).or_default();
        let uncovered: Vec<VenueSymbol> = symbols
            .iter()
            .filter(|symbol| {
                let key = source.id_key(symbol.as_str());
                !group
                    .connections
                    .iter()
                    .any(|connection| connection.keys.contains(&key))
            })
            .cloned()
            .collect();
        // Subscribed first: a candle that arrives as the socket opens is not lost.
        lock(&group.subscribers).push(subscription.clone());
        if !uncovered.is_empty() {
            let link = LiveLink::new();
            let keys: HashSet<String> = uncovered
                .iter()
                .map(|symbol| source.id_key(symbol.as_str()))
                .collect();
            let sink = Arc::new(Sink {
                source,
                subscribers: group.subscribers.clone(),
                keys: keys.clone(),
                link: link.clone(),
            });
            if open(&uncovered, &sink) {
                group.connections.push(Connection { keys, link });
            } else {
                lock(&group.subscribers).retain(|other| !Arc::ptr_eq(other, &subscription));
                if group.connections.is_empty() && lock(&group.subscribers).is_empty() {
                    groups.remove(&(listing, base));
                }
                return None;
            }
        }
        Some(subscription)
    }

    /// The reader is gone: the connections nobody wants any more end.
    pub(super) fn unsubscribe(
        &self,
        listing: Listing,
        base: Timeframe,
        subscription: &Arc<Subscription>,
    ) {
        let mut groups = lock(&self.groups);
        let Some(group) = groups.get_mut(&(listing, base)) else {
            return;
        };
        let remaining = {
            let mut subscribers = lock(&group.subscribers);
            subscribers.retain(|other| !Arc::ptr_eq(other, subscription));
            subscribers.clone()
        };
        group.connections.retain(|connection| {
            let wanted = remaining
                .iter()
                .any(|subscriber| subscriber.wants_any(&connection.keys));
            if !wanted {
                connection.link.stop();
            }
            wanted
        });
        if remaining.is_empty() {
            groups.remove(&(listing, base));
        }
    }

    /// The live connections of `listing` at `base`, for tests.
    #[cfg(test)]
    pub(super) fn connections(&self, listing: Listing, base: Timeframe) -> usize {
        lock(&self.groups)
            .get(&(listing, base))
            .map_or(0, |group| group.connections.len())
    }
}

#[cfg(test)]
mod tests;
