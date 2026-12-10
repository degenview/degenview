//! Bitget's `candle<interval>` channels, spot and perpetuals on one public socket. A push
//! `{"action":"update","arg":{"instType":"SPOT","channel":"candle1m","instId":"BTCUSDT"},
//! "data":[[…],[…]]}` holds rows like REST's, oldest first: the last is the forming candle.

use super::Bitget;
use super::klines::{channel_interval, parse_row};
use super::wire::{instrument_type, listing, market_of, session};
use crate::venue::streams::{CandleFeed, CandleSockets, CandleStream};
use degenview_market_core::market::grammar::perpetual::{join_market, split_market};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};

/// `base` is the length the socket was asked for: a row does not say where its candle closes.
fn parse_kline(base: Timeframe, text: &str) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    let arg = value.get("arg")?;
    arg.get("channel")?.as_str()?.strip_prefix("candle")?;
    let market = market_of(arg.get("instType")?.as_str()?)?;
    let symbol = join_market(&arg.get("instId")?.as_str()?.to_uppercase(), market);
    let row = value.get("data")?.as_array()?.last()?;
    Some((symbol, parse_row(listing(market), row, base).ok()?))
}

const LISTINGS: [Listing; 2] = [Listing::spot(DataSource::Bitget), Listing::BITGET_PERPETUAL];

impl CandleStream for Bitget {
    fn listings(&self) -> &'static [Listing] {
        &LISTINGS
    }

    fn open(
        &self,
        listing: Listing,
        symbols: &[VenueSymbol],
        base: Timeframe,
    ) -> Option<CandleFeed> {
        let channel = format!("candle{}", channel_interval(base)?);
        let args: Vec<Value> = symbols
            .iter()
            .map(|symbol| {
                json!({
                    "instType": instrument_type(listing.market),
                    "channel": channel,
                    "instId": split_market(symbol.as_str()).0,
                })
            })
            .collect();
        Some(CandleFeed::Sockets(CandleSockets::text(
            vec![session(&args)],
            move |text| parse_kline(base, text),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;

    fn open(listing: Listing, symbol: &str, base: Timeframe) -> Option<CandleFeed> {
        let rig = Rig::new();
        Bitget::new(&rig.context()).open(
            listing,
            &[VenueSymbol::new(DataSource::Bitget, symbol)],
            base,
        )
    }

    #[test]
    fn a_market_is_subscribed_by_its_kind_and_the_channel_of_the_base_candle() {
        let sockets = open(Listing::BITGET_PERPETUAL, "BTCUSDT.P", Timeframe::DAY_1)
            .and_then(CandleFeed::sockets)
            .unwrap();
        let session = &sockets.sessions[0];
        assert_eq!(session.url, "wss://ws.bitget.com/v2/ws/public");
        let message: Value = serde_json::from_str(&session.subscribe[0]).unwrap();
        assert_eq!(
            message["args"],
            json!([{"instType": "USDT-FUTURES", "channel": "candle1Dutc", "instId": "BTCUSDT"}])
        );
        assert!(
            open(
                Listing::spot(DataSource::Bitget),
                "BTCUSDT",
                Timeframe::SECOND_1
            )
            .is_none()
        );
    }

    #[test]
    fn the_last_row_of_a_push_is_the_forming_candle() {
        let text = r#"{"action":"update","arg":{"instType":"USDT-FUTURES","channel":"candle1m","instId":"BTCUSDT"},"data":[["1796410920000","1","1","1","1","1","1","1"],["1796410980000","2","4","1","3","5","6","6"]],"ts":1}"#;
        let (symbol, kline) = parse_kline(Timeframe::MINUTE_1, text).expect("candle");
        assert_eq!(symbol, "BTCUSDT.P");
        assert_eq!(kline.open_time, 1_796_410_980_000);
        assert_eq!(kline.close_time, 1_796_411_039_999);
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close, kline.volume),
            (2.0, 4.0, 1.0, 3.0, 5.0)
        );
    }

    #[test]
    fn acknowledgements_errors_and_other_channels_are_not_candles() {
        for ignored in [
            r#"{"event":"subscribe","arg":{"instType":"SPOT","channel":"candle1m","instId":"BTCUSDT"}}"#,
            r#"{"event":"error","arg":{"instType":"SPOT","channel":"candle1m","instId":"NOPEUSDT"},"code":30001}"#,
            r#"{"arg":{"instType":"SPOT","channel":"ticker","instId":"BTCUSDT"},"data":[{}]}"#,
            r#"{"arg":{"instType":"SPOT","channel":"candle1m","instId":"BTCUSDT"},"data":[]}"#,
            r#"{"arg":{"instType":"COIN-FUTURES","channel":"candle1m","instId":"BTCUSD"},"data":[["1","1","1","1","1","1"]]}"#,
            "not json",
        ] {
            assert!(
                parse_kline(Timeframe::MINUTE_1, ignored).is_none(),
                "{ignored}"
            );
        }
    }
}
