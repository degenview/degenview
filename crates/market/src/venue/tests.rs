//! What each venue can do, written out: a venue that gains or loses a capability changes one of
//! these lists, and that is a change to look at. Everything the app lists about its venues (the
//! ones that stream, the lane of a request, how long candles are held) is read from the venues, so
//! these are the lists the readers see.

use super::Venue;
use super::candles::CandleRequest;
use super::info::Caching;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::ports::http::Pace;
use crate::venues::Venues;
use DataSource::{
    Alpaca, Binance, BingX, Biquote, Bitget, Bitpanda, Bitstamp, Bitvavo, Bybit, CoinGecko,
    CoinMarketCap, Coinbase, CryptoCap, Custom, Deriv, DexScreener, DxFeed, Formula, Gate,
    Hyperliquid, Ibkr, Kalshi, Kraken, KuCoin, MetaTrader, Mexc, Moex, Oanda, Okx, Pionex,
    Polymarket, Robinhood, Tiingo, TwelveData, Vci, Yahoo,
};
use degenview_market_core::exchange::{Exchange, ExchangeMarket, Market};
use degenview_market_core::{DataSource, Listing, Timeframe};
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
fn a_time_range_of_candles_is_asked_of_thirty_two_venues() {
    assert_eq!(
        having(|venue| venue.candles().serves_ranges()),
        [
            Binance,
            Coinbase,
            Okx,
            Kraken,
            Bybit,
            Bitget,
            KuCoin,
            BingX,
            Gate,
            Mexc,
            Pionex,
            Bitvavo,
            Bitstamp,
            Bitpanda,
            Robinhood,
            Hyperliquid,
            DexScreener,
            Alpaca,
            Yahoo,
            Ibkr,
            Oanda,
            Tiingo,
            TwelveData,
            DxFeed,
            Biquote,
            MetaTrader,
            Deriv,
            Vci,
            Moex,
            CryptoCap,
            Formula,
            Custom
        ]
    );
}

#[test]
fn a_venue_without_a_time_range_refuses_one_asked_of_it_directly_and_makes_no_request() {
    let rig = Rig::new();
    let venues = Venues::new(&rig.context());
    for venue in venues.all() {
        let source = venue.info().id;
        let symbol = degenview_market_core::VenueSymbol::new(source, "x");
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
fn a_chart_takes_its_forming_candle_from_a_socket_on_seventeen_venues_and_twenty_three_listings() {
    assert_eq!(
        having(|venue| venue.candle_stream().is_some()),
        [
            Binance,
            Okx,
            Kraken,
            Bybit,
            Bitget,
            KuCoin,
            BingX,
            Gate,
            Mexc,
            Pionex,
            Bitvavo,
            Bitstamp,
            Hyperliquid,
            Tiingo,
            DxFeed,
            Biquote,
            Deriv
        ]
    );
    let listings: Vec<Listing> = venues()
        .all()
        .filter_map(Venue::candle_stream)
        .flat_map(|stream| stream.listings().iter().copied())
        .collect();
    assert_eq!(
        listings,
        [
            Listing::spot(Binance),
            Listing::BINANCE_PERPETUAL,
            Listing::spot(Okx),
            Listing::spot(Kraken),
            Listing::spot(Bybit),
            Listing::BYBIT_PERPETUAL,
            Listing::spot(Bitget),
            Listing::BITGET_PERPETUAL,
            Listing::spot(KuCoin),
            Listing::spot(BingX),
            Listing::BINGX_PERPETUAL,
            Listing::spot(Gate),
            Listing::spot(Mexc),
            Listing::spot(Pionex),
            Listing::PIONEX_PERPETUAL,
            Listing::spot(Bitvavo),
            Listing::spot(Bitstamp),
            Listing::spot(Hyperliquid),
            Listing::new(Hyperliquid, Market::Perpetual),
            Listing::spot(Tiingo),
            Listing::spot(DxFeed),
            Listing::spot(Biquote),
            Listing::spot(Deriv),
        ]
    );
}

#[test]
fn watchlist_prices_come_from_a_ticker_socket_on_seventeen_venues() {
    assert_eq!(
        having(|venue| venue.quote_stream().is_some()),
        [
            Coinbase,
            Okx,
            Kraken,
            Bybit,
            Bitget,
            KuCoin,
            BingX,
            Gate,
            Pionex,
            Bitvavo,
            Bitstamp,
            Hyperliquid,
            Alpaca,
            Tiingo,
            DxFeed,
            Biquote,
            Deriv
        ]
    );
}

#[test]
fn tiingo_metatrader_and_the_users_series_answer_a_glance_from_what_is_kept() {
    assert_eq!(
        having(|venue| venue.kept().is_some()),
        [Tiingo, MetaTrader, Custom]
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
        (Bitget, Some(5_000)),
        (KuCoin, Some(2_500)),
        (BingX, Some(5_000)),
        (Gate, Some(2_500)),
        (Mexc, Some(2_500)),
        (Pionex, Some(2_500)),
        (Bitvavo, Some(2_500)),
        (Bitstamp, Some(2_500)),
        (Bitpanda, Some(100)),
        (Robinhood, Some(50)),
        (Hyperliquid, Some(2_000)),
        (CoinGecko, Some(250)),
        (DexScreener, Some(30)),
        (Alpaca, Some(200)),
        (Yahoo, Some(50)),
        (Ibkr, Some(50)),
        (Oanda, Some(100)),
        (Tiingo, Some(100)),
        (TwelveData, Some(30)),
        (DxFeed, Some(50)),
        (Biquote, Some(50)),
        (MetaTrader, Some(50)),
        (Deriv, Some(50)),
        (Vci, Some(500)),
        (Moex, Some(100)),
        (CryptoCap, Some(usize::MAX)),
        (Polymarket, Some(100)),
        (Kalshi, Some(100)),
        (CoinMarketCap, None),
        (Formula, Some(usize::MAX)),
        // Nothing is requested, so nothing is batched.
        (Custom, Some(usize::MAX)),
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
    assert_eq!(
        having(|venue| venue.option_chains().is_some()),
        [Alpaca, Yahoo, Ibkr]
    );
}

#[test]
fn only_coingecko_ranks_coins_by_market_cap() {
    assert_eq!(having(|venue| venue.coins().is_some()), [CoinGecko]);
}

#[test]
fn the_venues_that_name_the_assets_they_list() {
    assert_eq!(
        having(|venue| venue.asset_names().is_some()),
        [
            KuCoin, Gate, Mexc, Bitvavo, Bitpanda, Robinhood, TwelveData, Biquote, Vci, Moex
        ]
    );
}

#[test]
fn a_request_to_a_host_with_a_schedule_waits_in_a_lane_of_its_own() {
    let paced: Vec<_> = venues()
        .all()
        .filter_map(|venue| Some((venue.info().id, venue.info().pace?)))
        .collect();
    assert_eq!(
        paced,
        [
            (
                Binance,
                Pace::Binance {
                    futures: false,
                    weight: 1
                }
            ),
            (Kraken, Pace::Kraken),
            (Pionex, Pace::Pionex { weight: 1 }),
            (CoinGecko, Pace::CoinGecko),
            (DexScreener, Pace::GeckoTerminal),
            (Alpaca, Pace::Alpaca { waits: true }),
            (Tiingo, Pace::Tiingo),
            (TwelveData, Pace::TwelveData { per_minute: 8 }),
            (Deriv, Pace::Deriv),
            (CryptoCap, Pace::CryptoCap),
        ]
    );
}

#[test]
fn the_sources_whose_candles_are_held_are_the_ones_that_were_hand_listed() {
    let held = |source: DataSource| venues().venue(source).info().caching;
    let always = |seconds| Caching::Always(Duration::from_secs(seconds));
    assert_eq!(held(CoinGecko), always(120));
    assert_eq!(held(DexScreener), always(30));
    assert_eq!(held(TwelveData), always(30), "a credit a request");
    for source in [
        Coinbase,
        Okx,
        Bitpanda,
        Robinhood,
        Hyperliquid,
        Alpaca,
        Yahoo,
        Ibkr,
        Deriv,
    ] {
        assert_eq!(held(source), always(0), "{source:?}");
    }
    assert_eq!(held(Tiingo), always(1), "drawn from the archive");
    for source in [Binance, Bybit, Gate, Mexc, Bitvavo, Bitstamp] {
        assert_eq!(held(source), Caching::WhenFolded, "{source:?}");
    }
    for source in [
        Kraken,
        Oanda,
        Biquote,
        CryptoCap,
        Polymarket,
        Kalshi,
        CoinMarketCap,
        Custom,
    ] {
        assert_eq!(held(source), Caching::Never, "{source:?}");
    }
}

#[test]
fn an_exchange_is_a_venue_that_says_so_and_the_model_names_the_same_ones() {
    let venues = venues();
    assert_eq!(
        having(|venue| venue.exchange().is_some()),
        [Binance, Bybit, Bitvavo]
    );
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
fn the_taker_flow_follows_the_markets_the_model_lists_and_only_derivative_exchanges_liquidate() {
    let venues = venues();
    for exchange in [Exchange::Binance, Exchange::Bybit, Exchange::Bitvavo] {
        let listed = ExchangeMarket::TAKER_FLOW
            .iter()
            .any(|market| market.exchange == exchange);
        let venue = venues.exchange(exchange);
        assert_eq!(venue.taker_flow().is_some(), listed, "{exchange:?}");
        assert!(listed, "{exchange:?} is in the taker flow");
        assert_eq!(
            venue.liquidations().is_some(),
            exchange != Exchange::Bitvavo,
            "{exchange:?}"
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

#[test]
fn the_exchanges_publish_their_price_steps() {
    assert_eq!(
        having(|venue| venue.price_steps().is_some()),
        [
            Binance, Coinbase, Okx, Kraken, Bybit, Bitget, KuCoin, BingX, Gate, Mexc, Pionex,
            Bitvavo, Bitstamp, Bitpanda, Robinhood
        ]
    );
}

/// A source, its market, the answers to its list requests and the step they give.
type Case = (
    DataSource,
    &'static str,
    &'static [(&'static str, &'static str)],
    f64,
);

#[test]
fn a_price_step_is_read_from_each_exchanges_own_list() {
    let cases: [Case; 18] = [
        (
            Binance,
            "BTCUSDT",
            &[(
                "exchangeInfo",
                r#"{"symbols":[{"symbol":"BTCUSDT","status":"TRADING","baseAsset":"BTC","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.01000000"}]}]}"#,
            )],
            0.01,
        ),
        (
            Binance,
            "BTCUSDT.P",
            &[(
                "exchangeInfo",
                r#"{"symbols":[{"symbol":"BTCUSDT","status":"TRADING","contractType":"PERPETUAL","baseAsset":"BTC","quoteAsset":"USDT","filters":[{"filterType":"PRICE_FILTER","tickSize":"0.10"}]}]}"#,
            )],
            0.1,
        ),
        (
            Coinbase,
            "PEPE-USD",
            &[(
                "/products",
                r#"[{"id":"PEPE-USD","base_currency":"PEPE","quote_currency":"USD","status":"online","quote_increment":"0.0000000001"}]"#,
            )],
            1e-10,
        ),
        (
            Okx,
            "PEPE-USDT",
            &[(
                "instType=SPOT",
                r#"{"code":"0","data":[{"instId":"PEPE-USDT","baseCcy":"PEPE","quoteCcy":"USDT","state":"live","tickSz":"0.000000001"}]}"#,
            )],
            1e-9,
        ),
        (
            Kraken,
            "BTC/USD",
            &[(
                "AssetPairs",
                r#"{"error":[],"result":{"XXBTZUSD":{"wsname":"XBT/USD","status":"online","pair_decimals":1,"tick_size":"1.0"}}}"#,
            )],
            0.1,
        ),
        (
            Bybit,
            "BTCUSDT",
            &[(
                "category=spot",
                r#"{"retCode":0,"result":{"list":[{"symbol":"BTCUSDT","status":"Trading","baseCoin":"BTC","quoteCoin":"USDT","priceFilter":{"tickSize":"0.5"}}]}}"#,
            )],
            0.5,
        ),
        (
            Bitget,
            "BTCUSDT",
            &[(
                "public/symbols",
                r#"{"code":"00000","data":[{"symbol":"BTCUSDT","status":"online","baseCoin":"BTC","quoteCoin":"USDT","pricePrecision":"2"}]}"#,
            )],
            0.01,
        ),
        (
            Bitget,
            "BTCUSDT.P",
            &[(
                "contracts",
                r#"{"code":"00000","data":[{"symbol":"BTCUSDT","symbolType":"perpetual","symbolStatus":"normal","baseCoin":"BTC","quoteCoin":"USDT","pricePlace":"1","priceEndStep":"5"}]}"#,
            )],
            0.5,
        ),
        (
            KuCoin,
            "BTC-USDT",
            &[
                (
                    "v2/symbols",
                    r#"{"code":"200000","data":[{"symbol":"BTC-USDT","baseCurrency":"BTC","quoteCurrency":"USDT","enableTrading":true,"priceIncrement":"0.1"}]}"#,
                ),
                ("v3/currencies", r#"{"code":"200000","data":[]}"#),
            ],
            0.1,
        ),
        (
            BingX,
            "BTCUSDT",
            &[(
                "common/symbols",
                r#"{"code":0,"data":{"symbols":[{"symbol":"BTC-USDT","status":1,"tickSize":1e-06}]}}"#,
            )],
            1e-6,
        ),
        (
            BingX,
            "BTCUSDT.P",
            &[(
                "quote/contracts",
                r#"{"code":0,"data":[{"symbol":"BTC-USDT","status":1,"pricePrecision":1}]}"#,
            )],
            0.1,
        ),
        (
            Pionex,
            "BTCUSDT",
            &[
                (
                    "common/symbols?type=SPOT",
                    r#"{"result":true,"data":{"symbols":[{"symbol":"BTC_USDT","enable":true,"quotePrecision":2}]}}"#,
                ),
                (
                    "market/tickers?type=SPOT",
                    r#"{"result":true,"data":{"tickers":[{"symbol":"BTC_USDT"}]}}"#,
                ),
            ],
            0.01,
        ),
        (
            Gate,
            "BTC_USDT",
            &[(
                "currency_pairs",
                r#"[{"id":"BTC_USDT","base":"BTC","quote":"USDT","trade_status":"tradable","precision":12}]"#,
            )],
            1e-12,
        ),
        (
            Mexc,
            "BTCUSDT",
            &[(
                "exchangeInfo",
                r#"{"symbols":[{"symbol":"BTCUSDT","status":"1","isSpotTradingAllowed":true,"baseAsset":"BTC","quoteAsset":"USDT","quotePrecision":2}]}"#,
            )],
            0.01,
        ),
        (
            Bitvavo,
            "BTC-EUR",
            &[
                (
                    "/markets",
                    r#"[{"market":"BTC-EUR","status":"trading","base":"BTC","quote":"EUR","tickSize":"1.00"}]"#,
                ),
                ("/assets", "[]"),
            ],
            1.0,
        ),
        (
            Bitstamp,
            "BTCEUR",
            &[(
                "/markets/",
                r#"[{"market_symbol":"btceur","base_currency":"BTC","counter_currency":"EUR","market_type":"SPOT","trading":"Enabled","counter_decimals":0}]"#,
            )],
            1.0,
        ),
        (
            Bitpanda,
            "BTC-EUR",
            &[
                (
                    "/pairs",
                    r#"[{"pair":"BTC-EUR","baseAsset":"BTC","quoteAsset":"EUR","tickSize":"0.01"}]"#,
                ),
                ("/assets", "[]"),
            ],
            0.01,
        ),
        (
            Robinhood,
            "BTC-USD",
            &[(
                "currency_pairs",
                r#"{"next":null,"results":[{"symbol":"BTC-USD","tradability":"tradable","min_order_price_increment":"0.010000000000000000"}]}"#,
            )],
            0.01,
        ),
    ];
    for (source, symbol, answers, step) in cases {
        let rig = Rig::new();
        rig.credentials.save_bitpanda("key");
        for (fragment, body) in answers {
            rig.http.on(fragment, body);
        }
        let venues = Venues::new(&rig.context());
        let steps = venues.venue(source).price_steps().unwrap();
        assert_eq!(
            steps.price_step(symbol),
            Ok(Some(step)),
            "{source:?} {symbol}"
        );
    }
}
