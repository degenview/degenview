//! The forming candle of a chart's markets, from the sockets of a venue that streams candles
//! (`degenview_market::venue::streams`): an engine on the venues, which keeps one feed per workspace
//! and source and leaves what it receives in an inbox for the workspace to apply.

use crate::service::net::ws;
use crate::service::notify::Notify;
use degenview_market::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::lock::lock;
use degenview_market_core::{Kline, Listing, Timeframe, VenueSymbol};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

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

/// A kline feed for one workspace's charts of one source: background threads (one per connection:
/// an exchange that caps the topics of a connection gets several) that reconnect with backoff and
/// put `(symbol, kline)` updates in the inbox.
pub struct LiveFeed {
    pub inbox: Arc<LiveInbox>,
    /// Whether its klines hold only what the socket saw of a bar ([`CandleStream::partial`]).
    pub partial: bool,
    signature: (Vec<VenueSymbol>, Timeframe),
    link: Arc<LiveLink>,
}

/// Shared lifetime and gap state for the connections that comprise a candle feed.
pub(crate) struct LiveLink {
    stopped: AtomicBool,
    workers: AtomicUsize,
    disconnects: AtomicUsize,
}

impl LiveLink {
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(crate) fn test_worker() -> (Arc<Self>, impl Drop) {
        let link = Arc::new(Self {
            stopped: AtomicBool::new(false),
            workers: AtomicUsize::new(1),
            disconnects: AtomicUsize::new(0),
        });
        (link.clone(), WorkerLink(link))
    }

    pub(crate) fn is_running(&self) -> bool {
        self.workers.load(Ordering::Acquire) > 0
    }
}

struct WorkerLink(Arc<LiveLink>);

impl Drop for WorkerLink {
    fn drop(&mut self) {
        self.0.workers.fetch_sub(1, Ordering::AcqRel);
    }
}

impl LiveFeed {
    /// Opens the stream of `base` candles for `symbols` of `listing`; `None` when the venue's
    /// socket cannot carry that candle length.
    pub fn connect(
        stream: &dyn CandleStream,
        listing: Listing,
        symbols: Vec<VenueSymbol>,
        base: Timeframe,
        notify: Notify,
    ) -> Option<Self> {
        let CandleSockets { sessions, parse } = stream.open(listing, &symbols, base)?;
        let inbox = Arc::new(LiveInbox::default());
        let link = Arc::new(LiveLink {
            stopped: AtomicBool::new(false),
            workers: AtomicUsize::new(sessions.len()),
            disconnects: AtomicUsize::new(0),
        });
        for session in sessions {
            let worker = WorkerLink(link.clone());
            let thread_inbox = Arc::clone(&inbox);
            let parse = Arc::clone(&parse);
            let notify = notify.clone();
            std::thread::spawn(move || {
                ws::run_linked(
                    &session,
                    &worker.0.stopped,
                    |connected| {
                        if !connected && !worker.0.stopped.load(Ordering::Acquire) {
                            worker.0.disconnects.fetch_add(1, Ordering::AcqRel);
                            notify.notify();
                        }
                    },
                    |frame| {
                        let updates = parse(frame);
                        if !updates.is_empty() {
                            for (symbol, kline) in updates {
                                thread_inbox.push(symbol, kline);
                            }
                            notify.notify();
                        }
                        true
                    },
                );
                drop(worker);
            });
        }
        Some(Self {
            inbox,
            partial: stream.partial(),
            signature: (symbols, base),
            link,
        })
    }

    /// A disconnected market needs a REST refresh before missing candles can be attributed to it.
    pub(crate) fn took_gap(&self) -> bool {
        self.link.disconnects.swap(0, Ordering::AcqRel) > 0
    }

    pub(crate) fn link(&self) -> Weak<LiveLink> {
        Arc::downgrade(&self.link)
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.link.is_stopped()
    }

    /// The symbols and candle length this feed was opened for, so the owner can tell when a
    /// reconnect is needed.
    pub fn signature(&self) -> &(Vec<VenueSymbol>, Timeframe) {
        &self.signature
    }
}

impl Drop for LiveFeed {
    fn drop(&mut self) {
        self.link.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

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
