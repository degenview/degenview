//! The forming candle: the candle subscription of the history, from the last candle on.

use super::{DxFeed, wire};
use crate::venue::socket::Frame;
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::json;
use std::sync::Arc;

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::DxFeed)];

/// The updates a message carries, under each market's own id.
fn parse(text: &str, length: i64) -> Vec<(String, Kline)> {
    wire::events(text)
        .iter()
        .filter_map(|event| {
            let (open_time, [open, high, low, close], volume) = wire::candle(event)?;
            Some((
                wire::event_market(event)?.to_uppercase(),
                Kline {
                    open_time,
                    close_time: open_time + length - 1,
                    open,
                    high,
                    low,
                    close,
                    volume,
                },
            ))
        })
        .collect()
}

impl CandleStream for DxFeed {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        if !DataSource::DxFeed.natives().contains(&base) {
            return None;
        }
        let connection = self.link.connection_at_hand().ok()?;
        let length = base.nominal_ms();
        let from = self.clock.now_ms().saturating_sub(2 * length).max(0);
        let asks = symbols
            .iter()
            .map(|symbol| {
                json!({
                    "type": "Candle",
                    "symbol": wire::candle_symbol(symbol.as_str(), base),
                    "fromTime": from,
                })
            })
            .collect();
        Some(CandleSockets {
            sessions: vec![wire::session(&connection, asks)],
            markets: None,
            parse: Arc::new(move |frame| match frame {
                // Newest first in a message; the chart takes them in the order they happened.
                Frame::Text(text) => {
                    let mut updates = parse(text, length);
                    updates.sort_by_key(|(_, kline)| kline.open_time);
                    updates
                }
                Frame::Binary(_) => Vec::new(),
            }),
        })
    }
}
