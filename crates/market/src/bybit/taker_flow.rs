//! Bybit's `publicTrade.<SYMBOL>` topic on the public spot and linear sockets. One subscribe
//! request names the one market, and its reply says whether the topic was taken.

use super::wire::Category;
use super::{Bybit, KEEPALIVE};
use crate::error::ProviderError;
use crate::venue::flows::{Heard, TakerFlowStream, TradeParser};
use crate::venue::socket::Session;
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::taker_flow::{Taker, Trade};
use serde_json::{Value, json};
use std::time::Duration;

const HOST: &str = "stream.bybit.com";

/// The `{ASSET}USDT` market of `market`; `asset` is upper case letters and digits.
fn session(market: Market, asset: &str) -> Session {
    let pair = format!("{asset}USDT");
    Session {
        url: format!(
            "wss://{HOST}/v5/public/{}",
            Category::of(market, &pair).name()
        ),
        host: HOST.to_owned(),
        port: 443,
        subscribe: vec![
            json!({"op": "subscribe", "args": [format!("publicTrade.{pair}")]}).to_string(),
        ],
        // A thin market can be quiet for a long while: the pong says the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: KEEPALIVE,
    }
}

/// `{"topic":"publicTrade.BTCUSDT","type":"snapshot","ts":…,"data":[{"T":…,"s":"BTCUSDT",
/// "S":"Buy","v":"0.001","p":"16578.50",…}]}`. `S` is the side of the taker.
fn parse(venue: ExchangeMarket, text: &str) -> Heard {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Heard::Trades(Vec::new());
    };
    match reply(&value) {
        Some(heard) => heard,
        None => Heard::Trades(trades(venue, &value)),
    }
}

/// The answer to the subscribe request: `{"success":true,"op":"subscribe",…}`, or a `success` of
/// false with `ret_msg` naming the topic Bybit does not have (`Invalid symbol :[…]` on spot,
/// `error:handler not found,…` on linear). Another refusal says nothing: the market stays not
/// followed.
fn reply(value: &Value) -> Option<Heard> {
    if value.get("op").and_then(Value::as_str) != Some("subscribe") {
        return None;
    }
    if value.get("success").and_then(Value::as_bool) == Some(true) {
        return Some(Heard::Subscribed);
    }
    let message = value.get("ret_msg").and_then(Value::as_str)?;
    ["Invalid symbol", "error:handler not found"]
        .iter()
        .any(|unknown| message.starts_with(unknown))
        .then_some(Heard::Unlisted)
}

fn trades(venue: ExchangeMarket, value: &Value) -> Vec<Trade> {
    let is_trade = value
        .get("topic")
        .and_then(Value::as_str)
        .is_some_and(|topic| topic.starts_with("publicTrade."));
    let Some(rows) = value
        .get("data")
        .and_then(Value::as_array)
        .filter(|_| is_trade)
    else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| parse_row(venue, row))
        .collect()
}

fn parse_row(venue: ExchangeMarket, row: &Value) -> Option<Trade> {
    let number = |key: &str| row.get(key)?.as_str()?.parse::<f64>().ok();
    let taker = match row.get("S")?.as_str()? {
        "Buy" => Taker::Buy,
        "Sell" => Taker::Sell,
        _ => return None,
    };
    let notional = number("p")? * number("v")?;
    let time_ms = row.get("T")?.as_i64()?;
    (notional > 0.0).then_some(Trade {
        venue,
        notional,
        taker,
        time_ms,
    })
}

impl TakerFlowStream for Bybit {
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser) {
        (session(market, asset), parse)
    }

    fn lists_traditional(&self, ticker: &str) -> Result<bool, ProviderError> {
        self.traditional_perpetual(ticker)
    }

    fn confirms(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUSH: &str = r#"{"topic":"publicTrade.BTCUSDT","type":"snapshot","ts":1672304486868,"data":[{"T":1672304486865,"s":"BTCUSDT","S":"Buy","v":"0.001","p":"16578.50","L":"PlusTick","i":"x","BT":false},{"T":1672304486866,"s":"BTCUSDT","S":"Sell","v":"0.5","p":"16578.00","i":"y","BT":false}]}"#;

    fn venue() -> ExchangeMarket {
        ExchangeMarket::TAKER_FLOW[2]
    }

    #[test]
    fn one_subscribe_request_on_the_spot_or_the_linear_socket() {
        let spot = session(Market::Spot, "BTC");
        assert_eq!(spot.url, "wss://stream.bybit.com/v5/public/spot");
        let sent: Value = serde_json::from_str(&spot.subscribe[0]).unwrap();
        assert_eq!(
            sent,
            json!({"op": "subscribe", "args": ["publicTrade.BTCUSDT"]})
        );
        assert_eq!(spot.subscribe.len(), 1);
        let perp = session(Market::Perpetual, "ETH");
        assert_eq!(perp.url, "wss://stream.bybit.com/v5/public/linear");
        assert_eq!(perp.keepalive, KEEPALIVE);
    }

    fn heard_trades(text: &str) -> Vec<Trade> {
        match parse(venue(), text) {
            Heard::Trades(trades) => trades,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_subscribe_reply_says_whether_the_market_is_followed() {
        for taken in [
            r#"{"success":true,"ret_msg":"subscribe","op":"subscribe"}"#,
            r#"{"success":true,"ret_msg":"","req_id":"","op":"subscribe"}"#,
        ] {
            assert_eq!(parse(venue(), taken), Heard::Subscribed, "{taken}");
        }
        for unknown in [
            r#"{"success":false,"ret_msg":"Invalid symbol :[publicTrade.NOPEUSDT]","op":"subscribe"}"#,
            r#"{"success":false,"ret_msg":"error:handler not found,topic:publicTrade.NOPEUSDT","op":"subscribe"}"#,
        ] {
            assert_eq!(parse(venue(), unknown), Heard::Unlisted, "{unknown}");
        }
        let refused = r#"{"success":false,"ret_msg":"too many requests","op":"subscribe"}"#;
        assert!(heard_trades(refused).is_empty());
    }

    #[test]
    fn the_side_is_the_takers_and_the_size_is_in_the_base_coin() {
        let trades = heard_trades(PUSH);
        assert_eq!(trades.len(), 2);
        assert_eq!(trades[0].taker, Taker::Buy);
        assert_eq!(trades[0].notional, 16578.50 * 0.001);
        assert_eq!(trades[0].time_ms, 1672304486865);
        assert_eq!(trades[1].taker, Taker::Sell);
        assert_eq!(trades[1].venue, venue());
    }

    #[test]
    fn pongs_other_topics_and_bad_rows_are_no_news() {
        for ignored in [
            "not json",
            r#"{"success":true,"ret_msg":"pong","op":"ping"}"#,
            r#"{"topic":"kline.1.BTCUSDT","data":[{"T":1,"S":"Buy","v":"1","p":"1"}]}"#,
            r#"{"topic":"publicTrade.BTCUSDT","data":[]}"#,
            r#"{"topic":"publicTrade.BTCUSDT","data":[{"T":1,"S":"None","v":"1","p":"1"}]}"#,
            r#"{"topic":"publicTrade.BTCUSDT","data":[{"T":1,"S":"Buy","v":"0","p":"1"}]}"#,
        ] {
            assert!(heard_trades(ignored).is_empty(), "{ignored}");
        }
    }
}
