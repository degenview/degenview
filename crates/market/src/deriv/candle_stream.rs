//! The forming candle of a market: `ticks_history` with `"subscribe":1` answers the newest candles
//! once, then pushes `{"msg_type":"ohlc","ohlc":{"symbol":…,"granularity":s,"open_time":s,
//! "open":"…",…}}` on every tick.

use super::Deriv;
use super::klines::parse_candle;
use super::wire::{MAX_SUBSCRIPTIONS, pushed, session};
use crate::venue::socket::Session;
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};

/// The connections of `base` candles for `symbols`; `None` when Deriv has no candle of `base`.
fn sessions(symbols: &[VenueSymbol], base: Timeframe) -> Option<Vec<Session>> {
    if !DataSource::Deriv.natives().contains(&base) {
        return None;
    }
    let seconds = base.nominal_ms() / 1_000;
    Some(
        symbols
            .chunks(MAX_SUBSCRIPTIONS)
            .map(|chunk| {
                session(chunk.iter().map(|symbol| {
                    json!({
                        "ticks_history": symbol.as_str(),
                        "style": "candles",
                        "granularity": seconds,
                        "count": 2,
                        "end": "latest",
                        "subscribe": 1,
                    })
                }))
            })
            .collect(),
    )
}

fn parse_kline(text: &str, base: Timeframe) -> Option<(String, Kline)> {
    let candle = pushed(text, "ohlc")?;
    let step_ms = base.nominal_ms();
    if candle.get("granularity").and_then(Value::as_i64) != Some(step_ms / 1_000) {
        return None;
    }
    let kline = parse_candle(&candle, "open_time", step_ms)?;
    Some((candle.get("symbol")?.as_str()?.to_owned(), kline))
}

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Deriv)];

impl CandleStream for Deriv {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(
        &self,
        _listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleSockets> {
        Some(
            CandleSockets::text(sessions(symbols, base)?, move |text| {
                parse_kline(text, base)
            })
            .carrying(
                symbols
                    .chunks(MAX_SUBSCRIPTIONS)
                    .map(<[_]>::to_vec)
                    .collect(),
            ),
        )
    }
}
