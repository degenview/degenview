//! The forming candle of a market, from the sockets of a venue that streams candles
//! (`degenview_market::venue::streams`): an engine on the venues. A reader (a chart's workspace,
//! the Pine alerts) opens a [`LiveFeed`] and applies what it finds in its inbox; the sockets
//! behind it are shared by every reader of the same markets (`hub`). A venue whose account allows
//! one connection and a few symbols (Alpaca's stock trades) has its own hub, `trades`.

pub(crate) mod hub;
pub(crate) mod trades;

use crate::service::net::ws;
use crate::service::notify::Notify;
use degenview_market::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Reopens the candle sockets of `source`: the settings or keys they were opened with changed.
pub(crate) fn restart(source: DataSource) {
    hub::hub().restart(source);
}

/// The most bars the inbox keeps. A feed nobody reads for days (a background tab, a hidden
/// window) still sees one new bar per symbol per interval, so this is only a backstop.
const INBOX_CAPACITY: usize = 4096;

/// What a live feed has received and the workspace has not applied yet: the latest update of each
/// `(bar, symbol)`. A kline stream resends the forming bar every second or two, and applying the
/// last of those is the same as applying all of them, so the queue never grows with time. A plain
/// channel did: it is only drained while the workspace is painted, and a tab left in the
/// background kept every update for as long as the app ran.
#[derive(Default)]
pub struct LiveInbox {
    latest: Mutex<BTreeMap<(i64, String), Kline>>,
}

impl LiveInbox {
    fn push(&self, symbol: String, kline: Kline) {
        let mut latest = lock(&self.latest);
        latest.insert((kline.open_time, symbol), kline);
        while latest.len() > INBOX_CAPACITY {
            latest.pop_first();
        }
    }

    /// Everything received since the last call, oldest bar first.
    pub fn drain(&self) -> Vec<(String, Kline)> {
        let mut latest = lock(&self.latest);
        std::mem::take(&mut *latest)
            .into_iter()
            .map(|((_, symbol), kline)| (symbol, kline))
            .collect()
    }
}

/// A reader's kline feed of some markets at a base interval: what the venue's sockets deliver for
/// them lands in the inbox. The sockets are shared with every other reader of the same venue and
/// base interval (see [`hub`]): one connection set carries the union of the markets asked for, and
/// ends with its last reader.
pub struct LiveFeed {
    pub inbox: Arc<LiveInbox>,
    /// Whether its klines hold only what the socket saw of a bar ([`CandleStream::partial`]).
    pub partial: bool,
    signature: (Vec<VenueSymbol>, Timeframe),
    subscription: Arc<hub::Subscription>,
    listing: Listing,
}

impl LiveFeed {
    /// Opens the stream of `base` candles for `symbols` of `listing`; `None` when the venue's
    /// socket cannot carry that candle length. Ask for a changed set of markets before dropping
    /// the feed it replaces: the markets they share are not reconnected twice.
    pub fn connect(
        stream: &'static dyn CandleStream,
        listing: Listing,
        symbols: Vec<VenueSymbol>,
        base: Timeframe,
        notify: Notify,
    ) -> Option<Self> {
        let open: hub::Opener =
            Arc::new(move |symbols, wiring| open_sockets(stream, listing, symbols, base, wiring));
        let subscription = hub::hub().subscribe(listing, base, &symbols, notify, open)?;
        Some(Self {
            inbox: Arc::clone(&subscription.inbox),
            partial: stream.partial(),
            signature: (symbols, base),
            subscription,
            listing,
        })
    }

    /// The markets (by `DataSource::id_key`) whose connection broke since the last call: a REST
    /// refresh must repair their candles before they are trusted. Markets on other connections
    /// of the feed are not named.
    pub(crate) fn take_gaps(&self) -> std::collections::HashSet<String> {
        self.subscription.take_gaps()
    }

    /// The symbols and candle length this feed was opened for, so the owner can tell when a
    /// reconnect is needed.
    pub fn signature(&self) -> &(Vec<VenueSymbol>, Timeframe) {
        &self.signature
    }
}

#[cfg(test)]
impl LiveFeed {
    /// What a break of the connection carrying `markets` leaves: a gap for them, in this feed.
    pub(crate) fn break_connection_for_test(&self, markets: &[&str]) {
        let source = self.listing.source;
        degenview_market_core::lock::lock(&self.subscription.gaps)
            .extend(markets.iter().map(|market| source.id_key(market)));
    }
}

/// A candle stream that opens no socket, for the tests of what a feed's readers do.
#[cfg(test)]
pub(crate) fn idle_stream() -> &'static dyn CandleStream {
    struct Idle;
    impl CandleStream for Idle {
        fn listings(&self) -> &'static [Listing] {
            &[]
        }

        fn open(&self, _: Listing, _: &[VenueSymbol], _: Timeframe) -> Option<CandleSockets> {
            Some(CandleSockets::text(Vec::new(), |_| None))
        }
    }
    static IDLE: Idle = Idle;
    &IDLE
}

impl Drop for LiveFeed {
    fn drop(&mut self) {
        hub::hub().unsubscribe(self.listing, self.signature.1, &self.subscription);
    }
}

/// Starts the threads of a connection set for `symbols`: one per session of the venue's sockets
/// (an exchange that caps the markets of a connection gets several), which reconnect with backoff
/// and report to `wiring`. `false` when the venue cannot carry them.
fn open_sockets(
    stream: &dyn CandleStream,
    listing: Listing,
    symbols: &[VenueSymbol],
    base: Timeframe,
    wiring: &Arc<hub::Wiring>,
) -> bool {
    let Some(CandleSockets {
        sessions,
        markets,
        parse,
    }) = stream.open(listing, symbols, base)
    else {
        return false;
    };
    wiring.expect(sessions.len());
    for (index, session) in sessions.into_iter().enumerate() {
        let sink = Arc::new(
            wiring.session(
                markets
                    .as_ref()
                    .and_then(|m| m.get(index))
                    .map(Vec::as_slice),
            ),
        );
        let parse = Arc::clone(&parse);
        std::thread::spawn(move || {
            let mut was_up = false;
            ws::run_linked(
                &session,
                sink.stopped(),
                |connected| {
                    if !connected {
                        sink.disconnected();
                    } else if !std::mem::replace(&mut was_up, true) {
                        sink.session_up();
                    }
                },
                |frame| {
                    let updates = parse(frame);
                    if !updates.is_empty() {
                        sink.deliver(updates);
                    }
                    true
                },
            );
        });
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The feed the app opens for `listing`; `None` when its venue has no candle stream.
    fn connect(
        listing: impl Into<Listing>,
        symbols: &[&str],
        base: Timeframe,
        notify: Notify,
    ) -> Option<LiveFeed> {
        let listing = listing.into();
        let stream = crate::service::for_source(listing.source).candle_stream()?;
        let symbols = symbols
            .iter()
            .map(|symbol| VenueSymbol::new(listing.source, symbol))
            .collect();
        LiveFeed::connect(stream, listing, symbols, base, notify)
    }

    /// A stream that counts the connections it is asked to open and runs no thread.
    #[derive(Default)]
    struct Counting(std::sync::atomic::AtomicUsize);

    fn counting() -> &'static Counting {
        Box::leak(Box::default())
    }

    impl CandleStream for Counting {
        fn listings(&self) -> &'static [Listing] {
            &[]
        }

        fn open(&self, _: Listing, _: &[VenueSymbol], _: Timeframe) -> Option<CandleSockets> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(CandleSockets::text(Vec::new(), |_| None))
        }
    }

    /// A venue that splits markets over connections says which markets each carries, so the hub
    /// can name a break's markets: every market is on exactly one connection, in step with the
    /// sessions, and the venues that cap a connection really split.
    #[test]
    fn a_venue_that_splits_markets_says_where_each_one_went() {
        let mut splitting = 0;
        for listing in crate::service::candle_stream_listings() {
            let Some(stream) = crate::service::for_source(listing.source).candle_stream() else {
                continue;
            };
            let symbols: Vec<VenueSymbol> = (0..2_001)
                .map(|n| VenueSymbol::new(listing.source, &format!("COIN{n}USDT")))
                .collect();
            let Some(sockets) = stream.open(listing, &symbols, Timeframe::MINUTE_1) else {
                continue;
            };
            assert!(!sockets.sessions.is_empty(), "{listing:?}");
            let Some(markets) = &sockets.markets else {
                continue;
            };
            splitting += 1;
            assert_eq!(markets.len(), sockets.sessions.len(), "{listing:?}");
            let mut seen: Vec<&VenueSymbol> = markets.iter().flatten().collect();
            seen.sort_by_key(|symbol| symbol.as_str());
            seen.dedup();
            assert_eq!(seen.len(), symbols.len(), "{listing:?}: each market once");
            assert!(markets.len() > 1, "{listing:?} splits 2,001 markets");
        }
        assert!(
            splitting >= 3,
            "MEXC, KuCoin and Hyperliquid split: {splitting}"
        );
    }

    /// A 1-minute chart and a 22-minute alert on one market read the same 1-minute stream: the
    /// second feed opens no socket, and the socket outlives the first feed.
    #[test]
    fn two_feeds_of_one_market_open_one_socket_between_them() {
        let (stream, listing) = (counting(), Listing::from(DataSource::Kraken));
        let symbols = vec![VenueSymbol::new(listing.source, "XBTUSD")];
        let open = |notify| {
            LiveFeed::connect(
                stream,
                listing,
                symbols.clone(),
                Timeframe::MINUTE_1,
                notify,
            )
            .expect("a feed")
        };
        let chart = open(Notify::new(|| {}));
        let alert = open(Notify::new(|| {}));
        assert_eq!(stream.0.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(
            !Arc::ptr_eq(&chart.inbox, &alert.inbox),
            "each has its own inbox"
        );
        drop(chart);
        let _third = open(Notify::new(|| {}));
        assert_eq!(
            stream.0.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the alert still held the socket"
        );
        drop((alert, _third));
        let _again = open(Notify::new(|| {}));
        assert_eq!(stream.0.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    fn kline(open_time: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 3_599_999,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn the_inbox_keeps_only_the_latest_update_of_a_bar() {
        let inbox = LiveInbox::default();
        for tick in 0..10_000 {
            inbox.push("BTCUSDT".into(), kline(1_000, f64::from(tick)));
        }
        let drained = inbox.drain();
        assert_eq!(drained.len(), 1);
        assert_eq!(drained[0].1.close, 9_999.0);
        assert!(inbox.drain().is_empty());
    }

    #[test]
    fn the_inbox_hands_over_older_bars_first() {
        let inbox = LiveInbox::default();
        inbox.push("ETHUSDT".into(), kline(2_000, 1.0));
        inbox.push("BTCUSDT".into(), kline(2_000, 2.0));
        inbox.push("BTCUSDT".into(), kline(1_000, 3.0));
        let order: Vec<_> = inbox
            .drain()
            .into_iter()
            .map(|(symbol, kline)| (kline.open_time, symbol))
            .collect();
        assert_eq!(
            order,
            [
                (1_000, "BTCUSDT".to_string()),
                (2_000, "BTCUSDT".to_string()),
                (2_000, "ETHUSDT".to_string())
            ]
        );
    }

    #[test]
    fn an_unread_inbox_stops_growing_at_its_capacity() {
        let inbox = LiveInbox::default();
        for bar in 0..(INBOX_CAPACITY as i64 + 500) {
            inbox.push("BTCUSDT".into(), kline(bar * 3_600_000, 1.0));
        }
        let drained = inbox.drain();
        assert_eq!(drained.len(), INBOX_CAPACITY);
        // The newest bars survive.
        assert_eq!(
            drained.last().unwrap().1.open_time,
            (INBOX_CAPACITY as i64 + 499) * 3_600_000
        );
    }

    /// Run with `cargo test --lib live::tests::live_binance_perpetual -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_binance_perpetual_streams_the_forming_candle() {
        let feed = connect(
            Listing::BINANCE_PERPETUAL,
            &["BTCUSDT.P"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("Binance streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some((symbol, kline)) = feed.inbox.drain().pop() {
                assert_eq!(symbol, "BTCUSDT.P");
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no candle in 30 s");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// Run with `cargo test --lib live::tests::live_biquote -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_biquote_streams_what_it_sees_of_the_forming_candle_past_the_server_pings() {
        // A coin ticks at the weekend too.
        let feed = connect(
            DataSource::Biquote,
            &["BTCUSD"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("biquote streams one-minute candles");
        assert!(feed.partial);
        // Longer than the 30 seconds after which the server closes a client that pinged once
        // and fell silent.
        let started = std::time::Instant::now();
        let mut heard = Vec::new();
        while started.elapsed() < std::time::Duration::from_secs(75) {
            if let Some((symbol, kline)) = feed.inbox.drain().pop() {
                assert_eq!(symbol, "BTCUSD");
                assert!(kline.low > 0.0 && kline.high >= kline.close);
                heard.push(started.elapsed().as_secs());
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("{} updates, last at {:?} s", heard.len(), heard.last());
        assert!(heard.last().is_some_and(|at| *at > 60));
    }

    /// Run with `cargo test --lib live::tests::live_bitstamp -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bitstamp_trades_build_the_forming_candle() {
        let feed = connect(
            DataSource::Bitstamp,
            &["BTCUSD"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("Bitstamp streams trades");
        assert!(feed.partial);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some((symbol, kline)) = feed.inbox.drain().pop() {
                assert_eq!(symbol, "BTCUSD");
                assert!(kline.low <= kline.close && kline.close <= kline.high);
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no trade in 60 s");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// Run with `cargo test --lib live::tests::live_okx -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_okx_streams_the_forming_candle() {
        let feed = connect(
            DataSource::Okx,
            &["BTC-USDT"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("OKX streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if let Some((symbol, kline)) = feed.inbox.drain().pop() {
                assert_eq!(symbol, "BTC-USDT");
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no candle in 30 s");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// Run with `cargo test --lib live::tests::live_kraken -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_kraken_streams_the_forming_candle() {
        let feed = connect(
            DataSource::Kraken,
            &["BTC/USD"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("Kraken streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some((symbol, kline)) = feed.inbox.drain().pop() {
                assert_eq!(symbol, "BTC/USD");
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                return;
            }
            assert!(std::time::Instant::now() < deadline, "no candle in 60 s");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// Run with `cargo test --lib live::tests::live_bybit -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bybit_streams_the_forming_candle_of_every_market_asked_for_even_beside_an_unknown_one()
    {
        let feed = connect(
            DataSource::Bybit,
            &["NOPEUSDT", "BTCUSDT", "eth/usdt"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("Bybit streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            for (symbol, kline) in feed.inbox.drain() {
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                seen.insert(symbol);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "only {seen:?} in 60 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["BTCUSDT", "ETHUSDT"]);
    }

    /// Run with `cargo test --lib live::tests::live_bitget -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bitget_streams_spot_and_perpetual_candles_beside_an_unknown_market() {
        for (listing, symbols, expected, timeframe) in [
            (
                Listing::spot(DataSource::Bitget),
                ["NOPEUSDT", "BTCUSDT", "eth/usdt"],
                ["BTCUSDT", "ETHUSDT"],
                Timeframe::MINUTE_1,
            ),
            (
                Listing::BITGET_PERPETUAL,
                ["NOPEUSDT.P", "BTCUSDT.P", "ETHUSDT.P"],
                ["BTCUSDT.P", "ETHUSDT.P"],
                Timeframe::DAY_1,
            ),
        ] {
            let feed = connect(listing, &symbols, timeframe, Notify::new(|| {}))
                .expect("Bitget streams candles");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut seen = std::collections::BTreeSet::new();
            while seen.len() < 2 {
                for (symbol, kline) in feed.inbox.drain() {
                    assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                    seen.insert(symbol);
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "only {seen:?} in 60 s"
                );
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            assert_eq!(seen.into_iter().collect::<Vec<_>>(), expected);
        }
    }

    /// Run with `cargo test --lib live::tests::live_bingx -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bingx_streams_spot_and_perpetual_candles_beside_an_unknown_market() {
        for (listing, symbols, expected, timeframe) in [
            (
                Listing::spot(DataSource::BingX),
                ["NOPEUSDT", "BTCUSDT", "eth/usdt"],
                ["BTCUSDT", "ETHUSDT"],
                Timeframe::MINUTE_1,
            ),
            (
                Listing::BINGX_PERPETUAL,
                ["NOPEUSDT.P", "BTCUSDT.P", "ETHUSDT.P"],
                ["BTCUSDT.P", "ETHUSDT.P"],
                Timeframe::HOUR_1,
            ),
        ] {
            let feed = connect(listing, &symbols, timeframe, Notify::new(|| {}))
                .expect("BingX streams candles");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut seen = std::collections::BTreeSet::new();
            while seen.len() < 2 {
                for (symbol, kline) in feed.inbox.drain() {
                    assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                    seen.insert(symbol);
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "only {seen:?} in 60 s"
                );
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            assert_eq!(seen.into_iter().collect::<Vec<_>>(), expected);
        }
    }

    /// Run with `cargo test --lib live::tests::live_pionex -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_pionex_streams_spot_and_perpetual_candles_beside_an_unknown_market() {
        for (listing, symbols, expected, timeframe) in [
            (
                Listing::spot(DataSource::Pionex),
                ["NOPEUSDT", "BTCUSDT", "eth/usdt"],
                ["BTCUSDT", "ETHUSDT"],
                Timeframe::MINUTE_1,
            ),
            (
                Listing::PIONEX_PERPETUAL,
                ["NOPEUSDT.P", "BTCUSDT.P", "ETHUSDT.P"],
                ["BTCUSDT.P", "ETHUSDT.P"],
                Timeframe::DAY_1,
            ),
        ] {
            let feed = connect(listing, &symbols, timeframe, Notify::new(|| {}))
                .expect("Pionex streams candles");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let mut seen = std::collections::BTreeSet::new();
            while seen.len() < 2 {
                for (symbol, kline) in feed.inbox.drain() {
                    assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                    seen.insert(symbol);
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "only {seen:?} in 60 s"
                );
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            assert_eq!(seen.into_iter().collect::<Vec<_>>(), expected);
        }
    }

    /// Run with `cargo test --lib live::tests::live_gate -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_gate_streams_the_forming_candle_of_every_market_asked_for_even_beside_an_unknown_one() {
        let feed = connect(
            DataSource::Gate,
            &["NOPE_USDT", "BTC_USDT", "eth/usdt"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("Gate.io streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            for (symbol, kline) in feed.inbox.drain() {
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                seen.insert(symbol);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "only {seen:?} in 60 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["BTC_USDT", "ETH_USDT"]
        );
    }

    /// Run with `cargo test --lib live::tests::live_mexc -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_mexc_streams_the_forming_candle_of_every_market_asked_for_even_beside_an_unknown_one() {
        let feed = connect(
            DataSource::Mexc,
            &["NOPEUSDT", "BTCUSDT", "eth/usdt"],
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("MEXC streams one-minute candles");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            for (symbol, kline) in feed.inbox.drain() {
                assert!(kline.close > 0.0 && kline.close_time > kline.open_time);
                seen.insert(symbol);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "only {seen:?} in 60 s"
            );
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["BTCUSDT", "ETHUSDT"]);
    }

    #[test]
    fn a_source_without_a_candle_stream_opens_none() {
        assert!(
            connect(
                DataSource::Coinbase,
                &["BTC-USD"],
                Timeframe::MINUTE_1,
                Notify::new(|| {})
            )
            .is_none()
        );
        // OKX has no 8-hour bar to stream.
        assert!(
            connect(
                DataSource::Okx,
                &["BTC-USDT"],
                Timeframe::parse("8h").unwrap(),
                Notify::new(|| {})
            )
            .is_none()
        );
    }
}
