//! Binance's combined kline stream: the symbols and interval are in the URL, nothing is sent.
//! Spot and perpetuals are separate sockets of the same shape.

use super::{Binance, endpoints};
use crate::url::encode_component;
use crate::venue::socket::{Keepalive, Session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::Value;
use std::time::Duration;

/// `symbols` are all of `market`, as the app names them.
fn session(market: Market, symbols: &[VenueSymbol], base: Timeframe) -> Session {
    let endpoints = endpoints(market);
    let interval = base.interval();
    let streams = symbols
        .iter()
        .map(|symbol| {
            let pair = split_market(symbol.as_str()).0.to_lowercase();
            format!("{}@kline_{interval}", encode_component(&pair))
        })
        .collect::<Vec<_>>()
        .join("/");
    Session {
        url: format!("{}?streams={streams}", endpoints.kline_stream_url),
        host: endpoints.stream_host.to_owned(),
        port: 443,
        headers: Vec::new(),
        subscribe: Vec::new(),
        max_data_silence: Duration::from_secs(60),
        keepalive: Keepalive::Frame,
        restart_on: None,
    }
}

/// `{"stream":"btcusdt@kline_1h","data":{"k":{"t","o","h","l","c","v",…}}}`, from `market`'s
/// socket: the symbol is given as the app names it.
fn parse_kline(market: Market, text: &str) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    let stream = value.get("stream")?.as_str()?;
    let symbol = join_market(&stream.split('@').next()?.to_uppercase(), market);
    let k = value.pointer("/data/k")?;
    let t = k.get("t").and_then(Value::as_i64)?;
    // `T` is the bar's last millisecond, as in the REST rows. Without it the forming bar would read
    // as already closed (`close_time <= now`) and Pine would rebuild on every tick.
    let close_time = k.get("T").and_then(Value::as_i64).unwrap_or(t);
    let open = k.get("o").and_then(Value::as_str)?.parse().ok()?;
    let high = k.get("h").and_then(Value::as_str)?.parse().ok()?;
    let low = k.get("l").and_then(Value::as_str)?.parse().ok()?;
    let close = k.get("c").and_then(Value::as_str)?.parse().ok()?;
    let volume = k.get("v").and_then(Value::as_str)?.parse().ok()?;
    Some((
        symbol,
        Kline {
            open_time: t,
            close_time,
            open,
            high,
            low,
            close,
            volume,
        },
    ))
}

const LISTINGS: [Listing; 2] = [
    Listing::spot(DataSource::Binance),
    Listing::BINANCE_PERPETUAL,
];

impl CandleStream for Binance {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(
        &self,
        listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleSockets> {
        let market = listing.market;
        Some(CandleSockets::text(
            vec![session(market, symbols, base)],
            move |text| parse_kline(market, text),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Binance, text))
            .collect()
    }

    #[test]
    fn the_symbols_and_interval_are_in_the_url() {
        let session = session(
            Market::Spot,
            &symbols(&["BTCUSDT", "ETHUSDT"]),
            Timeframe::HOUR_1,
        );
        assert_eq!(
            session.url,
            "wss://stream.binance.com/stream?streams=btcusdt@kline_1h/ethusdt@kline_1h"
        );
        assert!(session.subscribe.is_empty());
    }

    #[test]
    fn a_second_chart_streams_the_one_second_kline() {
        let session = session(Market::Spot, &symbols(&["BTCUSDT"]), Timeframe::SECOND_1);
        assert_eq!(
            session.url,
            "wss://stream.binance.com/stream?streams=btcusdt@kline_1s"
        );
    }

    #[test]
    fn a_perpetual_streams_from_the_market_path_and_keeps_its_suffix() {
        let session = session(
            Market::Perpetual,
            &symbols(&["BTCUSDT.P"]),
            Timeframe::HOUR_1,
        );
        assert_eq!(
            session.url,
            "wss://fstream.binance.com/market/stream?streams=btcusdt@kline_1h"
        );
        assert_eq!(session.host, "fstream.binance.com");
        let text = r#"{"stream":"btcusdt@kline_1h","data":{"k":{"t":1,"o":"1","h":"1","l":"1","c":"1","v":"1"}}}"#;
        let (symbol, _) = parse_kline(Market::Perpetual, text).expect("parse");
        assert_eq!(symbol, "BTCUSDT.P");
    }

    #[test]
    fn parses_kline_stream_message() {
        let text = r#"{"stream":"btcusdt@kline_1h","data":{"k":{"t":1700000000000,"T":1700003599999,"o":"10","h":"12","l":"9","c":"11","v":"42.5","q":"0","x":false}}}"#;
        let (symbol, kline) = parse_kline(Market::Spot, text).expect("parse");
        assert_eq!(symbol, "BTCUSDT");
        assert_eq!(kline.open_time, 1_700_000_000_000);
        assert_eq!(kline.close_time, 1_700_003_599_999);
        assert_eq!(kline.high, 12.0);
        assert_eq!(kline.low, 9.0);
        assert_eq!(kline.close, 11.0);
        assert_eq!(kline.volume, 42.5);
    }

    #[test]
    fn a_message_without_a_close_time_falls_back_to_the_open_time() {
        let text = r#"{"stream":"btcusdt@kline_1h","data":{"k":{"t":1700000000000,"o":"10","h":"12","l":"9","c":"11","v":"1"}}}"#;
        let (_, kline) = parse_kline(Market::Spot, text).expect("parse");
        assert_eq!(kline.close_time, 1_700_000_000_000);
    }
}
