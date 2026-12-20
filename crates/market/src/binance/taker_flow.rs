//! Binance's `<symbol>@aggTrade` stream, spot and USDⓈ-M futures: the stream is in the URL, so
//! nothing is sent. An aggregated trade is the fills of one taker order at one price, which is what
//! flow needs.

use super::Binance;
use crate::error::ProviderError;
use crate::venue::flows::{Heard, TakerFlowStream, TradeParser};
use crate::venue::socket::{Keepalive, Session};
use degenview_market_core::exchange::{ExchangeMarket, Market};
use degenview_market_core::taker_flow::{Taker, Trade};
use serde_json::Value;
use std::time::Duration;

const SPOT_HOST: &str = "stream.binance.com";
const FUTURES_HOST: &str = "fstream.binance.com";

/// The `{ASSET}USDT` market of `market`; `asset` is upper case letters and digits.
fn session(market: Market, asset: &str) -> Session {
    trade_socket(market, &format!("{}usdt", asset.to_lowercase()))
}

/// The trades of `pair`, written as a stream names it: lower case.
pub(super) fn trade_socket(market: Market, pair: &str) -> Session {
    let stream = format!("{pair}@aggTrade");
    let (host, path) = match market {
        Market::Spot => (SPOT_HOST, format!("/ws/{stream}")),
        Market::Perpetual => (FUTURES_HOST, format!("/market/ws/{stream}")),
    };
    Session {
        url: format!("wss://{host}{path}"),
        host: host.to_owned(),
        port: 443,
        subscribe: Vec::new(),
        // A thin market can be quiet for a long while: the ping says the socket is alive.
        max_data_silence: Duration::from_secs(600),
        keepalive: Keepalive::Frame,
    }
}

/// `{"e":"aggTrade","s":"BTCUSDT","p":"16578.5","q":"0.001","T":1672515782136,"m":true,…}`. `m` is
/// whether the buyer was the market maker: then the taker sold.
fn parse(venue: ExchangeMarket, text: &str) -> Heard {
    Heard::Trades(parse_trade(venue, text).into_iter().collect())
}

fn parse_trade(venue: ExchangeMarket, text: &str) -> Option<Trade> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("e")?.as_str()? != "aggTrade" {
        return None;
    }
    let number = |key: &str| value.get(key)?.as_str()?.parse::<f64>().ok();
    let notional = number("p")? * number("q")?;
    let taker = if value.get("m")?.as_bool()? {
        Taker::Sell
    } else {
        Taker::Buy
    };
    let time_ms = value.get("T")?.as_i64()?;
    (notional > 0.0).then_some(Trade {
        venue,
        notional,
        taker,
        time_ms,
    })
}

impl TakerFlowStream for Binance {
    fn open(&self, market: Market, asset: &str) -> (Session, TradeParser) {
        (session(market, asset), parse)
    }

    /// The stream is in the URL: nothing is sent, and nothing answers.
    fn lists_traditional(&self, ticker: &str) -> Result<bool, ProviderError> {
        self.traditional_perpetual(ticker)
    }

    fn confirms(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRADE: &str = r#"{"e":"aggTrade","E":1672515782136,"s":"BTCUSDT","a":12345,"p":"20000.5","q":"0.25","f":100,"l":105,"T":1672515782130,"m":false}"#;

    fn venue() -> ExchangeMarket {
        ExchangeMarket::TAKER_FLOW[0]
    }

    fn trades(text: &str) -> Vec<Trade> {
        match parse(venue(), text) {
            Heard::Trades(trades) => trades,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn spot_and_futures_streams_are_in_the_url_and_nothing_is_sent() {
        let spot = session(Market::Spot, "BTC");
        assert_eq!(spot.url, "wss://stream.binance.com/ws/btcusdt@aggTrade");
        assert!(spot.subscribe.is_empty());
        let perp = session(Market::Perpetual, "1000PEPE");
        assert_eq!(
            perp.url,
            "wss://fstream.binance.com/market/ws/1000pepeusdt@aggTrade"
        );
        assert_eq!(perp.host, "fstream.binance.com");
        assert!(matches!(perp.keepalive, Keepalive::Frame));
    }

    #[test]
    fn a_buyer_who_was_not_the_maker_is_a_taker_buy() {
        let [trade] = trades(TRADE).try_into().unwrap();
        assert_eq!(trade.taker, Taker::Buy);
        assert_eq!(trade.notional, 20000.5 * 0.25);
        assert_eq!(trade.time_ms, 1672515782130);
        assert_eq!(trade.venue, venue());
    }

    #[test]
    fn a_buyer_who_was_the_maker_means_the_taker_sold() {
        let sold = TRADE.replace(r#""m":false"#, r#""m":true"#);
        let [trade] = trades(&sold).try_into().unwrap();
        assert_eq!(trade.taker, Taker::Sell);
    }

    #[test]
    fn anything_else_is_ignored() {
        for ignored in [
            "not json",
            "{}",
            r#"{"result":null,"id":1}"#,
            r#"{"e":"kline","s":"BTCUSDT"}"#,
            r#"{"e":"aggTrade","s":"BTCUSDT","p":"0","q":"1","T":1,"m":true}"#,
            r#"{"e":"aggTrade","s":"BTCUSDT","p":"1","q":"1","m":true}"#,
        ] {
            assert!(trades(ignored).is_empty(), "{ignored}");
        }
    }
}
