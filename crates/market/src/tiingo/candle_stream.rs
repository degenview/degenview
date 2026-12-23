//! The forming half hour of a chart's pairs, from Tiingo's forex socket. The socket quotes the top
//! of the book; each quote is taken into the pair's half hour in the archive (`ticks`), and that
//! half hour is the kline a chart folds into its candle of any length.

use super::{HALF_HOUR, Tiingo, wire};
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use std::time::Duration;

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Tiingo)];

/// The socket answers heartbeats between quotes; a weekend is quiet for longer, and reconnects.
const MAX_SILENCE: Duration = Duration::from_secs(120);

impl CandleStream for Tiingo {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        if base != HALF_HOUR {
            return None;
        }
        let token = self.token().ok()?;
        let ticks = self.ticks.clone();
        Some(CandleSockets::text(
            vec![session(&token, symbols)],
            move |text| {
                let tick = wire::parse_tick(text)?;
                let candle = ticks.take(&tick.symbol, tick.at_ms, tick.price);
                Some((tick.symbol, candle))
            },
        ))
    }
}

/// Tiingo's forex socket, following `symbols`.
pub(super) fn session(token: &str, symbols: &[VenueSymbol]) -> Session {
    let ids: Vec<String> = symbols.iter().map(|s| s.as_str().to_owned()).collect();
    Session {
        url: "wss://api.tiingo.com/fx".to_owned(),
        host: "api.tiingo.com".to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: vec![wire::subscription(token, &ids)],
        max_data_silence: MAX_SILENCE,
        keepalive: Keepalive::Frame,
        restart_on: None,
    }
}
