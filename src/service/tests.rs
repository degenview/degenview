//! The functions of `service` that answer from the app's venues. What each venue can do is written
//! out in `crates/market/src/venue/tests.rs`; these check that what the app lists and asks follows it.

use crate::service::{
    candle_stream_listings, fetch_candles, for_source, pages_back, streams_candles,
    supports_trending, trending, venues,
};
use DataSource::{
    Alpaca, Binance, Bitget, Bitstamp, Bitvavo, Bybit, CoinGecko, CoinMarketCap, Coinbase,
    DexScreener, Formula, Gate, Hyperliquid, Kalshi, Kraken, KuCoin, Mexc, Oanda, Okx, Polymarket,
    Tiingo, Yahoo,
};
use degenview_market::error::ErrorKind;
use degenview_market::venue::Venue;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};

#[test]
fn the_app_lists_the_listings_that_stream_from_its_venues() {
    let from_the_venues: Vec<Listing> = venues()
        .filter_map(Venue::candle_stream)
        .flat_map(|stream| stream.listings().iter().copied())
        .collect();
    assert!(!from_the_venues.is_empty());
    assert_eq!(
        candle_stream_listings().collect::<Vec<_>>(),
        from_the_venues
    );
}

#[test]
fn the_app_asks_the_venue_behind_a_source() {
    for source in DataSource::ALL {
        assert_eq!(for_source(source).info().id, source);
    }
    assert_eq!(venues().count(), DataSource::ALL.len());
}

#[test]
fn only_polymarket_ranks_its_busiest_markets_for_the_app() {
    assert!(supports_trending(Polymarket));
    assert!(!supports_trending(Kalshi));
    assert_eq!(trending(Kalshi, 5).unwrap(), []);
}

#[test]
fn the_service_gives_the_same_answer_to_a_time_range() {
    for source in [CoinGecko, Polymarket, Kalshi, CoinMarketCap] {
        let symbol = VenueSymbol::new(source, "x");
        let error = fetch_candles(&CandleRequest::between(&symbol, Timeframe::HOUR_1, 0, 1, 1))
            .expect_err("no range");
        assert_eq!(error.kind, ErrorKind::NoTimeRange, "{source:?}");
    }
}

#[test]
fn a_listing_streams_its_candles_only_where_its_venue_follows_that_market() {
    for listing in candle_stream_listings() {
        assert!(streams_candles(listing), "{listing:?}");
    }
    assert!(!streams_candles(Listing::new(Okx, Market::Perpetual)));
    assert!(!streams_candles(Listing::spot(Alpaca)));
}

#[test]
fn older_candles_can_be_had_where_they_could_when_the_sources_were_listed_by_hand() {
    // The hand list: every exchange and Tiingo's archive, Kraken once (it holds 720 candles), and GeckoTerminal's
    // pools while a page of the base candles is short of its 180 days (from 1m up to the 8h
    // folded from 4h; no seconds, and 12h and longer are first-fetch cap); no line chart.
    let exchanges = [
        Binance,
        Coinbase,
        Okx,
        Kraken,
        Bybit,
        Bitget,
        KuCoin,
        Gate,
        Mexc,
        Bitvavo,
        Bitstamp,
        Hyperliquid,
        Alpaca,
        Yahoo,
        Oanda,
        Tiingo,
        // As far back as its legs go.
        Formula,
    ];
    let pools = [
        Timeframe::MINUTE_1,
        Timeframe::MINUTE_2,
        Timeframe::MINUTE_3,
        Timeframe::MINUTE_5,
        Timeframe::MINUTE_10,
        Timeframe::MINUTE_15,
        Timeframe::MINUTE_30,
        Timeframe::HOUR_1,
        Timeframe::HOUR_2,
        Timeframe::HOUR_3,
        Timeframe::HOUR_4,
        Timeframe::HOUR_6,
        Timeframe::HOUR_8,
    ];
    for source in DataSource::ALL {
        for timeframe in Timeframe::PRESETS {
            let expected = match source {
                source if exchanges.contains(&source) => true,
                DexScreener => pools.contains(&timeframe),
                _ => false,
            };
            assert_eq!(
                pages_back(source, timeframe),
                expected,
                "{source:?} {timeframe}"
            );
        }
    }
}
