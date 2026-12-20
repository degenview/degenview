//! Bitvavo's `ticker24h` channel: about once a second, one message with the tickers of every
//! subscribed market that changed. A request that names a market Bitvavo does not know is
//! refused whole, so each market is its own request.

use super::quotes::ticker;
use super::{Bitvavo, HOST, SOCKET_URL};
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

fn session(products: &[VenueSymbol]) -> Session {
    Session {
        url: SOCKET_URL.to_owned(),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: products
            .iter()
            .map(|product| {
                json!({
                    "action": "subscribe",
                    "channels": [{"name": "ticker24h", "markets": [product.as_str()]}],
                })
                .to_string()
            })
            .collect(),
        // A thin market's ticker is quiet for minutes: the answers to the pings say the socket is
        // alive, and REST refreshes a product the socket stays quiet about.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
        restart_on: None,
    }
}

/// `{"event":"ticker24h","data":[{"market":"BTC-EUR","timestamp":…,"open":"…","last":"…",
/// "volume":"…","volumeQuote":"…",…},…]}`.
fn parse_ticks(text: &str) -> Vec<StreamTick> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    if value.get("event").and_then(Value::as_str) != Some("ticker24h") {
        return Vec::new();
    }
    value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(ticker)
        .map(|(product_id, quote)| StreamTick {
            source: DataSource::Bitvavo,
            product_id,
            quote,
        })
        .collect()
}

impl QuoteStream for Bitvavo {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (session(products), parse_ticks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Bitvavo, text))
            .collect()
    }

    #[test]
    fn every_product_is_its_own_subscribe_request() {
        let session = session(&symbols(&["BTC-EUR", "ETH-EUR"]));
        assert_eq!(session.subscribe.len(), 2);
        let first: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            first,
            json!({"action": "subscribe", "channels": [{"name": "ticker24h", "markets": ["BTC-EUR"]}]})
        );
    }

    #[test]
    fn one_message_ticks_every_market_it_carries() {
        let text = r#"{"event":"ticker24h","data":[{"market":"BTC-EUR","timestamp":5,"open":"54922","last":"54499","volume":"998","volumeQuote":"54112096"},{"market":"ETH-EUR","timestamp":6,"open":"2000","last":"2100","volume":"1","volumeQuote":"2100"}]}"#;
        let ticks = parse_ticks(text);
        let seen: Vec<_> = ticks
            .iter()
            .map(|tick| (tick.product_id.as_str(), tick.quote.price))
            .collect();
        assert_eq!(seen, [("BTC-EUR", 54_499.0), ("ETH-EUR", 2_100.0)]);
        assert_eq!(ticks[0].source, DataSource::Bitvavo);
        assert_eq!(ticks[0].quote.timestamp_ms, Some(5));
    }

    #[test]
    fn answers_and_other_channels_tick_nothing() {
        for ignored in [
            r#"{"event":"subscribed","subscriptions":{"ticker24h":["BTC-EUR"]}}"#,
            r#"{"event":"ticker","market":"BTC-EUR","bestBid":"1"}"#,
            "not json",
        ] {
            assert!(parse_ticks(ignored).is_empty(), "{ignored}");
        }
    }
}
