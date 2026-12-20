//! KuCoin's public socket, the one of its unified-account API: it takes no token, unlike the
//! older one, and one subscription is one market's candles of one length. Every message is JSON in
//! a binary frame. It answers protocol pings (measured 2026-12-08).
//!
//! A chart follows its own candle length. A watchlist follows one-minute candles for their close,
//! the last trade: no channel of this socket carries the day's figures, so those are the polls'
//! ([`DataSource::ticks_are_bare_trades`]).

use super::KuCoin;
use super::klines::interval;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleSockets, CandleStream, QuoteStream, StreamTick, TickParser};
use crate::venue::ticker::number;
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const HOST: &str = "x-push-spot.kucoin.com";

/// A connection may send 300 messages in 10 seconds and each market is one, sent all at once.
const MARKETS_PER_CONNECTION: usize = 250;

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::KuCoin)];

/// The `interval` candles of `symbols`, on one connection.
fn session(symbols: &[VenueSymbol], interval: &str) -> Session {
    Session {
        url: format!("wss://{HOST}"),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: symbols
            .iter()
            .enumerate()
            .map(|(index, symbol)| {
                json!({
                    "id": index.to_string(),
                    "action": "SUBSCRIBE",
                    "channel": "kline",
                    "tradeType": "SPOT",
                    "symbol": symbol.as_str(),
                    "interval": interval,
                })
                .to_string()
            })
            .collect(),
        // A thin market is quiet for minutes: the answers to the pings say the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
        restart_on: None,
    }
}

/// One push of a market's forming candle.
struct Push {
    id: String,
    open_s: i64,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    /// When the socket sent it.
    sent_ms: Option<i64>,
}

/// `{"T":"kline.SPOT","P":<ns>,"d":{"s":"BTC-USDT","i":"1min","O":<open s>,"o":"…","h":"…",
/// "l":"…","c":"…","v":"…"}}`. The welcome and the answers to subscriptions are no candle.
fn push(text: &str) -> Option<Push> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("T")?.as_str()? != "kline.SPOT" {
        return None;
    }
    let data = value.get("d")?;
    let price = |key: &str| number(data.get(key)).filter(|price| *price > 0.0);
    Some(Push {
        id: data.get("s")?.as_str()?.to_owned(),
        open_s: data.get("O")?.as_i64()?,
        open: price("o")?,
        high: price("h")?,
        low: price("l")?,
        close: price("c")?,
        volume: number(data.get("v"))?,
        sent_ms: value
            .get("P")
            .and_then(Value::as_i64)
            .map(|nanoseconds| nanoseconds / 1_000_000),
    })
}

fn candle(base: Timeframe, push: Push) -> (String, Kline) {
    let open_time = push.open_s * 1_000;
    let kline = Kline {
        open_time,
        close_time: next_bucket_start_ms(base, open_time) - 1,
        open: push.open,
        high: push.high,
        low: push.low,
        close: push.close,
        volume: push.volume,
    };
    (push.id, kline)
}

impl CandleStream for KuCoin {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        let token = interval(base)?;
        Some(CandleSockets {
            sessions: symbols
                .chunks(MARKETS_PER_CONNECTION)
                .map(|symbols| session(symbols, token))
                .collect(),
            markets: Some(
                symbols
                    .chunks(MARKETS_PER_CONNECTION)
                    .map(<[_]>::to_vec)
                    .collect(),
            ),
            parse: Arc::new(move |frame| {
                frame
                    .text()
                    .and_then(push)
                    .map(|push| candle(base, push))
                    .into_iter()
                    .collect()
            }),
        })
    }
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    push(text)
        .map(|push| StreamTick {
            source: DataSource::KuCoin,
            product_id: push.id,
            quote: SourceQuote {
                price: push.close,
                timestamp_ms: push.sent_ms,
                ..SourceQuote::default()
            },
        })
        .into_iter()
        .collect()
}

impl QuoteStream for KuCoin {
    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        // The markets past what one connection takes are priced by the polls.
        let carried = &products[..products.len().min(MARKETS_PER_CONNECTION)];
        (session(carried, "1min"), parse_ticks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::socket::Frame;

    const PUSH: &str = r#"{"T":"kline.SPOT", "P":1796745668911245414, "d":{"a":"103562.9","s":"BTC-USDT","C":1796745720,"c":"46369.3","S":false,"v":"2.2345899","h":"46371.4","i":"1min","l":"46334.2","O":1796745660,"o":"46335.1"}}"#;

    fn symbols(count: usize) -> Vec<VenueSymbol> {
        (0..count)
            .map(|index| VenueSymbol::new(DataSource::KuCoin, &format!("C{index}-USDT")))
            .collect()
    }

    fn venue() -> KuCoin {
        KuCoin::new(&Rig::new().context())
    }

    #[test]
    fn a_candle_sent_in_a_binary_frame_is_read() {
        let sockets = CandleStream::open(&venue(), LISTINGS[0], &symbols(1), Timeframe::MINUTE_1)
            .expect("one-minute candles");
        let [(symbol, kline)] = &(sockets.parse)(Frame::Binary(PUSH.as_bytes()))[..] else {
            panic!("one candle");
        };
        assert_eq!(symbol, "BTC-USDT");
        assert_eq!(
            (kline.open_time, kline.close_time),
            (1_796_745_660_000, 1_796_745_719_999)
        );
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close, kline.volume),
            (46_335.1, 46_371.4, 46_334.2, 46_369.3, 2.234_589_9)
        );
        for other in [
            r#"{"sessionId":"x","message":"welcome","pingInterval":18000}"#,
            r#"{"id":"1","result":true}"#,
            r#"{"id":"2","result":false,"message":"invalid request data"}"#,
        ] {
            assert!((sockets.parse)(Frame::Binary(other.as_bytes())).is_empty());
        }
    }

    #[test]
    fn a_chart_subscribes_each_market_at_its_length_across_connections() {
        let venue = venue();
        let sockets = CandleStream::open(&venue, LISTINGS[0], &symbols(260), Timeframe::HOUR_4)
            .expect("four-hour candles");
        let sizes: Vec<usize> = sockets
            .sessions
            .iter()
            .map(|session| session.subscribe.len())
            .collect();
        assert_eq!(sizes, [250, 10]);
        let first: Value = serde_json::from_str(&sockets.sessions[0].subscribe[0]).unwrap();
        assert_eq!(
            first,
            json!({"id": "0", "action": "SUBSCRIBE", "channel": "kline", "tradeType": "SPOT",
                   "symbol": "C0-USDT", "interval": "4hour"})
        );
        // Weeks are folded from days, so no weekly candle is asked of the socket.
        assert!(CandleStream::open(&venue, LISTINGS[0], &symbols(1), Timeframe::WEEK_1).is_none());
    }

    #[test]
    fn a_watchlist_tick_is_the_close_of_the_forming_minute() {
        let (session, parse) = QuoteStream::open(&venue(), &symbols(300));
        assert_eq!(session.subscribe.len(), MARKETS_PER_CONNECTION);
        let [tick] = &parse(PUSH)[..] else {
            panic!("one tick");
        };
        assert_eq!(tick.product_id, "BTC-USDT");
        assert_eq!(tick.quote.price, 46_369.3);
        assert_eq!(tick.quote.timestamp_ms, Some(1_796_745_668_911));
        assert_eq!(tick.quote.previous_day_price, None);
    }
}
