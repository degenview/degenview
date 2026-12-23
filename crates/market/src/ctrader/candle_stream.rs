//! The forming candle of charts: one connection that follows the markets at one candle length, and
//! the `candle` events of it.

use super::CTrader;
use super::wire::{FOLLOWED_CANDLES, candle, event, name, session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::CTrader)];

fn parse_kline(text: &str, base: Timeframe) -> Option<(String, Kline)> {
    let data = event(text, "candle")?;
    let timeframe = data.get("timeframe").and_then(Value::as_str)?;
    if timeframe != base.to_string() {
        return None;
    }
    let symbol = name(data.get("symbol"))?.to_owned();
    Some((symbol, candle(data.get("candle")?, base)?))
}

impl CandleStream for CTrader {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(
        &self,
        _listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleSockets> {
        if !DataSource::CTrader.natives().contains(&base) {
            return None;
        }
        let login = self.login().ok()?;
        let timeframe = base.to_string();
        let sessions = symbols
            .chunks(FOLLOWED_CANDLES)
            .map(|chunk| {
                let candles = chunk
                    .iter()
                    .map(|symbol| json!({"symbol": symbol.as_str(), "timeframe": timeframe}))
                    .collect();
                session(&login, candles, Vec::new())
            })
            .collect();
        Some(
            CandleSockets::text(sessions, move |text| parse_kline(text, base)).carrying(
                symbols
                    .chunks(FOLLOWED_CANDLES)
                    .map(<[_]>::to_vec)
                    .collect(),
            ),
        )
    }
}
