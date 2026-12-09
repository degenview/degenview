use super::CTrader;
use super::wire::payload_type;
use crate::error::ErrorKind;
use crate::ports::ctrader::{CTraderSpotEvent, CTraderSubscription};
use crate::ports::fakes::Rig;
use crate::venue::Venue;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn demo_login() -> CTraderCredentials {
    CTraderCredentials {
        client_id: "cid".into(),
        client_secret: "csec".into(),
        access_token: "atok".into(),
        refresh_token: "rtok".into(),
        account_id: String::new(),
        environment: CTraderEnvironment::Demo,
    }
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::CTrader, text)
}

fn venue(rig: &Rig) -> CTrader {
    CTrader::new(&rig.context())
}

fn queue_catalog(rig: &Rig) {
    rig.ctrader
        .on(
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_RES,
            json!({
                "ctidTraderAccount": [
                    { "ctidTraderAccountId": 42_001, "traderLogin": 77_001, "isLive": false },
                    { "ctidTraderAccountId": 99_001, "traderLogin": 88_001, "isLive": true }
                ]
            }),
        )
        .on(
            payload_type::ASSET_LIST_REQ,
            payload_type::ASSET_LIST_RES,
            json!({
                "asset": [
                    { "assetId": 1, "name": "EUR" },
                    { "assetId": 2, "name": "USD" },
                    { "assetId": 3, "name": "XAU" },
                    { "assetId": 4, "name": "BTC" }
                ]
            }),
        )
        .on(
            payload_type::SYMBOLS_LIST_REQ,
            payload_type::SYMBOLS_LIST_RES,
            json!({
                "symbol": [
                    {
                        "symbolId": 1,
                        "symbolName": "EURUSD",
                        "enabled": true,
                        "baseAssetId": 1,
                        "quoteAssetId": 2,
                        "description": "Euro vs US Dollar"
                    },
                    {
                        "symbolId": 2,
                        "symbolName": "XAUUSD",
                        "enabled": true,
                        "baseAssetId": 3,
                        "quoteAssetId": 2,
                        "description": "Gold vs US Dollar"
                    },
                    {
                        "symbolId": 3,
                        "symbolName": "US500",
                        "enabled": true,
                        "description": "US 500 Index"
                    },
                    {
                        "symbolId": 4,
                        "symbolName": "BTCUSD",
                        "enabled": true,
                        "baseAssetId": 4,
                        "quoteAssetId": 2,
                        "description": "Bitcoin vs US Dollar"
                    },
                    {
                        "symbolId": 99,
                        "symbolName": "ARCHIVEDUSD",
                        "enabled": false
                    }
                ]
            }),
        );
}

fn queue_eurusd_digits(rig: &Rig) {
    rig.ctrader.on(
        payload_type::SYMBOL_BY_ID_REQ,
        payload_type::SYMBOL_BY_ID_RES,
        json!({
            "symbol": [
                { "symbolId": 1, "digits": 5 }
            ]
        }),
    );
}

#[test]
fn without_a_saved_login_nothing_is_asked_and_the_key_is_what_is_missing() {
    let rig = Rig::new();
    let ctrader = venue(&rig);

    let candle_err = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::MINUTE_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(candle_err.kind, ErrorKind::MissingKey);
    assert_eq!(
        ctrader.search_tickers("eur").unwrap_err().kind,
        ErrorKind::MissingKey
    );
    assert_eq!(
        ctrader
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(DataSource::CTrader, "EURUSD")]
            )
            .unwrap_err()
            .kind,
        ErrorKind::MissingKey
    );
    assert_eq!(
        ctrader
            .test_connection(&CTraderCredentials::default())
            .unwrap_err()
            .kind,
        ErrorKind::MissingKey
    );
    assert!(rig.ctrader.sent().is_empty());
}

#[test]
fn test_connection_trims_and_returns_resolved_account() {
    let rig = Rig::new();
    rig.ctrader.set_test_connection(Ok(42_001));
    let ctrader = venue(&rig);
    let mut login = demo_login();
    login.client_id = "  cid  ".into();
    assert_eq!(ctrader.test_connection(&login), Ok(42_001));
}

#[test]
fn search_resolves_assets_filters_disabled_and_caches_catalog() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    let ctrader = venue(&rig);

    let found = ctrader.search_tickers("eur").expect("search");
    assert_eq!(found.hits.len(), 1);
    assert_eq!(found.hits[0].full_symbol, "EURUSD");
    assert_eq!(
        found.hits[0].names.base.as_deref(),
        Some("Euro vs US Dollar")
    );
    assert_eq!(found.hits[0].base.as_deref(), Some("EUR"));
    assert_eq!(found.hits[0].quote.as_deref(), Some("USD"));

    let index_found = ctrader.search_tickers("us500").expect("index search");
    assert_eq!(index_found.hits.len(), 1);
    assert_eq!(index_found.hits[0].full_symbol, "US500");

    assert!(
        ctrader
            .search_tickers("ARCHIVEDUSD")
            .expect("disabled")
            .hits
            .is_empty()
    );

    let symbol_requests = rig
        .ctrader
        .sent()
        .into_iter()
        .filter(|sent| sent.payload_type == payload_type::SYMBOLS_LIST_REQ)
        .count();
    assert_eq!(
        symbol_requests, 1,
        "subsequent searches use the cached catalog"
    );
}

#[test]
fn fetch_candles_pages_decodes_deltas_and_drops_duplicates() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    // Rig::NOON = 1_794_830_400_000 ms = 29_913_840 minutes
    let noon_min = Rig::NOON / 60_000;
    // Latest page returns 2 bars; older page returns 3 bars (simulating weekend/gap paging).
    rig.ctrader
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 10, "period": "M1", "low": 108_400, "deltaOpen": 5, "deltaClose": 10, "deltaHigh": 15, "utcTimestampInMinutes": noon_min - 2 },
                    { "volume": 20, "period": "M1", "low": 108_410, "deltaOpen": 2, "deltaClose": 8, "deltaHigh": 12, "utcTimestampInMinutes": noon_min - 1 }
                ]
            }),
        )
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": true,
                "trendbar": [
                    { "volume": 5, "period": "M1", "low": 108_300, "deltaOpen": 1, "deltaClose": 2, "deltaHigh": 3, "utcTimestampInMinutes": noon_min - 7_203 },
                    { "volume": 6, "period": "M1", "low": 108_310, "deltaOpen": 1, "deltaClose": 2, "deltaHigh": 3, "utcTimestampInMinutes": noon_min - 7_202 },
                    { "volume": 7, "period": "M1", "low": 108_320, "deltaOpen": 1, "deltaClose": 2, "deltaHigh": 3, "utcTimestampInMinutes": noon_min - 7_201 }
                ]
            }),
        );

    let ctrader = venue(&rig);
    let bars = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EUR/USD"),
            Timeframe::MINUTE_1,
            5,
        ))
        .expect("candles");
    assert_eq!(bars.len(), 5);
    assert!(bars.windows(2).all(|w| w[0].open_time < w[1].open_time));
    assert_eq!(bars[0].low, 1.08300);
    assert_eq!(bars[4].low, 1.08410);
    assert_eq!(bars[4].close, 1.08418);
    assert_eq!(bars[4].high, 1.08422);
    assert_eq!(bars[4].volume, 20.0);
}

#[test]
fn fetch_candles_shrinks_window_after_incorrect_boundaries() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.ctrader
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::OA_ERROR_RES,
            json!({
                "errorCode": "INCORRECT_BOUNDARIES",
                "description": "Requested window too large"
            }),
        )
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 10, "period": "M1", "low": 108_500, "utcTimestampInMinutes": noon_min - 1 }
                ]
            }),
        );

    let ctrader = venue(&rig);
    let bars = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::MINUTE_1,
            1,
        ))
        .expect("halved window succeeds");
    assert_eq!(bars.len(), 1);

    let spans: Vec<i64> = rig
        .ctrader
        .sent()
        .into_iter()
        .filter(|s| s.payload_type == payload_type::GET_TRENDBARS_REQ)
        .map(|s| {
            s.payload["toTimestamp"].as_i64().unwrap()
                - s.payload["fromTimestamp"].as_i64().unwrap()
        })
        .collect();
    assert_eq!(spans.len(), 2);
    assert!(
        spans[1] < spans[0],
        "window shrinks after INCORRECT_BOUNDARIES: {spans:?}"
    );
}

#[test]
fn fetch_candles_propagates_unauthorized_and_rate_limit_errors() {
    for (code, expected) in [
        ("OA_AUTH_TOKEN_EXPIRED", ErrorKind::Unauthorized),
        ("REQUEST_FREQUENCY_EXCEEDED", ErrorKind::RateLimited),
    ] {
        let rig = Rig::new();
        rig.credentials.save_ctrader(demo_login());
        queue_catalog(&rig);
        queue_eurusd_digits(&rig);
        rig.ctrader.on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::OA_ERROR_RES,
            json!({ "errorCode": code }),
        );
        let ctrader = venue(&rig);
        let err = ctrader
            .fetch_candles(&CandleRequest::latest(
                &symbol("EURUSD"),
                Timeframe::MINUTE_1,
                1,
            ))
            .unwrap_err();
        assert_eq!(err.kind, expected, "{code}");
    }
}

#[test]
fn fetch_quotes_uses_latest_m1_then_caches_and_loads_day_ago_in_background() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    let noon_min = Rig::NOON / 60_000;
    let day_ago_min = noon_min - 24 * 60;
    // First GET_TRENDBARS_REQ: M1 latest quote fallback
    rig.ctrader.on(
        payload_type::GET_TRENDBARS_REQ,
        payload_type::GET_TRENDBARS_RES,
        json!({
            "trendbar": [
                { "volume": 12, "period": "M1", "low": 108_500, "deltaClose": 25, "utcTimestampInMinutes": noon_min - 1 }
            ]
        }),
    );
    // Second GET_TRENDBARS_REQ: H1 24h-ago reference in Background
    rig.ctrader.on(
        payload_type::GET_TRENDBARS_REQ,
        payload_type::GET_TRENDBARS_RES,
        json!({
            "trendbar": [
                { "volume": 200, "period": "H1", "low": 108_000, "deltaOpen": 10, "utcTimestampInMinutes": day_ago_min }
            ]
        }),
    );

    let ctrader = venue(&rig);
    let fetched = ctrader
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CTrader, "EURUSD")],
        )
        .expect("quotes");
    assert_eq!(fetched.outcome.quotes["EURUSD"].price, 1.08525);
    assert_eq!(fetched.outcome.quotes["EURUSD"].previous_day_price, None);

    fetched.background.expect("day-ago background task").run();

    // Advance 5 seconds (still inside 15s live spot cache) and check no new M1 poll runs + 24h ref attaches.
    rig.clock.advance(Duration::from_secs(5));
    let before_cached_round = rig
        .ctrader
        .sent()
        .into_iter()
        .filter(|s| s.payload_type == payload_type::GET_TRENDBARS_REQ)
        .count();
    let cached = ctrader
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CTrader, "EURUSD")],
        )
        .expect("cached quote");
    assert_eq!(cached.outcome.quotes["EURUSD"].price, 1.08525);
    assert_eq!(
        cached.outcome.quotes["EURUSD"].previous_day_price,
        Some(1.08010)
    );
    let after_cached_round = rig
        .ctrader
        .sent()
        .into_iter()
        .filter(|s| s.payload_type == payload_type::GET_TRENDBARS_REQ)
        .count();
    assert_eq!(before_cached_round, after_cached_round);
}

#[test]
fn candle_stream_subscribes_live_trendbars_and_decodes_events() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.ctrader.push_event(CTraderSpotEvent {
        symbol_id: 1,
        bid: Some(108_525),
        ask: Some(108_530),
        timestamp_ms: Some(Rig::NOON),
        session_close: None,
        trendbars: vec![json!({
            "volume": 9,
            "period": "M1",
            "low": 108_500,
            "deltaOpen": 10,
            "deltaClose": 25,
            "deltaHigh": 35,
            "utcTimestampInMinutes": noon_min
        })],
    });

    let ctrader = venue(&rig);
    let runner = ctrader
        .candle_stream()
        .expect("stream")
        .custom_feed(
            Listing::spot(DataSource::CTrader),
            &[symbol("EURUSD")],
            Timeframe::MINUTE_1,
        )
        .expect("custom feed");

    let shutdown = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::channel();
    runner(
        &shutdown,
        Box::new(move |sym, kline| {
            let _ = tx.send((sym, kline));
        }),
    );
    let emitted: Vec<_> = rx.try_iter().collect();

    assert_eq!(
        rig.ctrader.streams(),
        vec![vec![CTraderSubscription::Trendbars {
            symbol_id: 1,
            period: "M1",
        }]]
    );
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].0, "EURUSD");
    assert_eq!(emitted[0].1.close, 1.08525);
    assert_eq!(emitted[0].1.volume, 9.0);
}

#[test]
fn quote_stream_emits_ticks_populates_cache_and_retargets() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    rig.ctrader.push_event(CTraderSpotEvent {
        symbol_id: 1,
        bid: Some(108_512),
        ask: Some(108_520),
        timestamp_ms: Some(Rig::NOON),
        session_close: Some(108_000),
        trendbars: Vec::new(),
    });

    let ctrader = venue(&rig);
    let custom = ctrader
        .quote_stream()
        .expect("quote stream")
        .custom(&[symbol("EURUSD")])
        .expect("custom stream");

    let shutdown = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::channel();
    (custom.run)(
        &shutdown,
        Box::new(move |tick| {
            let _ = tx.send(tick);
            true
        }),
    );
    let ticks: Vec<_> = rx.try_iter().collect();

    assert_eq!(ticks.len(), 1);
    assert_eq!(ticks[0].product_id, "EURUSD");
    assert_eq!(ticks[0].quote.price, 1.08512);
    assert_eq!(ticks[0].quote.previous_day_price, Some(1.08));
    assert!((custom.retarget)(&[symbol("US500")]));
}

#[test]
fn live_stream_populates_forming_bar_until_history_closes_it() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.ctrader.push_event(CTraderSpotEvent {
        symbol_id: 1,
        bid: Some(108_279),
        ask: Some(108_280),
        timestamp_ms: Some(Rig::NOON),
        session_close: None,
        trendbars: vec![json!({
            "volume": 20,
            "period": 1,
            "low": 108_265,
            "deltaOpen": 4,
            "deltaHigh": 14,
            "utcTimestampInMinutes": noon_min
        })],
    });

    // Refresh #1: Spotware returns 2 closed bars ending at `noon_min - 1` (omitting live `noon_min`).
    rig.ctrader
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 8, "period": 1, "low": 108_240, "deltaOpen": 0, "deltaClose": 10, "deltaHigh": 12, "utcTimestampInMinutes": noon_min - 2 },
                    { "volume": 10, "period": 1, "low": 108_250, "deltaOpen": 0, "deltaClose": 19, "deltaHigh": 20, "utcTimestampInMinutes": noon_min - 1 }
                ]
            }),
        )
        // Refresh #2 (after rollover): Spotware now includes closed `noon_min` with explicit `deltaClose`.
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 10, "period": 1, "low": 108_250, "deltaOpen": 0, "deltaClose": 19, "deltaHigh": 20, "utcTimestampInMinutes": noon_min - 1 },
                    { "volume": 25, "period": 1, "low": 108_265, "deltaOpen": 4, "deltaClose": 2, "deltaHigh": 14, "utcTimestampInMinutes": noon_min }
                ]
            }),
        );

    let ctrader = venue(&rig);
    let runner = ctrader
        .candle_stream()
        .expect("stream")
        .custom_feed(
            Listing::spot(DataSource::CTrader),
            &[symbol("EURUSD")],
            Timeframe::MINUTE_1,
        )
        .expect("custom feed");
    let shutdown = AtomicBool::new(false);
    let (tx, rx) = std::sync::mpsc::channel();
    runner(
        &shutdown,
        Box::new(move |sym, kline| {
            let _ = tx.send((sym, kline));
        }),
    );
    let streamed: Vec<_> = rx.try_iter().collect();
    assert_eq!(streamed.len(), 1);
    assert_eq!(streamed[0].1.open, 1.08269);
    assert_eq!(streamed[0].1.close, 1.08279);

    let with_cached_live = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::MINUTE_1,
            2,
        ))
        .expect("refresh preserves live bar");
    assert_eq!(with_cached_live.len(), 2);
    assert_eq!(with_cached_live[1].open_time, Rig::NOON);
    assert_eq!(with_cached_live[1].close, 1.08279);

    let closed_from_history = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::MINUTE_1,
            2,
        ))
        .expect("closed bar replaces cached live snapshot");
    assert_eq!(closed_from_history.len(), 2);
    assert_eq!(closed_from_history[1].open_time, Rig::NOON);
    assert_eq!(closed_from_history[1].close, 1.08267);
    assert_eq!(closed_from_history[1].volume, 25.0);
}

#[test]
fn fetch_candles_requests_one_extra_bar_and_steps_before_oldest_open() {
    let rig = Rig::new();
    rig.credentials.save_ctrader(demo_login());
    queue_catalog(&rig);
    queue_eurusd_digits(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.ctrader
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": true,
                "trendbar": [
                    { "volume": 10, "period": "M1", "low": 108_400, "deltaClose": 10, "utcTimestampInMinutes": noon_min - 2 },
                    { "volume": 20, "period": "M1", "low": 108_410, "deltaClose": 8, "utcTimestampInMinutes": noon_min - 1 }
                ]
            }),
        )
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 5, "period": "M1", "low": 108_390, "deltaClose": 6, "utcTimestampInMinutes": noon_min - 3 }
                ]
            }),
        );

    let ctrader = venue(&rig);
    let bars = ctrader
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::MINUTE_1,
            3,
        ))
        .expect("candles");
    assert_eq!(bars.len(), 3);
    assert_eq!(bars[0].open_time, (noon_min - 3) * 60_000);

    let requests: Vec<_> = rig
        .ctrader
        .sent()
        .into_iter()
        .filter(|s| s.payload_type == payload_type::GET_TRENDBARS_REQ)
        .collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].payload["count"], json!(4));
    assert_eq!(
        requests[1].payload["toTimestamp"],
        json!((noon_min - 2) * 60_000 - 1)
    );
    assert_eq!(requests[1].payload["count"], json!(2));
}
