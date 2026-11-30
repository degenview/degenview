//! Watchlist prices from Tiingo's forex socket, with the price a day ago read from the archive so
//! a row shows its change from the first quote. The quotes are kept in the archive as well
//! (`ticks`), so the pairs of an open watchlist stay current there too.

use super::candle_stream::session;
use super::{Tiingo, wire};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use std::sync::Arc;

impl QuoteStream for Tiingo {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        // Without a token the socket refuses the subscription; the quotes say why (`MissingKey`).
        let token = self.token().unwrap_or_default();
        let ticks = self.ticks.clone();
        let parse = move |text: &str| {
            let Some(tick) = wire::parse_tick(text) else {
                return Vec::new();
            };
            ticks.take(&tick.symbol, tick.at_ms, tick.price);
            vec![StreamTick {
                source: DataSource::Tiingo,
                quote: SourceQuote {
                    price: tick.price,
                    previous_day_price: ticks.day_ago(&tick.symbol, tick.at_ms),
                    volume_24h: None,
                    volume_kind: None,
                    timestamp_ms: Some(tick.at_ms),
                    extended: None,
                },
                product_id: tick.symbol,
            }]
        };
        (session(&token, products), Arc::new(parse))
    }
}
