//! Bitstamp's socket, which has no candle or ticker channel: only `live_trades_<market>`, one
//! subscription a market on one connection (measured 2026-12-07). A chart's forming candle is
//! extended by what the trades show of it ([`CandleStream::partial`]), and a watchlist's price is
//! the last trade, with the day taken from the polls.
//!
//! A market it does not list is acknowledged and never trades. The server answers protocol pings.
//! Before a restart it asks the client to reconnect and then closes, which the transport answers
//! by connecting again.

use super::{Bitstamp, HOST, SOCKET_URL};
use crate::venue::socket::{Frame, Keepalive, Session};
use crate::venue::streams::{
    CandleSockets, CandleStream, QuoteStream, StreamTick, TickFinisher, TickParser, see_price,
};
use crate::venue::ticker::number;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::{bucket_start_ms, next_bucket_start_ms};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TRADES: &str = "live_trades_";

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Bitstamp)];

/// The trades of `symbols`.
fn session(symbols: &[VenueSymbol]) -> Session {
    Session {
        url: SOCKET_URL.to_owned(),
        host: HOST.to_owned(),
        port: 443,
        subscribe: symbols
            .iter()
            .map(|symbol| {
                let channel = format!("{TRADES}{}", symbol.as_str().to_lowercase());
                json!({"event": "bts:subscribe", "data": {"channel": channel}}).to_string()
            })
            .collect(),
        // A thin market trades hours apart: the answers to the pings say the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
    }
}

/// One trade: the market, its price and when it was made.
struct Trade {
    id: String,
    price: f64,
    at_ms: i64,
}

/// `{"event":"trade","channel":"live_trades_btcusd","data":{"price_str":"47560.57",
/// "microtimestamp":"1796642178268000",…}}`. Subscription answers and errors are no trade.
fn trade(text: &str) -> Option<Trade> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("event")?.as_str()? != "trade" {
        return None;
    }
    let data = value.get("data")?;
    let microseconds: i64 = data.get("microtimestamp")?.as_str()?.parse().ok()?;
    Some(Trade {
        id: value
            .get("channel")?
            .as_str()?
            .strip_prefix(TRADES)?
            .to_uppercase(),
        price: number(data.get("price_str")).filter(|price| *price > 0.0)?,
        at_ms: microseconds / 1_000,
    })
}

impl CandleStream for Bitstamp {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn partial(&self) -> bool {
        true
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        let seen = Mutex::new(HashMap::new());
        Some(CandleSockets {
            sessions: vec![session(symbols)],
            parse: Arc::new(move |frame| {
                let Frame::Text(text) = frame else {
                    return Vec::new();
                };
                trade(text)
                    .and_then(|trade| {
                        let open = bucket_start_ms(base, trade.at_ms);
                        let close = next_bucket_start_ms(base, trade.at_ms) - 1;
                        see_price(&mut lock(&seen), trade.id, (open, close), trade.price)
                    })
                    .into_iter()
                    .collect()
            }),
        })
    }
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    trade(text)
        .map(|trade| StreamTick {
            source: DataSource::Bitstamp,
            product_id: trade.id,
            quote: SourceQuote {
                price: trade.price,
                timestamp_ms: Some(trade.at_ms),
                ..SourceQuote::default()
            },
        })
        .into_iter()
        .collect()
}

impl QuoteStream for Bitstamp {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (session(products), parse_ticks)
    }

    fn finisher(&self) -> Option<TickFinisher> {
        let days = self.days.clone();
        let clock = self.clock.clone();
        Some(Arc::new(move |tick: &mut StreamTick| {
            days.complete(&tick.product_id, &mut tick.quote, clock.now_ms());
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Bitstamp, text))
            .collect()
    }

    fn message(price: &str, microseconds: i64) -> String {
        format!(
            r#"{{"event":"trade","channel":"live_trades_btcusd","data":{{"price_str":"{price}","microtimestamp":"{microseconds}"}}}}"#
        )
    }

    #[test]
    fn every_market_is_its_own_subscription_in_lower_case() {
        let session = session(&symbols(&["BTCUSD", "eth/eur"]));
        assert_eq!(session.url, "wss://ws.bitstamp.net");
        let second: Value = serde_json::from_str(&session.subscribe[1]).unwrap();
        assert_eq!(
            second,
            json!({"event": "bts:subscribe", "data": {"channel": "live_trades_etheur"}})
        );
    }

    #[test]
    fn trades_build_what_was_seen_of_the_bar() {
        let venue = Bitstamp::new(&crate::ports::fakes::Rig::new().context());
        let sockets = CandleStream::open(
            &venue,
            LISTINGS[0],
            &symbols(&["BTCUSD"]),
            Timeframe::MINUTE_1,
        )
        .unwrap();
        let take =
            |price, microseconds| (sockets.parse)(Frame::Text(&message(price, microseconds))).pop();
        take("10", 120_000_001_000);
        take("12", 120_010_000_000);
        let (id, bar) = take("11", 120_059_999_000).unwrap();
        assert_eq!(id, "BTCUSD");
        assert_eq!((bar.open_time, bar.close_time), (120_000_000, 120_059_999));
        assert_eq!(
            (bar.open, bar.high, bar.low, bar.close),
            (10.0, 12.0, 10.0, 11.0)
        );
        assert!(take("99", 60_000_000_000).is_none(), "a late trade");
        let (_, next) = take("9", 120_060_000_000).unwrap();
        assert_eq!((next.open_time, next.high), (120_060_000, 9.0));
    }

    #[test]
    fn a_trade_ticks_its_market() {
        let tick = parse_ticks(&message("47560.57", 1_796_642_178_268_000))
            .pop()
            .unwrap();
        assert_eq!(tick.product_id, "BTCUSD");
        assert_eq!(tick.quote.price, 47_560.57);
        assert_eq!(tick.quote.timestamp_ms, Some(1_796_642_178_268));
        for ignored in [
            r#"{"event":"bts:subscription_succeeded","channel":"live_trades_btcusd","data":{}}"#,
            r#"{"event":"bts:error","channel":"","data":{"message":"Invalid channel provided."}}"#,
            r#"{"event":"bts:request_reconnect","channel":"","data":""}"#,
            "not json",
        ] {
            assert!(parse_ticks(ignored).is_empty(), "{ignored}");
        }
    }
}
