//! One set of sockets per venue and candle length: the candle feeds of every reader share it.
//!
//! A chart's workspace and the Pine alerts each ask for the candles of some markets at a base
//! interval (`LiveFeed::connect`), and a 1-minute chart and a 22-minute alert both need the
//! venue's 1-minute stream. The hub keeps, per `(listing, base interval)`, one connection set that
//! carries the union of the markets anyone asked for, and hands every candle to each subscriber
//! that wants its market.
//!
//! When the union changes (a market is added, or nobody wants one any more) the set is rebuilt for
//! the new union, so the venue's own limits are the venue's to apply (`CandleStream::open` splits
//! markets over connections) and a market nobody wants cannot keep a connection failing (Hyperliquid
//! closes the whole socket on a name it does not list). The old set keeps serving until the new one
//! is up, so a rebuild is no gap. A connection that breaks is a gap for the markets it carried and
//! for no others.

use super::LiveInbox;
use crate::service::notify::Notify;
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// What one reader of a feed has asked for and received.
pub(super) struct Subscription {
    pub(super) inbox: Arc<LiveInbox>,
    symbols: Vec<VenueSymbol>,
    /// The markets it wants, by [`DataSource::id_key`]: a venue spells one market several ways.
    wanted: HashSet<String>,
    /// The markets (by id key) whose connection broke since the last call of `take_gaps`.
    pub(super) gaps: Mutex<HashSet<String>>,
    notify: Notify,
}

impl Subscription {
    fn new(source: DataSource, symbols: &[VenueSymbol], notify: Notify) -> Arc<Self> {
        Arc::new(Self {
            inbox: Arc::default(),
            symbols: symbols.to_vec(),
            wanted: symbols
                .iter()
                .map(|symbol| source.id_key(symbol.as_str()))
                .collect(),
            gaps: Mutex::default(),
            notify,
        })
    }

    /// The markets of this reader whose connection broke since the last call: candles of theirs
    /// may be missing. Others are not named, however many connections the feed has.
    pub(super) fn take_gaps(&self) -> HashSet<String> {
        std::mem::take(&mut lock(&self.gaps))
    }
}

/// What stops the threads of one connection set.
pub(super) struct LiveLink {
    stopped: AtomicBool,
}

impl LiveLink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            stopped: AtomicBool::new(false),
        })
    }

    pub(super) fn stopped(&self) -> &AtomicBool {
        &self.stopped
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

type Subscribers = Arc<Mutex<Vec<Arc<Subscription>>>>;

/// One connection set: the sessions the venue opened for a union of markets.
pub(super) struct Wiring {
    source: DataSource,
    subscribers: Subscribers,
    keys: HashSet<String>,
    pub(super) link: Arc<LiveLink>,
    /// Socket threads bring a set up without the hub's lock: whether it is up, and what that or
    /// its end does to the older sets, is read and changed in one hold of this.
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    /// Sessions that have not been up yet.
    pending: usize,
    /// Older sets to end when this one is up.
    retiring: Vec<Arc<Wiring>>,
}

impl Wiring {
    fn new(source: DataSource, subscribers: Subscribers, keys: HashSet<String>) -> Arc<Self> {
        Arc::new(Self {
            source,
            subscribers,
            keys,
            link: LiveLink::new(),
            progress: Mutex::default(),
        })
    }

    /// The venue opened `sessions` for this set; the older ones end when all have been up.
    pub(super) fn expect(&self, sessions: usize) {
        lock(&self.progress).pending = sessions;
        if sessions == 0 {
            self.retire();
        }
    }

    /// A session of this set is up (once each). A set that was stopped serves nothing, so a
    /// session that connects late does not end the older sets.
    pub(super) fn session_up(&self) {
        {
            let mut progress = lock(&self.progress);
            if self.link.is_stopped() || progress.pending == 0 {
                return;
            }
            progress.pending -= 1;
            if progress.pending > 0 {
                return;
            }
        }
        self.retire();
    }

    fn retire(&self) {
        let retiring = std::mem::take(&mut lock(&self.progress).retiring);
        for old in retiring {
            old.stop();
        }
    }

    /// Ends the set and every older one it was waiting to replace.
    fn stop(&self) {
        {
            // Under the lock, so no session comes up between the flag and what it guards.
            let _progress = lock(&self.progress);
            self.link.stopped.store(true, Ordering::Release);
        }
        self.retire();
    }

    /// `old`, the set this one replaces, is in `retiring` and ends when this one is up. If it has
    /// never been up it serves nothing: it ends now, and the older sets it was waiting to replace
    /// wait for this one instead.
    fn end_if_never_up(&self, old: &Arc<Self>) {
        let mut progress = lock(&self.progress);
        // Up already: `old` has been ended with the rest.
        if progress.pending == 0 {
            return;
        }
        let mut older = lock(&old.progress);
        if older.pending == 0 {
            return;
        }
        old.link.stopped.store(true, Ordering::Release);
        progress.retiring.retain(|other| !Arc::ptr_eq(other, old));
        progress.retiring.append(&mut older.retiring);
    }

    /// Where one session of the set reports. `markets` are the ones it carries, when the venue
    /// splits them; otherwise it carries all of the set's.
    pub(super) fn session(self: &Arc<Self>, markets: Option<&[VenueSymbol]>) -> Sink {
        let keys = match markets {
            Some(markets) => markets
                .iter()
                .map(|symbol| self.source.id_key(symbol.as_str()))
                .collect(),
            None => self.keys.clone(),
        };
        Sink {
            wiring: self.clone(),
            keys,
        }
    }
}

/// Where a session's threads report: its candles and its breaks go to the subscribers.
pub(super) struct Sink {
    wiring: Arc<Wiring>,
    keys: HashSet<String>,
}

impl Sink {
    pub(super) fn stopped(&self) -> &AtomicBool {
        self.wiring.link.stopped()
    }

    pub(super) fn session_up(&self) {
        self.wiring.session_up();
    }

    /// Hands candles to the subscribers that want their markets, waking each once.
    pub(super) fn deliver(&self, updates: Vec<(String, Kline)>) {
        // A set that was stopped may still be reading: what it says is no longer wanted.
        if self.wiring.link.is_stopped() {
            return;
        }
        let subscribers = lock(&self.wiring.subscribers).clone();
        let mut woken = vec![false; subscribers.len()];
        for (symbol, kline) in updates {
            let key = self.wiring.source.id_key(&symbol);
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
        if self.wiring.link.is_stopped() {
            return;
        }
        for subscriber in lock(&self.wiring.subscribers).iter() {
            let broken: Vec<_> = subscriber
                .wanted
                .intersection(&self.keys)
                .cloned()
                .collect();
            if !broken.is_empty() {
                lock(&subscriber.gaps).extend(broken);
                subscriber.notify.notify();
            }
        }
    }
}

/// What opens the sockets for some markets: it starts the threads of a connection set, reporting
/// to the wiring, and says whether the venue can carry them.
pub(super) type Opener = Arc<dyn Fn(&[VenueSymbol], &Arc<Wiring>) -> bool + Send + Sync>;

struct Group {
    subscribers: Subscribers,
    current: Option<Arc<Wiring>>,
    open: Opener,
}

impl Group {
    /// Brings the connection set in line with what the subscribers want now. `false` when the
    /// venue cannot carry it; the set there was is left as it is.
    fn reconcile(&mut self, source: DataSource) -> bool {
        let mut union = BTreeMap::new();
        for subscriber in lock(&self.subscribers).iter() {
            for symbol in &subscriber.symbols {
                union
                    .entry(source.id_key(symbol.as_str()))
                    .or_insert_with(|| symbol.clone());
            }
        }
        let keys: HashSet<String> = union.keys().cloned().collect();
        match &self.current {
            Some(current) if current.keys == keys => return true,
            None if keys.is_empty() => return true,
            _ => {}
        }
        if keys.is_empty() {
            if let Some(current) = self.current.take() {
                current.stop();
            }
            return true;
        }
        let symbols: Vec<VenueSymbol> = union.into_values().collect();
        let wiring = Wiring::new(source, self.subscribers.clone(), keys);
        // Listed before the sockets open, which may be up before `open` returns.
        if let Some(old) = &self.current {
            lock(&wiring.progress).retiring.push(old.clone());
        }
        if !(self.open)(&symbols, &wiring) {
            return false;
        }
        if let Some(old) = &self.current {
            wiring.end_if_never_up(old);
        }
        self.current = Some(wiring);
        true
    }
}

impl Group {
    /// Ends the connection set and opens another: what the sockets were opened with has changed.
    /// Candles may be missing or wrong for every market, so every reader is told of a gap.
    fn restart(&mut self, source: DataSource) {
        if let Some(current) = self.current.take() {
            current.stop();
        }
        for subscriber in lock(&self.subscribers).iter() {
            lock(&subscriber.gaps).extend(subscriber.wanted.iter().cloned());
            subscriber.notify.notify();
        }
        // A venue that can carry nothing now is asked again at the next change.
        self.reconcile(source);
    }
}

#[derive(Default)]
pub(super) struct Hub {
    groups: Mutex<HashMap<(Listing, Timeframe), Group>>,
}

static HUB: LazyLock<Hub> = LazyLock::new(Hub::default);

pub(super) fn hub() -> &'static Hub {
    &HUB
}

impl Hub {
    /// A reader's interest in `symbols` of `listing` at `base`: the connection set is rebuilt when
    /// it adds a market; `None` when the venue cannot carry them.
    pub(super) fn subscribe(
        &self,
        listing: Listing,
        base: Timeframe,
        symbols: &[VenueSymbol],
        notify: Notify,
        open: Opener,
    ) -> Option<Arc<Subscription>> {
        let source = listing.source;
        let subscription = Subscription::new(source, symbols, notify);
        let mut groups = lock(&self.groups);
        let group = groups.entry((listing, base)).or_insert_with(|| Group {
            subscribers: Subscribers::default(),
            current: None,
            open: open.clone(),
        });
        group.open = open;
        // Subscribed first: a candle that arrives as the socket opens is not lost.
        lock(&group.subscribers).push(subscription.clone());
        if group.reconcile(source) {
            return Some(subscription);
        }
        lock(&group.subscribers).retain(|other| !Arc::ptr_eq(other, &subscription));
        if lock(&group.subscribers).is_empty() {
            groups.remove(&(listing, base));
        }
        None
    }

    /// Reopens every connection set of `source`, after what it connects with changed.
    pub(super) fn restart(&self, source: DataSource) {
        for ((listing, _), group) in lock(&self.groups).iter_mut() {
            if listing.source == source {
                group.restart(source);
            }
        }
    }

    /// The reader is gone: what nobody wants any more is dropped from the sockets.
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
        lock(&group.subscribers).retain(|other| !Arc::ptr_eq(other, subscription));
        group.reconcile(listing.source);
        if lock(&group.subscribers).is_empty() {
            groups.remove(&(listing, base));
        }
    }

    /// Whether `listing` at `base` has a connection set, for tests.
    #[cfg(test)]
    pub(super) fn connected(&self, listing: Listing, base: Timeframe) -> bool {
        lock(&self.groups)
            .get(&(listing, base))
            .is_some_and(|group| group.current.is_some())
    }
}

#[cfg(test)]
mod tests;
