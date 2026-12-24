use super::*;
use crate::service::notify::counting::counter;
use std::sync::atomic::AtomicUsize;

const SOURCE: DataSource = DataSource::Binance;

fn listing() -> Listing {
    SOURCE.into()
}

fn symbol(name: &str) -> VenueSymbol {
    VenueSymbol::new(SOURCE, name)
}

fn kline(open_time: i64, close: f64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + 59_999,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

/// One connection set the stand-in venue opened.
struct Opened {
    markets: Vec<String>,
    wiring: Arc<Wiring>,
    sinks: Vec<Sink>,
}

impl Opened {
    fn stopped(&self) -> bool {
        self.wiring.link.is_stopped()
    }

    /// Every session of the set connects.
    fn up(&self) {
        for sink in &self.sinks {
            sink.session_up();
        }
    }

    fn deliver(&self, name: &str) {
        self.sinks[0].deliver(vec![(name.into(), kline(0, 1.0))]);
    }
}

/// The venue stand-in: it records what it was asked to open, `per_session` markets to a session.
struct Venue {
    opened: Mutex<Vec<Arc<Opened>>>,
    refuses: AtomicBool,
    /// The newest set comes up while the next one is being opened, once.
    comes_up_meanwhile: AtomicBool,
    per_session: usize,
}

impl Venue {
    fn new(per_session: usize) -> Arc<Self> {
        Arc::new(Self {
            opened: Mutex::default(),
            refuses: AtomicBool::new(false),
            comes_up_meanwhile: AtomicBool::new(false),
            per_session,
        })
    }

    fn opener(self: &Arc<Self>) -> Opener {
        let venue = self.clone();
        Arc::new(move |symbols, wiring| {
            if venue.refuses.load(Ordering::Acquire) {
                return false;
            }
            if venue.comes_up_meanwhile.swap(false, Ordering::AcqRel) {
                let newest = venue.set(venue.sets() - 1);
                newest.up();
            }
            let chunks: Vec<&[VenueSymbol]> = symbols.chunks(venue.per_session).collect();
            wiring.expect(chunks.len());
            lock(&venue.opened).push(Arc::new(Opened {
                markets: symbols.iter().map(|s| s.as_str().to_owned()).collect(),
                wiring: wiring.clone(),
                sinks: chunks
                    .iter()
                    .map(|chunk| wiring.session(Some(chunk)))
                    .collect(),
            }));
            true
        })
    }

    fn subscribe(
        self: &Arc<Self>,
        hub: &Hub,
        names: &[&str],
    ) -> Option<(Arc<Subscription>, Arc<AtomicUsize>)> {
        let symbols: Vec<_> = names.iter().map(|name| symbol(name)).collect();
        let (notify, wakes) = counter();
        hub.subscribe(
            listing(),
            Timeframe::MINUTE_1,
            &symbols,
            notify,
            self.opener(),
        )
        .map(|subscription| (subscription, wakes))
    }

    fn set(&self, index: usize) -> Arc<Opened> {
        lock(&self.opened)[index].clone()
    }

    fn sets(&self) -> usize {
        lock(&self.opened).len()
    }

    fn running(&self) -> usize {
        lock(&self.opened)
            .iter()
            .filter(|set| !set.stopped())
            .count()
    }
}

fn unsubscribe(hub: &Hub, subscription: &Arc<Subscription>) {
    hub.unsubscribe(listing(), Timeframe::MINUTE_1, subscription);
}

fn heard(reader: &Arc<Subscription>) -> Vec<String> {
    reader
        .inbox
        .drain()
        .into_iter()
        .map(|(symbol, _)| symbol)
        .collect()
}

fn gaps(reader: &Arc<Subscription>) -> Vec<String> {
    let mut gaps: Vec<_> = reader.take_gaps().into_iter().collect();
    gaps.sort();
    gaps
}

/// A 1-minute chart and a 22-minute alert both read the venue's 1-minute stream of one market:
/// one connection set, and each gets every candle.
#[test]
fn readers_of_one_market_share_one_connection() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (chart, chart_wakes) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (alert, alert_wakes) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    assert_eq!(venue.sets(), 1, "the second asks for nothing new");

    venue.set(0).deliver("BTCUSDT");
    for (reader, wakes) in [(&chart, &chart_wakes), (&alert, &alert_wakes)] {
        assert_eq!(heard(reader), ["BTCUSDT"]);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
}

/// A candle goes only to who wants its market, and a venue's spelling of it does not matter.
#[test]
fn candles_reach_only_the_readers_of_their_market() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (first, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (second, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    venue.set(1).deliver("btcusdt");
    venue.set(1).deliver("ETHUSDT");
    assert_eq!(heard(&first), ["btcusdt"]);
    assert_eq!(
        heard(&second),
        ["ETHUSDT", "btcusdt"],
        "oldest first, then by name"
    );
}

/// Markets are added one at a time, as charts open and alerts load: the venue is asked for the
/// union each time, so it can batch them as its limits allow, and never has more than the set
/// that serves and the one that replaces it.
#[test]
fn markets_added_one_by_one_are_one_set_not_one_socket_each() {
    let (hub, venue) = (Hub::default(), Venue::new(1_000));
    let names: Vec<String> = (0..11).map(|n| format!("COIN{n:02}USDT")).collect();
    let mut readers = Vec::new();
    for count in 1..=names.len() {
        let wanted: Vec<&str> = names[..count].iter().map(String::as_str).collect();
        readers.push(venue.subscribe(&hub, &wanted).unwrap());
        venue.set(venue.sets() - 1).up();
        assert_eq!(venue.running(), 1, "the one before ended once this was up");
    }
    assert_eq!(lock(&venue.opened).last().unwrap().markets.len(), 11);
    assert_eq!(venue.set(10).sinks.len(), 1, "all 11 in one session");
}

/// Sets that never came up are replaced, not stacked: a venue that limits connections is not
/// asked for one per market while it is slow to answer.
#[test]
fn a_set_that_never_came_up_is_replaced_not_kept() {
    let (hub, venue) = (Hub::default(), Venue::new(1_000));
    let mut readers = Vec::new();
    for count in 1..=11 {
        let names: Vec<String> = (0..count).map(|n| format!("COIN{n:02}USDT")).collect();
        let wanted: Vec<&str> = names.iter().map(String::as_str).collect();
        readers.push(venue.subscribe(&hub, &wanted).unwrap());
    }
    assert_eq!(venue.sets(), 11);
    assert_eq!(venue.running(), 1);
}

/// A replaced set's session may connect as it is stopped: that says nothing of the set which
/// replaced it, so what serves goes on serving.
#[test]
fn a_replaced_set_that_connects_late_ends_nothing() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let _first = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.set(0).up();
    let _second = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    let _third = venue.subscribe(&hub, &["SOLUSDT"]).unwrap();
    assert!(venue.set(1).stopped(), "never up, so replaced");
    venue.set(1).up();
    assert!(!venue.set(0).stopped(), "still the only one that is up");
    venue.set(2).up();
    assert_eq!(venue.running(), 1);
}

/// The set that serves keeps delivering until the one replacing it is up, so a rebuild loses no
/// candle and is no gap.
#[test]
fn a_rebuild_is_gapless() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (bitcoin, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.set(0).up();
    let (_ether, _) = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    assert!(!venue.set(0).stopped(), "still serving");
    venue.set(0).deliver("BTCUSDT");
    assert_eq!(heard(&bitcoin), ["BTCUSDT"]);
    venue.set(1).up();
    assert!(venue.set(0).stopped());
    venue.set(0).sinks[0].disconnected();
    assert_eq!(
        gaps(&bitcoin),
        Vec::<String>::new(),
        "ending it on purpose is no gap"
    );
}

/// A socket thread can bring a set up while its replacement is being opened: it then serves until
/// that one is up, and ends with it.
#[test]
fn a_set_that_comes_up_while_its_replacement_opens_serves_until_that_is_up() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (first, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.comes_up_meanwhile.store(true, Ordering::Release);
    let (second, _) = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    assert!(!venue.set(0).stopped(), "still serving");
    venue.set(1).up();
    assert!(venue.set(0).stopped());
    unsubscribe(&hub, &first);
    unsubscribe(&hub, &second);
    assert_eq!(venue.running(), 0, "no set is left running");
}

/// A market nobody wants is taken off the sockets, so one the venue refuses cannot keep the
/// others' connection from opening (Hyperliquid closes a socket asked for a name it lacks).
#[test]
fn a_market_nobody_wants_is_dropped_from_the_sockets() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (_good, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (delisted, _) = venue.subscribe(&hub, &["BTCUSDT", "GONEUSDT"]).unwrap();
    assert_eq!(venue.set(1).markets, ["BTCUSDT", "GONEUSDT"]);
    venue.set(1).up();
    unsubscribe(&hub, &delisted);
    assert_eq!(venue.sets(), 3);
    assert_eq!(venue.set(2).markets, ["BTCUSDT"], "rebuilt without it");
    venue.set(2).up();
    assert_eq!(venue.running(), 1);
}

/// A reader replaced by one of another set of markets (ask first, then drop) rebuilds once, at
/// the end.
#[test]
fn asking_for_the_new_set_before_dropping_the_old_rebuilds_once() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (old, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    venue.set(0).up();
    let (_new, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    assert_eq!(venue.sets(), 1, "same markets: nothing to open");
    unsubscribe(&hub, &old);
    assert_eq!(venue.sets(), 1);
}

/// A connection that breaks is a gap for the markets it carried, and for no others.
#[test]
fn a_disconnect_is_a_gap_for_the_markets_of_its_connection_only() {
    let (hub, venue) = (Hub::default(), Venue::new(1));
    let (both, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    let (bitcoin, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let set = venue.set(0);
    assert_eq!(set.markets, ["BTCUSDT", "ETHUSDT"]);
    set.sinks[1].disconnected();
    assert_eq!(gaps(&both), ["ethusdt"]);
    assert_eq!(gaps(&bitcoin), Vec::<String>::new());
    assert_eq!(gaps(&both), Vec::<String>::new(), "told once");
    set.sinks[0].disconnected();
    assert_eq!(gaps(&both), ["btcusdt"]);
    assert_eq!(gaps(&bitcoin), ["btcusdt"]);
}

/// A venue that does not say how it splits the markets: any break is a gap for all of them.
#[test]
fn a_session_not_said_to_split_markets_carries_them_all() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (reader, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    let set = venue.set(0);
    let whole = set.wiring.session(None);
    whole.disconnected();
    assert_eq!(gaps(&reader), ["btcusdt", "ethusdt"]);
}

/// The connections end when the last reader leaves, not before.
#[test]
fn the_sockets_end_with_the_last_reader() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (chart, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (alert, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    unsubscribe(&hub, &chart);
    assert!(!venue.set(0).stopped(), "the alert still reads it");
    unsubscribe(&hub, &alert);
    assert!(venue.set(0).stopped());
    assert!(!hub.connected(listing(), Timeframe::MINUTE_1));
}

/// A venue that cannot carry the markets gives no feed, leaves nothing behind and does not touch
/// the sockets that were serving.
#[test]
fn a_refused_set_leaves_no_reader_and_the_old_set_serving() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (serving, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.refuses.store(true, Ordering::Release);
    assert!(venue.subscribe(&hub, &["ETHUSDT"]).is_none());
    assert!(!venue.set(0).stopped());
    venue.set(0).deliver("BTCUSDT");
    assert_eq!(heard(&serving), ["BTCUSDT"]);
    unsubscribe(&hub, &serving);
    assert!(!hub.connected(listing(), Timeframe::MINUTE_1));
    assert!(venue.subscribe(&hub, &["ETHUSDT"]).is_none());
    assert!(!hub.connected(listing(), Timeframe::MINUTE_1));
}

/// With the split a real venue reports (MEXC: 30 markets a connection), the break of the second
/// connection is a gap for its markets only: the first connection's markets keep being trusted.
#[test]
fn a_real_venues_split_decides_which_markets_a_break_gaps() {
    let source = DataSource::Mexc;
    let listing = Listing::spot(source);
    let stream = crate::service::for_source(source)
        .candle_stream()
        .expect("MEXC streams candles");
    let symbols: Vec<VenueSymbol> = (0..65)
        .map(|n| VenueSymbol::new(source, &format!("COIN{n:02}USDT")))
        .collect();
    let sockets = stream
        .open(listing, &symbols, Timeframe::MINUTE_1)
        .expect("a 1m stream");
    let markets = sockets.markets.expect("MEXC says how it split them");
    assert_eq!(
        markets.iter().map(Vec::len).collect::<Vec<_>>(),
        [30, 30, 5]
    );

    let hub = Hub::default();
    let (notify, _) = counter();
    let reader = hub
        .subscribe(
            listing,
            Timeframe::MINUTE_1,
            &symbols,
            notify,
            Arc::new(|_, wiring| {
                wiring.expect(0);
                true
            }),
        )
        .unwrap();
    let wiring = lock(&hub.groups)
        .get(&(listing, Timeframe::MINUTE_1))
        .and_then(|group| group.current.clone())
        .unwrap();
    wiring.session(Some(&markets[1])).disconnected();
    let gapped = reader.take_gaps();
    assert_eq!(gapped.len(), 30);
    for symbol in &markets[1] {
        assert!(gapped.contains(&source.id_key(symbol.as_str())));
    }
    for symbol in markets[0].iter().chain(&markets[2]) {
        assert!(!gapped.contains(&source.id_key(symbol.as_str())));
    }
}

/// Readers coming and going from several threads, sockets coming up and breaking meanwhile (as
/// the socket threads do): no deadlock or panic, and nothing keeps running once all are gone.
#[test]
fn readers_and_sockets_racing_leave_nothing_running() {
    let (hub, venue) = (Arc::new(Hub::default()), Venue::new(3));
    let names: Vec<String> = (0..8).map(|n| format!("COIN{n}USDT")).collect();
    let workers: Vec<_> = (0..6_usize)
        .map(|worker| {
            let (hub, venue, names) = (hub.clone(), venue.clone(), names.clone());
            std::thread::spawn(move || {
                let mut readers = Vec::new();
                for step in 0..400_usize {
                    match (step * 7 + worker * 3) % 5 {
                        0 | 1 => {
                            let count = 1 + (step + worker) % names.len();
                            let from = (step * 3 + worker) % names.len();
                            let wanted: Vec<&str> = (0..count)
                                .map(|k| names[(from + k) % names.len()].as_str())
                                .collect();
                            readers.extend(venue.subscribe(&hub, &wanted));
                        }
                        2 if !readers.is_empty() => {
                            let (reader, _) = readers.swap_remove(step % readers.len());
                            unsubscribe(&hub, &reader);
                        }
                        3 => {
                            let sets = venue.sets();
                            if sets > 0 {
                                venue.set((step + worker) % sets).up();
                            }
                        }
                        _ => {
                            let sets = venue.sets();
                            if sets > 0 {
                                let set = venue.set((step * 5 + worker) % sets);
                                set.sinks[0].disconnected();
                                set.deliver(&names[step % names.len()]);
                            }
                        }
                    }
                }
                for (reader, _) in readers {
                    unsubscribe(&hub, &reader);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().expect("no panic");
    }
    assert_eq!(venue.running(), 0, "every set ended with its last reader");
    assert!(!hub.connected(listing(), Timeframe::MINUTE_1));
}

/// The settings or key a venue connects with changed: the open sockets are closed and opened
/// again, and every reader repairs what it may have missed. A venue that can open none now has
/// none running until it is asked again.
#[test]
fn a_restart_replaces_every_socket_of_the_source() {
    let (hub, venue) = (Hub::default(), Venue::new(10));
    let (chart, wakes) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.set(0).up();

    hub.restart(SOURCE);
    assert_eq!((venue.sets(), venue.running()), (2, 1));
    assert!(venue.set(0).stopped());
    assert_eq!(gaps(&chart), [SOURCE.id_key("BTCUSDT")]);
    assert!(wakes.load(Ordering::SeqCst) > 0);
    venue.set(0).deliver("BTCUSDT");
    assert!(
        heard(&chart).is_empty(),
        "the closed socket is not listened to"
    );

    venue.refuses.store(true, Ordering::Release);
    hub.restart(SOURCE);
    assert_eq!(venue.running(), 0);
    venue.refuses.store(false, Ordering::Release);
    hub.restart(SOURCE);
    assert_eq!(venue.running(), 1, "opened again once it can be");
}
