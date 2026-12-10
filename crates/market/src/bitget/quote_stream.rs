//! Bitget's `ticker` channel on the public socket, for spot and perpetuals alike: every push is a
//! whole ticker, with the last trade, the change over 24 hours and the volumes.

use super::Bitget;
use super::quotes::ticker;
use super::wire::{instrument_type, market_of, session};
use crate::venue::streams::{QuoteFeed, QuoteStream, StreamTick};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::{Value, json};

/// `{"arg":{"instType":"SPOT","channel":"ticker","instId":"ETHUSDT"},"data":[{"instId":"ETHUSDT",
/// "lastPr":"…","change24h":"…","baseVolume":"…","quoteVolume":"…","ts":"…"}]}`.
fn parse_tick(text: &str) -> Option<StreamTick> {
    let value: Value = serde_json::from_str(text).ok()?;
    let arg = value.get("arg")?;
    if arg.get("channel")?.as_str()? != "ticker" {
        return None;
    }
    let market = market_of(arg.get("instType")?.as_str()?)?;
    let data = value.get("data")?.as_array()?.first()?;
    let (pair, mut quote) = ticker(data)?;
    quote.timestamp_ms = data.get("ts").and_then(Value::as_str)?.parse().ok();
    Some(StreamTick {
        source: DataSource::Bitget,
        product_id: join_market(&pair, market),
        quote,
    })
}

impl QuoteStream for Bitget {
    fn carries(&self, _: Market) -> bool {
        true
    }

    fn open(&self, products: &[VenueSymbol]) -> QuoteFeed {
        let args: Vec<Value> = products
            .iter()
            .map(|product| {
                let (pair, market) = split_market(product.as_str());
                json!({
                    "instType": instrument_type(market),
                    "channel": "ticker",
                    "instId": pair,
                })
            })
            .collect();
        QuoteFeed::Socket(session(&args), |text| {
            parse_tick(text).into_iter().collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    #[test]
    fn spot_and_perpetual_products_share_one_subscription() {
        let rig = Rig::new();
        let products =
            ["BTCUSDT", "BTCUSDT.P"].map(|text| VenueSymbol::new(DataSource::Bitget, text));
        let (session, _) = Bitget::new(&rig.context())
            .open(&products)
            .socket()
            .expect("a socket");
        let message: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            message["args"],
            json!([
                {"instType": "SPOT", "channel": "ticker", "instId": "BTCUSDT"},
                {"instType": "USDT-FUTURES", "channel": "ticker", "instId": "BTCUSDT"},
            ])
        );
    }

    /// A push as the spot socket sent it: its `open24h` is not the price its own change is
    /// measured from.
    #[test]
    fn a_spot_ticks_change_is_the_one_it_reports_not_one_from_its_open() {
        let text = r#"{"arg":{"instType":"SPOT","channel":"ticker","instId":"BTCUSDT"},"data":[{"instId":"BTCUSDT","lastPr":"48306.31","open24h":"51150.02","change24h":"-0.08630","ts":"1796415305000"}]}"#;
        let quote = parse_tick(text).expect("tick").quote;
        assert_eq!(quote.previous_day_price.map(f64::round), Some(52_869.0));
    }

    #[test]
    fn a_tick_is_named_as_the_app_names_its_market() {
        let text = r#"{"action":"snapshot","arg":{"instType":"USDT-FUTURES","channel":"ticker","instId":"BTCUSDT"},"data":[{"instId":"BTCUSDT","lastPr":"49127.2","change24h":"-0.05527","open24h":"52001.4","baseVolume":"161233","quoteVolume":"8327141705","ts":"1796410986462"}]}"#;
        let tick = parse_tick(text).expect("tick");
        assert_eq!(tick.source, DataSource::Bitget);
        assert_eq!(tick.product_id, "BTCUSDT.P");
        assert_eq!(tick.quote.price, 49_127.2);
        assert_eq!(
            tick.quote.previous_day_price.map(f64::round),
            Some(52_001.0)
        );
        assert_eq!(tick.quote.timestamp_ms, Some(1_796_410_986_462));
        for ignored in [
            r#"{"event":"subscribe","arg":{"instType":"SPOT","channel":"ticker","instId":"BTCUSDT"}}"#,
            r#"{"arg":{"instType":"SPOT","channel":"candle1m","instId":"BTCUSDT"},"data":[["1"]]}"#,
            "pong",
        ] {
            assert!(parse_tick(ignored).is_none(), "{ignored}");
        }
    }
}
