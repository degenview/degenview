//! Watchlist prices as they move: `{"ticks":"R_75","subscribe":1}` pushes
//! `{"msg_type":"tick","tick":{"symbol":"R_75","quote":39995.8,"epoch":s,…}}`. A tick says nothing
//! of the day, so the watchlist polls beside the socket (`DataSource::polls_beside_its_stream`).

use super::Deriv;
use super::wire::{carried, pushed, session};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use crate::venue::ticker::number;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::json;

/// The first markets the connection has room for; the polls price the rest.
fn subscribe(products: &[VenueSymbol]) -> Session {
    session(
        carried(products)
            .iter()
            .map(|product| json!({"ticks": product.as_str(), "subscribe": 1})),
    )
}

fn parse_tick(text: &str) -> Option<StreamTick> {
    let tick = pushed(text, "tick")?;
    Some(StreamTick {
        source: DataSource::Deriv,
        product_id: tick.get("symbol")?.as_str()?.to_owned(),
        quote: SourceQuote {
            price: number(tick.get("quote")).filter(|price| *price > 0.0)?,
            timestamp_ms: tick.get("epoch")?.as_i64()?.checked_mul(1_000),
            ..SourceQuote::default()
        },
    })
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    parse_tick(text).into_iter().collect()
}

impl QuoteStream for Deriv {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (subscribe(products), parse_ticks)
    }
}
