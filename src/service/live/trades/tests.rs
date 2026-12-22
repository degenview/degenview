use super::*;
use crate::service::notify::counting::counter;
use degenview_market::venue::socket::{Keepalive, Session};
use degenview_market::venue::streams::TickParser;
use degenview_market_core::market::quote::SourceQuote;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

const SOURCE: DataSource = DataSource::Alpaca;

fn symbol(name: &str) -> VenueSymbol {
    VenueSymbol::new(SOURCE, name)
}

fn wants(want: Want, names: &[&str]) -> Wants {
    names.iter().map(|name| (want, symbol(name))).collect()
}

fn names(symbols: &[VenueSymbol]) -> Vec<String> {
    let mut names: Vec<String> = symbols.iter().map(|s| s.as_str().to_owned()).collect();
    names.sort();
    names
}

fn trade(name: &str, price: f64) -> StreamTick {
    StreamTick {
        source: SOURCE,
        product_id: name.to_owned(),
        quote: SourceQuote {
            price,
            timestamp_ms: Some(1_000),
            ..SourceQuote::default()
        },
    }
}

/// The plan's side of the stand-in venue: whether its login is there, which login it is, and how
/// many symbols a connection carries.
struct Plan {
    available: AtomicBool,
    stamp: AtomicU64,
    allowance: Option<usize>,
    /// Whether the venue says which markets it carries (Alpaca does); a venue that does not is
    /// taken to carry what an up connection was asked for.
    acknowledges: AtomicBool,
}

impl QuoteStream for Plan {
    fn open(&self, _: &[VenueSymbol]) -> (Session, TickParser) {
        let session = Session {
            url: "ws://127.0.0.1:1".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 1,
            subscribe: Vec::new(),
            max_data_silence: Duration::from_secs(60),
            keepalive: Keepalive::Frame,
        };
        (session, |_| Vec::new())
    }

    fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    fn login_stamp(&self) -> u64 {
        self.stamp.load(Ordering::SeqCst)
    }

    fn named_only(&self) -> bool {
        true
    }

    fn symbol_allowance(&self) -> Option<usize> {
        self.allowance
    }

    fn acknowledgements(&self) -> Option<degenview_market::venue::streams::AcknowledgementParser> {
        self.acknowledges.load(Ordering::SeqCst).then_some(|_| None)
    }
}

/// The connections the stand-in venue was asked for.
#[derive(Default)]
struct Venue {
    dials: Mutex<Vec<Vec<String>>>,
    /// How many connections had finished closing when each dial was made.
    closed_at_dial: Mutex<Vec<usize>>,
    retargets: Mutex<Vec<Vec<String>>>,
    /// What the hub asked a connection for again, and when.
    resubscribes: Mutex<Vec<(Instant, Vec<String>)>>,
    listeners: Mutex<Vec<Arc<dyn Listener>>>,
    open_now: AtomicUsize,
    most_open: AtomicUsize,
    closed: AtomicUsize,
    /// Whether a connection changes its subscriptions without reconnecting.
    in_place: AtomicBool,
    /// How long a connection takes to end once it was told to stop, in milliseconds.
    ends_after_ms: AtomicU64,
    /// Whether a connection never ends, as a thread stuck in a handshake does not.
    never_ends: AtomicBool,
}

impl Venue {
    fn dialled(&self) -> usize {
        lock(&self.dials).len()
    }

    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }

    /// What the newest connection reports to.
    fn listener(&self) -> Arc<dyn Listener> {
        lock(&self.listeners).last().cloned().expect("a connection")
    }
}

struct Connection(Arc<Venue>, Option<Instant>);

impl Line for Connection {
    fn retarget(&mut self, symbols: &[VenueSymbol]) -> bool {
        if !self.0.in_place.load(Ordering::SeqCst) {
            return false;
        }
        lock(&self.0.retargets).push(names(symbols));
        true
    }

    fn resubscribe(&mut self, symbols: &[VenueSymbol]) {
        lock(&self.0.resubscribes).push((Instant::now(), names(symbols)));
    }

    fn begin_close(&mut self) {
        self.1.get_or_insert_with(Instant::now);
    }

    /// A connection takes a moment to end, as a socket's thread does.
    fn ended(&self) -> bool {
        let took = Duration::from_millis(self.0.ends_after_ms.load(Ordering::SeqCst));
        !self.0.never_ends.load(Ordering::SeqCst)
            && self.1.is_some_and(|told| told.elapsed() >= took)
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.open_now.fetch_sub(1, Ordering::SeqCst);
        self.0.closed.fetch_add(1, Ordering::SeqCst);
    }
}

/// A clock that stands still until the test moves it on.
#[derive(Clone)]
struct HandClock(Arc<Mutex<Instant>>);

impl HandClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn advance(&self, by: Duration) {
        *lock(&self.0) += by;
    }
}

struct Rig {
    hub: &'static TradeHub,
    plan: &'static Plan,
    venue: Arc<Venue>,
    dial: Dial,
}

impl Rig {
    fn new(allowance: Option<usize>) -> Self {
        Self::with_policy(
            allowance,
            Policy {
                resubscribe_first: Duration::from_millis(100),
                resubscribe_cap: Duration::from_millis(400),
                closing_cap: Duration::from_secs(5),
                shown_within: Duration::from_secs(3600),
            },
        )
    }

    fn with_policy(allowance: Option<usize>, policy: Policy) -> Self {
        Self::with_hub(
            allowance,
            TradeHub {
                policy,
                ..TradeHub::default()
            },
        )
    }

    /// A rig whose hub tells the time by the clock it comes with.
    fn with_clock(allowance: Option<usize>, policy: Policy) -> (Self, HandClock) {
        let clock = HandClock::new();
        let read = clock.clone();
        let hub = TradeHub {
            policy,
            clock: Box::new(move || *lock(&read.0)),
            ..TradeHub::default()
        };
        (Self::with_hub(allowance, hub), clock)
    }

    fn with_hub(allowance: Option<usize>, hub: TradeHub) -> Self {
        let venue = Arc::new(Venue::default());
        venue.in_place.store(true, Ordering::SeqCst);
        venue.ends_after_ms.store(50, Ordering::SeqCst);
        let dialling = Arc::clone(&venue);
        let dial: Dial = Arc::new(move |symbols, listener| {
            lock(&dialling.dials).push(names(symbols));
            lock(&dialling.closed_at_dial).push(dialling.closed());
            lock(&dialling.listeners).push(listener);
            let open = dialling.open_now.fetch_add(1, Ordering::SeqCst) + 1;
            dialling.most_open.fetch_max(open, Ordering::SeqCst);
            Box::new(Connection(Arc::clone(&dialling), None))
        });
        Self {
            hub: Box::leak(Box::new(hub)),
            plan: Box::leak(Box::new(Plan {
                available: AtomicBool::new(true),
                stamp: AtomicU64::new(1),
                allowance,
                acknowledges: AtomicBool::new(true),
            })),
            venue,
            dial,
        }
    }

    fn reader(&self) -> TradeFeed {
        self.counted().0
    }

    fn counted(&self) -> (TradeFeed, Arc<AtomicUsize>) {
        let (notify, calls) = counter();
        let feed = self
            .hub
            .feed(SOURCE, self.plan, Arc::clone(&self.dial), notify);
        (feed, calls)
    }

    /// Syncs until no connection is left ending: one that was told to stop is waited for, and
    /// the connection that replaces it is dialled in a later sync.
    fn sync(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.hub.sync();
            if self.hub.status(SOURCE).closing == 0 || Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn carried(&self) -> Vec<String> {
        // The hub keys markets by `id_key`, which is lower case.
        let carried = self.hub.status(SOURCE).carried;
        carried.iter().map(|key| key.to_uppercase()).collect()
    }
}

#[test]
fn two_charts_and_a_row_on_one_symbol_are_one_subscription_and_the_last_reader_closes_it() {
    let rig = Rig::new(Some(30));
    let (row, chart, other_chart) = (rig.reader(), rig.reader(), rig.reader());
    row.want(wants(Want::Row, &["AAPL"]));
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    other_chart.want(wants(Want::Chart, &["AAPL"]));
    rig.sync();
    assert_eq!(*lock(&rig.venue.dials), [["AAPL"]], "one connection, once");
    assert_eq!(rig.carried(), ["AAPL"]);

    // Two of the three leave: the market is still wanted, and nothing on the wire changes.
    drop(row);
    drop(chart);
    rig.sync();
    assert_eq!(rig.venue.dialled(), 1);
    assert!(lock(&rig.venue.retargets).is_empty());
    assert_eq!(rig.venue.closed(), 0, "the last chart still wants it");
    assert_eq!(rig.carried(), ["AAPL"]);

    drop(other_chart);
    rig.sync();
    assert_eq!(
        rig.venue.closed(),
        1,
        "the last reader closes the connection"
    );
    assert!(rig.carried().is_empty());
    rig.sync();
    assert_eq!(rig.venue.dialled(), 1, "and nothing opens it again");
}

#[test]
fn a_change_of_what_is_wanted_is_made_on_the_open_connection() {
    let rig = Rig::new(Some(30));
    let (row, chart) = (rig.reader(), rig.reader());
    row.want(wants(Want::Row, &["AAPL"]));
    rig.sync();

    // Selecting another row moves the one subscription.
    row.want(wants(Want::Row, &["MSFT"]));
    rig.sync();
    assert_eq!(*lock(&rig.venue.retargets), [["MSFT"]]);

    // A chart of a stock no watchlist shows joins the union.
    chart.want(wants(Want::FocusedChart, &["TSLA"]));
    rig.sync();
    assert_eq!(lock(&rig.venue.retargets)[1], ["MSFT", "TSLA"]);

    // Nothing changed: nothing is sent.
    rig.sync();
    assert_eq!(lock(&rig.venue.retargets).len(), 2);
    assert_eq!(rig.venue.dialled(), 1, "never a second connection");
    assert_eq!(rig.venue.closed(), 0);
    assert_eq!(rig.venue.most_open.load(Ordering::SeqCst), 1);
}

#[test]
fn a_connection_that_cannot_change_in_place_is_replaced_never_joined_by_another() {
    let rig = Rig::new(Some(30));
    rig.venue.in_place.store(false, Ordering::SeqCst);
    let row = rig.reader();
    row.want(wants(Want::Row, &["AAPL"]));
    rig.sync();
    row.want(wants(Want::Row, &["MSFT"]));
    rig.sync();

    assert_eq!(*lock(&rig.venue.dials), [["AAPL"], ["MSFT"]]);
    assert_eq!(rig.venue.closed(), 1);
    assert_eq!(rig.venue.most_open.load(Ordering::SeqCst), 1);
}

#[test]
fn a_changed_login_reopens_the_one_connection_and_a_removed_one_closes_it() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    assert_eq!(rig.venue.dialled(), 1);

    // Keys replaced: the connection signs in again, and is never two at once.
    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.venue.dialled(), 2);
    assert_eq!(rig.venue.closed(), 1);
    assert_eq!(rig.venue.most_open.load(Ordering::SeqCst), 1);
    assert_eq!(rig.carried(), ["AAPL"]);

    // Keys removed: no connection, the chart is polled, and it still wants its market.
    rig.plan.available.store(false, Ordering::SeqCst);
    rig.plan.stamp.store(3, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.venue.closed(), 2);
    assert!(rig.carried().is_empty());
    assert!(chart.wants_any());

    // Keys saved again: it opens with them.
    rig.plan.available.store(true, Ordering::SeqCst);
    rig.plan.stamp.store(4, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.venue.dialled(), 3);
    assert_eq!(rig.carried(), ["AAPL"]);
}

#[test]
fn a_reader_that_wants_before_the_keys_exist_is_served_once_they_do() {
    let rig = Rig::new(Some(30));
    rig.plan.available.store(false, Ordering::SeqCst);
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    assert_eq!(rig.venue.dialled(), 0, "no keys, nothing to connect with");

    rig.plan.available.store(true, Ordering::SeqCst);
    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.carried(), ["AAPL"]);
}

#[test]
fn the_allowance_keeps_the_selected_rows_then_the_focused_chart_and_says_what_it_cut() {
    let rig = Rig::new(Some(3));
    let (rows, focused, charts) = (rig.reader(), rig.reader(), rig.reader());
    rows.want(wants(Want::Row, &["ROWB"]));
    focused.want(wants(Want::FocusedChart, &["FOCUS"]));
    charts.want(wants(Want::Chart, &["AAA", "BBB", "CCC"]));
    rig.sync();
    assert_eq!(rig.carried(), ["AAA", "FOCUS", "ROWB"]);
    let status = rig.hub.status(SOURCE);
    assert_eq!(status.beyond_allowance, 2);

    // A second selected row takes a chart's place, and the focused chart keeps its own.
    rows.want(wants(Want::Row, &["ROWB", "ROWA"]));
    rig.sync();
    assert_eq!(rig.carried(), ["FOCUS", "ROWA", "ROWB"]);
    assert_eq!(rig.hub.status(SOURCE).beyond_allowance, 3);
}

#[test]
fn a_market_wanted_twice_takes_the_stronger_want() {
    let rig = Rig::new(Some(1));
    let (chart, row) = (rig.reader(), rig.reader());
    chart.want(wants(Want::Chart, &["AAPL", "MSFT"]));
    row.want(wants(Want::Row, &["MSFT"]));
    rig.sync();
    assert_eq!(
        rig.carried(),
        ["MSFT"],
        "the row that wants it ranks it first"
    );
}

#[test]
fn a_trade_reaches_every_reader_of_its_market_and_no_other_and_wakes_each_once() {
    let rig = Rig::new(Some(30));
    let ((row, row_wakes), (chart, chart_wakes), (other, other_wakes)) =
        (rig.counted(), rig.counted(), rig.counted());
    row.want(wants(Want::Row, &["AAPL"]));
    // A stock no watchlist has: only this chart wants it.
    chart.want(wants(Want::FocusedChart, &["AAPL", "NOLIST"]));
    other.want(wants(Want::Chart, &["MSFT"]));
    rig.sync();
    let line = rig.venue.listener();

    assert!(line.tick(trade("AAPL", 190.0)));
    assert!(line.tick(trade("AAPL", 190.5)));
    assert!(line.tick(trade("NOLIST", 12.0)));

    let heard = |feed: &TradeFeed| -> Vec<(String, f64)> {
        feed.drain()
            .into_iter()
            .map(|tick| (tick.product_id, tick.quote.price))
            .collect()
    };
    assert_eq!(
        heard(&row),
        [("AAPL".to_owned(), 190.0), ("AAPL".to_owned(), 190.5)],
        "the row and the chart consume the same trades"
    );
    assert_eq!(
        heard(&chart),
        [
            ("AAPL".to_owned(), 190.0),
            ("AAPL".to_owned(), 190.5),
            ("NOLIST".to_owned(), 12.0)
        ]
    );
    assert!(heard(&other).is_empty(), "MSFT traded nothing");
    assert_eq!(row_wakes.load(Ordering::SeqCst), 1, "a burst is one wake");
    assert_eq!(chart_wakes.load(Ordering::SeqCst), 1);
    assert_eq!(other_wakes.load(Ordering::SeqCst), 0);
    assert!(row.drain().is_empty(), "a trade is handed over once");

    // Drained, the next trade wakes it again.
    line.tick(trade("AAPL", 191.0));
    assert_eq!(row_wakes.load(Ordering::SeqCst), 2);
}

#[test]
fn a_trade_of_a_market_nobody_wants_any_more_is_not_kept() {
    let rig = Rig::new(Some(30));
    let row = rig.reader();
    row.want(wants(Want::Row, &["AAPL"]));
    rig.sync();
    let line = rig.venue.listener();
    row.want(wants(Want::Row, &["MSFT"]));
    // The unsubscribe has not reached the venue yet: a late trade of the old market is not handed on.
    line.tick(trade("AAPL", 190.0));
    assert!(row.drain().is_empty());
}

#[test]
fn a_reader_nobody_drains_keeps_the_newest_trades_only() {
    let rig = Rig::new(Some(30));
    let row = rig.reader();
    row.want(wants(Want::Row, &["AAPL"]));
    rig.sync();
    let line = rig.venue.listener();
    for n in 0..(INBOX_CAPACITY + 10) {
        line.tick(trade("AAPL", n as f64 + 1.0));
    }
    let held = row.drain();
    assert_eq!(held.len(), INBOX_CAPACITY);
    assert_eq!(
        held.last().unwrap().quote.price,
        (INBOX_CAPACITY + 10) as f64
    );
}

#[test]
fn a_break_is_a_gap_for_the_markets_the_connection_carried_that_a_reader_wants() {
    let rig = Rig::new(Some(1));
    let (chart, other, bystander) = (rig.reader(), rig.reader(), rig.reader());
    chart.want(wants(Want::FocusedChart, &["AAPL", "MSFT"]));
    other.want(wants(Want::Chart, &["AAPL"]));
    bystander.want(wants(Want::Chart, &["MSFT"]));
    rig.sync();
    assert_eq!(rig.carried(), ["AAPL"], "the allowance carries one");
    let line = rig.venue.listener();

    line.link(true);
    assert!(chart.take_gaps().is_empty(), "up is no gap");
    line.acknowledged(vec!["AAPL".to_owned()]);
    line.link(false);

    let aapl = SOURCE.id_key("AAPL");
    assert_eq!(chart.take_gaps(), HashSet::from([aapl.clone()]));
    assert_eq!(other.take_gaps(), HashSet::from([aapl]));
    assert!(
        bystander.take_gaps().is_empty(),
        "a market the connection did not carry lost nothing"
    );
    assert!(chart.take_gaps().is_empty(), "named once");
}

#[test]
fn a_refusal_stays_until_the_venue_carries_everything_asked_for_or_the_connection_is_new() {
    let rig = Rig::new(Some(30));
    let row = rig.reader();
    row.want(wants(Want::Row, &["AAPL", "MSFT"]));
    rig.sync();
    assert_eq!(rig.hub.status(SOURCE).refusal, None);
    let line = rig.venue.listener();
    line.link(true);

    // The venue rejects a market and leaves it out of what it says it carries.
    line.refused(StreamRefusal::SymbolLimit);
    line.acknowledged(vec!["AAPL".to_owned()]);
    rig.sync();
    assert_eq!(
        rig.hub.status(SOURCE).refusal,
        Some(StreamRefusal::SymbolLimit)
    );
    assert_eq!(
        rig.carried(),
        ["AAPL", "MSFT"],
        "the hub keeps asking, and the readers keep polling"
    );

    // A trade of the market that works says nothing about the one that was refused.
    line.tick(trade("AAPL", 190.0));
    rig.sync();
    assert_eq!(
        rig.hub.status(SOURCE).refusal,
        Some(StreamRefusal::SymbolLimit),
        "a trade of another symbol hides nothing"
    );

    // The venue carries both: the refusal is over.
    line.acknowledged(vec!["AAPL".to_owned(), "MSFT".to_owned()]);
    rig.sync();
    assert_eq!(rig.hub.status(SOURCE).refusal, None);

    // A new login is a new try, whatever the old one was refused.
    line.refused(StreamRefusal::Login);
    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.hub.status(SOURCE).refusal, None);
}

#[test]
fn a_venue_that_does_not_acknowledge_is_taken_to_carry_what_an_up_connection_was_asked() {
    let rig = Rig::new(Some(30));
    rig.plan.acknowledges.store(false, Ordering::SeqCst);
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let line = rig.venue.listener();

    line.link(false);
    assert!(
        chart.take_gaps().is_empty(),
        "a connection never up lost nothing"
    );
    line.link(true);
    line.link(false);
    assert_eq!(chart.take_gaps(), HashSet::from([SOURCE.id_key("AAPL")]));
}

#[test]
fn a_refused_connection_never_makes_a_gap_and_an_acknowledged_one_that_drops_does_once() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let line = rig.venue.listener();

    // The venue answers 406 to every try: the socket is "up" for the moment between sending its
    // subscription and being refused, and carries nothing.
    for _ in 0..5 {
        line.link(true);
        line.refused(StreamRefusal::ConnectionLimit);
        line.link(false);
        assert!(
            chart.take_gaps().is_empty(),
            "nothing was lost, nothing was carried"
        );
    }

    // Accepted this time, and then cut.
    line.link(true);
    line.acknowledged(vec!["AAPL".to_owned()]);
    line.link(false);
    assert_eq!(chart.take_gaps(), HashSet::from([SOURCE.id_key("AAPL")]));

    // The next try is refused again: no new gap.
    line.link(true);
    line.link(false);
    assert!(chart.take_gaps().is_empty());
}

#[test]
fn a_market_the_venue_leaves_out_is_asked_for_again_with_growing_pauses_until_it_is_carried() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL", "MSFT"]));
    rig.sync();
    let line = rig.venue.listener();
    line.link(true);
    line.acknowledged(vec!["AAPL".to_owned()]);
    let began = Instant::now();

    let deadline = Instant::now() + Duration::from_secs(10);
    while lock(&rig.venue.resubscribes).len() < 3 && Instant::now() < deadline {
        rig.hub.sync();
        std::thread::sleep(Duration::from_millis(10));
    }
    let asked = lock(&rig.venue.resubscribes).clone();
    assert!(asked.len() >= 3, "{asked:?}");
    assert!(
        asked.iter().all(|(_, names)| names == &["MSFT"]),
        "only the market that is not carried: {asked:?}"
    );
    let first = asked[0].0 - began;
    let second = asked[1].0 - asked[0].0;
    let third = asked[2].0 - asked[1].0;
    assert!(first >= Duration::from_millis(90), "{first:?}");
    assert!(
        second >= Duration::from_millis(180),
        "pauses double: {second:?}"
    );
    assert!(third >= Duration::from_millis(350), "{third:?}");

    // Carried at last: nothing more is asked.
    line.acknowledged(vec!["AAPL".to_owned(), "MSFT".to_owned()]);
    rig.sync();
    let count = lock(&rig.venue.resubscribes).len();
    std::thread::sleep(Duration::from_millis(600));
    rig.sync();
    assert_eq!(lock(&rig.venue.resubscribes).len(), count);
    assert_eq!(
        rig.venue.dialled(),
        1,
        "asked on the open connection, never a new one"
    );
}

#[test]
fn nothing_is_asked_again_while_the_connection_is_down() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let line = rig.venue.listener();
    // A refused connection is up for a moment and then down, over and over.
    for _ in 0..8 {
        line.link(true);
        rig.hub.sync();
        line.link(false);
        std::thread::sleep(Duration::from_millis(40));
        rig.hub.sync();
    }
    assert!(lock(&rig.venue.resubscribes).is_empty());
}

#[test]
fn the_chart_of_the_workspace_that_is_shown_beats_one_that_is_not_at_the_cap() {
    let policy = Policy::default();
    let shown_within = policy.shown_within;
    let (rig, clock) = Rig::with_clock(Some(2), policy);
    let (row, left, right) = (rig.reader(), rig.reader(), rig.reader());
    row.want(wants(Want::Row, &["ROW"]));
    // Both tabs have a focused chart; the names would give the plan to AAA.
    let renew = |feed: &TradeFeed, name: &str| feed.want(wants(Want::FocusedChart, &[name]));
    renew(&left, "AAA");
    renew(&right, "ZZZ");
    rig.hub.sync();
    assert_eq!(
        rig.carried(),
        ["AAA", "ROW"],
        "both shown: the name decides"
    );

    // The right tab is the one on screen: the left one stops renewing, and counts as shown until
    // `shown_within` has passed.
    clock.advance(shown_within);
    renew(&right, "ZZZ");
    rig.hub.sync();
    assert_eq!(rig.carried(), ["AAA", "ROW"], "not hidden for long enough");
    clock.advance(Duration::from_millis(1));
    rig.hub.sync();
    assert_eq!(rig.carried(), ["ROW", "ZZZ"]);
    assert_eq!(rig.hub.status(SOURCE).beyond_allowance, 1);

    // The left tab is brought back and the right one hidden: its wants win again.
    clock.advance(shown_within);
    renew(&left, "AAA");
    rig.hub.sync();
    assert_eq!(rig.carried(), ["AAA", "ROW"]);

    // And the right one's again.
    clock.advance(shown_within + Duration::from_millis(1));
    renew(&right, "ZZZ");
    rig.hub.sync();
    assert_eq!(rig.carried(), ["ROW", "ZZZ"]);

    // Both on screen (two windows): the name decides again.
    renew(&left, "AAA");
    renew(&right, "ZZZ");
    rig.hub.sync();
    assert_eq!(rig.carried(), ["AAA", "ROW"]);
}

#[test]
fn a_hidden_workspaces_markets_stay_subscribed_while_there_is_room() {
    let policy = Policy::default();
    let hidden_after = policy.shown_within + Duration::from_millis(1);
    let (rig, clock) = Rig::with_clock(Some(3), policy);
    let (hidden, shown) = (rig.reader(), rig.reader());
    hidden.want(wants(Want::FocusedChart, &["HID"]));
    shown.want(wants(Want::FocusedChart, &["SHOWN"]));
    clock.advance(hidden_after);
    shown.want(wants(Want::FocusedChart, &["SHOWN"]));
    rig.sync();
    assert_eq!(rig.carried(), ["HID", "SHOWN"]);
    assert_eq!(rig.venue.dialled(), 1);
}

#[test]
fn a_connection_that_ends_late_is_waited_for_and_never_overlapped_by_the_next() {
    let rig = Rig::new(Some(30));
    rig.venue.ends_after_ms.store(700, Ordering::SeqCst);
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let told = Instant::now();

    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.hub.sync();
    assert_eq!(rig.venue.dialled(), 1, "the old connection is still ending");
    assert_eq!(rig.hub.status(SOURCE).closing, 1);
    assert!(rig.carried().is_empty());
    std::thread::sleep(Duration::from_millis(300));
    rig.hub.sync();
    assert_eq!(rig.venue.dialled(), 1, "still ending 300 ms later");

    rig.sync();
    assert!(told.elapsed() >= Duration::from_millis(700));
    assert_eq!(rig.venue.dialled(), 2);
    assert_eq!(*lock(&rig.venue.closed_at_dial), [0, 1]);
    assert_eq!(rig.venue.most_open.load(Ordering::SeqCst), 1);
    assert_eq!(rig.carried(), ["AAPL"]);
}

#[test]
fn a_connection_that_never_ends_is_given_up_after_the_cap_and_the_next_is_dialled() {
    let rig = Rig::with_policy(
        Some(30),
        Policy {
            closing_cap: Duration::from_millis(400),
            ..Policy::default()
        },
    );
    rig.venue.never_ends.store(true, Ordering::SeqCst);
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let told = Instant::now();

    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.hub.sync();
    assert_eq!(rig.venue.dialled(), 1);
    rig.sync();
    assert!(
        told.elapsed() >= Duration::from_millis(400),
        "not before the cap"
    );
    assert_eq!(rig.venue.dialled(), 2);
    assert_eq!(rig.hub.status(SOURCE).closing, 0);
    assert_eq!(rig.carried(), ["AAPL"]);
}

#[test]
fn what_a_connection_told_to_stop_still_says_is_not_heard() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();
    let old = rig.venue.listener();
    old.link(true);
    old.acknowledged(vec!["AAPL".to_owned()]);

    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.sync();
    assert_eq!(rig.venue.dialled(), 2);
    let new = rig.venue.listener();
    new.link(true);
    new.acknowledged(vec!["AAPL".to_owned()]);

    // The old connection's last words reach nobody.
    old.refused(StreamRefusal::ConnectionLimit);
    old.acknowledged(Vec::new());
    old.link(false);
    assert_eq!(rig.hub.status(SOURCE).refusal, None);
    assert_eq!(rig.hub.status(SOURCE).acked, ["aapl"]);
    assert!(chart.take_gaps().is_empty());

    // The new one is heard.
    new.link(false);
    assert_eq!(chart.take_gaps(), HashSet::from([SOURCE.id_key("AAPL")]));
}

#[test]
fn a_connection_is_gone_before_the_next_is_dialled() {
    let rig = Rig::new(Some(30));
    let chart = rig.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    rig.sync();

    // A new login: the venue refuses a second connection while the first is open, so the first
    // must have finished closing when the second is dialled.
    rig.plan.stamp.store(2, Ordering::SeqCst);
    rig.sync();
    assert_eq!(*lock(&rig.venue.closed_at_dial), [0, 1]);

    // The same when a connection that cannot change in place is replaced.
    rig.venue.in_place.store(false, Ordering::SeqCst);
    chart.want(wants(Want::FocusedChart, &["MSFT"]));
    rig.sync();
    assert_eq!(*lock(&rig.venue.closed_at_dial), [0, 1, 2]);
}

#[test]
fn a_reader_that_returns_at_once_finds_the_connection_still_open() {
    let rig = Rig::new(Some(30));
    let first = rig.reader();
    first.want(wants(Want::Row, &["AAPL"]));
    rig.sync();
    drop(first);
    let second = rig.reader();
    second.want(wants(Want::Row, &["AAPL"]));
    rig.sync();
    assert_eq!(rig.venue.dialled(), 1, "no second connection");
    assert_eq!(rig.venue.closed(), 0);
}

/// The venue's own connection on `hub`, signed in with the developer's keys; `None` without them.
fn live_reader(hub: &'static TradeHub) -> Option<(TradeFeed, &'static dyn QuoteStream)> {
    use degenview_market::ports::fakes::Rig;
    use degenview_market::venues::Venues;
    let (Some(key), Some(secret)) = (
        std::env::var("DEGENVIEW_ALPACA_KEY_ID").ok(),
        std::env::var("DEGENVIEW_ALPACA_SECRET_KEY").ok(),
    ) else {
        println!("skipped: set DEGENVIEW_ALPACA_KEY_ID and DEGENVIEW_ALPACA_SECRET_KEY");
        return None;
    };
    let rig = Rig::new();
    rig.credentials.save_alpaca(&key, &secret);
    let venues: &'static Venues = Box::leak(Box::new(Venues::new(&rig.context())));
    let stream = venues.venue(SOURCE).quote_stream().expect("a stock socket");
    Some((
        hub.feed(SOURCE, stream, wire(stream), Notify::new(|| {})),
        stream,
    ))
}

/// Run with `DEGENVIEW_ALPACA_KEY_ID=… DEGENVIEW_ALPACA_SECRET_KEY=… cargo test --lib
/// trades::tests::live_alpaca -- --ignored --nocapture` during the US regular session (09:30 to
/// 16:00 in New York on a weekday): a row and a chart of two different stocks share the one
/// connection, which then moves to a third in place, and a second hub that wants its own
/// connection is refused with the typed 406.
#[test]
#[ignore = "needs the network and a US trading session"]
fn live_alpaca_one_connection_serves_a_row_and_a_chart_and_a_second_is_refused() {
    use std::time::Instant;
    let hub: &'static TradeHub = Box::leak(Box::default());
    let Some((row, stream)) = live_reader(hub) else {
        return;
    };
    let chart = hub.feed(SOURCE, stream, wire(stream), Notify::new(|| {}));
    row.want(wants(Want::Row, &["SPY"]));
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    let heard = |feed: &TradeFeed, name: &str, secs: u64| {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            hub.sync();
            if let Some(tick) = feed
                .drain()
                .into_iter()
                .find(|tick| tick.product_id == name)
            {
                println!("{tick:?}");
                assert!(tick.quote.price > 0.0 && tick.quote.timestamp_ms.is_some());
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    };
    assert!(heard(&row, "SPY", 60), "no SPY trade in 60 s");
    assert!(heard(&chart, "AAPL", 60), "no AAPL trade in 60 s");
    assert_eq!(hub.status(SOURCE).refusal, None);

    // Another stock joins: the same connection is changed in place and carries all three.
    chart.want(wants(Want::FocusedChart, &["AAPL", "MSFT"]));
    assert!(heard(&chart, "MSFT", 60), "no MSFT trade in 60 s");
    assert_eq!(hub.status(SOURCE).carried, ["aapl", "msft", "spy"]);

    // The account has one connection: a second hub's is refused, and says so.
    let second: &'static TradeHub = Box::leak(Box::default());
    let (other, _) = live_reader(second).expect("keys");
    other.want(wants(Want::Row, &["SPY"]));
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline && second.status(SOURCE).refusal.is_none() {
        second.sync();
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(
        second.status(SOURCE).refusal,
        Some(StreamRefusal::ConnectionLimit)
    );
}

// ---------------------------------------------------------------------------------------------
// The real socket and the real hub against a fake Alpaca on this machine: one connection allowed
// (a second answers 406), JSON auth, subscribe and unsubscribe messages, trades for what is
// subscribed.
// ---------------------------------------------------------------------------------------------
mod fake_alpaca {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::net::TcpListener;
    use std::sync::mpsc::{Sender, channel};
    use std::time::Instant;
    use tungstenite::Message;

    #[derive(Default)]
    pub struct State {
        pub accepted: AtomicUsize,
        pub authed_now: AtomicUsize,
        pub most_authed: AtomicUsize,
        pub refused_406: AtomicUsize,
        pub auths: AtomicUsize,
        pub log: Mutex<Vec<(usize, String)>>,
        pub subs: Mutex<HashMap<usize, HashSet<String>>>,
        pub outs: Mutex<Vec<(usize, Sender<String>)>>,
        pub cut_up_to: AtomicUsize,
        /// Answers every sign-in with 406, as another tool holding the connection would.
        pub always_406: AtomicBool,
        /// Symbols a subscribe is answered with 405 for, and which the connection never carries.
        pub rejected: Mutex<HashSet<String>>,
        /// The first `slow_first` connections complete their handshake `handshake_ms` late.
        pub slow_first: AtomicUsize,
        pub handshake_ms: AtomicU64,
        /// How long a connection that has gone still counts against the account: a venue does not
        /// hear of a close the moment the client makes it.
        pub release_ms: AtomicU64,
        /// Every subscribe message of every connection, in order: `(connection, symbols)`.
        pub subscribes: Mutex<Vec<(usize, Vec<String>)>>,
        /// How many connections signed in, as the one that signed in.
        pub signed_in: Mutex<Vec<usize>>,
    }

    impl State {
        pub fn subscribed(&self) -> Vec<String> {
            let mut all: Vec<String> = lock(&self.subs)
                .values()
                .flatten()
                .cloned()
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            all.sort();
            all
        }

        pub fn emit(&self, symbol: &str, price: f64, ms: i64) {
            let text =
                format!(r#"[{{"T":"t","S":"{symbol}","p":{price},"ms":{ms},"c":["@"],"z":"C"}}]"#);
            for (_, out) in lock(&self.outs).iter() {
                let _ = out.send(text.clone());
            }
        }

        pub fn cut_everything(&self) {
            self.cut_up_to
                .store(self.accepted.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    }

    pub fn start() -> (u16, Arc<State>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(State::default());
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let no = shared.accepted.fetch_add(1, Ordering::SeqCst) + 1;
                let state = Arc::clone(&shared);
                std::thread::spawn(move || serve(stream, &state, no));
            }
        });
        (port, state)
    }

    fn serve(stream: std::net::TcpStream, state: &State, no: usize) {
        if no <= state.slow_first.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(
                state.handshake_ms.load(Ordering::SeqCst),
            ));
        }
        let Ok(mut ws) = tungstenite::accept(stream) else {
            return;
        };
        let _ = ws
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(20)));
        let (tx, rx) = channel::<String>();
        lock(&state.outs).push((no, tx));
        let say = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>, text: &str| {
            ws.send(Message::Text(text.into())).is_ok()
        };
        let mut authed = false;
        // After a 406 the real server keeps reading for a moment, and answers what the socket
        // sent right behind its auth message (the subscription) with 401 "not authenticated".
        let mut refused_at: Option<std::time::Instant> = None;
        say(&mut ws, r#"[{"T":"success","msg":"connected"}]"#);
        loop {
            if no <= state.cut_up_to.load(Ordering::SeqCst)
                || refused_at.is_some_and(|at| at.elapsed() > Duration::from_millis(150))
            {
                break;
            }
            while let Ok(text) = rx.try_recv() {
                let mine = lock(&state.subs).get(&no).cloned().unwrap_or_default();
                let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                let symbol = value[0]["S"].as_str().unwrap().to_owned();
                if authed && mine.contains(&symbol) {
                    let ms = value[0]["ms"].as_i64().unwrap();
                    let price = value[0]["p"].as_f64().unwrap();
                    let at = degenview_market_core::calendar::iso8601(ms);
                    let out = format!(
                        r#"[{{"T":"t","S":"{symbol}","p":{price},"s":10,"t":"{at}","c":["@"],"z":"C"}}]"#
                    );
                    say(&mut ws, &out);
                }
            }
            match ws.read() {
                Ok(Message::Text(text)) => {
                    lock(&state.log).push((no, text.to_string()));
                    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
                    match value["action"].as_str() {
                        Some("auth") => {
                            if state.always_406.load(Ordering::SeqCst)
                                || state.authed_now.load(Ordering::SeqCst) >= 1
                            {
                                state.refused_406.fetch_add(1, Ordering::SeqCst);
                                say(
                                    &mut ws,
                                    r#"[{"T":"error","code":406,"msg":"connection limit exceeded"}]"#,
                                );
                                refused_at = Some(std::time::Instant::now());
                                continue;
                            }
                            authed = true;
                            lock(&state.signed_in).push(no);
                            state.auths.fetch_add(1, Ordering::SeqCst);
                            let now = state.authed_now.fetch_add(1, Ordering::SeqCst) + 1;
                            state.most_authed.fetch_max(now, Ordering::SeqCst);
                            say(&mut ws, r#"[{"T":"success","msg":"authenticated"}]"#);
                        }
                        Some(action @ ("subscribe" | "unsubscribe")) if authed => {
                            let names: Vec<String> = value["trades"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|name| name.as_str().unwrap().to_owned())
                                .collect();
                            if action == "subscribe" {
                                lock(&state.subscribes).push((no, names.clone()));
                            }
                            let mut refused = false;
                            let carried: Vec<String> = {
                                let mut subs = lock(&state.subs);
                                let mine = subs.entry(no).or_default();
                                for name in names {
                                    if action == "subscribe" {
                                        if lock(&state.rejected).contains(&name) {
                                            refused = true;
                                        } else {
                                            mine.insert(name);
                                        }
                                    } else {
                                        mine.remove(&name);
                                    }
                                }
                                let mut carried: Vec<String> = mine.iter().cloned().collect();
                                carried.sort();
                                carried
                            };
                            if refused {
                                say(
                                    &mut ws,
                                    r#"[{"T":"error","code":405,"msg":"symbol limit exceeded"}]"#,
                                );
                            }
                            // Alpaca answers every change with the complete set it carries.
                            say(
                                &mut ws,
                                &serde_json::json!([{"T": "subscription", "trades": carried}])
                                    .to_string(),
                            );
                        }
                        Some("subscribe" | "unsubscribe") => {
                            say(
                                &mut ws,
                                r#"[{"T":"error","code":401,"msg":"not authenticated"}]"#,
                            );
                        }
                        _ => {}
                    }
                }
                Ok(Message::Close(_)) => break,
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        if authed {
            std::thread::sleep(Duration::from_millis(
                state.release_ms.load(Ordering::SeqCst),
            ));
            state.authed_now.fetch_sub(1, Ordering::SeqCst);
        }
        lock(&state.subs).remove(&no);
        lock(&state.outs).retain(|(other, _)| *other != no);
    }

    /// The venue: Alpaca's messages, pointed at the fake.
    pub struct Venue {
        port: u16,
        pub stamp: AtomicU64,
        allowance: usize,
    }

    fn parse(text: &str) -> Vec<StreamTick> {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
            return Vec::new();
        };
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter(|message| message["T"] == "t")
            .filter_map(|message| {
                Some(StreamTick {
                    source: SOURCE,
                    product_id: message["S"].as_str()?.to_owned(),
                    quote: SourceQuote {
                        price: message["p"].as_f64()?,
                        timestamp_ms: message["t"]
                            .as_str()
                            .and_then(degenview_market_core::calendar::parse_iso8601),
                        ..SourceQuote::default()
                    },
                })
            })
            .collect()
    }

    fn acknowledgements(text: &str) -> Option<Vec<String>> {
        let value = serde_json::from_str::<serde_json::Value>(text).ok()?;
        value.as_array()?.iter().find_map(|message| {
            if message.get("T")?.as_str()? != "subscription" {
                return None;
            }
            Some(
                message
                    .get("trades")?
                    .as_array()?
                    .iter()
                    .filter_map(|symbol| symbol.as_str().map(str::to_owned))
                    .collect(),
            )
        })
    }

    fn refusals(text: &str) -> Option<StreamRefusal> {
        let value = serde_json::from_str::<serde_json::Value>(text).ok()?;
        value.as_array()?.iter().find_map(|message| {
            if message.get("T")?.as_str()? != "error" {
                return None;
            }
            Some(match message.get("code")?.as_u64()? {
                406 => StreamRefusal::ConnectionLimit,
                405 => StreamRefusal::SymbolLimit,
                402 | 404 => StreamRefusal::Login,
                401 => return None,
                409 => StreamRefusal::NotSubscribed,
                other => StreamRefusal::Other(other as u16),
            })
        })
    }

    impl QuoteStream for Venue {
        fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
            let names: Vec<&str> = products.iter().map(VenueSymbol::as_str).collect();
            let session = Session {
                url: format!("ws://127.0.0.1:{}", self.port),
                host: "127.0.0.1".to_owned(),
                port: self.port,
                subscribe: vec![
                    r#"{"action":"auth","key":"k","secret":"s"}"#.to_owned(),
                    serde_json::json!({"action": "subscribe", "trades": names}).to_string(),
                ],
                max_data_silence: Duration::from_secs(60),
                keepalive: Keepalive::Frame,
            };
            (session, parse)
        }
        fn login_stamp(&self) -> u64 {
            self.stamp.load(Ordering::SeqCst)
        }
        fn named_only(&self) -> bool {
            true
        }
        fn symbol_allowance(&self) -> Option<usize> {
            Some(self.allowance)
        }
        fn refusals(&self) -> Option<degenview_market::venue::streams::RefusalParser> {
            Some(refusals)
        }
        fn acknowledgements(
            &self,
        ) -> Option<degenview_market::venue::streams::AcknowledgementParser> {
            Some(acknowledgements)
        }
        fn change(&self, from: &[VenueSymbol], to: &[VenueSymbol]) -> Option<Vec<String>> {
            let from: Vec<&str> = from.iter().map(VenueSymbol::as_str).collect();
            let to: Vec<&str> = to.iter().map(VenueSymbol::as_str).collect();
            let added: Vec<&str> = to.iter().copied().filter(|s| !from.contains(s)).collect();
            let removed: Vec<&str> = from.iter().copied().filter(|s| !to.contains(s)).collect();
            let mut messages = Vec::new();
            if !removed.is_empty() {
                messages.push(
                    serde_json::json!({"action": "unsubscribe", "trades": removed}).to_string(),
                );
            }
            if !added.is_empty() {
                messages
                    .push(serde_json::json!({"action": "subscribe", "trades": added}).to_string());
            }
            Some(messages)
        }
    }

    pub struct World {
        pub hub: &'static TradeHub,
        pub venue: &'static Venue,
        pub server: Arc<State>,
        pub port: u16,
    }

    impl World {
        pub fn new(allowance: usize) -> Self {
            Self::with_policy(
                allowance,
                Policy {
                    // A test is never long enough for a reader to look hidden.
                    shown_within: Duration::from_secs(3600),
                    ..Policy::default()
                },
            )
        }

        pub fn with_policy(allowance: usize, policy: Policy) -> Self {
            let (port, server) = start();
            let venue: &'static Venue = Box::leak(Box::new(Venue {
                port,
                stamp: AtomicU64::new(1),
                allowance,
            }));
            Self {
                hub: Box::leak(Box::new(TradeHub {
                    policy,
                    ..TradeHub::default()
                })),
                venue,
                server,
                port,
            }
        }

        pub fn reader(&self) -> TradeFeed {
            self.hub
                .feed(SOURCE, self.venue, wire(self.venue), Notify::new(|| {}))
        }

        /// Syncs the hub until `done`, for at most `secs`.
        pub fn settle(&self, secs: u64, mut done: impl FnMut() -> bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < deadline {
                self.hub.sync();
                if done() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            false
        }

        pub fn hears(&self, feed: &TradeFeed, symbol: &str, ms: i64, secs: u64) -> Vec<StreamTick> {
            let mut got = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < deadline {
                self.hub.sync();
                self.server.emit(symbol, 100.0, ms);
                std::thread::sleep(Duration::from_millis(60));
                got.extend(feed.drain());
                if !got.is_empty() {
                    break;
                }
            }
            got
        }
    }
}

use fake_alpaca::World;

#[test]
fn fake_alpaca_a_row_and_a_chart_share_one_connection_and_each_hears_only_its_market() {
    let world = World::new(30);
    let row = world.reader();
    let chart = world.reader();
    row.want(wants(Want::Row, &["SPY"]));
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(
        world.settle(10, || world.server.subscribed() == ["AAPL", "SPY"]),
        "subscribed: {:?}",
        world.server.subscribed()
    );
    assert_eq!(world.server.auths.load(Ordering::SeqCst), 1);
    assert_eq!(world.server.refused_406.load(Ordering::SeqCst), 0);

    let spy = world.hears(&row, "SPY", 1_800_000_000_000, 10);
    let aapl = world.hears(&chart, "AAPL", 1_800_000_000_001, 10);
    assert!(spy.iter().all(|t| t.product_id == "SPY") && !spy.is_empty());
    assert!(aapl.iter().all(|t| t.product_id == "AAPL") && !aapl.is_empty());
    assert!(row.drain().iter().all(|t| t.product_id == "SPY"));
    assert!(chart.drain().iter().all(|t| t.product_id == "AAPL"));

    // A third market joins: in place, no new auth, no new connection.
    chart.want(wants(Want::FocusedChart, &["AAPL", "MSFT"]));
    assert!(world.settle(10, || world.server.subscribed() == ["AAPL", "MSFT", "SPY"]));
    assert_eq!(world.server.auths.load(Ordering::SeqCst), 1, "no reconnect");
    assert_eq!(world.server.accepted.load(Ordering::SeqCst), 1);
    let msft = world.hears(&chart, "MSFT", 1_800_000_000_002, 10);
    assert!(!msft.is_empty());

    // One leaves: unsubscribed in place.
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(10, || world.server.subscribed() == ["AAPL", "SPY"]));
    assert_eq!(world.server.accepted.load(Ordering::SeqCst), 1);
    assert_eq!(world.hub.status(SOURCE).refusal, None);
}

#[test]
fn fake_alpaca_a_changed_login_never_meets_a_406_even_ten_times_over() {
    let world = World::new(30);
    let chart = world.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(10, || world.server.subscribed() == ["AAPL"]));
    for round in 2..=11u64 {
        world.venue.stamp.store(round, Ordering::SeqCst);
        assert!(
            world.settle(15, || world.server.auths.load(Ordering::SeqCst)
                == round as usize
                && world.server.subscribed() == ["AAPL"]),
            "round {round}: auths {}, subscribed {:?}, 406s {}",
            world.server.auths.load(Ordering::SeqCst),
            world.server.subscribed(),
            world.server.refused_406.load(Ordering::SeqCst)
        );
    }
    assert_eq!(
        world.server.refused_406.load(Ordering::SeqCst),
        0,
        "a 406 was seen"
    );
    assert_eq!(world.server.most_authed.load(Ordering::SeqCst), 1);
    assert_eq!(world.hub.status(SOURCE).refusal, None);
}

#[test]
fn fake_alpaca_a_replacement_waits_until_the_venue_has_let_the_old_connection_go() {
    let world = World::new(30);
    world.server.release_ms.store(500, Ordering::SeqCst);
    let chart = world.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(10, || world.server.subscribed() == ["AAPL"]));
    world.venue.stamp.store(2, Ordering::SeqCst);
    assert!(
        world.settle(15, || world.server.auths.load(Ordering::SeqCst) == 2),
        "auths {}, 406s {}",
        world.server.auths.load(Ordering::SeqCst),
        world.server.refused_406.load(Ordering::SeqCst)
    );
    assert_eq!(
        world.server.refused_406.load(Ordering::SeqCst),
        0,
        "a 406 was seen"
    );
}

#[test]
fn fake_alpaca_a_cut_connection_reconnects_resubscribes_and_names_the_gap() {
    let world = World::new(30);
    let row = world.reader();
    let chart = world.reader();
    row.want(wants(Want::Row, &["SPY"]));
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    // Subscribed on the server's side, and acknowledged on ours: only what was carried is lost.
    assert!(
        world.settle(10, || world.server.subscribed() == ["AAPL", "SPY"]
            && world.hub.status(SOURCE).acked == ["aapl", "spy"])
    );

    world.server.cut_everything();
    // The client reconnects by itself (backoff), signs in again and asks for both.
    assert!(
        world.settle(40, || world.server.auths.load(Ordering::SeqCst) == 2
            && world.server.subscribed() == ["AAPL", "SPY"]),
        "auths {} subscribed {:?}",
        world.server.auths.load(Ordering::SeqCst),
        world.server.subscribed()
    );
    assert_eq!(world.server.most_authed.load(Ordering::SeqCst), 1);
    assert_eq!(world.server.refused_406.load(Ordering::SeqCst), 0);
    let gaps = chart.take_gaps();
    assert!(gaps.contains("aapl"), "gaps: {gaps:?}");
    assert!(row.take_gaps().contains("spy"));
    // And trades flow again.
    assert!(
        !world
            .hears(&chart, "AAPL", 1_800_000_000_100, 10)
            .is_empty()
    );
}

#[test]
fn fake_alpaca_another_tool_holding_the_connection_is_a_typed_refusal_and_it_heals() {
    let world = World::new(30);
    // Another tool of the account signs in first and holds the connection.
    let url = format!("ws://127.0.0.1:{}", world.port);
    let (mut other, _) = tungstenite::connect(url).unwrap();
    other
        .send(tungstenite::Message::Text(
            r#"{"action":"auth","key":"k","secret":"s"}"#.into(),
        ))
        .unwrap();
    assert!(world.settle(5, || world.server.authed_now.load(Ordering::SeqCst) == 1));

    let row = world.reader();
    row.want(wants(Want::Row, &["SPY"]));
    assert!(
        world.settle(15, || world.hub.status(SOURCE).refusal
            == Some(StreamRefusal::ConnectionLimit)),
        "no typed 406: {:?}",
        world.hub.status(SOURCE).refusal
    );
    assert!(world.server.refused_406.load(Ordering::SeqCst) >= 1);

    // The other tool lets go: the hub's retry gets in, subscribes, and the refusal is over once the
    // venue's acknowledgement is in.
    drop(other);
    let began = std::time::Instant::now();
    assert!(
        world.settle(90, || world.server.subscribed() == ["SPY"]),
        "never got in after the holder left"
    );
    println!("got in {:?} after the holder left", began.elapsed());
    assert!(!world.hears(&row, "SPY", 1_800_000_000_200, 10).is_empty());
    // The server holds the subscription before the hub has heard that it does.
    assert!(
        world.settle(10, || world.hub.status(SOURCE).refusal.is_none()),
        "still refused: {:?}",
        world.hub.status(SOURCE).refusal
    );
}

#[test]
fn fake_alpaca_the_last_reader_leaving_ends_the_connection() {
    let world = World::new(30);
    let chart = world.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(10, || world.server.authed_now.load(Ordering::SeqCst) == 1));
    drop(chart);
    assert!(
        world.settle(15, || world.server.authed_now.load(Ordering::SeqCst) == 0),
        "the server still sees the connection"
    );
    // A reader that comes back later opens a fresh one without a 406.
    let again = world.reader();
    again.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(15, || world.server.subscribed() == ["AAPL"]));
    assert_eq!(world.server.refused_406.load(Ordering::SeqCst), 0);
}

#[test]
fn fake_alpaca_the_allowance_keeps_rows_then_focused_chart_and_never_over_subscribes() {
    let world = World::new(3);
    let row = world.reader();
    let focused = world.reader();
    let others = world.reader();
    row.want(wants(Want::Row, &["SPY"]));
    focused.want(wants(Want::FocusedChart, &["AAPL"]));
    others.want(wants(Want::Chart, &["ZZZ", "MSFT", "NVDA"]));
    assert!(world.settle(10, || world.server.subscribed().len() == 3));
    let carried = world.server.subscribed();
    assert!(
        carried.contains(&"SPY".to_owned()) && carried.contains(&"AAPL".to_owned()),
        "{carried:?}"
    );
    assert_eq!(world.hub.status(SOURCE).beyond_allowance, 2);
}

#[test]
fn fake_alpaca_stress_churn_of_wants_and_logins_from_four_threads_never_makes_a_second_connection()
{
    let world = Arc::new(World::new(30));
    let stop = Arc::new(AtomicBool::new(false));
    let pool = ["AAPL", "MSFT", "NVDA", "SPY", "QQQ", "TSLA", "AMD", "META"];
    // The hub's own thread, as the app has.
    let syncer = {
        let world = Arc::clone(&world);
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                world.hub.sync();
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };
    let workers: Vec<_> = (0..4u64)
        .map(|index| {
            let world = Arc::clone(&world);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut seed = 0x9E37_79B9_7F4A_7C15u64.wrapping_mul(index + 1);
                let mut next = move || {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seed
                };
                let mut feed = Some(world.reader());
                while !stop.load(Ordering::SeqCst) {
                    match next() % 6 {
                        0 => feed = None,
                        1 if feed.is_none() => feed = Some(world.reader()),
                        2 if index == 0 => {
                            world.venue.stamp.fetch_add(1, Ordering::SeqCst);
                        }
                        _ => {
                            if let Some(feed) = &feed {
                                let n = (next() % 4) as usize;
                                let picks: Vec<&str> =
                                    (0..n).map(|_| pool[(next() % 8) as usize]).collect();
                                let mut picks = picks;
                                picks.sort_unstable();
                                picks.dedup();
                                feed.want(wants(Want::Chart, &picks));
                                for name in &picks {
                                    world.server.emit(
                                        name,
                                        50.0,
                                        1_800_000_001_000 + (next() % 1000) as i64,
                                    );
                                }
                                feed.drain();
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(30 + next() % 120));
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_secs(8));
    stop.store(true, Ordering::SeqCst);
    for worker in workers {
        worker.join().unwrap();
    }
    syncer.join().unwrap();
    let held = world.reader();
    drop(held);
    // Everyone left: the connection must end.
    assert!(
        world.settle(20, || world.server.authed_now.load(Ordering::SeqCst) == 0),
        "still connected after every reader left"
    );
    println!(
        "accepted {} auths {} 406s {} most at once {}",
        world.server.accepted.load(Ordering::SeqCst),
        world.server.auths.load(Ordering::SeqCst),
        world.server.refused_406.load(Ordering::SeqCst),
        world.server.most_authed.load(Ordering::SeqCst)
    );
    assert_eq!(world.server.most_authed.load(Ordering::SeqCst), 1);
    assert_eq!(
        world.server.refused_406.load(Ordering::SeqCst),
        0,
        "overlap: a 406 was seen"
    );
}

#[test]
fn fake_alpaca_a_server_that_always_answers_406_leaves_no_gap_and_a_cut_connection_does() {
    let world = World::new(30);
    world.server.always_406.store(true, Ordering::SeqCst);
    let row = world.reader();
    let chart = world.reader();
    row.want(wants(Want::Row, &["SPY"]));
    chart.want(wants(Want::FocusedChart, &["AAPL"]));

    // Every try signs in, is told 406 and goes down; none of them carried anything.
    let mut gaps = HashSet::new();
    let mut refusals = Vec::new();
    assert!(
        world.settle(30, || {
            gaps.extend(chart.take_gaps());
            gaps.extend(row.take_gaps());
            refusals.push(world.hub.status(SOURCE).refusal);
            world.server.refused_406.load(Ordering::SeqCst) >= 4
        }),
        "406s: {}",
        world.server.refused_406.load(Ordering::SeqCst)
    );
    assert!(gaps.is_empty(), "a refused connection made gaps: {gaps:?}");
    assert_eq!(
        world.hub.status(SOURCE).refusal,
        Some(StreamRefusal::ConnectionLimit)
    );
    // The server answers the subscription behind the refused auth with 401 "not authenticated";
    // that is no "login refused" and the refusal never flips to one.
    assert!(
        refusals
            .iter()
            .all(|refusal| matches!(refusal, None | Some(StreamRefusal::ConnectionLimit))),
        "the refusal flipped: {refusals:?}"
    );
    assert_eq!(world.server.auths.load(Ordering::SeqCst), 0);

    // The other tool lets go: this one gets in, and the refusal is over once the venue says it
    // carries both markets.
    world.server.always_406.store(false, Ordering::SeqCst);
    assert!(
        world.settle(30, || world.hub.status(SOURCE).acked == ["aapl", "spy"]
            && world.hub.status(SOURCE).refusal.is_none()),
        "{:?}",
        world.hub.status(SOURCE)
    );
    gaps.extend(chart.take_gaps());
    assert!(gaps.is_empty(), "getting in is no gap: {gaps:?}");

    // Now it was carried, and a cut loses trades: the gap is named.
    world.server.cut_everything();
    assert!(
        world.settle(30, || {
            gaps.extend(chart.take_gaps());
            gaps.contains("aapl")
        }),
        "no gap after a cut connection"
    );
}

#[test]
fn fake_alpaca_a_symbol_the_server_rejects_is_asked_for_again_and_a_trade_of_another_hides_nothing()
{
    let world = World::with_policy(
        30,
        Policy {
            resubscribe_first: Duration::from_millis(300),
            resubscribe_cap: Duration::from_millis(1200),
            shown_within: Duration::from_secs(3600),
            ..Policy::default()
        },
    );
    world
        .server
        .rejected
        .lock()
        .unwrap()
        .insert("MSFT".to_owned());
    let chart = world.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL", "MSFT"]));
    assert!(
        world.settle(10, || world.server.subscribed() == ["AAPL"]
            && world.hub.status(SOURCE).refusal
                == Some(StreamRefusal::SymbolLimit)),
        "{:?} {:?}",
        world.server.subscribed(),
        world.hub.status(SOURCE)
    );

    // A trade of the market that works must not hide that the other was refused.
    assert!(
        !world
            .hears(&chart, "AAPL", 1_800_000_000_300, 10)
            .is_empty()
    );
    world.hub.sync();
    assert_eq!(
        world.hub.status(SOURCE).refusal,
        Some(StreamRefusal::SymbolLimit),
        "a trade of AAPL says nothing of MSFT"
    );

    // The hub asks for MSFT again, with growing pauses, on the connection it has.
    let asks = || {
        lock(&world.server.subscribes)
            .iter()
            .filter(|(_, names)| names.iter().any(|name| name == "MSFT"))
            .count()
    };
    assert!(world.settle(15, || asks() >= 3), "asked {} times", asks());
    assert_eq!(world.server.accepted.load(Ordering::SeqCst), 1);
    assert_eq!(
        world.server.auths.load(Ordering::SeqCst),
        1,
        "never a new connection"
    );

    // The server allows it at last: the next ask is carried and the refusal is over.
    world.server.rejected.lock().unwrap().clear();
    assert!(
        world.settle(15, || world.server.subscribed() == ["AAPL", "MSFT"]
            && world.hub.status(SOURCE).refusal.is_none()),
        "{:?} {:?}",
        world.server.subscribed(),
        world.hub.status(SOURCE)
    );
    assert!(
        !world
            .hears(&chart, "MSFT", 1_800_000_000_301, 10)
            .is_empty()
    );
}

#[test]
fn fake_alpaca_a_handshake_slower_than_the_old_wait_never_overlaps_the_replacement() {
    let world = World::new(30);
    // The first connection's handshake completes seven seconds late, longer than the hub ever
    // waited for a connection to end in its first form (six).
    world.server.slow_first.store(1, Ordering::SeqCst);
    world.server.handshake_ms.store(7_000, Ordering::SeqCst);
    let chart = world.reader();
    chart.want(wants(Want::FocusedChart, &["AAPL"]));
    assert!(world.settle(5, || world.server.accepted.load(Ordering::SeqCst) == 1));

    // The keys change while the first is still in its handshake.
    world.venue.stamp.store(2, Ordering::SeqCst);
    let told = std::time::Instant::now();
    assert!(!world.settle(3, || world.server.accepted.load(Ordering::SeqCst) > 1));
    assert_eq!(
        world.server.accepted.load(Ordering::SeqCst),
        1,
        "the replacement was dialled while the old connection was still in its handshake"
    );

    // Once the old one has ended, the replacement signs in, and nothing else ever did.
    assert!(
        world.settle(30, || world.server.subscribed() == ["AAPL"]),
        "subscribed: {:?}",
        world.server.subscribed()
    );
    assert!(told.elapsed() >= Duration::from_secs(6));
    assert_eq!(world.server.accepted.load(Ordering::SeqCst), 2);
    assert_eq!(
        *lock(&world.server.signed_in),
        [2],
        "the first connection signed in after it was told to stop"
    );
    assert_eq!(world.server.most_authed.load(Ordering::SeqCst), 1);
    assert_eq!(world.server.refused_406.load(Ordering::SeqCst), 0);
}
