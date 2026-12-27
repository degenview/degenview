//! Watchlist prices, kept current for the markets the visible sidebars show.
//!
//! Sidebars say which markets they need and whether they are on screen
//! (`set_demand`); the coordinator merges those needs by market, polls each source
//! once per round in a background thread, and feeds one shared ticker socket per streamed source
//! (a source whose account allows one connection, Alpaca's, is on the shared trade hub instead:
//! the engine only says which rows are selected, `service::live::trades`). Quotes
//! land in a `WatchlistQuoteBook` the UI reads; a repaint callback fires when any
//! quote changes. Nothing here touches the database or the egui types.

mod book;
mod engine;
#[cfg(test)]
mod live_tests;
mod login;
mod owner;
pub(in crate::service) mod provider;
pub(in crate::service) mod quote_stream;

pub use book::WatchlistQuoteBook;
use degenview_market_core::lock::lock;
pub use engine::Config;
#[cfg(test)]
pub use engine::SIDEBAR_LEASE_MS;
pub use owner::QuoteOwner;
pub use provider::QuoteProvider;
#[cfg(test)]
pub use provider::Supply;

use crate::clock::now_ms;
use crate::model::alert::AlertProviderHealth;
use crate::service::live::trades::{self, TradeFeed, Want};
use crate::service::notify::Notify;
use crate::service::venues;
use degenview_market::venue::streams::{QuoteStream, StreamTick};
use degenview_market_core::{DataSource, InstrumentId};
use engine::{Arrived, Engine};
use login::LoginWatch;
use provider::LiveProvider;
use quote_stream::{Listener, QuoteSocket};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How often the loop drains the tick channel: a busy feed becomes a few updates a second per
/// product.
const TICK: Duration = Duration::from_millis(250);

/// How often it does while the watchlist has a row on a shared trade socket
/// (`QuoteStream::named_only`): a stock's trades show as they come, up to twenty book and repaint
/// updates a second. Every other feed keeps the slower pace, so a watchlist of coins costs no more
/// than it did.
const FOCUSED_TICK: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub struct WatchlistQuoteCoordinator {
    inner: Arc<CoordinatorInner>,
}

/// Hands the loop a socket's ticks with the time each arrived: the loop may be held up by a slow
/// provider when they do.
struct Arrivals(Sender<Arrived>);

impl Listener for Arrivals {
    fn tick(&self, tick: StreamTick) -> bool {
        let at_ms = now_ms();
        self.0.send(Arrived { tick, at_ms }).is_ok()
    }
}

struct CoordinatorInner {
    engine: Arc<Mutex<Engine>>,
    shutdown: Arc<AtomicBool>,
}

/// The live quote feed the app already runs for its watchlists. Cheap to clone and safe to use
/// from any thread: asking for a market's quote is a short lock on the coordinator, never a
/// workspace or the store.
#[derive(Clone)]
pub struct QuoteAccess {
    pub book: WatchlistQuoteBook,
    pub coordinator: WatchlistQuoteCoordinator,
}

impl WatchlistQuoteCoordinator {
    /// Starts the background loop. `repaint` is called (from that thread) whenever a
    /// quote changed.
    pub fn new(book: WatchlistQuoteBook, repaint: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::with_provider(
            book,
            repaint,
            Arc::new(LiveProvider::app()),
            Config::default(),
        )
    }

    pub fn with_provider(
        book: WatchlistQuoteBook,
        repaint: Arc<dyn Fn() + Send + Sync>,
        provider: Arc<dyn QuoteProvider>,
        config: Config,
    ) -> Self {
        let engine = Arc::new(Mutex::new(Engine::new(
            book.clone(),
            config,
            provider.as_ref(),
        )));
        let shutdown = Arc::new(AtomicBool::new(false));
        {
            let (engine, book, shutdown) =
                (Arc::clone(&engine), book.clone(), Arc::clone(&shutdown));
            std::thread::spawn(move || run(&engine, &book, &provider, &repaint, &shutdown));
        }
        Self {
            inner: Arc::new(CoordinatorInner { engine, shutdown }),
        }
    }

    /// What `owner` (a window's sidebar; see [`QuoteOwner`]) needs now. A hidden sidebar keeps its
    /// place but asks for nothing until it is visible again.
    pub fn set_demand(&self, owner: u64, instruments: Vec<InstrumentId>, visible: bool) {
        lock(&self.inner.engine).update(owner, instruments, visible, now_ms());
    }

    /// Like `set_demand`, for a new price of each: the next round asks for them once, in its
    /// source's batch, whatever its source's interval and however current their price.
    pub fn press(&self, owner: u64, instruments: Vec<InstrumentId>) {
        lock(&self.inner.engine).press(owner, instruments, now_ms());
    }

    /// Like `set_demand`, for a workspace's sidebar. The demand also lapses when the
    /// sidebar stops asking for `SIDEBAR_LEASE_MS`: it asks on every frame it draws, so
    /// a background tab or a hidden or covered window stops costing requests by itself.
    pub fn set_sidebar_demand(&self, owner: u64, instruments: Vec<InstrumentId>, visible: bool) {
        lock(&self.inner.engine).update_leased(owner, instruments, visible, now_ms());
    }

    /// The market `owner`'s sidebar has selected: the only row of a source on the shared trade
    /// socket (Alpaca's) that is streamed for the watchlist, and `None` for no selection. Charts
    /// ask the same socket for their own markets.
    pub fn set_sidebar_focus(&self, owner: u64, focus: Option<InstrumentId>) {
        lock(&self.inner.engine).set_focus(owner, focus, now_ms());
    }

    /// Drops a window's demand when it closes.
    pub fn release(&self, owner: u64) {
        lock(&self.inner.engine).release(owner, now_ms());
    }

    #[cfg(test)]
    pub fn has_subscriptions(&self) -> bool {
        lock(&self.inner.engine).has_subscriptions()
    }

    pub fn provider_health(&self) -> Vec<AlertProviderHealth> {
        lock(&self.inner.engine).provider_health()
    }
}

impl Drop for CoordinatorInner {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
    }
}

fn run(
    engine: &Arc<Mutex<Engine>>,
    book: &WatchlistQuoteBook,
    provider: &Arc<dyn QuoteProvider>,
    repaint: &Arc<dyn Fn() + Send + Sync>,
    shutdown: &AtomicBool,
) {
    let (sender, receiver): (_, Receiver<Arrived>) = mpsc::channel();
    let mut sockets: HashMap<DataSource, QuoteSocket> = HashMap::new();
    // The rows on the shared trade sockets (`QuoteStream::named_only`): the one connection of such a
    // source belongs to the trade hub, which also carries the open charts' markets.
    let mut rows: HashMap<DataSource, TradeFeed> = HashMap::new();
    let streamed: Vec<(DataSource, &dyn QuoteStream)> = venues()
        .filter_map(|venue| Some((venue.info().id, venue.quote_stream()?)))
        .collect();
    let mut last_round = i64::MIN / 2;
    // A key saved, replaced or removed opens, reopens or closes the socket that signs in with it
    // without a restart, so each socket's login stamp is read every tick (an atomic).
    let mut logins = LoginWatch::new(&streamed);
    let mut seen_revision = book.revision();

    while !shutdown.load(Ordering::Acquire) {
        let rows_streamed = rows.values().any(TradeFeed::wants_any);
        std::thread::sleep(if rows_streamed { FOCUSED_TICK } else { TICK });
        let now = now_ms();
        let changed = logins.changed(&streamed);
        if !changed.is_empty() {
            lock(engine).refresh_supplies(provider.as_ref(), now);
            // A replaced key is used by a new connection; removing the open one makes the next
            // pass open it with the keys now saved. The trade hub reads the same stamp itself.
            for source in changed {
                sockets.remove(&source);
            }
        }
        let (streams, interval, active, renew) = {
            let mut guard = lock(engine);
            guard.expire_leases(now);
            guard.set_daily_change(crate::model::watchlist::daily_change::active(), now);
            (
                streamed
                    .iter()
                    .map(|&(source, stream)| (source, stream, guard.stream_products(source)))
                    .collect::<Vec<_>>(),
                guard.poll_interval_ms(),
                guard.has_subscriptions(),
                guard.lease_aging(now),
            )
        };
        if renew {
            // A sidebar that is on screen answers by drawing; one that is not lapses.
            repaint();
        }

        // One socket per streamed source, for every product any visible sidebar shows of it.
        for (source, stream, products) in streams {
            if stream.named_only() {
                let row = |symbol| (Want::Row, symbol);
                if let Some(feed) = rows.get(&source) {
                    feed.want(products.into_iter().map(row).collect());
                } else if !products.is_empty()
                    && let Some(feed) = trades::feed(source, Notify::new(|| {}))
                {
                    feed.want(products.into_iter().map(row).collect());
                    rows.insert(source, feed);
                }
                continue;
            }
            if let Some(socket) = sockets.get_mut(&source)
                && !products.is_empty()
                && (socket.products() == products || socket.retarget(stream, &products))
            {
                continue;
            }
            sockets.remove(&source);
            if !products.is_empty() {
                sockets.insert(
                    source,
                    QuoteSocket::listened(stream, products, Arc::new(Arrivals(sender.clone()))),
                );
            }
        }

        let mut ticks: Vec<Arrived> = receiver.try_iter().collect();
        // The hub keeps trades without the time they came: one is no older than its own time.
        ticks.extend(
            rows.values()
                .flat_map(TradeFeed::drain)
                .map(|tick| Arrived {
                    at_ms: tick.quote.timestamp_ms.map_or(now, |at| at.min(now)),
                    tick,
                }),
        );
        if !ticks.is_empty() {
            lock(engine).receive(ticks, now);
        }

        if active && now - last_round >= interval {
            last_round = now;
            engine::poll(engine, provider.as_ref(), &now_ms);
            let formulas = lock(engine).claim_formulas(now_ms());
            for planned in formulas {
                let (engine, provider) = (Arc::clone(engine), Arc::clone(provider));
                let Some((_, first)) = planned.requests.first() else {
                    continue;
                };
                let symbol = first.symbol.as_str().to_owned();
                crate::service::work_queue::submit_for_market(
                    DataSource::Formula,
                    &symbol,
                    move || engine::fetch_claimed(&engine, provider.as_ref(), &planned, &now_ms),
                );
            }
            // The previous closes of markets that lack one are read on each source's own lane, so a
            // slow candle endpoint never holds back the prices, the ticks or the repaints.
            let asked_at = now_ms();
            for instrument in lock(engine).claim_references(asked_at) {
                let (engine, provider) = (Arc::clone(engine), Arc::clone(provider));
                crate::service::work_queue::submit_for(instrument.source, move || {
                    engine::look_up_reference(&engine, provider.as_ref(), &instrument, asked_at);
                });
            }
        }

        let revision = book.revision();
        if revision != seen_revision {
            seen_revision = revision;
            repaint();
        }
    }
}
