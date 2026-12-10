//! Bitvavo's `candles` channel: the forming candle of `1m` to `1d` (it has no weekly or monthly
//! one). A request that names a market Bitvavo does not know is refused whole, so each market is
//! its own request. The socket is kept alive with protocol pings, which the server answers.

use super::klines::{interval, parse_row};
use super::{Bitvavo, HOST, SOCKET_URL};
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleFeed, CandleSockets, CandleStream};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

/// `None` when the channel has no candle of `base`.
fn session(symbols: &[VenueSymbol], base: Timeframe) -> Option<Session> {
    let interval = interval(base).filter(|_| base.nominal_ms() <= Timeframe::DAY_1.nominal_ms())?;
    let subscribe = symbols
        .iter()
        .map(|symbol| {
            json!({
                "action": "subscribe",
                "channels": [
                    {"name": "candles", "interval": [interval], "markets": [symbol.as_str()]},
                ],
            })
            .to_string()
        })
        .collect();
    Some(Session {
        url: SOCKET_URL.to_owned(),
        host: HOST.to_owned(),
        port: 443,
        subscribe,
        // A thin market's candle is quiet for minutes: the answers to the pings say the socket is
        // alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
    })
}

/// `{"event":"candle","market":"BTC-EUR","interval":"1m","candle":[[1796089680000,"54471",
/// "54486","54463","54486","0.00442906"]]}`, the rows oldest first or alone. Subscription
/// answers, errors and other channels carry no candle.
fn parse_kline(text: &str, base: Timeframe) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("event")?.as_str()? != "candle" {
        return None;
    }
    let symbol = value.get("market")?.as_str()?.to_uppercase();
    let newest = value
        .get("candle")?
        .as_array()?
        .iter()
        .filter_map(|row| parse_row(row, base).ok())
        .max_by_key(|candle| candle.open_time)?;
    Some((symbol, newest))
}

const LISTINGS: [Listing; 1] = [Listing::spot(DataSource::Bitvavo)];

impl CandleStream for Bitvavo {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(&self, _: Listing, symbols: &[VenueSymbol], base: Timeframe) -> Option<CandleFeed> {
        Some(CandleFeed::Sockets(CandleSockets::text(
            vec![session(symbols, base)?],
            move |text| parse_kline(text, base),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Bitvavo, text))
            .collect()
    }

    #[test]
    fn every_market_is_its_own_subscribe_request() {
        let session = session(&symbols(&["btc-eur", "ETH-EUR"]), Timeframe::HOUR_1).unwrap();
        assert_eq!(session.url, "wss://ws.bitvavo.com/v2/");
        let second: Value = serde_json::from_str(&session.subscribe[1]).unwrap();
        assert_eq!(session.subscribe.len(), 2);
        assert_eq!(
            second,
            json!({"action": "subscribe", "channels": [
                {"name": "candles", "interval": ["1h"], "markets": ["ETH-EUR"]}
            ]})
        );
    }

    #[test]
    fn weeks_months_and_lengths_it_has_not_have_no_session() {
        for timeframe in [Timeframe::WEEK_1, Timeframe::MONTH_1, Timeframe::SECOND_1] {
            assert!(session(&symbols(&["BTC-EUR"]), timeframe).is_none());
        }
        assert!(session(&symbols(&["BTC-EUR"]), Timeframe::DAY_1).is_some());
    }

    #[test]
    fn parses_a_candle_push_with_the_close_of_its_bucket() {
        let text = r#"{"event":"candle","market":"BTC-EUR","interval":"1m","candle":[[1796089680000,"54471","54486","54463","54486","0.00442906"]]}"#;
        let (symbol, kline) = parse_kline(text, Timeframe::MINUTE_1).expect("parse");
        assert_eq!(symbol, "BTC-EUR");
        assert_eq!(kline.open_time, 1_796_089_680_000);
        assert_eq!(kline.close_time, 1_796_089_739_999);
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close),
            (54_471.0, 54_486.0, 54_463.0, 54_486.0)
        );
    }

    #[test]
    fn answers_and_errors_are_not_candles() {
        for ignored in [
            r#"{"event":"subscribed","subscriptions":{"candles":{"1m":["BTC-EUR"]}}}"#,
            r#"{"action":"subscribe","errorCode":205,"error":"market parameter is invalid."}"#,
            r#"{"event":"candle","market":"BTC-EUR","candle":[]}"#,
            r#"{"event":"trade","market":"BTC-EUR"}"#,
            "not json",
        ] {
            assert!(
                parse_kline(ignored, Timeframe::MINUTE_1).is_none(),
                "{ignored}"
            );
        }
    }
}
