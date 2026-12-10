use super::CTrader;
use super::wire::payload_type;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::venue::Venue;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use crate::venue::streams::{CandleFeed, QuoteFeed};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub(super) fn demo_login() -> CTraderCredentials {
    CTraderCredentials {
        client_id: "cid".into(),
        client_secret: "csec".into(),
        access_token: "atok".into(),
        refresh_token: "rtok".into(),
        account_id: String::new(),
        environment: CTraderEnvironment::Demo,
    }
}

/// Answers every connection's authentication for a demo account 42001 and a live one 99001.
pub(super) fn serve_login(rig: &Rig) {
    rig.sockets
        .always(
            payload_type::APPLICATION_AUTH_REQ,
            payload_type::APPLICATION_AUTH_RES,
            json!({}),
        )
        .always(
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_REQ,
            payload_type::GET_ACCOUNTS_BY_ACCESS_TOKEN_RES,
            json!({
                "ctidTraderAccount": [
                    { "ctidTraderAccountId": 42_001, "traderLogin": 77_001, "isLive": false },
                    { "ctidTraderAccountId": 99_001, "traderLogin": 88_001, "isLive": true }
                ]
            }),
        )
        .always(
            payload_type::ACCOUNT_AUTH_REQ,
            payload_type::ACCOUNT_AUTH_RES,
            json!({}),
        );
}

/// Ends a feed running in a scope, also when an assertion inside it fails: the scope would
/// otherwise wait for it for ever.
struct StopOnDrop<'a>(&'a AtomicBool);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Waits for `done`, which another thread brings about.
pub(super) fn wait_until(done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::CTrader, text)
}

fn venue(rig: &Rig) -> CTrader {
    CTrader::new(&rig.context())
}

fn serve(rig: &Rig) {
    rig.credentials.save_ctrader(demo_login());
    serve_login(rig);
    rig.sockets
        .always(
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
        .always(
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
    assert!(rig.sockets.urls().is_empty());
}

#[test]
fn test_connection_authenticates_what_was_typed_and_returns_the_account() {
    let rig = Rig::new();
    serve_login(&rig);
    let ctrader = venue(&rig);
    let mut login = demo_login();
    login.client_id = "  cid  ".into();

    assert_eq!(ctrader.test_connection(&login), Ok(42_001));
    let application = &rig.sockets.sent_of(payload_type::APPLICATION_AUTH_REQ)[0];
    assert_eq!(application["clientId"], json!("cid"));
}

#[test]
fn search_resolves_assets_filters_disabled_and_caches_catalog() {
    let rig = Rig::new();
    serve(&rig);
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

    // The broker's own names find a market too, from the start of a word and never inside one.
    for (query, symbol) in [
        ("gold", "XAUUSD"),
        ("bitcoin", "BTCUSD"),
        ("index", "US500"),
    ] {
        let named = ctrader.search_tickers(query).expect("name search").hits;
        assert_eq!(named.len(), 1, "{query}");
        assert_eq!(named[0].full_symbol, symbol, "{query}");
    }
    assert!(
        ctrader
            .search_tickers("old")
            .expect("inside a word")
            .hits
            .is_empty()
    );

    assert!(
        ctrader
            .search_tickers("ARCHIVEDUSD")
            .expect("disabled")
            .hits
            .is_empty()
    );

    assert_eq!(
        rig.sockets.sent_of(payload_type::SYMBOLS_LIST_REQ).len(),
        1,
        "subsequent searches use the cached catalog"
    );
}

#[test]
fn fetch_candles_pages_decodes_deltas_and_drops_duplicates() {
    let rig = Rig::new();
    serve(&rig);

    // Rig::NOON = 1_794_830_400_000 ms = 29_913_840 minutes
    let noon_min = Rig::NOON / 60_000;
    // Latest page returns 2 bars; older page returns 3 bars (simulating weekend/gap paging).
    rig.sockets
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
    serve(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.sockets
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
        .sockets
        .sent_of(payload_type::GET_TRENDBARS_REQ)
        .into_iter()
        .map(|asked| {
            asked["toTimestamp"].as_i64().unwrap() - asked["fromTimestamp"].as_i64().unwrap()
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
        serve(&rig);
        // The server's answer each time it is asked: an expired token is asked again once.
        rig.sockets.always(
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
    serve(&rig);

    let noon_min = Rig::NOON / 60_000;
    let day_ago_min = noon_min - 24 * 60;
    // First GET_TRENDBARS_REQ: M1 latest quote fallback
    rig.sockets.on(
        payload_type::GET_TRENDBARS_REQ,
        payload_type::GET_TRENDBARS_RES,
        json!({
            "trendbar": [
                { "volume": 12, "period": "M1", "low": 108_500, "deltaClose": 25, "utcTimestampInMinutes": noon_min - 1 }
            ]
        }),
    );
    // Second GET_TRENDBARS_REQ: H1 24h-ago reference in Background
    rig.sockets.on(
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

    // The next round finds the price a day ago and asks for it no more.
    rig.sockets.on(
        payload_type::GET_TRENDBARS_REQ,
        payload_type::GET_TRENDBARS_RES,
        json!({
            "trendbar": [
                { "volume": 13, "period": "M1", "low": 108_500, "deltaClose": 30, "utcTimestampInMinutes": noon_min - 1 }
            ]
        }),
    );
    let next = ctrader
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CTrader, "EURUSD")],
        )
        .expect("second round");
    assert_eq!(next.outcome.quotes["EURUSD"].price, 1.0853);
    assert_eq!(
        next.outcome.quotes["EURUSD"].previous_day_price,
        Some(1.0801)
    );
    assert!(next.background.is_none());

    let day_ago = &rig.sockets.sent_of(payload_type::GET_TRENDBARS_REQ)[1];
    assert_eq!(day_ago["period"], json!("H1"));
    assert_eq!(
        day_ago["toTimestamp"].as_i64().unwrap() - day_ago["fromTimestamp"].as_i64().unwrap(),
        3_599_999,
        "the next hour's bar is outside the range"
    );
    // One bar is wanted each time, and Spotware keeps a slot of `count` for the forming one.
    assert!(
        rig.sockets
            .sent_of(payload_type::GET_TRENDBARS_REQ)
            .iter()
            .all(|request| request["count"] == json!(2))
    );
}

#[test]
fn fetch_candles_requests_one_extra_bar_and_steps_before_oldest_open() {
    let rig = Rig::new();
    serve(&rig);

    let noon_min = Rig::NOON / 60_000;
    rig.sockets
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

    let requests = rig.sockets.sent_of(payload_type::GET_TRENDBARS_REQ);
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["count"], json!(4));
    assert_eq!(
        requests[1]["toTimestamp"],
        json!((noon_min - 2) * 60_000 - 1)
    );
    assert_eq!(requests[1]["count"], json!(2));
}

fn spot_event(bid: Option<u64>, trendbar: Option<Value>) -> Value {
    let mut event = json!({
        "ctidTraderAccountId": 42_001,
        "symbolId": 1,
        "timestamp": Rig::NOON,
    });
    if let Some(bid) = bid {
        event["bid"] = json!(bid);
    }
    if let Some(trendbar) = trendbar {
        event["trendbar"] = json!([trendbar]);
    }
    event
}

#[test]
fn a_candle_feed_asks_nothing_until_run_then_follows_the_live_bar() {
    let rig = Rig::new();
    serve(&rig);
    let ctrader = venue(&rig);
    let noon_min = Rig::NOON / 60_000;

    let Some(CandleFeed::Task(task)) = ctrader.candle_stream().expect("stream").open(
        Listing::spot(DataSource::CTrader),
        &[symbol("EURUSD")],
        Timeframe::MINUTE_1,
    ) else {
        panic!("a task of its own");
    };
    assert!(rig.sockets.urls().is_empty(), "opening is on the UI thread");

    let shutdown = AtomicBool::new(false);
    let (heard, bars) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let _stop = StopOnDrop(&shutdown);
        scope.spawn(|| {
            task(&shutdown, &mut |symbol, bar| {
                let _ = heard.send((symbol, bar));
            });
        });
        wait_until(|| {
            !rig.sockets
                .sent_of(payload_type::SUBSCRIBE_LIVE_TRENDBAR_REQ)
                .is_empty()
        });
        rig.sockets.push(
            payload_type::SPOT_EVENT,
            spot_event(
                Some(108_279),
                Some(json!({
                    "volume": 20,
                    "period": 1,
                    "low": 108_265,
                    "deltaOpen": 4,
                    "deltaHigh": 14,
                    "utcTimestampInMinutes": noon_min
                })),
            ),
        );
        let (name, bar) = bars
            .recv_timeout(Duration::from_secs(10))
            .expect("live bar");
        assert_eq!(name, "EURUSD");
        assert_eq!((bar.open, bar.close), (1.08269, 1.08279));

        // History stops at the closed bar before: the forming one joins it.
        rig.sockets.always(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({ "trendbar": [] }),
        );
        rig.sockets.on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "hasMore": false,
                "trendbar": [
                    { "volume": 10, "period": 1, "low": 108_250, "deltaClose": 19, "deltaHigh": 20, "utcTimestampInMinutes": noon_min - 1 }
                ]
            }),
        );
        let history = ctrader
            .fetch_candles(&CandleRequest::latest(
                &symbol("EURUSD"),
                Timeframe::MINUTE_1,
                2,
            ))
            .expect("history");
        assert_eq!(history.len(), 2);
        assert_eq!(history[1].open_time, Rig::NOON);
        assert_eq!(history[1].close, 1.08279);
    });
}

#[test]
fn a_quote_feed_prices_from_the_bid_reads_the_day_ago_itself_and_retargets() {
    let rig = Rig::new();
    serve(&rig);
    let noon_min = Rig::NOON / 60_000;
    // The first market read has a price a day ago; the one retargeted to has none.
    rig.sockets
        .on(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({
                "trendbar": [
                    { "volume": 200, "period": "H1", "low": 108_000, "utcTimestampInMinutes": noon_min - 24 * 60 }
                ]
            }),
        )
        .always(
            payload_type::GET_TRENDBARS_REQ,
            payload_type::GET_TRENDBARS_RES,
            json!({ "trendbar": [] }),
        );
    let ctrader = venue(&rig);
    let QuoteFeed::Task(task) = ctrader
        .quote_stream()
        .expect("quote stream")
        .open(&[symbol("EURUSD")])
    else {
        panic!("a task of its own");
    };

    let shutdown = AtomicBool::new(false);
    let (heard, ticks) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let _stop = StopOnDrop(&shutdown);
        scope.spawn(|| {
            task.run(&shutdown, &mut |tick| heard.send(tick).is_ok());
        });
        wait_until(|| {
            !rig.sockets
                .sent_of(payload_type::SUBSCRIBE_SPOTS_REQ)
                .is_empty()
        });
        // An ask alone says nothing about the price.
        rig.sockets.push(
            payload_type::SPOT_EVENT,
            json!({ "symbolId": 1, "ask": 108_600 }),
        );
        rig.sockets
            .push(payload_type::SPOT_EVENT, spot_event(Some(108_512), None));
        let first = ticks.recv_timeout(Duration::from_secs(10)).expect("tick");
        assert_eq!(first.product_id, "EURUSD");
        assert_eq!(first.quote.price, 1.08512);
        wait_until(|| {
            ticks
                .try_iter()
                .any(|tick| tick.quote.previous_day_price == Some(1.08))
        });

        task.retarget(&[symbol("US500")]);
        wait_until(|| {
            rig.sockets
                .sent_of(payload_type::SUBSCRIBE_SPOTS_REQ)
                .iter()
                .any(|asked| asked["symbolId"] == json!([3]))
        });
        assert_eq!(
            rig.sockets.sent_of(payload_type::UNSUBSCRIBE_SPOTS_REQ)[0]["symbolId"],
            json!([1])
        );
    });
    assert_eq!(rig.sockets.urls().len(), 1, "one connection serves it all");
}
