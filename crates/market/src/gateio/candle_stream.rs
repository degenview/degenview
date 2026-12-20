//! Gate.io's `spot.candlesticks` channel on the v4 socket. A subscribe request names one interval
//! and one market, and one market it does not know refuses its request, so each market is its own
//! request. The socket is kept alive with protocol pings, which the server answers.

use super::Gate;
use super::klines::interval;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::market::bucket::next_bucket_start_ms;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

const HOST: &str = "api.gateio.ws";

/// `None` when Gate.io has no interval of `base`.
fn session(symbols: &[VenueSymbol], base: Timeframe) -> Option<Session> {
    let interval = interval(base)?;
    let subscribe = symbols
        .iter()
        .map(|symbol| {
            json!({
                "channel": "spot.candlesticks",
                "event": "subscribe",
                "payload": [interval, symbol.as_str()],
            })
            .to_string()
        })
        .collect();
    Some(Session {
        url: format!("wss://{HOST}/ws/v4/"),
        host: HOST.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe,
        // A thin market's candle is quiet for minutes: the answers to the pings say the socket is
        // alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
        restart_on: None,
    })
}

/// `{"channel":"spot.candlesticks","event":"update","result":{"t":"1794918300","v":"6630.1",
/// "c":"64955.5","h":"64961.7","l":"64955.5","o":"64958.3","n":"1m_BTC_USDT","a":"0.102065",
/// "w":false}}`: `t` is the open in seconds, `v` the quote volume and `a` the base volume, a
/// running total. Subscription answers, errors and other channels carry no candle.
fn parse_kline(text: &str, base: Timeframe) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("channel")?.as_str()? != "spot.candlesticks"
        || value.get("event")?.as_str()? != "update"
    {
        return None;
    }
    let row = value.get("result")?;
    let number = |key: &str| row.get(key)?.as_str()?.parse::<f64>().ok();
    // `n` is `<interval>_<market>`, and an interval has no underscore.
    let symbol = row.get("n")?.as_str()?.split_once('_')?.1.to_uppercase();
    let open_time = row.get("t")?.as_str()?.parse::<i64>().ok()? * 1_000;
    Some((
        symbol,
        Kline {
            open_time,
            close_time: next_bucket_start_ms(base, open_time) - 1,
            open: number("o")?,
            high: number("h")?,
            low: number("l")?,
            close: number("c")?,
            volume: number("a")?,
        },
    ))
}

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Gate)];

impl CandleStream for Gate {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleSockets> {
        Some(CandleSockets::text(
            vec![session(symbols, base)?],
            move |text| parse_kline(text, base),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Gate, text))
            .collect()
    }

    #[test]
    fn every_market_is_its_own_subscribe_request_for_the_interval_of_the_base_candle() {
        let days = session(&symbols(&["btc/usdt", "ETH_USDT"]), Timeframe::DAY_1).unwrap();
        assert_eq!(days.url, "wss://api.gateio.ws/ws/v4/");
        let messages: Vec<Value> = days
            .subscribe
            .iter()
            .map(|message| serde_json::from_str(message).unwrap())
            .collect();
        assert_eq!(
            messages,
            [
                json!({"channel": "spot.candlesticks", "event": "subscribe", "payload": ["1d", "BTC_USDT"]}),
                json!({"channel": "spot.candlesticks", "event": "subscribe", "payload": ["1d", "ETH_USDT"]}),
            ]
        );
        let weeks = session(&symbols(&["BTC_USDT"]), Timeframe::WEEK_1).unwrap();
        assert!(weeks.subscribe[0].contains(r#"["7d","BTC_USDT"]"#));
        assert_eq!(days.keepalive, Keepalive::Frame);
    }

    #[test]
    fn a_length_gate_does_not_document_has_no_session() {
        for text in ["3m", "2h", "6h", "12h", "3M"] {
            let timeframe = Timeframe::parse(text).unwrap();
            assert!(
                session(&symbols(&["BTC_USDT"]), timeframe).is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn a_ten_second_candle_is_subscribed_as_such_and_closes_ten_seconds_later() {
        let session = session(&symbols(&["BTC_USDT"]), Timeframe::SECOND_10).unwrap();
        let message: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(message["payload"], json!(["10s", "BTC_USDT"]));
        let text = r#"{"channel":"spot.candlesticks","event":"update","result":{"t":"1794918310","v":"1","c":"2","h":"3","l":"1","o":"2","n":"10s_BTC_USDT","a":"0.5","w":false}}"#;
        let (symbol, kline) = parse_kline(text, Timeframe::SECOND_10).expect("parse");
        assert_eq!(symbol, "BTC_USDT");
        assert_eq!(kline.close_time, 1_794_918_319_999);
    }

    #[test]
    fn parses_an_update_with_the_close_of_its_bucket() {
        let text = r#"{"time":1794918322,"time_ms":1794918322926,"channel":"spot.candlesticks","event":"update","result":{"t":"1794918300","v":"6630.1164403","c":"64955.5","h":"64961.7","l":"64955.1","o":"64958.3","n":"1m_BTC_USDT","a":"0.102065","w":false}}"#;
        let (symbol, kline) = parse_kline(text, Timeframe::MINUTE_1).expect("parse");
        assert_eq!(symbol, "BTC_USDT");
        assert_eq!(kline.open_time, 1_794_918_300_000);
        assert_eq!(kline.close_time, 1_794_918_359_999);
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close),
            (64_958.3, 64_961.7, 64_955.1, 64_955.5)
        );
        assert_eq!(kline.volume, 0.102065);
    }

    #[test]
    fn answers_errors_and_other_channels_are_not_candles() {
        for ignored in [
            r#"{"channel":"spot.candlesticks","event":"subscribe","payload":["1m","BTC_USDT"],"result":{"status":"success"}}"#,
            r#"{"channel":"spot.candlesticks","event":"subscribe","payload":["1m","NOPE_USDT"],"error":{"code":2,"message":"unknown currency pair"},"result":{"status":"fail"}}"#,
            r#"{"channel":"spot.pong","event":"","result":null}"#,
            r#"{"channel":"spot.tickers","event":"update","result":{"currency_pair":"BTC_USDT"}}"#,
            r#"{"channel":"spot.candlesticks","event":"update","result":{"t":"1","n":"1m_BTC_USDT","o":"x"}}"#,
            "not json",
        ] {
            assert!(
                parse_kline(ignored, Timeframe::MINUTE_1).is_none(),
                "{ignored}"
            );
        }
    }
}
