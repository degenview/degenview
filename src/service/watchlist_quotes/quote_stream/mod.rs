//! One shared ticker socket per streamed source, for every market a visible watchlist shows of
//! it. The ticker carries the last trade plus the 24h open and volume, which is all a row needs.

use crate::service::net::ws;
use degenview_market::venue::streams::{QuoteStream, StreamRefusal, StreamTick};
use degenview_market_core::VenueSymbol;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// Who hears a socket: its ticks, what its venue refuses, and when it is up or down.
pub trait Listener: Send + Sync + 'static {
    /// A tick arrived; `false` when nobody listens any more.
    fn tick(&self, tick: StreamTick) -> bool;

    /// The venue turned the connection or a subscription down.
    fn refused(&self, _refusal: StreamRefusal) {}

    /// The socket is up (`true`, connected and subscription sent: the venue has not necessarily
    /// accepted either) or down again (`false`).
    fn link(&self, _up: bool) {}

    /// The venue says which markets the connection carries now, all of them
    /// (`QuoteStream::acknowledgements`).
    fn acknowledged(&self, _markets: Vec<String>) {}
}

impl Listener for Sender<StreamTick> {
    fn tick(&self, tick: StreamTick) -> bool {
        self.send(tick).is_ok()
    }
}

/// Marks a socket's thread as ended when it is dropped, a panic included.
struct Ended(Arc<AtomicBool>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// A live connection; dropping it closes the socket.
pub struct QuoteSocket {
    shutdown: Arc<AtomicBool>,
    /// Set when the socket's thread has ended, however it did.
    ended: Arc<AtomicBool>,
    products: Vec<VenueSymbol>,
    changes: Arc<ws::Changes>,
}

impl QuoteSocket {
    /// Opens the ticker of `products` on `stream`, its ticks sent to `sender`.
    pub fn connect(
        stream: &dyn QuoteStream,
        products: Vec<VenueSymbol>,
        sender: Sender<StreamTick>,
    ) -> Self {
        Self::listened(stream, products, Arc::new(sender))
    }

    /// Opens the ticker of `products` on `stream`, reporting to `listener`.
    pub fn listened(
        stream: &dyn QuoteStream,
        products: Vec<VenueSymbol>,
        listener: Arc<dyn Listener>,
    ) -> Self {
        let (session, parse) = stream.open(&products);
        let finish = stream.finisher();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let changes = Arc::new(ws::Changes::default());
        let thread_changes = Arc::clone(&changes);
        let in_place = stream.change(&products, &products).is_some();
        let refusals = stream.refusals();
        let acknowledgements = stream.acknowledgements();
        let ended = Arc::new(AtomicBool::new(false));
        let thread_ended = Arc::clone(&ended);
        std::thread::spawn(move || {
            let _ended = Ended(thread_ended);
            let on_text = |text: &str| {
                if let Some(refusal) = refusals.and_then(|read| read(text)) {
                    listener.refused(refusal);
                }
                if let Some(markets) = acknowledgements.and_then(|read| read(text)) {
                    listener.acknowledged(markets);
                }
                parse(text).into_iter().all(|mut tick| {
                    if let Some(finish) = &finish {
                        finish(&mut tick);
                    }
                    listener.tick(tick)
                })
            };
            if in_place {
                ws::run_changing(
                    &session,
                    &thread_changes,
                    &thread_shutdown,
                    |up| {
                        // A socket that was told to stop is no break.
                        if up || !thread_shutdown.load(Ordering::Acquire) {
                            listener.link(up);
                        }
                    },
                    on_text,
                );
            } else {
                ws::run(&session, &thread_shutdown, on_text);
            }
        });
        Self {
            shutdown,
            ended,
            products,
            changes,
        }
    }

    /// Tells the socket to stop; it ends at its next read timeout or backoff step, not at once
    /// ([`Self::ended`] says when). Never blocks.
    pub fn begin_close(&self) {
        self.shutdown.store(true, Ordering::Release);
    }

    /// Whether the socket's thread has ended and its connection is closed: a venue that allows one
    /// connection refuses the next while this one is open.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Asks the open connection for `products` again, without changing what a new one asks for: a
    /// subscription the venue did not acknowledge. `false` for a venue that cannot say it in
    /// place.
    pub fn resubscribe(&self, stream: &dyn QuoteStream, products: &[VenueSymbol]) -> bool {
        let Some(messages) = stream.change(&[], products) else {
            return false;
        };
        self.changes.send(messages);
        true
    }

    /// Moves the open socket to `products`; `false` for a venue that has to open another.
    pub fn retarget(&mut self, stream: &dyn QuoteStream, products: &[VenueSymbol]) -> bool {
        let Some(messages) = stream.change(&self.products, products) else {
            return false;
        };
        self.changes
            .change(stream.open(products).0.subscribe, messages);
        self.products = products.to_vec();
        true
    }

    pub fn products(&self) -> &[VenueSymbol] {
        &self.products
    }
}

impl Drop for QuoteSocket {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market::venue::socket::{Keepalive, Session};
    use degenview_market::venue::streams::TickParser;
    use degenview_market_core::DataSource;
    use std::time::{Duration, Instant};

    fn connect(source: DataSource, products: &[&str], sender: Sender<StreamTick>) -> QuoteSocket {
        let stream = crate::service::for_source(source)
            .quote_stream()
            .expect("the source has a ticker socket");
        let products = products
            .iter()
            .map(|product| VenueSymbol::new(source, product))
            .collect();
        QuoteSocket::connect(stream, products, sender)
    }

    /// A venue on this machine whose subscription messages are the product names.
    struct Local(u16);

    impl QuoteStream for Local {
        fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
            let session = Session {
                url: format!("ws://127.0.0.1:{}", self.0),
                host: "127.0.0.1".to_owned(),
                port: self.0,
                subscribe: vec![products.iter().map(VenueSymbol::as_str).collect()],
                message_gap: None,
                after: None,
                max_data_silence: std::time::Duration::from_secs(60),
                keepalive: Keepalive::Frame,
            };
            (session, |_| Vec::new())
        }

        fn change(&self, _: &[VenueSymbol], to: &[VenueSymbol]) -> Option<Vec<String>> {
            Some(to.iter().map(|to| format!("+{}", to.as_str())).collect())
        }
    }

    #[test]
    fn a_changed_set_of_markets_keeps_the_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (heard, hears) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            while let Ok(message) = socket.read() {
                if let tungstenite::Message::Text(text) = message {
                    let _ = heard.send(text.to_string());
                }
            }
        });
        let venue = Local(port);
        let product = |name| VenueSymbol::new(DataSource::Hyperliquid, name);
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut socket = QuoteSocket::connect(&venue, vec![product("BTC")], sender);
        let wait = std::time::Duration::from_secs(10);
        assert_eq!(hears.recv_timeout(wait).unwrap(), "BTC");
        assert!(socket.retarget(&venue, &[product("ETH")]));
        assert_eq!(hears.recv_timeout(wait).unwrap(), "+ETH");
        assert_eq!(socket.products(), [product("ETH")]);
    }

    #[test]
    fn a_socket_told_to_stop_says_when_its_thread_has_ended() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (heard, hears) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut socket = tungstenite::accept(stream).unwrap();
            while let Ok(message) = socket.read() {
                if let tungstenite::Message::Text(text) = message {
                    let _ = heard.send(text.to_string());
                }
            }
        });
        let (sender, _receiver) = std::sync::mpsc::channel();
        let socket = QuoteSocket::connect(
            &Local(port),
            vec![VenueSymbol::new(DataSource::Hyperliquid, "BTC")],
            sender,
        );
        hears.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!socket.ended(), "it is connected");
        socket.begin_close();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !socket.ended() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(socket.ended(), "the thread ends once it was told to stop");
    }

    /// Run with `cargo test --lib quote_stream::tests::live_bitvavo -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bitvavo_streams_every_subscribed_ticker_and_again() {
        use std::collections::HashMap;
        use std::time::{Duration, Instant};
        let products = ["BTC-EUR", "ETH-EUR", "PEPE-EUR"];
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Bitvavo, &products, sender);
        let mut heard: HashMap<String, usize> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(90);
        // Twice each: a first answer and then updates.
        while Instant::now() < deadline
            && products.iter().any(|id| heard.get(*id).copied() < Some(2))
        {
            if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1)) {
                assert!(tick.quote.price > 0.0, "{tick:?}");
                assert!(tick.quote.previous_day_price.is_some(), "{tick:?}");
                *heard.entry(tick.product_id).or_default() += 1;
            }
        }
        println!("ticks {heard:?}");
        for id in products {
            assert!(heard.get(id).copied() >= Some(2), "{id}: {heard:?}");
        }
    }

    /// Run with `cargo test --lib quote_stream::tests::live_kucoin -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_kucoin_ticks_each_market_past_an_unlisted_one() {
        use std::collections::HashMap;
        use std::time::{Duration, Instant};
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(
            DataSource::KuCoin,
            &["NOPE-USDT", "BTC-USDT", "ETH-USDT"],
            sender,
        );
        let mut heard: HashMap<String, usize> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline
            && ["BTC-USDT", "ETH-USDT"]
                .iter()
                .any(|id| heard.get(*id).copied() < Some(2))
        {
            if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1)) {
                assert!(tick.quote.price > 0.0, "{tick:?}");
                assert!(tick.quote.timestamp_ms.is_some(), "{tick:?}");
                *heard.entry(tick.product_id).or_default() += 1;
            }
        }
        println!("ticks {heard:?}");
        assert_eq!(heard.len(), 2, "{heard:?}");
    }

    /// Run with `cargo test --lib quote_stream::tests::live_bitstamp -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bitstamp_ticks_each_market_from_its_trades() {
        use std::collections::HashSet;
        use std::time::{Duration, Instant};
        let products = ["BTCUSD", "ETHUSD"];
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Bitstamp, &products, sender);
        let mut heard = HashSet::new();
        let deadline = Instant::now() + Duration::from_secs(90);
        while Instant::now() < deadline && heard.len() < products.len() {
            if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1)) {
                assert!(tick.quote.price > 0.0, "{tick:?}");
                heard.insert(tick.product_id);
            }
        }
        assert_eq!(heard.len(), products.len(), "{heard:?}");
    }

    /// Run with `cargo test --lib quote_stream::tests::live_biquote -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_biquote_adds_a_market_on_the_open_hub_connection() {
        use std::time::{Duration, Instant};
        // Coins tick at the weekend too.
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut socket = connect(DataSource::Biquote, &["BTCUSD", "EURUSD"], sender);
        let hear = |wanted: &str| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1))
                    && tick.product_id == wanted
                {
                    println!("{tick:?}");
                    return;
                }
            }
            panic!("no tick of {wanted} in 30 s");
        };
        hear("EURUSD");
        hear("BTCUSD");
        let stream = crate::service::for_source(DataSource::Biquote)
            .quote_stream()
            .expect("a hub");
        let products = ["BTCUSD", "ETHUSD"].map(|id| VenueSymbol::new(DataSource::Biquote, id));
        assert!(socket.retarget(stream, &products));
        hear("ETHUSD");
    }

    /// Run with `cargo test --lib quote_stream::tests::live_hyperliquid -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_hyperliquid_streams_a_price_of_a_perpetual_and_a_spot_pair() {
        use std::time::{Duration, Instant};
        let products = ["BTC", "xyz:SP500", "@107"];
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Hyperliquid, &products, sender);
        let mut heard = std::collections::BTreeSet::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline && heard.len() < products.len() {
            if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1)) {
                println!("{tick:?}");
                assert_eq!(tick.source, DataSource::Hyperliquid);
                assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
                heard.insert(tick.product_id);
            }
        }
        assert_eq!(heard.len(), products.len(), "{heard:?}");
    }

    /// Run with `cargo test --lib quote_stream::tests::live_okx -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_okx_streams_a_ticker() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Okx, &["BTC-USDT", "ETH-USDT"], sender);
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("a tick in 30 s");
        assert_eq!(tick.source, DataSource::Okx);
        assert!(["BTC-USDT", "ETH-USDT"].contains(&tick.product_id.as_str()));
        assert!(tick.quote.price > 0.0);
    }

    /// Run with `cargo test --lib quote_stream::tests::live_kraken -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_kraken_streams_a_ticker() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Kraken, &["BTC/USD", "ETH/USD"], sender);
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("a tick in 30 s");
        assert_eq!(tick.source, DataSource::Kraken);
        assert!(["BTC/USD", "ETH/USD"].contains(&tick.product_id.as_str()));
        assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
    }

    /// Run with `cargo test --lib quote_stream::tests::live_bybit -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bybit_streams_a_ticker_beside_an_unknown_product() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Bybit, &["NOPEUSDT", "BTCUSDT"], sender);
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("a tick in 30 s");
        assert_eq!(tick.source, DataSource::Bybit);
        assert_eq!(tick.product_id, "BTCUSDT");
        assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
    }

    /// Run with `cargo test --lib quote_stream::tests::live_bitget -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bitget_streams_spot_and_perpetual_tickers_beside_an_unknown_product() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(
            DataSource::Bitget,
            &["NOPEUSDT", "BTCUSDT", "BTCUSDT.P"],
            sender,
        );
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            let tick = receiver
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("a tick in 30 s");
            assert_eq!(tick.source, DataSource::Bitget);
            assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
            seen.insert(tick.product_id);
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["BTCUSDT", "BTCUSDT.P"]
        );
    }

    /// Run with `cargo test --lib quote_stream::tests::live_bingx -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_bingx_streams_perpetual_tickers_beside_an_unknown_product() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(
            DataSource::BingX,
            &["NOPEUSDT.P", "BTCUSDT.P", "ETHUSDT.P"],
            sender,
        );
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            let tick = receiver
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("a tick in 30 s");
            assert_eq!(tick.source, DataSource::BingX);
            assert!(tick.quote.price > 0.0 && tick.quote.timestamp_ms.is_some());
            seen.insert(tick.product_id);
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["BTCUSDT.P", "ETHUSDT.P"]
        );
    }

    /// Run with `cargo test --lib quote_stream::tests::live_pionex -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_pionex_streams_the_trades_of_both_markets_beside_an_unknown_product() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(
            DataSource::Pionex,
            &["NOPEUSDT.P", "BTCUSDT.P", "BTCUSDT"],
            sender,
        );
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 2 {
            let tick = receiver
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("a tick in 30 s");
            assert_eq!(tick.source, DataSource::Pionex);
            assert!(tick.quote.price > 0.0 && tick.quote.timestamp_ms.is_some());
            seen.insert(tick.product_id);
        }
        assert_eq!(
            seen.into_iter().collect::<Vec<_>>(),
            ["BTCUSDT", "BTCUSDT.P"]
        );
    }

    /// Run with `cargo test --lib quote_stream::tests::live_gate -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_gate_streams_a_ticker_beside_an_unknown_product() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(DataSource::Gate, &["NOPE_USDT", "BTC_USDT"], sender);
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("a tick in 30 s");
        assert_eq!(tick.source, DataSource::Gate);
        assert_eq!(tick.product_id, "BTC_USDT");
        assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
    }

    /// Run with `DEGENVIEW_ALPACA_KEY_ID=… DEGENVIEW_ALPACA_SECRET_KEY=… cargo test --lib
    /// quote_stream::tests::live_alpaca -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_alpaca_ticks_the_focused_share() {
        use degenview_market::ports::fakes::Rig;
        use degenview_market::venues::Venues;
        use std::time::{Duration, Instant};
        // A share trades only in its session, so this is no build's test: the keys are the
        // developer's, and without them there is nothing to connect with.
        let (Some(key), Some(secret)) = (
            std::env::var("DEGENVIEW_ALPACA_KEY_ID").ok(),
            std::env::var("DEGENVIEW_ALPACA_SECRET_KEY").ok(),
        ) else {
            println!("skipped: set DEGENVIEW_ALPACA_KEY_ID and DEGENVIEW_ALPACA_SECRET_KEY");
            return;
        };
        let rig = Rig::new();
        rig.credentials.save_alpaca(&key, &secret);
        let venues = Venues::new(&rig.context());
        let stream = venues
            .venue(DataSource::Alpaca)
            .quote_stream()
            .expect("a stock socket");
        assert!(stream.available(), "the keys just saved");
        let products = [VenueSymbol::new(DataSource::Alpaca, "AAPL")];
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = QuoteSocket::connect(stream, products.to_vec(), sender);
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if let Ok(tick) = receiver.recv_timeout(Duration::from_secs(1)) {
                println!("{tick:?}");
                assert_eq!(tick.source, DataSource::Alpaca);
                assert_eq!(tick.product_id, "AAPL");
                assert!(tick.quote.price > 0.0, "{tick:?}");
                assert!(tick.quote.timestamp_ms.is_some(), "{tick:?}");
                return;
            }
        }
        panic!("no AAPL trade in 60 s");
    }
}
