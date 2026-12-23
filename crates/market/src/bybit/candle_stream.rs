//! Bybit's `kline.<interval>.<SYMBOL>` topics on the public spot, linear and inverse sockets. Each topic is its own
//! subscribe request: a request takes at most ten topics and one unknown symbol refuses the whole
//! of it, so a market that was delisted would silence its neighbours. The socket is kept alive
//! with `{"op":"ping"}`.

use super::klines::interval;
use super::wire::Category;
use super::{Bybit, KEEPALIVE};
use crate::venue::socket::Session;
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::time::Duration;

const HOST: &str = "stream.bybit.com";

/// One socket for each category the `symbols` fall into; they are all of `market`, as the app
/// names them. `None` when Bybit has no interval of `base`.
fn sessions(market: Market, symbols: &[VenueSymbol], base: Timeframe) -> Option<Vec<Session>> {
    let interval = interval(base)?;
    let session = |category: &Category| {
        let subscribe: Vec<String> = symbols
            .iter()
            .map(|symbol| split_market(symbol.as_str()).0)
            .filter(|pair| Category::of(market, pair) == *category)
            .map(|pair| {
                let topic = format!("kline.{interval}.{pair}");
                json!({"op": "subscribe", "args": [topic]}).to_string()
            })
            .collect();
        (!subscribe.is_empty()).then(|| Session {
            url: format!("wss://{HOST}/v5/public/{}", category.name()),
            host: HOST.to_owned(),
            port: 443,
            headers: Vec::new(),
            subscribe,
            // A thin market's kline is quiet for minutes: the pong says the socket is alive.
            max_data_silence: Duration::from_secs(600),
            keepalive: KEEPALIVE,
            restart_on: None,
        })
    };
    Some(Category::all(market).iter().filter_map(session).collect())
}

/// `{"topic":"kline.1.BTCUSDT","type":"snapshot","data":[{"start":1794913860000,
/// "end":1794913919999,"interval":"1","open":"…","close":"…","high":"…","low":"…","volume":"…",
/// "turnover":"…","confirm":false}]}`. The volume is the running total of the forming candle, in
/// dollars for an inverse contract, as TradingView writes it.
/// Subscription replies, pongs and errors carry no candle. The message comes from a socket of
/// `market`, and the symbol is given as the app names it.
fn parse_kline(market: Market, text: &str) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    let pair = value
        .get("topic")?
        .as_str()?
        .strip_prefix("kline.")?
        .split_once('.')?
        .1
        .to_uppercase();
    let symbol = join_market(&pair, market);
    let row = value.get("data")?.as_array()?.first()?;
    let number = |key: &str| row.get(key)?.as_str()?.parse::<f64>().ok();
    Some((
        symbol,
        Kline {
            open_time: row.get("start")?.as_i64()?,
            close_time: row.get("end")?.as_i64()?,
            open: number("open")?,
            high: number("high")?,
            low: number("low")?,
            close: number("close")?,
            volume: number("volume")?,
        },
    ))
}

const LISTINGS: [Listing; 2] = [Listing::spot(DataSource::Bybit), Listing::BYBIT_PERPETUAL];

impl CandleStream for Bybit {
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
            sessions(market, symbols, base)?,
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
            .map(|text| VenueSymbol::new(DataSource::Bybit, text))
            .collect()
    }

    fn session(market: Market, symbols: &[VenueSymbol], base: Timeframe) -> Option<Session> {
        let mut sessions = sessions(market, symbols, base)?;
        assert_eq!(sessions.len(), 1, "one category");
        sessions.pop()
    }

    #[test]
    fn every_market_is_its_own_subscribe_request_for_the_interval_of_the_base_candle() {
        let days = session(
            Market::Spot,
            &symbols(&["btc/usdt", "ETHUSDT"]),
            Timeframe::DAY_1,
        )
        .unwrap();
        assert_eq!(days.url, "wss://stream.bybit.com/v5/public/spot");
        let messages: Vec<Value> = days
            .subscribe
            .iter()
            .map(|message| serde_json::from_str(message).unwrap())
            .collect();
        assert_eq!(
            messages,
            [
                json!({"op": "subscribe", "args": ["kline.D.BTCUSDT"]}),
                json!({"op": "subscribe", "args": ["kline.D.ETHUSDT"]}),
            ]
        );
        let hours = session(Market::Spot, &symbols(&["BTCUSDT"]), Timeframe::HOUR_4).unwrap();
        assert!(hours.subscribe[0].contains("kline.240.BTCUSDT"));
    }

    #[test]
    fn a_perpetual_streams_from_the_linear_socket_and_keeps_its_suffix() {
        let session = session(
            Market::Perpetual,
            &symbols(&["BTCUSDT.P"]),
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert_eq!(session.url, "wss://stream.bybit.com/v5/public/linear");
        assert!(session.subscribe[0].contains(r#""kline.60.BTCUSDT""#));
        let text = r#"{"topic":"kline.60.BTCUSDT","data":[{"start":1,"end":2,"open":"1","high":"1","low":"1","close":"1","volume":"1"}]}"#;
        let (symbol, _) = parse_kline(Market::Perpetual, text).expect("parse");
        assert_eq!(symbol, "BTCUSDT.P");
    }

    #[test]
    fn linear_and_inverse_perpetuals_stream_from_their_own_sockets() {
        let sessions = sessions(
            Market::Perpetual,
            &symbols(&["BTCUSD.P", "BTCUSDT.P", "ETHUSD.P"]),
            Timeframe::HOUR_1,
        )
        .unwrap();
        let urls: Vec<&str> = sessions
            .iter()
            .map(|session| session.url.as_str())
            .collect();
        assert_eq!(
            urls,
            [
                "wss://stream.bybit.com/v5/public/linear",
                "wss://stream.bybit.com/v5/public/inverse"
            ]
        );
        assert_eq!(sessions[0].subscribe.len(), 1);
        assert_eq!(sessions[1].subscribe.len(), 2);
        assert!(sessions[1].subscribe[0].contains(r#""kline.60.BTCUSD""#));
        let text = r#"{"topic":"kline.60.BTCUSD","data":[{"start":1,"end":2,"open":"1","high":"1","low":"1","close":"1","volume":"9222646","turnover":"191.2"}]}"#;
        let (symbol, kline) = parse_kline(Market::Perpetual, text).expect("parse");
        assert_eq!((symbol.as_str(), kline.volume), ("BTCUSD.P", 9_222_646.0));
    }

    #[test]
    fn a_length_bybit_has_no_interval_for_has_no_session() {
        let eight_hours = Timeframe::parse("8h").unwrap();
        assert!(session(Market::Spot, &symbols(&["BTCUSDT"]), eight_hours).is_none());
        assert!(
            session(
                Market::Spot,
                &symbols(&["BTCUSDT"]),
                Timeframe::parse("3M").unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn parses_a_push_whichever_its_type() {
        for kind in ["snapshot", "delta"] {
            let text = format!(
                r#"{{"type":"{kind}","topic":"kline.60.ETHUSDT","data":[{{"start":1794913200000,"end":1794916799999,"interval":"60","open":"1788.99","close":"1796.76","high":"1797.44","low":"1786.76","volume":"929.60082","turnover":"1666024.34","confirm":false,"timestamp":1794913916197}}],"ts":1794913916197}}"#
            );
            let (symbol, kline) = parse_kline(Market::Spot, &text).expect("parse");
            assert_eq!(symbol, "ETHUSDT");
            assert_eq!(kline.open_time, 1_794_913_200_000);
            assert_eq!(kline.close_time, 1_794_916_799_999);
            assert_eq!(
                (kline.open, kline.high, kline.low, kline.close),
                (1788.99, 1797.44, 1786.76, 1796.76)
            );
            assert_eq!(kline.volume, 929.60082);
        }
    }

    #[test]
    fn acknowledgements_pongs_errors_and_other_topics_are_not_candles() {
        for ignored in [
            r#"{"success":true,"ret_msg":"subscribe","conn_id":"a","op":"subscribe"}"#,
            r#"{"success":true,"ret_msg":"pong","conn_id":"a","op":"ping"}"#,
            r#"{"success":false,"ret_msg":"Invalid symbol :[kline.1.NOPEUSDT]","op":"subscribe"}"#,
            r#"{"topic":"tickers.BTCUSDT","ts":1,"type":"snapshot","data":{"symbol":"BTCUSDT"}}"#,
            r#"{"topic":"kline.1.BTCUSDT","data":[]}"#,
            r#"{"topic":"kline.1.BTCUSDT","data":[{"start":1,"end":2,"open":"x"}]}"#,
            "not json",
        ] {
            assert!(parse_kline(Market::Spot, ignored).is_none(), "{ignored}");
        }
    }
}
