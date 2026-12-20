//! Hyperliquid's `candle` channel: the forming candle of a market and interval, pushed whenever a
//! trade changes it. One connection carries every market asked for, because an address is given
//! few of them (ten). A subscription to a name Hyperliquid does not list closes the whole
//! connection, so the app streams no market its candle requests answered "unknown" for.

use super::Hyperliquid;
use super::klines::{interval, parse_candle};
use super::wire::{MAX_SUBSCRIPTIONS, channel_message, session};
use crate::venue::socket::Session;
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::json;

/// `None` when Hyperliquid has no candle of `base`.
fn sessions(symbols: &[VenueSymbol], base: Timeframe) -> Option<Vec<Session>> {
    let interval = interval(base)?;
    Some(
        symbols
            .chunks(MAX_SUBSCRIPTIONS)
            .map(|chunk| {
                session(chunk.iter().map(|symbol| {
                    json!({"type": "candle", "coin": symbol.as_str(), "interval": interval})
                }))
            })
            .collect(),
    )
}

/// `{"channel":"candle","data":{"t":…,"T":…,"s":"BTC","i":"1m","o":"…",…}}`. The volume is the
/// running total of the forming candle. Acknowledgements, errors and pongs carry no candle.
fn parse_kline(market: Market, text: &str, base: Timeframe) -> Option<(String, Kline)> {
    let (channel, data) = channel_message(text)?;
    if channel != "candle" {
        return None;
    }
    let kline = parse_candle(market, &data, base).ok()?;
    Some((data.get("s")?.as_str()?.to_owned(), kline))
}

const LISTINGS: [Listing; 2] = [
    Listing::spot(DataSource::Hyperliquid),
    Listing::new(DataSource::Hyperliquid, Market::Perpetual),
];

impl CandleStream for Hyperliquid {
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
        Some(
            CandleSockets::text(sessions(symbols, base)?, move |text| {
                parse_kline(market, text, base)
            })
            .carrying(
                symbols
                    .chunks(MAX_SUBSCRIPTIONS)
                    .map(<[_]>::to_vec)
                    .collect(),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
        texts
            .iter()
            .map(|text| VenueSymbol::new(DataSource::Hyperliquid, text))
            .collect()
    }

    #[test]
    fn every_market_shares_one_connection() {
        let sessions = sessions(&symbols(&["BTC", "xyz:SP500"]), Timeframe::HOUR_4).unwrap();
        assert_eq!(sessions.len(), 1, "an address has ten connections");
        assert_eq!(sessions[0].url, "wss://api.hyperliquid.xyz/ws");
        let subscribed: Vec<Value> = sessions[0]
            .subscribe
            .iter()
            .map(|message| serde_json::from_str(message).unwrap())
            .collect();
        assert_eq!(
            subscribed,
            [
                json!({"method": "subscribe", "subscription": {"type": "candle", "coin": "BTC", "interval": "4h"}}),
                json!({"method": "subscribe", "subscription": {"type": "candle", "coin": "xyz:SP500", "interval": "4h"}}),
            ]
        );
    }

    #[test]
    fn a_length_without_a_candle_has_no_session() {
        for base in [Timeframe::WEEK_1, Timeframe::MONTH_1, Timeframe::SECOND_1] {
            assert!(sessions(&symbols(&["BTC"]), base).is_none(), "{base}");
        }
    }

    #[test]
    fn parses_a_pushed_candle_under_the_name_it_was_asked_by() {
        let text = r#"{"channel":"candle","data":{"t":1795230240000,"T":1795230299999,"s":"xyz:SP500","i":"1m","o":"6978.6","c":"6978.1","h":"6979.4","l":"6978.0","v":"3.322","n":42}}"#;
        let (symbol, kline) =
            parse_kline(Market::Perpetual, text, Timeframe::MINUTE_1).expect("candle");
        assert_eq!(symbol, "xyz:SP500");
        assert_eq!(kline.open_time, 1_795_230_240_000);
        assert_eq!(kline.close_time, 1_795_230_299_999);
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close, kline.volume),
            (6978.6, 6979.4, 6978.0, 6978.1, 3.322)
        );
    }

    #[test]
    fn answers_pongs_errors_and_other_channels_are_not_candles() {
        for ignored in [
            r#"{"channel":"subscriptionResponse","data":{"method":"subscribe"}}"#,
            r#"{"channel":"pong"}"#,
            r#"{"channel":"error","data":"Invalid subscription"}"#,
            r#"{"channel":"candle","data":{"t":1,"s":"BTC","o":"x"}}"#,
            r#"{"channel":"candle","data":[]}"#,
            "not json",
        ] {
            assert!(
                parse_kline(Market::Perpetual, ignored, Timeframe::MINUTE_1).is_none(),
                "{ignored}"
            );
        }
    }
}
