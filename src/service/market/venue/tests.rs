//! What each venue can do, written out: a venue that gains or loses a capability changes one of
//! these lists, and that is a change to look at. Everything the app lists about its venues (the
//! ones that stream, the lane of a request, how long candles are held) is read from the venues, so
//! these are the lists the readers see.

use super::Venue;
use super::candles::CandleRequest;
use super::info::Caching;
use crate::model::exchange::{Exchange, Market};
use crate::model::{DataSource, Listing, Timeframe};
use crate::service::market::error::ErrorKind;
use crate::service::market::ports::fakes::Rig;
use crate::service::market::ports::http::{Pace, Request};
use crate::service::market::venues::Venues;
use DataSource::{
    Alpaca, Binance, Bybit, CoinGecko, CoinMarketCap, Coinbase, DexScreener, Gate, Kalshi, Kraken,
    Mexc, Oanda, Okx, Polymarket,
};
use std::time::Duration;

fn venues() -> Venues {
    Venues::new(&Rig::new().context())
}

/// The sources whose venue has the capability, in the order the pickers list them.
fn having(capability: impl Fn(&dyn Venue) -> bool) -> Vec<DataSource> {
    venues()
        .all()
        .filter(|venue| capability(*venue))
        .map(|venue| venue.info().id)
        .collect()
}

#[test]
fn every_source_has_the_venue_that_names_it() {
    let venues = venues();
    for source in DataSource::ALL {
        assert_eq!(venues.venue(source).info().id, source);
    }
    assert_eq!(venues.all().count(), DataSource::ALL.len());
}

#[test]
fn a_time_range_of_candles_is_asked_of_ten_venues() {
    assert_eq!(
        having(|venue| venue.candles().serves_ranges()),
        [
            Binance,
            Coinbase,
            Okx,
            Kraken,
            Bybit,
            Gate,
            Mexc,
            DexScreener,
            Alpaca,
            Oanda
        ]
    );
}

#[test]
fn a_venue_without_a_time_range_refuses_one_asked_of_it_directly_and_makes_no_request() {
    let rig = Rig::new();
    let venues = Venues::new(&rig.context());
    for venue in venues.all() {
        let source = venue.info().id;
        let symbol = crate::model::VenueSymbol::new(source, "x");
        let request = CandleRequest::between(&symbol, Timeframe::HOUR_1, 0, 1, 1);
        let asked_before = rig.http.urls().len();
        let refused = venue
            .candles()
            .fetch(&request)
            .is_err_and(|error| error.kind == ErrorKind::NoTimeRange);
        assert_eq!(refused, !venue.candles().serves_ranges(), "{source:?}");
        if refused {
            assert_eq!(rig.http.urls().len(), asked_before, "{source:?}");
        }
    }
}

#[test]
fn the_service_gives_the_same_answer_to_a_time_range() {
    for source in [CoinGecko, Polymarket, Kalshi, CoinMarketCap] {
        let symbol = crate::model::VenueSymbol::new(source, "x");
        let error = crate::service::fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::HOUR_1,
            0,
            1,
            1,
        ))
        .expect_err("no range");
        assert_eq!(error.kind, ErrorKind::NoTimeRange, "{source:?}");
    }
}

#[test]
fn a_chart_takes_its_forming_candle_from_a_socket_on_six_venues_and_seven_listings() {
    assert_eq!(
        having(|venue| venue.candle_stream().is_some()),
        [Binance, Okx, Kraken, Bybit, Gate, Mexc]
    );
    assert_eq!(
        crate::service::candle_stream_listings().collect::<Vec<_>>(),
        [
            Listing::spot(Binance),
            Listing::BINANCE_PERPETUAL,
            Listing::spot(Okx),
            Listing::spot(Kraken),
            Listing::spot(Bybit),
            Listing::spot(Gate),
            Listing::spot(Mexc),
        ]
    );
}

#[test]
fn a_listing_streams_its_candles_only_where_its_venue_follows_that_market() {
    for listing in crate::service::candle_stream_listings() {
        assert!(crate::service::streams_candles(listing), "{listing:?}");
    }
    assert!(!crate::service::streams_candles(Listing::new(
        Okx,
        Market::Perpetual
    )));
    assert!(!crate::service::streams_candles(Listing::spot(Alpaca)));
}

#[test]
fn older_candles_can_be_had_where_they_could_when_the_sources_were_listed_by_hand() {
    // The hand list: every exchange, Kraken once (it holds 720 candles), and GeckoTerminal's
    // pools while a page of the base candles is short of its 180 days (from 1m up to the 8h
    // folded from 4h; no seconds, and 12h and longer are first-fetch cap); no line chart.
    let exchanges = [
        Binance, Coinbase, Okx, Kraken, Bybit, Gate, Mexc, Alpaca, Oanda,
    ];
    let pools = [
        Timeframe::MINUTE_1,
        Timeframe::MINUTE_5,
        Timeframe::MINUTE_15,
        Timeframe::MINUTE_30,
        Timeframe::HOUR_1,
        Timeframe::HOUR_4,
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
                crate::service::pages_back(source, timeframe),
                expected,
                "{source:?} {timeframe}"
            );
        }
    }
}

#[test]
fn watchlist_prices_come_from_a_ticker_socket_on_five_venues() {
    assert_eq!(
        having(|venue| venue.quote_stream().is_some()),
        [Coinbase, Okx, Kraken, Bybit, Gate]
    );
}

#[test]
fn only_dexscreener_finds_the_network_of_a_pool() {
    assert_eq!(having(|venue| venue.pool_chains().is_some()), [DexScreener]);
}

#[test]
fn each_venue_carries_as_many_markets_a_request_as_its_api_takes() {
    let venues = venues();
    let batch = |source: DataSource, market: Market| {
        venues
            .venue(source)
            .quotes()
            .map(|quotes| quotes.batch_size(market))
    };
    let expected = [
        (Binance, Some(100)),
        (Coinbase, Some(20)),
        (Okx, Some(2_000)),
        (Kraken, Some(100)),
        (Bybit, Some(2_000)),
        (Gate, Some(2_500)),
        (Mexc, Some(2_500)),
        (CoinGecko, Some(250)),
        (DexScreener, Some(30)),
        (Alpaca, Some(200)),
        (Oanda, Some(100)),
        (Polymarket, Some(100)),
        (Kalshi, Some(100)),
        (CoinMarketCap, None),
    ];
    assert_eq!(expected.map(|(source, _)| source), DataSource::ALL);
    for (source, size) in expected {
        assert_eq!(batch(source, Market::Spot), size, "{source:?}");
    }
    // The futures API ignores a list: one call answers every market.
    assert_eq!(batch(Binance, Market::Perpetual), Some(usize::MAX));
}

#[test]
fn every_venue_has_prices_for_a_watchlist_but_coinmarketcap() {
    assert_eq!(having(|venue| venue.quotes().is_none()), [CoinMarketCap]);
}

#[test]
fn only_polymarket_ranks_its_busiest_markets() {
    assert_eq!(having(|venue| venue.trending().is_some()), [Polymarket]);
    assert!(crate::service::supports_trending(Polymarket));
    assert!(!crate::service::supports_trending(Kalshi));
    assert_eq!(crate::service::trending(Kalshi, 5).unwrap(), []);
}

#[test]
fn gate_and_mexc_name_the_assets_they_list() {
    assert_eq!(having(|venue| venue.asset_names().is_some()), [Gate, Mexc]);
}

#[test]
fn a_request_to_a_host_with_a_schedule_waits_in_a_lane_of_its_own() {
    let paced: Vec<_> = venues()
        .all()
        .filter_map(|venue| Some((venue.info().id, venue.info().pace()?)))
        .collect();
    assert_eq!(
        paced,
        [
            (Kraken, Pace::Kraken),
            (CoinGecko, Pace::CoinGecko),
            (DexScreener, Pace::GeckoTerminal),
        ]
    );
}

#[test]
fn a_request_waits_on_the_schedule_the_venue_says_its_host_keeps() {
    let venues = venues();
    let pace =
        |source: DataSource, url: &str| venues.venue(source).info().paced(Request::get(url)).pace;
    assert_eq!(
        pace(Kraken, "https://api.kraken.com/0/public/OHLC?pair=XBTUSD"),
        Some(Pace::Kraken)
    );
    assert_eq!(
        pace(CoinGecko, "https://api.coingecko.com/api/v3/coins/markets"),
        Some(Pace::CoinGecko)
    );
    // DEXScreener's own API keeps no schedule; the GeckoTerminal behind its candles does.
    assert_eq!(
        pace(
            DexScreener,
            "https://api.geckoterminal.com/api/v2/networks/eth/pools/0xabc/ohlcv/hour"
        ),
        Some(Pace::GeckoTerminal)
    );
    assert_eq!(
        pace(
            DexScreener,
            "https://api.dexscreener.com/latest/dex/search?q=pepe"
        ),
        None
    );
    // A host of another venue is none of this venue's.
    assert_eq!(pace(Kraken, "https://api.coingecko.com/api/v3/ping"), None);
    assert_eq!(pace(Binance, "https://api.kraken.com/0/public/Time"), None);
    for venue in venues.all() {
        let paces: Vec<Pace> = venue
            .info()
            .paced_hosts
            .iter()
            .map(|paced| paced.pace)
            .collect();
        assert!(
            paces.iter().all(|pace| *pace == paces[0]),
            "{:?} has one lane to run on",
            venue.info().id
        );
    }
}

#[test]
fn the_sources_whose_candles_are_held_are_the_ones_that_were_hand_listed() {
    let held = |source: DataSource| venues().venue(source).info().caching;
    let always = |seconds| Caching::Always(Duration::from_secs(seconds));
    assert_eq!(held(CoinGecko), always(120));
    assert_eq!(held(DexScreener), always(30));
    for source in [Coinbase, Okx, Alpaca] {
        assert_eq!(held(source), always(0), "{source:?}");
    }
    for source in [Binance, Bybit, Gate, Mexc] {
        assert_eq!(held(source), Caching::WhenFolded, "{source:?}");
    }
    for source in [Kraken, Oanda, Polymarket, Kalshi, CoinMarketCap] {
        assert_eq!(held(source), Caching::Never, "{source:?}");
    }
}

#[test]
fn an_exchange_is_a_venue_that_says_so_and_the_model_names_the_same_ones() {
    let venues = venues();
    assert_eq!(having(|venue| venue.exchange().is_some()), [Binance, Bybit]);
    for source in DataSource::ALL {
        let venue = venues.venue(source).exchange();
        let Some(exchange) = Exchange::of(source) else {
            assert!(venue.is_none(), "{source:?}");
            continue;
        };
        let venue = venue.unwrap_or_else(|| panic!("{source:?} is an exchange"));
        assert!(
            std::ptr::addr_eq(venue, venues.exchange(exchange)),
            "{exchange:?} is found the same way by its source and by itself"
        );
    }
}

#[test]
fn binance_serves_a_book_for_spot_and_for_its_perpetual() {
    let venues = venues();
    let depth = venues.exchange(Exchange::Binance).depth();
    let spot = depth.book(Market::Spot);
    let perpetual = depth.book(Market::Perpetual);
    assert_ne!(
        spot.sessions("BTCUSDT").book.url,
        perpetual.sessions("BTCUSDT").book.url
    );
}
