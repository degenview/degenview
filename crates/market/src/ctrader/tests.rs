//! The venue against a bridge's messages, as `docs/protocol.md` of the bridge writes them.

use super::CTrader;
use super::wire::restarts;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::ports::http::Error;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use crate::venue::socket::Frame;
use crate::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::market::ctrader::CTraderCredentials;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::json;

const HOUR_MS: i64 = 3_600_000;

fn signed_in() -> Rig {
    let rig = Rig::new();
    rig.credentials.save_ctrader(CTraderCredentials {
        token: "dvbridge_secret".into(),
        port: "9000".into(),
    });
    rig
}

fn venue(rig: &Rig) -> CTrader {
    CTrader::new(&rig.context())
}

fn symbol(name: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::CTrader, name)
}

fn answer(result: serde_json::Value) -> String {
    json!({"id": 2, "result": result}).to_string()
}

fn refusal(code: &str) -> String {
    json!({"id": 2, "error": {"code": code, "message": "for the log"}}).to_string()
}

fn row(open_time: i64, close: f64) -> serde_json::Value {
    json!({"t": open_time, "end": open_time + HOUR_MS, "o": 1.0, "h": 3.0, "l": 0.5, "c": close, "v": 7})
}

fn history(rig: &Rig) -> Result<Vec<degenview_market_core::Kline>, ErrorKind> {
    venue(rig)
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::HOUR_1,
            2,
        ))
        .map_err(|error| error.kind)
}

#[test]
fn a_question_says_hello_and_shows_the_token_to_the_bridge() {
    let rig = signed_in();
    rig.socket.answer(&answer(
        json!({"candles": [row(HOUR_MS, 2.0), row(2 * HOUR_MS, 2.5)], "more": true}),
    ));

    let candles = history(&rig).unwrap();

    assert_eq!(candles.len(), 2);
    assert_eq!(candles[1].close, 2.5);
    assert_eq!(candles[1].close_time, 3 * HOUR_MS - 1);
    assert_eq!(candles[1].volume, 7.0);
    let asked = rig.socket.asked().remove(0);
    assert_eq!(asked.url, "ws://127.0.0.1:9000/v1");
    assert_eq!(
        asked.headers,
        [(
            "Authorization".to_owned(),
            "Bearer dvbridge_secret".to_owned()
        )]
    );
    assert_eq!(asked.greeting.unwrap()["method"], "hello");
    assert_eq!(asked.message["method"], "history");
    assert_eq!(asked.message["params"]["symbol"], "EURUSD");
    assert_eq!(asked.message["params"]["timeframe"], "1h");
}

#[test]
fn older_pages_are_asked_until_the_bridge_has_none() {
    let rig = signed_in();
    rig.socket
        .answer(&answer(
            json!({"candles": [row(2 * HOUR_MS, 2.0)], "more": true}),
        ))
        .answer(&answer(
            json!({"candles": [row(HOUR_MS, 1.5)], "more": false}),
        ))
        .answer(&answer(json!({"candles": [], "more": false})));

    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD"),
            Timeframe::HOUR_1,
            500,
        ))
        .unwrap();

    assert_eq!(candles.len(), 2);
    let befores: Vec<_> = rig
        .socket
        .asked()
        .iter()
        .map(|asked| asked.message["params"]["before"].clone())
        .collect();
    // The newest page names no moment, so it may end with the forming candle.
    assert_eq!(befores[0], serde_json::Value::Null);
    assert_eq!(befores[1], json!(2 * HOUR_MS));
    assert_eq!(befores[2], json!(HOUR_MS));
}

#[test]
fn what_a_bridge_cannot_do_is_said_as_it_is() {
    for (code, kind) in [
        ("unknown_symbol", ErrorKind::UnknownSymbol),
        ("sign_in_needed", ErrorKind::BridgeSignedOut),
        ("upstream_unavailable", ErrorKind::BridgeOffline),
        ("rate_limited", ErrorKind::RateLimited),
        ("internal", ErrorKind::Refused(None)),
    ] {
        let rig = signed_in();
        rig.socket.answer(&refusal(code));
        assert_eq!(history(&rig), Err(kind), "{code}");
    }
    // Nothing answering on the port, and a token the bridge turns down.
    assert_eq!(history(&signed_in()), Err(ErrorKind::BridgeUnreachable));
    let rig = signed_in();
    rig.socket.fail(Error::Status(401));
    assert_eq!(history(&rig), Err(ErrorKind::Unauthorized));
    // Without a token nothing is asked.
    let rig = Rig::new();
    assert_eq!(history(&rig), Err(ErrorKind::MissingKey));
    assert!(rig.socket.asked().is_empty());
}

#[test]
fn a_candle_that_could_not_have_traded_is_not_read() {
    let rig = signed_in();
    let mut broken = row(HOUR_MS, 2.0);
    broken["h"] = json!(0.1);
    rig.socket
        .answer(&answer(json!({"candles": [broken], "more": false})));
    assert!(matches!(history(&rig), Err(ErrorKind::Malformed(_))));
}

#[test]
fn a_search_keeps_the_brokers_names_and_pairs_only_what_is_a_pair() {
    let rig = signed_in();
    rig.socket.answer(&answer(json!({"symbols": [
        {"symbol": "EURUSD", "description": "Euro vs US Dollar", "class": "forex", "base": "EUR", "quote": "USD"},
        {"symbol": "US Tech 100", "class": "index", "base": "US Tech 100", "quote": "USD"},
        {"symbol": ""}
    ], "truncated": false})));

    let hits = venue(&rig).search_tickers(" eur/usd ").unwrap().hits;

    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].full_symbol, "EURUSD");
    assert_eq!(hits[0].pair_label(), "EUR/USD");
    assert_eq!(hits[0].names.base.as_deref(), Some("Euro vs US Dollar"));
    assert_eq!(hits[1].full_symbol, "US Tech 100");
    assert_eq!(hits[1].pair_label(), "US Tech 100");
    assert_eq!(rig.socket.asked()[0].message["params"]["query"], "eurusd");
}

#[test]
fn a_chart_follows_its_markets_on_one_connection_and_reads_its_length_only() {
    let rig = signed_in();
    let venue = venue(&rig);
    let feed = CandleStream::open(
        &venue,
        Listing::spot(DataSource::CTrader),
        &[symbol("EURUSD"), symbol("XAUUSD")],
        Timeframe::HOUR_1,
    )
    .unwrap();
    assert_eq!(feed.sessions.len(), 1);
    let session = &feed.sessions[0];
    assert_eq!(session.url, "ws://127.0.0.1:9000/v1");
    assert_eq!(session.headers[0].1, "Bearer dvbridge_secret");
    let follow: serde_json::Value = serde_json::from_str(&session.subscribe[1]).unwrap();
    assert_eq!(
        follow["params"]["candles"],
        json!([
            {"symbol": "EURUSD", "timeframe": "1h"},
            {"symbol": "XAUUSD", "timeframe": "1h"}
        ])
    );

    let event = |timeframe: &str| {
        json!({"event": "candle", "data": {
            "symbol": "XAUUSD", "timeframe": timeframe, "candle": row(HOUR_MS, 2.0)
        }})
        .to_string()
    };
    let read = (feed.parse)(Frame::Text(&event("1h")));
    assert_eq!(read[0].0, "XAUUSD");
    assert_eq!(read[0].1.close, 2.0);
    assert!((feed.parse)(Frame::Text(&event("1m"))).is_empty());
}

#[test]
fn a_bridge_that_reached_ctrader_again_is_followed_again() {
    let event = |name: &str, data: serde_json::Value| {
        restarts(&json!({"event": name, "data": data}).to_string())
    };
    assert!(event("status", json!({"state": "ready"})));
    assert!(event("gap", json!({"since": 1})));
    assert!(!event("status", json!({"state": "offline"})));
    assert!(!event("candle", json!({})));
    assert!(!restarts(r#"{"id":2,"result":{}}"#));
}

#[test]
fn a_quote_carries_the_price_a_day_before_from_the_stream_or_the_candles() {
    let rig = signed_in();
    let venue = venue(&rig);
    let (session, parse) = QuoteStream::open(&venue, &[symbol("EURUSD")]);
    let follow: serde_json::Value = serde_json::from_str(&session.subscribe[1]).unwrap();
    assert_eq!(follow["params"]["quotes"], json!(["EURUSD"]));
    let tick = parse(
        &json!({"event": "quote", "data": {
            "symbol": "EURUSD", "price": 1.2, "time": 5, "price_24h_ago": 1.1
        }})
        .to_string(),
    )
    .remove(0);
    assert_eq!(tick.product_id, "EURUSD");
    assert_eq!(tick.quote.price, 1.2);
    assert_eq!(tick.quote.previous_day_price, Some(1.1));

    let day: Vec<_> = (0..25)
        .map(|hour| row(hour * HOUR_MS, 1.0 + hour as f64 / 100.0))
        .collect();
    rig.socket
        .answer(&answer(json!({"candles": day, "more": true})))
        .answer(&refusal("unknown_symbol"));
    let requests = [
        QuoteRequest::plain(DataSource::CTrader, "EURUSD"),
        QuoteRequest::plain(DataSource::CTrader, "GONE"),
    ];
    let outcome = venue.fetch_quotes(Market::Spot, &requests).unwrap().outcome;
    let quote = &outcome.quotes["EURUSD"];
    assert_eq!(quote.price, 1.24);
    assert_eq!(quote.previous_day_price, Some(1.0));
    assert!(outcome.rejected.contains("GONE"));
}
