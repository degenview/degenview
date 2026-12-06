//! biquote's SignalR hub, `/hubs/tick`, spoken as SignalR's JSON protocol over a plain
//! WebSocket: every record ends in `0x1E`, the handshake and the subscription go out together,
//! and `ReceiveTick` pushes each quote of a subscribed market (measured 2026-12-06). The server
//! sends a ping every 15 seconds; ours are WebSocket ping frames, since after one SignalR ping
//! from a client the server closes a connection that stops sending them.
//!
//! The hub's candle events arrive only when a bar closes, so the forming candle of a chart is
//! made of the ticks: what was seen of the bar, which extends the candle REST gave
//! ([`CandleStream::partial`]). A tick says neither whether its market is open nor what the
//! day's change is measured from, so a watchlist polls beside the socket
//! (`DataSource::polls_beside_its_stream`).

use super::{Biquote, DAY_MS, klines};
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{
    CandleSockets, CandleStream, QuoteStream, StreamTick, TickFinisher, TickParser,
};
use crate::venue::ticker::number;
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::lock::lock;
use degenview_market_core::market::grammar::biquote;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What ends every record of SignalR's JSON protocol.
const RECORD_END: char = '\u{1e}';

/// The server pings every 15 seconds, open market or not.
const MAX_SILENCE: Duration = Duration::from_secs(60);

/// A quote older than this is of a shut market: what the hub sends of one on subscribing is its
/// last, and biquote counts a market with no price for five minutes as closed.
const CLOSED_AFTER_MS: i64 = 5 * 60_000;

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Biquote)];

fn record(message: Value) -> String {
    format!("{message}{RECORD_END}")
}

fn invocation(target: &str, symbols: &[&str]) -> String {
    record(json!({"type": 1, "target": target, "arguments": [symbols]}))
}

/// The hub, following `symbols`.
fn session(symbols: &[VenueSymbol]) -> Session {
    let ids: Vec<&str> = symbols.iter().map(VenueSymbol::as_str).collect();
    Session {
        url: "wss://biquote.io/hubs/tick".to_owned(),
        host: "biquote.io".to_owned(),
        port: 443,
        subscribe: vec![
            record(json!({"protocol": "json", "version": 1})),
            invocation("Subscribe", &ids),
        ],
        max_data_silence: MAX_SILENCE,
        keepalive: Keepalive::Frame,
    }
}

/// One quote the hub pushed.
#[derive(Debug, PartialEq)]
struct Tick {
    symbol: String,
    /// The mid price, which biquote's candles and quotes are made of.
    price: f64,
    at_ms: i64,
}

/// The quotes among the records of `text`.
fn ticks(text: &str) -> impl Iterator<Item = Tick> + '_ {
    text.split(RECORD_END).filter_map(|record| {
        let value: Value = serde_json::from_str(record).ok()?;
        if value.get("target")?.as_str()? != "ReceiveTick" {
            return None;
        }
        let tick = value.get("arguments")?.get(0)?;
        Some(Tick {
            symbol: tick.get("symbol")?.as_str()?.to_owned(),
            price: number(tick.get("mid")).filter(|price| *price > 0.0)?,
            at_ms: parse_iso8601(tick.get("timestamp")?.as_str()?)?,
        })
    })
}

/// The ticks a message names, with what the message says and nothing more.
fn parse_ticks(text: &str) -> Vec<StreamTick> {
    ticks(text)
        .map(|tick| StreamTick {
            source: DataSource::Biquote,
            quote: SourceQuote {
                price: tick.price,
                timestamp_ms: Some(tick.at_ms),
                ..SourceQuote::default()
            },
            product_id: tick.symbol,
        })
        .collect()
}

impl QuoteStream for Biquote {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (session(products), parse_ticks)
    }

    fn change(&self, from: &[VenueSymbol], to: &[VenueSymbol]) -> Option<Vec<String>> {
        let missing = |of: &[VenueSymbol], among: &[VenueSymbol], target| {
            let ids: Vec<&str> = of
                .iter()
                .filter(|symbol| !among.contains(symbol))
                .map(VenueSymbol::as_str)
                .collect();
            (!ids.is_empty()).then(|| invocation(target, &ids))
        };
        Some(
            [
                missing(from, to, "Unsubscribe"),
                missing(to, from, "Subscribe"),
            ]
            .into_iter()
            .flatten()
            .collect(),
        )
    }

    fn finisher(&self) -> Option<TickFinisher> {
        let previous = self.previous.clone();
        let clock = Arc::clone(&self.clock);
        Some(Arc::new(move |tick: &mut StreamTick| {
            if let Some(at_ms) = tick.quote.timestamp_ms {
                tick.quote.market_closed = clock.now_ms() - at_ms > CLOSED_AFTER_MS;
                tick.quote.previous_day_price =
                    previous.of(&tick.product_id, at_ms.div_euclid(DAY_MS));
            }
        }))
    }
}

/// The day a tick of `symbol` at `at_ms` belongs to on a daily chart: a Sunday evening is part
/// of Monday's candle where [`klines`] joins them.
fn day_of(symbol: &str, at_ms: i64) -> i64 {
    let day = at_ms.div_euclid(DAY_MS);
    // 1970-01-01 was a Thursday.
    let sunday = (day + 4).rem_euclid(7) == 0;
    let joined =
        klines::has_sunday_openings(symbol, Timeframe::DAY_1) && !biquote::is_bazaar(symbol);
    if sunday && joined { day + 1 } else { day }
}

/// Takes `tick` into what was seen of the `base` bar of its market: the bar as it stands, or
/// `None` for a tick of an earlier bar than the one held.
fn see(seen: &mut HashMap<String, Kline>, base: Timeframe, tick: Tick) -> Option<(String, Kline)> {
    let open_time = if base == Timeframe::DAY_1 {
        day_of(&tick.symbol, tick.at_ms) * DAY_MS
    } else {
        tick.at_ms - tick.at_ms.rem_euclid(base.nominal_ms())
    };
    let bar = match seen.get(&tick.symbol) {
        Some(bar) if bar.open_time > open_time => return None,
        Some(bar) if bar.open_time == open_time => Kline {
            high: bar.high.max(tick.price),
            low: bar.low.min(tick.price),
            close: tick.price,
            ..bar.clone()
        },
        _ => Kline {
            open_time,
            close_time: open_time + base.nominal_ms() - 1,
            open: tick.price,
            high: tick.price,
            low: tick.price,
            close: tick.price,
            volume: 0.0,
        },
    };
    seen.insert(tick.symbol.clone(), bar.clone());
    Some((tick.symbol, bar))
}

impl CandleStream for Biquote {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn partial(&self) -> bool {
        true
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        // The lengths biquote serves, all cut on the UTC clock; a week is not.
        if base.nominal_ms() > DAY_MS {
            return None;
        }
        let seen = Mutex::new(HashMap::new());
        Some(CandleSockets {
            sessions: vec![session(symbols)],
            parse: Arc::new(move |frame| match frame {
                crate::venue::socket::Frame::Text(text) => {
                    let mut seen = lock(&seen);
                    ticks(text)
                        .filter_map(|tick| see(&mut seen, base, tick))
                        .collect()
                }
                crate::venue::socket::Frame::Binary(_) => Vec::new(),
            }),
        })
    }
}

#[cfg(test)]
mod tests;
