//! Watchlist prices as they move: one connection that follows the quotes, and its `quote` events.
//! Each carries the price a day ago, so nothing is polled beside it.

use super::CTrader;
use super::wire::{FOLLOWED_QUOTES, event, name, number, session};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::Value;

/// The quote a `quote` event's data holds, and the market it is of.
pub(super) fn quote(data: &Value) -> Option<(String, SourceQuote)> {
    let symbol = name(data.get("symbol"))?.to_owned();
    Some((
        symbol,
        SourceQuote {
            price: number(data.get("price"))?,
            previous_day_price: number(data.get("price_24h_ago")),
            timestamp_ms: data.get("time").and_then(Value::as_i64),
            ..SourceQuote::default()
        },
    ))
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    event(text, "quote")
        .and_then(|data| quote(&data))
        .map(|(product_id, quote)| StreamTick {
            source: DataSource::CTrader,
            product_id,
            quote,
        })
        .into_iter()
        .collect()
}

impl QuoteStream for CTrader {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        // Without a login the app opens nothing (`available`).
        let login = self.credentials.ctrader().unwrap_or_default();
        let quotes = products
            .iter()
            .take(FOLLOWED_QUOTES)
            .map(VenueSymbol::as_str)
            .collect();
        (session(&login, Vec::new(), quotes), parse_ticks)
    }

    fn available(&self) -> bool {
        self.credentials.ctrader_configured()
    }

    fn login_stamp(&self) -> u64 {
        self.credentials.ctrader_login_stamp()
    }
}
