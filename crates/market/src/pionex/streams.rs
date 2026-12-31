//! Pionex's public socket, which has no candle or ticker topic: only `TRADE`, one subscription a
//! market (measured 2026-12-31). A chart's forming candle is extended by what the trades show of
//! it ([`CandleStream::partial`]), and a watchlist's price is the last trade, with the day taken
//! from the polls ([`DataSource::ticks_are_bare_trades`]).
//!
//! Every message is JSON in a binary frame. The server says `{"op": "PING"}` every 15 seconds and
//! closes a connection that missed three answers; a `PONG` it did not ask for counts as one. It
//! closes a connection that sends more than ten messages in a second, refuses more than 100 topics
//! on one, and allows an address ten connections.

use super::Pionex;
use super::wire::{id_of, native};
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{
    CandleSockets, CandleStream, QuoteStream, StreamTick, TickParser, see_price,
};
use crate::venue::ticker::number;
use degenview_market_core::exchange::Market;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::{bucket_start_ms, next_bucket_start_ms};
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const HOST: &str = "ws.pionex.com";
const TOPICS_PER_CONNECTION: usize = 100;
/// Under the five messages a second Pionex allows a connection, with room for the heartbeat.
const MESSAGE_GAP: Duration = Duration::from_millis(250);

const LISTINGS: [Listing; 2] = [Listing::spot(DataSource::Pionex), Listing::PIONEX_PERPETUAL];

/// The message that starts or ends (`op`) the trades of `symbol`; `None` for an id that names no
/// pair.
fn message(op: &str, symbol: &VenueSymbol) -> Option<String> {
    let (name, _) = native(symbol.as_str())?;
    Some(json!({"op": op, "topic": "TRADE", "symbol": name}).to_string())
}

/// The trades of `symbols`, on one connection.
fn session(symbols: &[VenueSymbol]) -> Session {
    Session {
        url: format!("wss://{HOST}/wsPub"),
        host: HOST.to_owned(),
        port: 443,
        subscribe: symbols
            .iter()
            .filter_map(|symbol| message("SUBSCRIBE", symbol))
            .collect(),
        message_gap: Some(MESSAGE_GAP),
        after: None,
        // A thin market trades hours apart: the server's pings, every 15 seconds, count as data
        // here and say the socket is alive.
        max_data_silence: Duration::from_secs(60),
        keepalive: Keepalive::Beat {
            ping: r#"{"op":"PONG"}"#,
            // Nothing answers a pong.
            pong: r#"{"op":"PONG""#,
            every: Duration::from_secs(15),
        },
    }
}

struct Trade {
    price: f64,
    at_ms: i64,
    /// Counts up, and orders trades of one millisecond.
    id: u64,
}

/// The market of a push and its trades, oldest first. Acknowledgements, refusals and pings hold
/// none.
///
/// `{"topic":"TRADE","symbol":"BTC_USDT","data":[{"tradeId":"3200","price":"50969.89",
/// "size":"0.000021","side":"SELL","timestamp":1798723130081}],"timestamp":1798723130098}`
fn trades(text: &str) -> Option<(String, Vec<Trade>)> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("topic")?.as_str()? != "TRADE" {
        return None;
    }
    let mut trades: Vec<Trade> = value
        .get("data")?
        .as_array()?
        .iter()
        .filter_map(|row| {
            Some(Trade {
                price: number(row.get("price")).filter(|price| *price > 0.0)?,
                at_ms: row.get("timestamp")?.as_i64()?,
                id: row.get("tradeId")?.as_str()?.parse().ok()?,
            })
        })
        .collect();
    trades.sort_by_key(|trade| (trade.at_ms, trade.id));
    Some((id_of(value.get("symbol")?.as_str()?), trades))
}

impl CandleStream for Pionex {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn partial(&self) -> bool {
        true
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        let seen = Mutex::new(HashMap::new());
        let groups = || symbols.chunks(TOPICS_PER_CONNECTION);
        Some(CandleSockets {
            sessions: groups().map(session).collect(),
            markets: Some(groups().map(<[_]>::to_vec).collect()),
            parse: Arc::new(move |frame| {
                let Some((id, trades)) = frame.text().and_then(trades) else {
                    return Vec::new();
                };
                let mut seen = lock(&seen);
                trades
                    .into_iter()
                    .filter_map(|trade| {
                        let open = bucket_start_ms(base, trade.at_ms);
                        let close = next_bucket_start_ms(base, trade.at_ms) - 1;
                        see_price(&mut seen, id.clone(), (open, close), trade.price)
                    })
                    .collect()
            }),
        })
    }
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    trades(text)
        .and_then(|(product_id, mut trades)| {
            let last = trades.pop()?;
            Some(StreamTick {
                source: DataSource::Pionex,
                product_id,
                quote: SourceQuote {
                    price: last.price,
                    timestamp_ms: Some(last.at_ms),
                    ..SourceQuote::default()
                },
            })
        })
        .into_iter()
        .collect()
}

/// The markets one connection carries of `products`; the polls price the rest.
fn carried(products: &[VenueSymbol]) -> &[VenueSymbol] {
    &products[..products.len().min(TOPICS_PER_CONNECTION)]
}

impl QuoteStream for Pionex {
    fn carries(&self, _: Market) -> bool {
        true
    }

    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (session(carried(products)), parse_ticks)
    }

    fn change(&self, from: &[VenueSymbol], to: &[VenueSymbol]) -> Option<Vec<String>> {
        let (from, to) = (carried(from), carried(to));
        let gone = from.iter().filter(|symbol| !to.contains(symbol));
        let new = to.iter().filter(|symbol| !from.contains(symbol));
        // Room is made before it is taken.
        Some(
            gone.filter_map(|symbol| message("UNSUBSCRIBE", symbol))
                .chain(new.filter_map(|symbol| message("SUBSCRIBE", symbol)))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::socket::Frame;

    fn venue() -> Pionex {
        Pionex::new(&Rig::new().context())
    }

    fn symbols<T: AsRef<str>>(texts: &[T]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Pionex, text.as_ref()))
            .collect()
    }

    fn push(symbol: &str, trades: &[(&str, i64, u64)]) -> String {
        let rows: Vec<Value> = trades
            .iter()
            .map(|(price, at, id)| {
                json!({"symbol": symbol, "tradeId": id.to_string(), "price": price, "size": "1", "side": "BUY", "timestamp": at})
            })
            .collect();
        json!({"topic": "TRADE", "symbol": symbol, "data": rows, "timestamp": 1}).to_string()
    }

    #[test]
    fn a_connection_carries_a_hundred_markets_under_pionexs_names() {
        let names: Vec<String> = (0..150).map(|index| format!("COIN{index}USDT.P")).collect();
        let products = symbols(&names);
        let sockets = CandleStream::open(
            &venue(),
            Listing::PIONEX_PERPETUAL,
            &products,
            Timeframe::MINUTE_1,
        )
        .unwrap();
        let sizes: Vec<usize> = sockets.sessions.iter().map(|s| s.subscribe.len()).collect();
        assert_eq!(sizes, [100, 50]);
        let first: Value = serde_json::from_str(&sockets.sessions[0].subscribe[0]).unwrap();
        assert_eq!(
            first,
            json!({"op": "SUBSCRIBE", "topic": "TRADE", "symbol": "COIN0_USDT_PERP"})
        );
        let (session, _) = QuoteStream::open(&venue(), &products);
        assert_eq!(session.subscribe.len(), 100);
    }

    #[test]
    fn a_changed_watchlist_leaves_what_is_gone_before_it_joins_what_is_new() {
        let messages = venue()
            .change(
                &symbols(&["BTCUSDT", "ETHUSDT"]),
                &symbols(&["ETHUSDT", "SOLUSDT"]),
            )
            .unwrap();
        let read = |index: usize| -> (String, String) {
            let value: Value = serde_json::from_str(&messages[index]).unwrap();
            let text = |key: &str| value[key].as_str().unwrap().to_owned();
            (text("op"), text("symbol"))
        };
        assert_eq!(messages.len(), 2);
        assert_eq!(read(0), ("UNSUBSCRIBE".to_owned(), "BTC_USDT".to_owned()));
        assert_eq!(read(1), ("SUBSCRIBE".to_owned(), "SOL_USDT".to_owned()));
    }

    #[test]
    fn trades_build_what_was_seen_of_the_bar_whatever_order_they_come_in() {
        let sockets = CandleStream::open(
            &venue(),
            LISTINGS[0],
            &symbols(&["BTCUSDT"]),
            Timeframe::MINUTE_1,
        )
        .unwrap();
        let text = push(
            "BTC_USDT",
            &[("11", 179_999, 7), ("12", 130_000, 6), ("10", 130_000, 5)],
        );
        let bars = (sockets.parse)(Frame::Binary(text.as_bytes()));
        let (id, bar) = bars.last().unwrap();
        assert_eq!(id, "BTCUSDT");
        assert_eq!((bar.open_time, bar.close_time), (120_000, 179_999));
        assert_eq!(
            (bar.open, bar.high, bar.low, bar.close),
            (10.0, 12.0, 10.0, 11.0)
        );
    }

    #[test]
    fn a_tick_is_the_last_trade_and_nothing_else_is_one() {
        let ticks = parse_ticks(&push("BTC_USDT_PERP", &[("3", 20, 9), ("2", 20, 8)]));
        assert_eq!(ticks.len(), 1);
        assert_eq!(ticks[0].product_id, "BTCUSDT.P");
        assert_eq!(ticks[0].quote.price, 3.0);
        assert_eq!(ticks[0].quote.timestamp_ms, Some(20));
        for ignored in [
            r#"{"type":"SUBSCRIBED","topic":"TRADE","symbol":"BTC_USDT"}"#,
            r#"{"type":"ERROR","code":"INVALID_SYMBOL","message":"invalid `symbol`","timestamp":1}"#,
            r#"{"op": "PING", "timestamp": 1798723182670}"#,
            "not json",
        ] {
            assert!(parse_ticks(ignored).is_empty(), "{ignored}");
        }
    }
}
