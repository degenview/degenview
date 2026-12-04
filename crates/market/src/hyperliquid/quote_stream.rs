//! Hyperliquid's `activeAssetCtx` channel: the mark price, the price a day ago and the day's
//! volume of every market asked for, pushed when they change. One connection, one subscription per
//! market (a name Hyperliquid does not list is answered with an `error` message and the connection
//! stays). A spot pair is subscribed the same way and answered on `activeSpotAssetCtx`.

use super::Hyperliquid;
use super::quotes::context_quote;
use super::wire::{MAX_SUBSCRIPTIONS, channel_message, session};
use crate::venue::socket::Session;
use crate::venue::streams::{QuoteStream, StreamTick, TickParser};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, VenueSymbol};
use serde_json::json;

/// The first markets the connection has room for; REST prices the rest.
fn subscribe(products: &[VenueSymbol]) -> Session {
    session(
        products
            .iter()
            .take(MAX_SUBSCRIPTIONS)
            .map(|product| json!({"type": "activeAssetCtx", "coin": product.as_str()})),
    )
}

/// `{"channel":"activeAssetCtx","data":{"coin":"BTC","ctx":{"markPx":"…","prevDayPx":"…",
/// "dayNtlVlm":"…",…}}}`.
fn parse_tick(text: &str) -> Option<StreamTick> {
    let (channel, data) = channel_message(text)?;
    if !matches!(channel.as_str(), "activeAssetCtx" | "activeSpotAssetCtx") {
        return None;
    }
    Some(StreamTick {
        source: DataSource::Hyperliquid,
        product_id: data.get("coin")?.as_str()?.to_owned(),
        quote: context_quote(data.get("ctx")?)?,
    })
}

fn parse_ticks(text: &str) -> Vec<StreamTick> {
    parse_tick(text).into_iter().collect()
}

impl QuoteStream for Hyperliquid {
    fn carries(&self, _: Market) -> bool {
        true
    }

    fn open(&self, products: &[VenueSymbol]) -> (Session, TickParser) {
        (subscribe(products), parse_ticks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn every_product_is_a_subscription_of_one_connection() {
        let products: Vec<_> = ["BTC", "xyz:SP500", "@107"]
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Hyperliquid, text))
            .collect();
        let messages: Vec<Value> = subscribe(&products)
            .subscribe
            .iter()
            .map(|message| serde_json::from_str(message).unwrap())
            .collect();
        assert_eq!(
            messages,
            [
                json!({"method": "subscribe", "subscription": {"type": "activeAssetCtx", "coin": "BTC"}}),
                json!({"method": "subscribe", "subscription": {"type": "activeAssetCtx", "coin": "xyz:SP500"}}),
                json!({"method": "subscribe", "subscription": {"type": "activeAssetCtx", "coin": "@107"}}),
            ]
        );
    }

    #[test]
    fn parses_a_perpetual_context_and_a_spot_one() {
        let perp = r#"{"channel":"activeAssetCtx","data":{"coin":"xyz:SP500","ctx":{"prevDayPx":"7165.2","dayNtlVlm":"735223786.8","markPx":"6978.6"}}}"#;
        let tick = parse_tick(perp).expect("tick");
        assert_eq!(tick.product_id, "xyz:SP500");
        assert_eq!(tick.quote.price, 6978.6);
        assert_eq!(tick.quote.previous_day_price, Some(7165.2));
        assert_eq!(tick.quote.volume_24h, Some(735_223_786.8));

        let spot = r#"{"channel":"activeSpotAssetCtx","data":{"coin":"@107","ctx":{"prevDayPx":"65.973","dayNtlVlm":"143513702.5","markPx":"59.077","coin":"@107"}}}"#;
        let tick = parse_tick(spot).expect("tick");
        assert_eq!(
            (tick.product_id.as_str(), tick.quote.price),
            ("@107", 59.077)
        );
    }

    #[test]
    fn answers_pongs_errors_and_priceless_markets_are_no_ticks() {
        for ignored in [
            r#"{"channel":"subscriptionResponse","data":{"method":"subscribe"}}"#,
            r#"{"channel":"pong"}"#,
            r#"{"channel":"error","data":"Invalid subscription"}"#,
            r#"{"channel":"activeAssetCtx","data":{"coin":"xyz:VIX","ctx":{"markPx":"0"}}}"#,
            r#"{"channel":"activeAssetCtx","data":{"coin":"BTC"}}"#,
            "not json",
        ] {
            assert!(parse_ticks(ignored).is_empty(), "{ignored}");
        }
    }
}
