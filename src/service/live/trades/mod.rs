//! The one trade socket of a venue whose account allows a single connection and a few symbols
//! (`QuoteStream::named_only`: Alpaca's IEX stock feed), shared by everything that wants its trades.
//!
//! A watchlist's selected row and every open intraday stock chart each name the markets they want
//! (`TradeFeed::want`), and the hub keeps one connection for the union: a market two charts and a
//! row all want is subscribed once, and every one of them is handed its trades. A second
//! connection is never opened, because the venue refuses it (Alpaca: error 406, "connection limit
//! exceeded"), so a change of the union is made on the open connection (`Line::retarget`, which
//! subscribes and unsubscribes in place) and only a connection that cannot do that, or whose login
//! changed, is closed and opened again. The last reader leaving closes it.
//!
//! The union is cut to what the plan carries (`QuoteStream::symbol_allowance`, 30 on Alpaca's free
//! plan), most wanted first: the watchlist's selected rows, then the focused chart, then the other
//! charts, each by name. A market cut off is not streamed and stays with its poll; the status says
//! how many.
//!
//! Dialling reads the saved keys, which may be a Keychain lookup, so it is never done on a frame:
//! `want` only records, and the hub's own thread ([`TradeHub::sync`], every [`SYNC_EVERY`]) opens,
//! changes and closes the connection. What the venue refuses (`StreamRefusal`) is kept per source
//! and reported by [`status`]; the readers keep polling meanwhile.

use crate::service::notify::Notify;
use crate::service::watchlist_quotes::quote_stream::{Listener, QuoteSocket};
use degenview_market::venue::streams::{QuoteStream, StreamRefusal, StreamTick};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, VenueSymbol};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::Duration;

/// How often the hub's thread looks for a changed union or login.
const SYNC_EVERY: Duration = Duration::from_millis(100);

/// The most trades a reader's inbox keeps. A reader nobody drains (a background tab) must not grow
/// for as long as the app runs; the oldest go first.
const INBOX_CAPACITY: usize = 4096;

/// What a reader wants a market for. The plan's allowance cuts the last first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Want {
    /// The row a watchlist has selected.
    Row,
    /// The chart a workspace has focused.
    FocusedChart,
    /// Any other open chart.
    Chart,
}

/// The markets a reader wants and what for.
pub type Wants = Vec<(Want, VenueSymbol)>;

/// An open connection as the hub holds it: the venue's socket, or a stand-in in a test.
pub(super) trait Line: Send {
    /// Moves the open connection to `symbols` without reconnecting; `false` when it cannot.
    fn retarget(&mut self, symbols: &[VenueSymbol]) -> bool;
}

/// What opens a connection for `symbols`, reporting to the listener.
pub(super) type Dial =
    Arc<dyn Fn(&[VenueSymbol], Arc<dyn Listener>) -> Box<dyn Line> + Send + Sync>;

/// The venue's own socket.
struct Wire {
    socket: QuoteSocket,
    stream: &'static dyn QuoteStream,
}

impl Line for Wire {
    fn retarget(&mut self, symbols: &[VenueSymbol]) -> bool {
        self.socket.retarget(self.stream, symbols)
    }
}

fn wire(stream: &'static dyn QuoteStream) -> Dial {
    Arc::new(move |symbols, listener| {
        Box::new(Wire {
            socket: QuoteSocket::listened(stream, symbols.to_vec(), listener),
            stream,
        })
    })
}

/// One reader of the hub: what it wants and what it has been handed.
struct Reader {
    wants: Mutex<Wants>,
    /// The markets wanted, by [`DataSource::id_key`]: a venue spells one market several ways.
    keys: Mutex<HashSet<String>>,
    inbox: Mutex<Vec<StreamTick>>,
    /// The markets (by id key) whose connection broke since the last call of `take_gaps`.
    gaps: Mutex<HashSet<String>>,
    notify: Notify,
}

/// What the hub keeps per source.
struct Source {
    source: DataSource,
    stream: &'static dyn QuoteStream,
    dial: Dial,
    readers: Vec<Arc<Reader>>,
    /// The open connection and what it carries; `None` while none is open, and while `sync` has
    /// it in hand to change it.
    open: Option<Open>,
    /// What the connection carries (by id key), kept apart so a break can name its markets.
    carried: HashSet<String>,
    /// The login the connection was opened with (`QuoteStream::login_stamp`).
    login: u64,
    refusal: Option<StreamRefusal>,
    /// How many markets the allowance cut off the union at the last `sync`.
    cut: usize,
}

struct Open {
    line: Box<dyn Line>,
    symbols: Vec<VenueSymbol>,
}

impl Source {
    /// What the readers want now: each market once, most wanted first, cut to the allowance. The
    /// second is how many were cut.
    fn union(&self) -> (Vec<VenueSymbol>, usize) {
        let source = self.source;
        let mut union: HashMap<String, (Want, VenueSymbol)> = HashMap::new();
        for reader in &self.readers {
            for (want, symbol) in lock(&reader.wants).iter() {
                union
                    .entry(source.id_key(symbol.as_str()))
                    .and_modify(|held| held.0 = held.0.min(*want))
                    .or_insert_with(|| (*want, symbol.clone()));
            }
        }
        let mut ranked: Vec<(Want, String, VenueSymbol)> = union
            .into_iter()
            .map(|(key, (want, symbol))| (want, key, symbol))
            .collect();
        ranked.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let allowance = self.stream.symbol_allowance().unwrap_or(usize::MAX);
        let cut = ranked.len().saturating_sub(allowance);
        ranked.truncate(allowance);
        (
            ranked.into_iter().map(|(_, _, symbol)| symbol).collect(),
            cut,
        )
    }
}

/// What the hub knows of a source's connection, for the readers that want to say why a market is
/// not streaming.
#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TradeStatus {
    /// The markets the connection carries, most wanted first.
    pub carried: Vec<VenueSymbol>,
    /// How many wanted markets the plan's allowance cut off: they are polled.
    pub beyond_allowance: usize,
    /// What the venue last refused, until a trade arrives or the connection is opened again.
    pub refusal: Option<StreamRefusal>,
}

#[derive(Default)]
pub struct TradeHub {
    sources: Mutex<HashMap<DataSource, Source>>,
    /// One `sync` at a time: it works on a source outside the lock.
    gate: Mutex<()>,
}

static HUB: LazyLock<TradeHub> = LazyLock::new(TradeHub::default);

pub fn hub() -> &'static TradeHub {
    &HUB
}

/// A reader's trade feed of `source`, on the app's one hub; `None` for a source whose socket is not
/// one shared connection (`QuoteStream::named_only`).
pub fn feed(source: DataSource, notify: Notify) -> Option<TradeFeed> {
    let stream: &'static dyn QuoteStream = crate::service::for_source(source)
        .quote_stream()
        .filter(|stream| stream.named_only())?;
    static THREAD: Once = Once::new();
    THREAD.call_once(|| {
        std::thread::spawn(|| {
            loop {
                std::thread::sleep(SYNC_EVERY);
                hub().sync();
            }
        });
    });
    Some(hub().feed(source, stream, dial(stream), notify))
}

/// What opens the app's connection. A test of the app never reaches the network, whatever keys its
/// developer has in the environment.
#[cfg(not(test))]
fn dial(stream: &'static dyn QuoteStream) -> Dial {
    wire(stream)
}

#[cfg(test)]
fn dial(_stream: &'static dyn QuoteStream) -> Dial {
    struct Silent;
    impl Line for Silent {
        fn retarget(&mut self, _: &[VenueSymbol]) -> bool {
            true
        }
    }
    Arc::new(|_, _| Box::new(Silent))
}

/// A trade reaching the app's readers, as the connection's thread would hand it over.
#[cfg(test)]
pub(crate) fn inject(source: DataSource, tick: StreamTick) {
    hub().deliver(source, tick);
}

/// What the hub knows of `source`'s connection: no screen shows it yet, so only tests read it.
#[allow(dead_code)]
pub fn status(source: DataSource) -> TradeStatus {
    hub().status(source)
}

impl TradeHub {
    /// A new reader of `source`, wanting nothing yet.
    pub(super) fn feed(
        &'static self,
        source: DataSource,
        stream: &'static dyn QuoteStream,
        dial: Dial,
        notify: Notify,
    ) -> TradeFeed {
        let reader = Arc::new(Reader {
            wants: Mutex::default(),
            keys: Mutex::default(),
            inbox: Mutex::default(),
            gaps: Mutex::default(),
            notify,
        });
        lock(&self.sources)
            .entry(source)
            .or_insert_with(|| Source {
                source,
                stream,
                dial,
                readers: Vec::new(),
                open: None,
                carried: HashSet::new(),
                login: stream.login_stamp(),
                refusal: None,
                cut: 0,
            })
            .readers
            .push(Arc::clone(&reader));
        TradeFeed {
            hub: self,
            source,
            reader,
        }
    }

    #[allow(dead_code)]
    pub(super) fn status(&self, source: DataSource) -> TradeStatus {
        let sources = lock(&self.sources);
        let Some(held) = sources.get(&source) else {
            return TradeStatus::default();
        };
        TradeStatus {
            carried: held
                .open
                .as_ref()
                .map(|open| open.symbols.clone())
                .unwrap_or_default(),
            beyond_allowance: held.cut,
            refusal: held.refusal,
        }
    }

    /// Brings every source's connection in line with what its readers want and the login it signs
    /// in with: opens it for the first market asked for, changes it in place for a changed union,
    /// opens it again for a changed login, and closes it when nobody wants a market (or the login
    /// is gone). Does the network and Keychain work, so it runs on the hub's thread.
    pub(super) fn sync(&'static self) {
        let _one_at_a_time = lock(&self.gate);
        let sources: Vec<DataSource> = lock(&self.sources).keys().copied().collect();
        for source in sources {
            self.sync_source(source);
        }
    }

    fn sync_source(&'static self, source: DataSource) {
        let (dial, target, held, link) = {
            let mut sources = lock(&self.sources);
            let Some(held) = sources.get_mut(&source) else {
                return;
            };
            let stamp = held.stream.login_stamp();
            let login_changed = stamp != held.login;
            let (union, cut) = held.union();
            held.cut = cut;
            // No keys, no connection: the readers are polled.
            let target = if held.stream.available() {
                union
            } else {
                Vec::new()
            };
            let wanted: HashSet<String> = target
                .iter()
                .map(|symbol| source.id_key(symbol.as_str()))
                .collect();
            if !login_changed && held.carried == wanted {
                return;
            }
            held.login = stamp;
            // A new login opens a new connection with its keys, so what the old one was refused
            // is no news.
            let open = held.open.take();
            if login_changed {
                held.refusal = None;
            }
            let kept = open.filter(|_| !login_changed);
            (
                Arc::clone(&held.dial),
                target,
                kept,
                Arc::new(Link { hub: self, source }),
            )
        };
        // Outside the lock: dialling reads the keys and starts a thread.
        let mut dialled = false;
        let open = if target.is_empty() {
            None
        } else {
            let moved = held.and_then(|mut open| {
                let moved = open.line.retarget(&target);
                moved.then_some(open)
            });
            Some(match moved {
                Some(mut open) => {
                    open.symbols = target.clone();
                    open
                }
                None => {
                    dialled = true;
                    Open {
                        line: dial(&target, link),
                        symbols: target.clone(),
                    }
                }
            })
        };
        let mut sources = lock(&self.sources);
        if let Some(held) = sources.get_mut(&source) {
            if dialled || open.is_none() {
                // A new connection has refused nothing yet, and none has nothing to refuse.
                held.refusal = None;
            }
            held.carried = target
                .iter()
                .map(|symbol| source.id_key(symbol.as_str()))
                .collect();
            held.open = open;
        }
    }

    /// Hands a trade to the readers that want its market, waking each once.
    fn deliver(&self, source: DataSource, tick: StreamTick) {
        let key = source.id_key(&tick.product_id);
        let mut wake = Vec::new();
        {
            let mut sources = lock(&self.sources);
            let Some(held) = sources.get_mut(&source) else {
                return;
            };
            held.refusal = None;
            for reader in &held.readers {
                if !lock(&reader.keys).contains(&key) {
                    continue;
                }
                let mut inbox = lock(&reader.inbox);
                let was_empty = inbox.is_empty();
                inbox.push(tick.clone());
                if inbox.len() > INBOX_CAPACITY {
                    inbox.remove(0);
                }
                if was_empty {
                    wake.push(reader.notify.clone());
                }
            }
        }
        for notify in wake {
            notify.notify();
        }
    }

    fn refused(&self, source: DataSource, refusal: StreamRefusal) {
        if let Some(held) = lock(&self.sources).get_mut(&source) {
            held.refusal = Some(refusal);
        }
    }

    /// The connection went down (not because it was closed): trades of the markets it carried may
    /// be missing, for the readers that want them.
    fn broke(&self, source: DataSource) {
        let mut wake = Vec::new();
        {
            let sources = lock(&self.sources);
            let Some(held) = sources.get(&source) else {
                return;
            };
            for reader in &held.readers {
                let broken: Vec<String> = lock(&reader.keys)
                    .intersection(&held.carried)
                    .cloned()
                    .collect();
                if !broken.is_empty() {
                    lock(&reader.gaps).extend(broken);
                    wake.push(reader.notify.clone());
                }
            }
        }
        for notify in wake {
            notify.notify();
        }
    }
}

/// What a connection reports to: the hub, for one source.
struct Link {
    hub: &'static TradeHub,
    source: DataSource,
}

impl Listener for Link {
    fn tick(&self, tick: StreamTick) -> bool {
        self.hub.deliver(self.source, tick);
        true
    }

    fn refused(&self, refusal: StreamRefusal) {
        self.hub.refused(self.source, refusal);
    }

    fn link(&self, up: bool) {
        if !up {
            self.hub.broke(self.source);
        }
    }
}

/// A reader's hold on the hub: its wants, the trades it was handed and the gaps it saw. Dropping
/// it removes its wants from the union, and the last one closes the connection.
pub struct TradeFeed {
    hub: &'static TradeHub,
    source: DataSource,
    reader: Arc<Reader>,
}

impl TradeFeed {
    /// What this reader wants now, replacing what it wanted. The connection follows at the hub's
    /// next `sync`; an unchanged list costs a comparison.
    pub fn want(&self, wants: Wants) {
        if *lock(&self.reader.wants) == wants {
            return;
        }
        let keys = wants
            .iter()
            .map(|(_, symbol)| self.source.id_key(symbol.as_str()))
            .collect();
        // Keys first: a trade that arrives as the connection changes is not lost to a stale set.
        *lock(&self.reader.keys) = keys;
        *lock(&self.reader.wants) = wants;
    }

    /// What this reader wants now.
    #[cfg(test)]
    pub fn wants(&self) -> Wants {
        lock(&self.reader.wants).clone()
    }

    /// Whether this reader wants anything.
    pub fn wants_any(&self) -> bool {
        !lock(&self.reader.wants).is_empty()
    }

    /// The trades handed over since the last call, oldest first.
    pub fn drain(&self) -> Vec<StreamTick> {
        std::mem::take(&mut *lock(&self.reader.inbox))
    }

    /// The markets (by `DataSource::id_key`) of this reader whose connection broke since the last
    /// call: trades of theirs may be missing. Markets the connection did not carry are not named.
    pub fn take_gaps(&self) -> HashSet<String> {
        std::mem::take(&mut *lock(&self.reader.gaps))
    }
}

#[cfg(test)]
impl TradeFeed {
    /// What a break of the connection carrying `markets` leaves: a gap for them, in this reader.
    pub(crate) fn break_for_test(&self, markets: &[&str]) {
        lock(&self.reader.gaps).extend(markets.iter().map(|market| self.source.id_key(market)));
    }
}

impl Drop for TradeFeed {
    fn drop(&mut self) {
        let closing = {
            let mut sources = lock(&self.hub.sources);
            let Some(held) = sources.get_mut(&self.source) else {
                return;
            };
            held.readers
                .retain(|other| !Arc::ptr_eq(other, &self.reader));
            if held.readers.is_empty() {
                held.carried.clear();
                held.open.take()
            } else {
                None
            }
        };
        // Closing a connection is dropping its thread's flag: outside the lock all the same.
        drop(closing);
    }
}

#[cfg(test)]
mod tests;
