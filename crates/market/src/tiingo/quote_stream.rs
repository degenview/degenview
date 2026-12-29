//! Watchlist prices from Tiingo's forex socket, with the price a day ago read from the archive so
//! a row shows its change from the first quote. The quotes are kept in the archive as well
//! (`ticks`), so the pairs of an open watchlist stay current there too.

use super::candle_stream::session;
use super::{Tiingo, wire};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickFinisher, TickParser};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use std::sync::Arc;

/// The tick a message names, with what the message says and nothing more.
fn parse_ticks(text: &str) -> Vec<StreamTick> {
    wire::parse_tick(text)
        .map(|tick| StreamTick {
            source: DataSource::Tiingo,
            quote: SourceQuote {
                price: tick.price,
                previous_day_price: None,
                bid: None,
                ask: None,
                volume_24h: None,
                volume_kind: None,
                timestamp_ms: Some(tick.at_ms),
                extended: None,
                market_closed: false,
                trade_time_unknown: false,
                own: Vec::new(),
            },
            product_id: tick.symbol,
        })
        .into_iter()
        .collect()
}

impl QuoteStream for Tiingo {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        // Without a token the socket refuses the subscription; the quotes say why (`MissingKey`).
        let token = self.token().unwrap_or_default();
        (session(&token, products), parse_ticks)
    }

    fn finisher(&self) -> Option<TickFinisher> {
        let ticks = self.ticks.clone();
        Some(Arc::new(move |tick: &mut StreamTick| {
            if let Some(at_ms) = tick.quote.timestamp_ms {
                ticks.take(&tick.product_id, at_ms, tick.quote.price);
                tick.quote.previous_day_price = ticks.day_ago(&tick.product_id, at_ms);
            }
        }))
    }
}
