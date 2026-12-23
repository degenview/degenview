//! BingX's `ticker` channel on the public swap socket, for the perpetuals of a watchlist. A push
//! is `{"code":0,"dataType":"BTC-USDT@ticker","data":{"e":"24hTicker","E":…,"s":"BTC-USDT",
//! "c":"45351.0",…}}`. Only its last price is read: the swap socket's change (`p`, `P`, `o`) is
//! measured over a few minutes, not 24 hours (its `O` opens that window two and a half minutes
//! before the tick), so the day's figures are the polls' (`DataSource::ticks_are_bare_trades`).
//! Spot is polled too: one connection takes 200 topics, and a spot ticker is not worth another.

use super::BingX;
use super::wire::{TOPICS_PER_CONNECTION, id_of, native, session};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use crate::venue::ticker::number;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::quote::SourceQuote;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::Value;

fn parse_tick(text: &str) -> Option<StreamTick> {
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("dataType")?.as_str()?.strip_suffix("@ticker")?;
    let data = value.get("data")?;
    let price = number(data.get("c")).filter(|price| *price > 0.0)?;
    Some(StreamTick {
        source: DataSource::BingX,
        product_id: id_of(data.get("s")?.as_str()?, Market::Perpetual),
        quote: SourceQuote {
            price,
            timestamp_ms: data.get("E").and_then(Value::as_i64),
            ..SourceQuote::default()
        },
    })
}

impl QuoteStream for BingX {
    fn carries(&self, market: Market) -> bool {
        market == Market::Perpetual
    }

    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        let topics: Vec<String> = products
            .iter()
            .filter_map(|product| native(product.as_str()))
            .map(|(name, _)| format!("{name}@ticker"))
            .take(TOPICS_PER_CONNECTION)
            .collect();
        (session(Market::Perpetual, &topics), |text| {
            parse_tick(text).into_iter().collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use serde_json::json;

    #[test]
    fn a_perpetual_is_subscribed_by_its_ticker_topic_and_no_more_than_a_connection_takes() {
        let rig = Rig::new();
        let products: Vec<VenueSymbol> = (0..250)
            .map(|index| VenueSymbol::new(DataSource::BingX, &format!("COIN{index}USDT.P")))
            .collect();
        let (session, _) = BingX::new(&rig.context()).open(&products);
        assert_eq!(session.url, "wss://open-api-swap.bingx.com/swap-market");
        assert_eq!(session.subscribe.len(), TOPICS_PER_CONNECTION);
        let first: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            first,
            json!({"id": "COIN0-USDT@ticker", "reqType": "sub", "dataType": "COIN0-USDT@ticker"})
        );
    }

    #[test]
    fn only_the_perpetuals_ride_the_socket() {
        let rig = Rig::new();
        let venue = BingX::new(&rig.context());
        assert!(venue.carries(Market::Perpetual));
        assert!(!venue.carries(Market::Spot));
    }

    #[test]
    fn a_tick_is_the_last_price_under_the_name_the_app_gives_the_market() {
        let text = r#"{"code":0,"dataType":"BTC-USDT@ticker","data":{"e":"24hTicker","E":1797949191915,"s":"BTC-USDT","p":"1.2","P":"0.00","c":"45351.0","h":"45889.1","o":"45349.8","O":1797949037153}}"#;
        let tick = parse_tick(text).expect("tick");
        assert_eq!(tick.source, DataSource::BingX);
        assert_eq!(tick.product_id, "BTCUSDT.P");
        assert_eq!(tick.quote.price, 45_351.0);
        assert_eq!(tick.quote.timestamp_ms, Some(1_797_949_191_915));
        assert_eq!(
            tick.quote.previous_day_price, None,
            "the socket's own change is not a day's"
        );
        for ignored in [
            r#"{"id":"BTC-USDT@ticker","code":0,"msg":"","dataType":"","data":null}"#,
            r#"{"code":0,"dataType":"BTC-USDT@kline_1m","s":"BTC-USDT","data":[{"c":"1"}]}"#,
            r#"{"code":0,"dataType":"BTC-USDT@ticker","data":{"s":"BTC-USDT","c":"0"}}"#,
            "Ping",
        ] {
            assert!(parse_tick(ignored).is_none(), "{ignored}");
        }
    }
}
