//! The one trade socket of a venue whose account allows a single connection and a few symbols
//! (`QuoteStream::named_only`: Alpaca's IEX stock feed), shared by everything that wants its trades.
//!
//! A watchlist's selected row and every open intraday stock chart each name the markets they want
//! (`TradeFeed::want`), and the hub keeps one connection for the union: a market two charts and a
//! row all want is subscribed once, and every one of them is handed its trades. A second
//! connection is never opened, because the venue refuses it (Alpaca: error 406, "connection limit
//! exceeded"), so a change of the union is made on the open connection (`Line::retarget`, which
//! subscribes and unsubscribes in place) and only a connection that cannot do that, or whose login
//! changed, is closed and opened again. The last reader leaving closes it. A connection that was
//! told to stop is kept in a list until it has really ended (`Line::ended`), and nothing is dialled
//! while one is in it.
//!
//! The union is cut to what the plan carries (`QuoteStream::symbol_allowance`, 30 on Alpaca's free
//! plan), most wanted first: the watchlist's selected rows, then the focused chart of a workspace
//! that is shown, then its other charts, then the charts of workspaces that are not shown, each by
//! name. A market cut off is not streamed and stays with its poll; the status says how many.
//!
//! What the hub asked for is not what the venue accepted. A connection is *up* once it sent its
//! subscription; the markets it carries are those the venue *acknowledged*
//! (`QuoteStream::acknowledgements`, the complete set each time). A break is a gap only for markets
//! that were acknowledged, a refused connection (406) never carried any, and a market the venue
//! leaves out of its acknowledgement is asked for again, with a growing pause.
//!
//! Dialling reads the saved keys, which may be a Keychain lookup, so it is never done on a frame:
//! `want` only records, and the hub's own thread ([`TradeHub::sync`], every [`SYNC_EVERY`]) opens,
//! changes and closes the connection. What the venue refuses (`StreamRefusal`) is kept per source
//! and reported on stderr; the readers keep polling meanwhile.

use crate::service::notify::Notify;
use crate::service::watchlist_quotes::quote_stream::{Listener, QuoteSocket};
use degenview_market::venue::streams::{QuoteStream, StreamRefusal, StreamTick};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, VenueSymbol};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::{Duration, Instant};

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
    /// The chart a shown workspace has focused.
    FocusedChart,
    /// Any other chart of a shown workspace.
    Chart,
    /// A chart of a workspace that is not shown (another tab): it may stay subscribed while the
    /// plan has room, and gives way to everything the person is looking at. A reader does not ask
    /// for this: a chart's wants are renewed every frame it is drawn (`TradeFeed::want`), and the
    /// hub ranks the chart wants of a reader that has stopped renewing them here.
    Background,
}

/// The markets a reader wants and what for.
pub type Wants = Vec<(Want, VenueSymbol)>;

/// An open connection as the hub holds it: the venue's socket, or a stand-in in a test.
pub(super) trait Line: Send {
    /// Moves the open connection to `symbols` without reconnecting; `false` when it cannot.
    fn retarget(&mut self, symbols: &[VenueSymbol]) -> bool;

    /// Asks the open connection for `symbols` again, because the venue did not acknowledge them.
    fn resubscribe(&mut self, _symbols: &[VenueSymbol]) {}

    /// Tells the connection to stop. Never blocks: the connection ends in a moment, and
    /// [`Line::ended`] says when.
    fn begin_close(&mut self) {}

    /// Whether the connection is gone. The venue refuses a second connection while the first is
    /// open, so a new one is dialled only when this is `true` of every one told to stop.
    fn ended(&self) -> bool {
        true
    }
}

/// How the pauses and caps of the hub go, so a test need not wait for the real ones.
#[derive(Clone, Copy, Debug)]
pub(super) struct Policy {
    /// How long a market the venue has not acknowledged waits before it is asked for again; each
    /// further ask waits twice as long, up to `resubscribe_cap`.
    pub resubscribe_first: Duration,
    pub resubscribe_cap: Duration,
    /// How long a connection that was told to stop may take to end before the hub stops waiting
    /// for it and dials the next one (said once on stderr). Longer than a connect times out.
    pub closing_cap: Duration,
    /// How long a reader's chart wants count as shown after it last renewed them. A workspace
    /// renews its wants on every frame it draws (at least four a second), so a tab that is not on
    /// screen, in this window or another, stops doing so.
    pub shown_within: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            resubscribe_first: Duration::from_secs(30),
            resubscribe_cap: Duration::from_secs(10 * 60),
            closing_cap: Duration::from_secs(30),
            shown_within: Duration::from_secs(3),
        }
    }
}

/// What the hub reads the time from. A test stops it and moves it itself, so that how long ago
/// something happened does not depend on the machine keeping up.
#[derive(Default)]
pub(super) struct Clock {
    #[cfg(test)]
    stopped: Mutex<Option<Instant>>,
}

impl Clock {
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = *lock(&self.stopped) {
            return now;
        }
        Instant::now()
    }

    #[cfg(test)]
    pub(super) fn stop(&self) {
        *lock(&self.stopped) = Some(Instant::now());
    }

    #[cfg(test)]
    pub(super) fn advance(&self, by: Duration) {
        let mut stopped = lock(&self.stopped);
        *stopped = Some(stopped.expect("the clock is stopped") + by);
    }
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

    fn resubscribe(&mut self, symbols: &[VenueSymbol]) {
        self.socket.resubscribe(self.stream, symbols);
    }

    fn begin_close(&mut self) {
        self.socket.begin_close();
    }

    fn ended(&self) -> bool {
        self.socket.ended()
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
    /// When the reader last said what it wants, even if it was the same as before.
    renewed: Mutex<Instant>,
    notify: Notify,
}

/// What the hub keeps per source.
struct Source {
    source: DataSource,
    stream: &'static dyn QuoteStream,
    dial: Dial,
    readers: Vec<Arc<Reader>>,
    /// The open connection; `None` while none is open, and while `sync` has it in hand to change
    /// it.
    open: Option<Open>,
    /// Connections told to stop that have not ended yet.
    closing: Vec<Closing>,
    /// What the connection was asked for (by id key), kept apart so what it carries can be told
    /// from what it should.
    carried: HashSet<String>,
    /// The same, as the symbols that were handed to the connection.
    symbols: Vec<VenueSymbol>,
    /// The markets the venue said the connection carries (by id key): its last acknowledgement.
    acked: HashSet<String>,
    /// Whether the connection is up: connected, with its subscription sent.
    up: bool,
    /// When a market the venue has not acknowledged is asked for again.
    pending: HashMap<String, Resend>,
    /// Which connection the events a listener reports belong to; one that was told to stop is no
    /// longer heard.
    epoch: u64,
    /// The login the connection was opened with (`QuoteStream::login_stamp`).
    login: u64,
    refusal: Option<StreamRefusal>,
    /// How many markets the allowance cut off the union at the last `sync`.
    cut: usize,
}

struct Open {
    line: Box<dyn Line>,
}

struct Closing {
    line: Box<dyn Line>,
    since: Instant,
}

struct Resend {
    at: Instant,
    wait: Duration,
}

impl Source {
    /// What the readers want now: each market once, most wanted first, cut to the allowance. The
    /// second is how many were cut.
    fn union(&self, policy: &Policy, now: Instant) -> (Vec<VenueSymbol>, usize) {
        let source = self.source;
        let mut union: HashMap<String, (Want, VenueSymbol)> = HashMap::new();
        for reader in &self.readers {
            // A reader that has stopped renewing its wants is a tab nobody is looking at: its
            // charts rank after every chart that is.
            let shown = now.duration_since(*lock(&reader.renewed)) <= policy.shown_within;
            for (want, symbol) in lock(&reader.wants).iter() {
                let want = if shown || *want == Want::Row {
                    *want
                } else {
                    Want::Background
                };
                union
                    .entry(source.id_key(symbol.as_str()))
                    .and_modify(|held| held.0 = held.0.min(want))
                    .or_insert_with(|| (want, symbol.clone()));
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

    /// The markets the connection really carries (by id key): what the venue acknowledged, or,
    /// for a venue that says nothing, what an up connection was asked for.
    fn confirmed(&self) -> HashSet<String> {
        if self.stream.acknowledgements().is_some() {
            self.acked.clone()
        } else if self.up {
            self.carried.clone()
        } else {
            HashSet::new()
        }
    }

    /// Forgets the connection's state: it carries nothing and nothing is owed to it.
    fn forget_connection(&mut self) {
        self.up = false;
        self.acked.clear();
        self.pending.clear();
    }

    /// Drops the connections told to stop that have ended, and those that have not for too long.
    /// Whether any is still ending.
    fn settle_closing(&mut self, policy: &Policy, now: Instant) -> bool {
        let source = self.source;
        self.closing.retain(|closing| {
            if closing.line.ended() {
                return false;
            }
            if now.duration_since(closing.since) >= policy.closing_cap {
                report(
                    source,
                    &format!(
                        "an old connection has not ended {} s after it was told to stop; \
                         opening the next one anyway",
                        policy.closing_cap.as_secs()
                    ),
                );
                return false;
            }
            true
        });
        !self.closing.is_empty()
    }

    /// Nothing changed in what is wanted: what the venue said about it may have. A refusal is
    /// over once the venue carries everything asked for, and a market it has left out is asked
    /// for again, after a pause that grows while it keeps leaving it out.
    fn reconcile(&mut self, policy: &Policy, now: Instant) {
        if self.carried.is_empty() || self.open.is_none() {
            self.pending.clear();
            return;
        }
        let confirmed = self.confirmed();
        let missing: Vec<&String> = self
            .carried
            .iter()
            .filter(|key| !confirmed.contains(*key))
            .collect();
        if missing.is_empty() {
            self.refusal = None;
            self.pending.clear();
            return;
        }
        // Only a venue that answers can be asked again, and only a connection that is up.
        if self.stream.acknowledgements().is_none() || !self.up {
            self.pending.clear();
            return;
        }
        let missing: HashSet<String> = missing.into_iter().cloned().collect();
        self.pending.retain(|key, _| missing.contains(key));
        let mut due = HashSet::new();
        for key in &missing {
            match self.pending.get_mut(key) {
                None => {
                    self.pending.insert(
                        key.clone(),
                        Resend {
                            at: now + policy.resubscribe_first,
                            wait: policy.resubscribe_first,
                        },
                    );
                }
                Some(resend) if resend.at <= now => {
                    due.insert(key.clone());
                    resend.wait = (resend.wait * 2).min(policy.resubscribe_cap);
                    resend.at = now + resend.wait;
                }
                Some(_) => {}
            }
        }
        if due.is_empty() {
            return;
        }
        let symbols: Vec<VenueSymbol> = self
            .symbols
            .iter()
            .filter(|symbol| due.contains(&self.source.id_key(symbol.as_str())))
            .cloned()
            .collect();
        if let Some(open) = &mut self.open {
            open.line.resubscribe(&symbols);
        }
    }
}

/// What the hub knows of a source's connection, as a test reads it.
#[cfg(test)]
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct TradeStatus {
    /// The markets the connection was asked for (by id key, lower case), sorted.
    pub carried: Vec<String>,
    /// The markets the venue said it carries, sorted.
    pub acked: Vec<String>,
    /// How many wanted markets the plan's allowance cut off: they are polled.
    pub beyond_allowance: usize,
    /// What the venue last refused, until it carries everything asked for or the connection is
    /// opened again.
    pub refusal: Option<StreamRefusal>,
    /// How many connections were told to stop and have not ended.
    pub closing: usize,
}

/// Says something about a source's connection on the app's diagnostic stream (stderr, as the
/// app's other background workers do): the readers keep polling whatever happens here, so the
/// person sees prices either way, and this is how a developer learns why they are not ticking.
fn report(source: DataSource, what: &str) {
    eprintln!("DegenView: {} trade stream: {what}", source.display_name());
}

/// What a refusal means, in words for [`report`].
fn describe(refusal: StreamRefusal) -> String {
    match refusal {
        StreamRefusal::ConnectionLimit => {
            "the account's one connection is in use elsewhere; rows and charts keep polling"
                .to_owned()
        }
        StreamRefusal::SymbolLimit => {
            "more markets than the plan carries; rows and charts keep polling".to_owned()
        }
        StreamRefusal::Login => {
            "the login was not accepted; rows and charts keep polling".to_owned()
        }
        StreamRefusal::NotSubscribed => {
            "the plan does not include this feed; rows and charts keep polling".to_owned()
        }
        StreamRefusal::Other(code) => {
            format!("refused with error {code}; rows and charts keep polling")
        }
    }
}

#[derive(Default)]
pub struct TradeHub {
    pub(super) clock: Clock,
    sources: Mutex<HashMap<DataSource, Source>>,
    /// One `sync` at a time: it works on a source outside the lock.
    gate: Mutex<()>,
    policy: Policy,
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
            renewed: Mutex::new(self.clock.now()),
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
                closing: Vec::new(),
                carried: HashSet::new(),
                symbols: Vec::new(),
                acked: HashSet::new(),
                up: false,
                pending: HashMap::new(),
                epoch: 0,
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

    #[cfg(test)]
    pub(super) fn status(&self, source: DataSource) -> TradeStatus {
        let sources = lock(&self.sources);
        let Some(held) = sources.get(&source) else {
            return TradeStatus::default();
        };
        let sorted = |keys: &HashSet<String>| {
            let mut keys: Vec<String> = keys.iter().cloned().collect();
            keys.sort();
            keys
        };
        TradeStatus {
            carried: sorted(&held.carried),
            acked: sorted(&held.acked),
            beyond_allowance: held.cut,
            refusal: held.refusal,
            closing: held.closing.len(),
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
        let now = self.clock.now();
        let (target, old, replace) = {
            let mut sources = lock(&self.sources);
            let Some(held) = sources.get_mut(&source) else {
                return;
            };
            let still_closing = held.settle_closing(&self.policy, now);
            let stamp = held.stream.login_stamp();
            let login_changed = stamp != held.login;
            let (union, cut) = held.union(&self.policy, now);
            if cut != held.cut && cut > 0 {
                report(
                    source,
                    &format!(
                        "{cut} wanted market(s) are beyond the plan's allowance and keep polling"
                    ),
                );
            }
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
                held.reconcile(&self.policy, now);
                return;
            }
            // An old connection is still ending, and the venue would refuse a new one while it is
            // open: nothing is changed, and the next sync looks again.
            if held.open.is_none() && !target.is_empty() && still_closing {
                return;
            }
            held.login = stamp;
            // A new login opens a new connection with its keys, so what the old one was refused
            // is no news.
            if login_changed {
                held.refusal = None;
            }
            (target, held.open.take(), login_changed)
        };
        // Outside the lock: changing a connection reads the keys.
        let mut kept = None;
        let mut closing = None;
        if let Some(mut old) = old {
            if !replace && !target.is_empty() && old.line.retarget(&target) {
                kept = Some(old);
            } else {
                // The venue refuses a second connection while this one is open: it is told to
                // stop, and nothing is dialled until it has ended.
                old.line.begin_close();
                closing = Some(old.line);
            }
        }
        let keys: HashSet<String> = target
            .iter()
            .map(|symbol| source.id_key(symbol.as_str()))
            .collect();
        let link = {
            let mut sources = lock(&self.sources);
            let Some(held) = sources.get_mut(&source) else {
                return;
            };
            if let Some(line) = closing {
                held.closing.push(Closing { line, since: now });
                // Nothing the old connection still says is heard.
                held.epoch += 1;
                held.forget_connection();
            }
            if let Some(open) = kept {
                held.carried = keys;
                held.symbols = target;
                held.open = Some(open);
                return;
            }
            held.carried.clear();
            held.symbols.clear();
            held.open = None;
            if target.is_empty() || !held.closing.is_empty() {
                // Nothing to carry, or an old connection still ending: the next sync dials.
                held.refusal = None;
                return;
            }
            // A new connection has refused nothing yet. What it asks for and which one it is are
            // set before it is dialled: its first message may beat the dial's return.
            held.refusal = None;
            held.carried = keys;
            held.symbols = target.clone();
            held.epoch += 1;
            Arc::new(Link {
                hub: self,
                source,
                epoch: held.epoch,
            })
        };
        // Dialling reads the keys and starts a thread.
        let dial = lock(&self.sources)
            .get(&source)
            .map(|held| Arc::clone(&held.dial));
        let Some(dial) = dial else {
            return;
        };
        let line = dial(&target, link);
        if let Some(held) = lock(&self.sources).get_mut(&source) {
            held.open = Some(Open { line });
        }
    }

    /// Hands a trade to the readers that want its market, waking each once. A trade is handed on
    /// whichever connection it came by: it happened.
    fn deliver(&self, source: DataSource, tick: StreamTick) {
        let key = source.id_key(&tick.product_id);
        let mut wake = Vec::new();
        {
            let sources = lock(&self.sources);
            let Some(held) = sources.get(&source) else {
                return;
            };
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

    /// The source's state, unless `epoch` is a connection that was told to stop.
    fn current(
        sources: &mut HashMap<DataSource, Source>,
        source: DataSource,
        epoch: u64,
    ) -> Option<&mut Source> {
        sources.get_mut(&source).filter(|held| held.epoch == epoch)
    }

    fn refused(&self, source: DataSource, epoch: u64, refusal: StreamRefusal) {
        let news = Self::current(&mut lock(&self.sources), source, epoch)
            .is_some_and(|held| held.refusal.replace(refusal) != Some(refusal));
        // The venue repeats a refusal on every retry: said once, until something else happens.
        if news {
            report(source, &describe(refusal));
        }
    }

    /// The venue says which markets the connection carries now.
    fn acknowledged(&self, source: DataSource, epoch: u64, markets: Vec<String>) {
        if let Some(held) = Self::current(&mut lock(&self.sources), source, epoch) {
            held.acked = markets.iter().map(|market| source.id_key(market)).collect();
        }
    }

    /// The connection is up: it has sent its subscription, and the venue has acknowledged nothing
    /// of this connection yet.
    fn came_up(&self, source: DataSource, epoch: u64) {
        if let Some(held) = Self::current(&mut lock(&self.sources), source, epoch) {
            held.up = true;
            held.acked.clear();
        }
    }

    /// The connection went down (not because it was told to stop): trades of the markets it
    /// carried may be missing, for the readers that want them. A market it was only asked for is
    /// not one: a connection the venue refused (406) carried nothing, and loses nothing.
    fn broke(&self, source: DataSource, epoch: u64) {
        let mut wake = Vec::new();
        {
            let mut sources = lock(&self.sources);
            let Some(held) = Self::current(&mut sources, source, epoch) else {
                return;
            };
            let carried = held.confirmed();
            held.forget_connection();
            for reader in &held.readers {
                let broken: Vec<String> =
                    lock(&reader.keys).intersection(&carried).cloned().collect();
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

/// What a connection reports to: the hub, for one source and one connection of it.
struct Link {
    hub: &'static TradeHub,
    source: DataSource,
    epoch: u64,
}

impl Listener for Link {
    fn tick(&self, tick: StreamTick) -> bool {
        self.hub.deliver(self.source, tick);
        true
    }

    fn refused(&self, refusal: StreamRefusal) {
        self.hub.refused(self.source, self.epoch, refusal);
    }

    fn acknowledged(&self, markets: Vec<String>) {
        self.hub.acknowledged(self.source, self.epoch, markets);
    }

    fn link(&self, up: bool) {
        if up {
            self.hub.came_up(self.source, self.epoch);
        } else {
            self.hub.broke(self.source, self.epoch);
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
    /// next `sync`; an unchanged list costs a comparison. A reader that is drawn says it every
    /// frame: it is how the hub knows its charts are on screen.
    pub fn want(&self, wants: Wants) {
        *lock(&self.reader.renewed) = self.hub.clock.now();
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
    /// What a tick does to this reader: wakes whoever reads it.
    pub(crate) fn wake_for_test(&self) {
        self.reader.notify.notify();
    }

    /// What a break of the connection carrying `markets` leaves: a gap for them, in this reader.
    pub(crate) fn break_for_test(&self, markets: &[&str]) {
        lock(&self.reader.gaps).extend(markets.iter().map(|market| self.source.id_key(market)));
    }
}

impl Drop for TradeFeed {
    /// Removes this reader's wants from the union. A connection nobody wants is closed at the
    /// hub's next `sync`, which waits for it to end: a reader that comes straight back finds it
    /// still open instead of dialling a second one.
    fn drop(&mut self) {
        if let Some(held) = lock(&self.hub.sources).get_mut(&self.source) {
            held.readers
                .retain(|other| !Arc::ptr_eq(other, &self.reader));
        }
    }
}

#[cfg(test)]
mod tests;
