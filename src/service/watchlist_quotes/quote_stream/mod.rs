//! One shared ticker socket per streamed source, for every market a visible watchlist shows of
//! it. The ticker carries the last trade plus the 24h open and volume, which is all a row needs.

use crate::service::net::ws;
use degenview_market::venue::streams::{QuoteStream, StreamTick};
use degenview_market_core::VenueSymbol;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// A live connection; dropping it closes the socket.
pub struct QuoteSocket {
    shutdown: Arc<AtomicBool>,
    products: Vec<VenueSymbol>,
}

impl QuoteSocket {
    /// Opens the ticker of `products` on `stream`.
    pub fn connect(
        stream: &dyn QuoteStream,
        products: Vec<VenueSymbol>,
        sender: Sender<StreamTick>,
    ) -> Self {
        let (session, parse) = stream.open(&products);
        let finish = stream.finisher();
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        std::thread::spawn(move || {
            ws::run(&session, &thread_shutdown, |text| {
                parse(text).into_iter().all(|mut tick| {
                    if let Some(finish) = &finish {
                        finish(&mut tick);
                    }
                    sender.send(tick).is_ok()
                })
            });
        });
        Self { shutdown, products }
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
    use degenview_market_core::DataSource;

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
}
