use super::*;
use crate::service::notify::counting::counter;
use degenview_market_core::lock::lock;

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

/// The venue stand-in: what each connection was opened for, and the sink it reports to.
#[derive(Default)]
struct Venue {
    opened: Mutex<Vec<(Vec<String>, Arc<Sink>)>>,
    refuses: AtomicBool,
}

impl Venue {
    fn subscribe(
        &self,
        hub: &Hub,
        symbols: &[&str],
    ) -> Option<(Arc<Subscription>, Arc<AtomicUsize>)> {
        let symbols: Vec<_> = symbols.iter().map(|name| symbol(name)).collect();
        let (notify, wakes) = counter();
        hub.subscribe(
            listing(),
            Timeframe::MINUTE_1,
            &symbols,
            notify,
            &|uncovered, sink| {
                if self.refuses.load(Ordering::Acquire) {
                    return false;
                }
                lock(&self.opened).push((
                    uncovered.iter().map(|s| s.as_str().to_owned()).collect(),
                    sink.clone(),
                ));
                true
            },
        )
        .map(|subscription| (subscription, wakes))
    }

    fn connection(&self, index: usize) -> Arc<Sink> {
        lock(&self.opened)[index].1.clone()
    }

    fn opened_for(&self) -> Vec<Vec<String>> {
        lock(&self.opened)
            .iter()
            .map(|(symbols, _)| symbols.clone())
            .collect()
    }
}

fn unsubscribe(hub: &Hub, subscription: &Arc<Subscription>) {
    hub.unsubscribe(listing(), Timeframe::MINUTE_1, subscription);
}

/// A 1-minute chart and a 22-minute alert both read the venue's 1-minute stream of one market:
/// one connection, and each gets every candle.
#[test]
fn readers_of_one_market_share_one_connection() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (chart, chart_wakes) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (alert, alert_wakes) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    assert_eq!(
        venue.opened_for(),
        [["BTCUSDT"]],
        "the second asks for nothing new"
    );
    assert_eq!(hub.connections(listing(), Timeframe::MINUTE_1), 1);

    venue
        .connection(0)
        .deliver(vec![("BTCUSDT".into(), kline(0, 1.0))]);
    for (reader, wakes) in [(&chart, &chart_wakes), (&alert, &alert_wakes)] {
        let heard = reader.inbox.drain();
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].1.close, 1.0);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
}

/// A reader that wants a market nobody carries opens a connection for that market alone; the
/// others' connection is not touched, so they see no gap, and candles go only to who wants them.
#[test]
fn a_new_market_opens_only_its_own_connection() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (first, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (second, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    assert_eq!(venue.opened_for(), [vec!["BTCUSDT"], vec!["ETHUSDT"]]);
    assert!(!first.took_gap(), "its connection was not restarted");

    venue
        .connection(0)
        .deliver(vec![("BTCUSDT".into(), kline(0, 1.0))]);
    venue
        .connection(1)
        .deliver(vec![("ETHUSDT".into(), kline(0, 2.0))]);
    let heard = |reader: &Arc<Subscription>| {
        reader
            .inbox
            .drain()
            .into_iter()
            .map(|(symbol, _)| symbol)
            .collect::<Vec<_>>()
    };
    assert_eq!(heard(&first), ["BTCUSDT"]);
    assert_eq!(heard(&second), ["BTCUSDT", "ETHUSDT"]);
}

/// A venue spells a market its own ways: a candle named in another case still reaches who asked.
#[test]
fn a_candle_is_matched_to_the_market_however_the_venue_spells_it() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (reader, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue
        .connection(0)
        .deliver(vec![("btcusdt".into(), kline(0, 1.0))]);
    assert_eq!(reader.inbox.drain().len(), 1);
}

/// A break in a connection is a gap for the readers of its markets, once, and for no one else.
#[test]
fn a_disconnect_is_a_gap_for_the_readers_of_its_markets_only() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (bitcoin, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (both, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    let (ether, _) = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    venue.connection(1).disconnected();
    assert!(!bitcoin.took_gap());
    assert!(both.took_gap());
    assert!(ether.took_gap());
    assert!(!both.took_gap(), "told once");
    venue.connection(0).disconnected();
    assert!(bitcoin.took_gap());
    assert!(both.took_gap());
    assert!(!ether.took_gap());
}

/// A connection ends when the last reader of its markets leaves, not before.
#[test]
fn a_connection_ends_with_its_last_reader() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (chart, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (alert, _) = venue.subscribe(&hub, &["BTCUSDT", "ETHUSDT"]).unwrap();
    let (bitcoin, ether) = (venue.connection(0), venue.connection(1));
    unsubscribe(&hub, &chart);
    assert!(!bitcoin.link.is_stopped(), "the alert still reads it");
    unsubscribe(&hub, &alert);
    assert!(bitcoin.link.is_stopped());
    assert!(ether.link.is_stopped());
    assert_eq!(hub.connections(listing(), Timeframe::MINUTE_1), 0);
}

/// A reader that leaves frees the markets only it wanted, and the next one for them reconnects.
#[test]
fn a_market_nobody_wants_is_carried_again_when_asked_for_again() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (stays, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    let (leaves, _) = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    unsubscribe(&hub, &leaves);
    assert!(venue.connection(1).link.is_stopped());
    assert_eq!(hub.connections(listing(), Timeframe::MINUTE_1), 1);
    let (_again, _) = venue.subscribe(&hub, &["ETHUSDT"]).unwrap();
    assert_eq!(venue.opened_for().len(), 3);
    assert!(!stays.took_gap());
}

/// A venue that cannot carry the markets gives no feed and leaves nothing behind.
#[test]
fn a_refused_connection_leaves_no_reader_behind() {
    let (hub, venue) = (Hub::default(), Venue::default());
    venue.refuses.store(true, Ordering::Release);
    assert!(venue.subscribe(&hub, &["BTCUSDT"]).is_none());
    assert_eq!(hub.connections(listing(), Timeframe::MINUTE_1), 0);
    venue.refuses.store(false, Ordering::Release);
    let (reader, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue
        .connection(0)
        .deliver(vec![("BTCUSDT".into(), kline(0, 1.0))]);
    assert_eq!(reader.inbox.drain().len(), 1);
}

/// A connection stopped on purpose is no gap: its readers are gone or no longer want it.
#[test]
fn a_stopped_connection_reports_no_gap() {
    let (hub, venue) = (Hub::default(), Venue::default());
    let (reader, _) = venue.subscribe(&hub, &["BTCUSDT"]).unwrap();
    venue.connection(0).link.stop();
    venue.connection(0).disconnected();
    assert!(!reader.took_gap());
}
