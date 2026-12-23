//! Bitvavo's `trades` channel for one asset's euro market. One subscribe request names the one
//! market, and its reply says whether it was taken. The notional is in euros: the feed converts
//! it.

use super::depth::parse_trade;
use super::{Bitvavo, HOST, SOCKET_URL};
use crate::venue::flows::{Heard, TakerFlowStream, TradeParser};
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::taker_flow::Trade;
use serde_json::{Value, json};
use std::time::Duration;

/// The `{ASSET}-EUR` market; `asset` is upper case letters and digits.
fn session(asset: &str) -> Session {
    let market = format!("{asset}-EUR");
    Session {
        url: SOCKET_URL.to_owned(),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: vec![
            json!({"action": "subscribe", "channels": [{"name": "trades", "markets": [market]}]})
                .to_string(),
        ],
        // A thin market can be quiet for a long while: the pong says the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
        restart_on: None,
    }
}

/// `{"event":"trade","amount":"0.00073262","price":"54462","timestamp":1796089734786,
/// "market":"BTC-EUR","side":"buy",…}`. `side` is the taker's.
fn parse(venue: ExchangeMarket, text: &str) -> Heard {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Heard::Trades(Vec::new());
    };
    match value.get("event").and_then(Value::as_str) {
        Some("trade") => Heard::Trades(trades(venue, &value)),
        Some("subscribed") if value.pointer("/subscriptions/trades").is_some() => Heard::Subscribed,
        // `{"action":"subscribe","errorCode":205,"error":"market parameter … is invalid."}`.
        // Another refusal says nothing: the market stays not followed.
        _ if value.get("errorCode").and_then(Value::as_u64) == Some(205) => Heard::Unlisted,
        _ => Heard::Trades(Vec::new()),
    }
}

fn trades(venue: ExchangeMarket, value: &Value) -> Vec<Trade> {
    parse_trade(value)
        .and_then(|trade| {
            let notional = trade.price.parse::<f64>().ok()? * trade.size;
            (notional > 0.0).then_some(Trade {
                venue,
                notional,
                taker: trade.taker,
                time_ms: trade.time_ms,
            })
        })
        .into_iter()
        .collect()
}

impl TakerFlowStream for Bitvavo {
    fn open(&self, _: Market, asset: &str) -> (Session, TradeParser) {
        // It lists spot markets only.
        (session(asset), parse)
    }

    fn confirms(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::exchange::Exchange;
    use degenview_market_core::taker_flow::Taker;

    const VENUE: ExchangeMarket = ExchangeMarket::new(Exchange::Bitvavo, Market::Spot);

    #[test]
    fn it_subscribes_to_the_assets_euro_market() {
        let sent: Value = serde_json::from_str(&session("BTC").subscribe[0]).unwrap();
        assert_eq!(
            sent,
            json!({"action": "subscribe", "channels": [{"name": "trades", "markets": ["BTC-EUR"]}]})
        );
    }

    #[test]
    fn a_trade_is_worth_its_price_times_its_size_in_euros() {
        let text = r#"{"event":"trade","id":"x","amount":"0.5","price":"54000","timestamp":1796089734786,"market":"BTC-EUR","side":"sell"}"#;
        assert_eq!(
            parse(VENUE, text),
            Heard::Trades(vec![Trade {
                venue: VENUE,
                notional: 27_000.0,
                taker: Taker::Sell,
                time_ms: 1_796_089_734_786,
            }])
        );
    }

    #[test]
    fn the_subscribe_reply_says_whether_the_market_is_followed() {
        let taken = r#"{"event":"subscribed","subscriptions":{"trades":["BTC-EUR"]}}"#;
        assert_eq!(parse(VENUE, taken), Heard::Subscribed);
        let unknown = r#"{"action":"subscribe","errorCode":205,"error":"market parameter ZEC-EUR is invalid."}"#;
        assert_eq!(parse(VENUE, unknown), Heard::Unlisted);
    }

    #[test]
    fn other_refusals_other_events_and_bad_rows_trade_nothing() {
        for ignored in [
            "not json",
            r#"{"action":"subscribe","errorCode":112,"error":"rate limit"}"#,
            r#"{"event":"book","market":"BTC-EUR","price":"1","amount":"1"}"#,
            r#"{"event":"trade","side":"buy","amount":"1","price":"x","timestamp":1}"#,
        ] {
            assert_eq!(
                parse(VENUE, ignored),
                Heard::Trades(Vec::new()),
                "{ignored}"
            );
        }
    }
}
