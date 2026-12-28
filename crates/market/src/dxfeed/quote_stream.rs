//! Watchlist prices as they trade: one `Trade` subscription for every market shown. A trade is a
//! price and its time; the previous close and whether the market is open are the polls'
//! (`DataSource::polls_beside_its_stream`).

use super::{DxFeed, wire};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::json;

fn parse(text: &str) -> Vec<StreamTick> {
    wire::events(text)
        .iter()
        .filter(|event| event["eventType"] == "Trade")
        .filter_map(|event| {
            Some(StreamTick {
                source: DataSource::DxFeed,
                product_id: wire::event_market(event)?.to_owned(),
                quote: SourceQuote {
                    price: wire::number(&event["price"])?,
                    timestamp_ms: event["time"].as_i64().filter(|time| *time > 0),
                    ..SourceQuote::default()
                },
            })
        })
        .collect()
}

impl QuoteStream for DxFeed {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        let asks = products
            .iter()
            .map(|symbol| json!({"type": "Trade", "symbol": symbol.as_str()}))
            .collect();
        // Opened only while `available`; settings changed since then give a session that reaches
        // nothing, which the change of the stamp replaces.
        let connection =
            self.link
                .connection_at_hand()
                .unwrap_or_else(|_| crate::ports::dxlink::Connection {
                    url: String::new(),
                    host: String::new(),
                    port: 0,
                    token: None,
                });
        (wire::session(&connection, asks), parse)
    }

    fn available(&self) -> bool {
        self.link.available()
    }

    fn login_stamp(&self) -> u64 {
        self.link.stamp()
    }
}
