//! BingX's kline channels, on the public socket of each market, one subscription a market and
//! candle length (`BTC-USDT@kline_1m`; spot names its lengths `1min`, `60min`, `2hour`). A
//! perpetual's push holds the forming candle as `{"s","data":[{"o","h","l","c","v","T"}]}`, `T`
//! being its open time; spot's as `{"data":{"s","K":{"t","o","h","l","c","v","i"}}}`, `t` being
//! its open time. One connection takes 200 topics, so more markets are split over several.

use super::BingX;
use super::klines::{Bar, interval, number, spot_channel_interval};
use super::wire::{TOPICS_PER_CONNECTION, id_of, native, session};
use crate::venue::streams::{CandleSockets, CandleStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Kline, Listing, Timeframe, VenueSymbol};
use serde_json::Value;

/// The market and candle a message holds, as the app names the market. `None` for what is not a
/// candle: an acknowledgement, a refusal, another channel.
fn parse_kline(market: Market, base: Timeframe, text: &str) -> Option<(String, Kline)> {
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("dataType")?.as_str()?.split_once("@kline_")?;
    let (symbol, bar) = match market {
        Market::Perpetual => {
            let row = value.get("data")?.as_array()?.last()?;
            (
                value.get("s")?.as_str()?,
                Bar {
                    open_time: row.get("T")?.as_i64()?,
                    open: number(row.get("o"))?,
                    high: number(row.get("h"))?,
                    low: number(row.get("l"))?,
                    close: number(row.get("c"))?,
                    volume: number(row.get("v"))?,
                },
            )
        }
        Market::Spot => {
            let data = value.get("data")?;
            let bar = data.get("K")?;
            (
                data.get("s")?.as_str()?,
                Bar {
                    open_time: bar.get("t")?.as_i64()?,
                    open: number(bar.get("o"))?,
                    high: number(bar.get("h"))?,
                    low: number(bar.get("l"))?,
                    close: number(bar.get("c"))?,
                    volume: number(bar.get("v"))?,
                },
            )
        }
    };
    Some((id_of(symbol, market), bar.into_kline(base)))
}

const LISTINGS: [Listing; 2] = [Listing::spot(DataSource::BingX), Listing::BINGX_PERPETUAL];

impl CandleStream for BingX {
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
        let channel = match market {
            Market::Spot => spot_channel_interval(base)?,
            Market::Perpetual => interval(base)?,
        };
        let carried: Vec<(String, &VenueSymbol)> = symbols
            .iter()
            .filter_map(|symbol| {
                let (name, _) = native(symbol.as_str())?;
                Some((format!("{name}@kline_{channel}"), symbol))
            })
            .collect();
        let mut sessions = Vec::new();
        let mut markets = Vec::new();
        for group in carried.chunks(TOPICS_PER_CONNECTION) {
            let topics: Vec<String> = group.iter().map(|(topic, _)| topic.clone()).collect();
            sessions.push(session(market, &topics));
            markets.push(group.iter().map(|(_, symbol)| (*symbol).clone()).collect());
        }
        Some(
            CandleSockets::text(sessions, move |text| parse_kline(market, base, text))
                .carrying(markets),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use serde_json::json;

    fn open(listing: Listing, symbols: &[&str], base: Timeframe) -> Option<CandleSockets> {
        let rig = Rig::new();
        let symbols: Vec<VenueSymbol> = symbols
            .iter()
            .map(|symbol| VenueSymbol::new(DataSource::BingX, symbol))
            .collect();
        BingX::new(&rig.context()).open(listing, &symbols, base)
    }

    #[test]
    fn each_market_is_subscribed_on_its_own_socket_under_its_own_names_for_the_length() {
        let swap = open(Listing::BINGX_PERPETUAL, &["BTCUSDT.P"], Timeframe::HOUR_1).unwrap();
        assert_eq!(
            swap.sessions[0].url,
            "wss://open-api-swap.bingx.com/swap-market"
        );
        let message: Value = serde_json::from_str(&swap.sessions[0].subscribe[0]).unwrap();
        assert_eq!(message["dataType"], json!("BTC-USDT@kline_1h"));
        let spot = open(
            Listing::spot(DataSource::BingX),
            &["BTCUSDT"],
            Timeframe::HOUR_1,
        )
        .unwrap();
        assert_eq!(spot.sessions[0].url, "wss://open-api-ws.bingx.com/market");
        let message: Value = serde_json::from_str(&spot.sessions[0].subscribe[0]).unwrap();
        assert_eq!(message["dataType"], json!("BTC-USDT@kline_60min"));
        assert!(open(Listing::BINGX_PERPETUAL, &["BTCUSDT.P"], Timeframe::DAY_1).is_none());
    }

    #[test]
    fn more_markets_than_a_connection_takes_are_split_over_several() {
        let names: Vec<String> = (0..450).map(|index| format!("COIN{index}USDT.P")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let sockets = open(Listing::BINGX_PERPETUAL, &names, Timeframe::MINUTE_1).unwrap();
        let sizes: Vec<usize> = sockets.sessions.iter().map(|s| s.subscribe.len()).collect();
        assert_eq!(sizes, [200, 200, 50]);
        let carried: Vec<usize> = sockets.markets.unwrap().iter().map(Vec::len).collect();
        assert_eq!(carried, [200, 200, 50]);
    }

    #[test]
    fn a_perpetual_push_is_the_forming_candle_named_as_the_app_names_it() {
        let text = r#"{"code":0,"dataType":"BTC-USDT@kline_1m","s":"BTC-USDT","data":[{"c":"45351.1","o":"45337.8","h":"45358.3","l":"45335.3","v":"1.8370","T":1797949140000}]}"#;
        let (symbol, kline) =
            parse_kline(Market::Perpetual, Timeframe::MINUTE_1, text).expect("candle");
        assert_eq!(symbol, "BTCUSDT.P");
        assert_eq!(kline.open_time, 1_797_949_140_000);
        assert_eq!(kline.close_time, 1_797_949_199_999);
        assert_eq!(
            (kline.open, kline.high, kline.low, kline.close, kline.volume),
            (45_337.8, 45_358.3, 45_335.3, 45_351.1, 1.837)
        );
    }

    #[test]
    fn a_spot_push_holds_its_candle_under_k() {
        let text = r#"{"code":0,"data":{"E":1797949500822,"K":{"T":1797949559999,"c":"45341.569","h":"45341.569","i":"1min","l":"45337.421","n":1,"o":"45337.421","q":"1071.5","s":"BTC-USDT","t":1797949500000,"v":"0.023632"},"e":"kline","s":"BTC-USDT"},"dataType":"BTC-USDT@kline_1min","success":true,"timestamp":1797949500822}"#;
        let (symbol, kline) = parse_kline(Market::Spot, Timeframe::MINUTE_1, text).expect("candle");
        assert_eq!(symbol, "BTCUSDT");
        assert_eq!(kline.open_time, 1_797_949_500_000);
        assert_eq!(kline.close_time, 1_797_949_559_999);
        assert_eq!(kline.volume, 0.023632);
    }

    #[test]
    fn acknowledgements_refusals_and_other_channels_are_not_candles() {
        for ignored in [
            r#"{"id":"BTC-USDT@kline_1m","code":0,"msg":"","dataType":"","data":null}"#,
            r#"{"id":"X","code":80403,"msg":"your topic num over max 200","dataType":"","data":null}"#,
            r#"{"code":0,"dataType":"BTC-USDT@ticker","data":{"s":"BTC-USDT","c":"1"}}"#,
            r#"{"code":0,"dataType":"BTC-USDT@kline_1m","s":"BTC-USDT","data":[]}"#,
            "Ping",
            "not json",
        ] {
            assert!(
                parse_kline(Market::Perpetual, Timeframe::MINUTE_1, ignored).is_none(),
                "{ignored}"
            );
        }
    }
}
