//! One shared ticker socket per streamed source, for every market a visible watchlist shows of
//! it. The ticker carries the last trade plus the 24h open and volume, which is all a row needs.

mod bybit;
mod coinbase;
mod gateio;
mod kraken;
mod okx;

use crate::service::market::venue::streams::{QuoteStream, StreamTick};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

/// A live connection; dropping it closes the socket.
pub struct QuoteSocket {
    shutdown: Arc<AtomicBool>,
    products: Vec<String>,
}

impl QuoteSocket {
    /// Opens the ticker of `products` on `stream`.
    pub fn connect(
        stream: &dyn QuoteStream,
        products: Vec<String>,
        sender: Sender<StreamTick>,
    ) -> Self {
        let (session, parse) = stream.open(&products);
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        std::thread::spawn(move || {
            session.run(&thread_shutdown, |text| {
                parse(text).is_none_or(|tick| sender.send(tick).is_ok())
            });
        });
        Self { shutdown, products }
    }

    pub fn products(&self) -> &[String] {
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
    use crate::model::DataSource;

    fn connect(
        source: DataSource,
        products: Vec<String>,
        sender: Sender<StreamTick>,
    ) -> QuoteSocket {
        let stream = crate::service::for_source(source)
            .quote_stream()
            .expect("the source has a ticker socket");
        QuoteSocket::connect(stream, products, sender)
    }

    /// Run with `cargo test --lib quote_stream::tests::live_okx -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs the network"]
    fn live_okx_streams_a_ticker() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let _socket = connect(
            DataSource::Okx,
            vec!["BTC-USDT".to_owned(), "ETH-USDT".to_owned()],
            sender,
        );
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
        let _socket = connect(
            DataSource::Kraken,
            vec!["BTC/USD".to_owned(), "ETH/USD".to_owned()],
            sender,
        );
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
        let _socket = connect(
            DataSource::Bybit,
            vec!["NOPEUSDT".to_owned(), "BTCUSDT".to_owned()],
            sender,
        );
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
        let _socket = connect(
            DataSource::Gate,
            vec!["NOPE_USDT".to_owned(), "BTC_USDT".to_owned()],
            sender,
        );
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("a tick in 30 s");
        assert_eq!(tick.source, DataSource::Gate);
        assert_eq!(tick.product_id, "BTC_USDT");
        assert!(tick.quote.price > 0.0 && tick.quote.previous_day_price.is_some());
    }
}
