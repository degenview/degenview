use super::Deriv;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::ports::http::{Error, Pace};
use crate::venue::Venue;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{NAME_SEPARATOR, SymbolSearch};
use crate::venue::socket::Frame;
use crate::venue::streams::{CandleStream, QuoteStream};
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing, Timeframe, VenueSymbol};
use serde_json::{Value, json};

/// The rig's clock in epoch seconds.
const NOW: i64 = Rig::NOON / 1_000;

fn venue() -> (Rig, Deriv) {
    let rig = Rig::new();
    let venue = Deriv::new(&rig.context());
    (rig, venue)
}

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::Deriv, text)
}

/// An answer of candles opening at `opens`, each closing at its open second plus one.
fn candles(opens: &[i64]) -> String {
    let rows: Vec<Value> = opens
        .iter()
        .map(|open| json!({"epoch": open, "open": 10.0, "high": 12.0, "low": 9.0, "close": 11.0}))
        .collect();
    json!({"msg_type": "candles", "candles": rows}).to_string()
}

#[test]
fn the_newest_candles_are_one_question_and_carry_no_volume() {
    let (rig, venue) = venue();
    rig.socket
        .answer(&candles(&[NOW - 7_200, NOW - 3_600, NOW]));
    let answered = venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::HOUR_1,
            3,
        ))
        .unwrap();
    assert_eq!(answered.len(), 3);
    assert_eq!(answered[2].open_time, Rig::NOON);
    assert_eq!(answered[2].close_time, Rig::NOON + 3_599_999);
    assert_eq!(answered[2].volume, 0.0);
    let asked = rig.socket.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].url,
        "wss://api.derivws.com/trading/v1/options/ws/public"
    );
    assert_eq!(asked[0].pace, Some(Pace::Deriv));
    assert_eq!(
        asked[0].message,
        json!({"ticks_history": "R_75", "style": "candles", "granularity": 3600, "count": 4, "end": "latest"})
    );
}

#[test]
fn older_candles_end_before_the_oldest_held_and_old_ones_wait_on_the_smaller_allowance() {
    let (rig, venue) = venue();
    let day = 86_400;
    let oldest = NOW - NOW % day - 100 * day;
    rig.socket
        .answer(&candles(&[oldest - 2 * day, oldest - day]));
    // Nothing older: an `end` before the history answers the newest again.
    rig.socket
        .answer(&candles(&[NOW - NOW % day - day, NOW - NOW % day]));
    let answered = venue
        .fetch_candles(&CandleRequest::between(
            &symbol("R_75"),
            Timeframe::DAY_1,
            0,
            oldest * 1_000,
            2,
        ))
        .unwrap();
    assert_eq!(answered.len(), 2);
    let asked = rig.socket.asked();
    assert_eq!(asked[0].message["end"], (oldest - 1).to_string());
    assert_eq!(asked[0].pace, Some(Pace::DerivHistory));
}

#[test]
fn a_fragment_off_the_grid_is_left_out_and_one_candle_is_never_asked_for() {
    let (rig, venue) = venue();
    rig.socket.answer(&candles(&[NOW - 3_540, NOW]));
    let answered = venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::HOUR_1,
            1,
        ))
        .unwrap();
    assert_eq!(
        answered
            .iter()
            .map(|candle| candle.open_time)
            .collect::<Vec<_>>(),
        [Rig::NOON]
    );
    assert_eq!(rig.socket.asked()[0].message["count"], 2);
}

#[test]
fn a_fragment_does_not_end_the_history_it_pages_through() {
    let (rig, venue) = venue();
    let minute = |back: i64| NOW - back * 60;
    // A full page whose oldest row is a fragment, then what is still missing.
    let mut first: Vec<i64> = (0..2_001).rev().map(minute).collect();
    first[0] += 17;
    rig.socket.answer(&candles(&first));
    rig.socket.answer(&candles(
        &(2_000..2_501).rev().map(minute).collect::<Vec<_>>(),
    ));
    let answered = venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::MINUTE_1,
            2_500,
        ))
        .unwrap();
    assert_eq!(answered.len(), 2_500);
}

#[test]
fn a_time_past_the_clock_is_unreadable() {
    let (rig, venue) = venue();
    rig.socket.answer(&candles(&[9_223_372_036_854_775]));
    let error = venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::MINUTE_1,
            1,
        ))
        .unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{error:?}");
}

#[test]
fn a_connection_of_shut_baskets_alone_waits_out_the_weekend() {
    let (_rig, venue) = venue();
    let silence = |names: &[&str]| {
        let symbols: Vec<VenueSymbol> = names.iter().map(|name| symbol(name)).collect();
        CandleStream::open(
            &venue,
            Listing::spot(DataSource::Deriv),
            &symbols,
            Timeframe::MINUTE_1,
        )
        .unwrap()
        .sessions[0]
            .max_data_silence
            .as_secs()
    };
    assert_eq!(silence(&["WLDAUD", "WLDXAU"]), 600);
    assert_eq!(silence(&["WLDAUD", "R_75"]), 30);
}

#[test]
fn a_week_is_folded_from_days() {
    let (rig, venue) = venue();
    rig.socket.answer(&candles(&[NOW - NOW % 86_400]));
    venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::WEEK_1,
            2,
        ))
        .unwrap();
    assert_eq!(rig.socket.asked()[0].message["granularity"], 86_400);
}

#[test]
fn refusals_say_what_they_are() {
    for (code, kind) in [
        ("InvalidSymbol", ErrorKind::UnknownSymbol),
        ("RateLimit", ErrorKind::RateLimited),
        ("Other", ErrorKind::Refused(Some("no".to_owned()))),
    ] {
        let (rig, venue) = venue();
        rig.socket
            .answer(&json!({"error": {"code": code, "message": "no"}}).to_string());
        let error = venue
            .fetch_candles(&CandleRequest::latest(
                &symbol("R_75"),
                Timeframe::HOUR_1,
                3,
            ))
            .unwrap_err();
        assert_eq!(error.kind, kind, "{code}");
    }
    let (rig, venue) = venue();
    rig.socket.fail(Error::Network("down".to_owned()));
    let error = venue
        .fetch_candles(&CandleRequest::latest(
            &symbol("R_75"),
            Timeframe::HOUR_1,
            3,
        ))
        .unwrap_err();
    assert!(error.is_transient(), "{error:?}");
}

#[test]
fn search_offers_synthetic_indices_by_code_or_name_and_asks_for_the_list_once() {
    let (rig, venue) = venue();
    rig.socket.answer(
        &json!({"active_symbols": [
            {"market": "synthetic_index", "underlying_symbol": "R_75", "underlying_symbol_name": "Volatility 75 Index"},
            {"market": "synthetic_index", "underlying_symbol": "stpRNG", "underlying_symbol_name": "Step Index 100"},
            {"market": "forex", "underlying_symbol": "frxAUDJPY", "underlying_symbol_name": "AUD/JPY"},
        ]})
        .to_string(),
    );
    let found = |query: &str| -> Vec<(String, String)> {
        venue
            .search_tickers(query)
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| (hit.full_symbol, hit.symbol))
            .collect()
    };
    let r75 = (
        "R_75".to_owned(),
        format!("R_75{NAME_SEPARATOR}Volatility 75 Index"),
    );
    assert_eq!(found("volatility 75"), std::slice::from_ref(&r75));
    assert_eq!(found("r_75"), [r75]);
    assert_eq!(found("STPRNG")[0].0, "stpRNG");
    assert!(found("aud").is_empty());
    assert!(found("  ").is_empty());
    assert_eq!(rig.socket.asked().len(), 1);
}

#[test]
fn a_quote_is_the_last_close_and_the_open_a_day_ago() {
    let (rig, venue) = venue();
    let day_ago = NOW - 86_400;
    rig.socket.answer(&candles(&[day_ago, NOW - 900, NOW]));
    // A market with less than a day of candles has no price a day ago.
    rig.socket.answer(&candles(&[NOW - 900, NOW]));
    rig.socket
        .answer(&json!({"error": {"code": "InvalidSymbol", "message": "no"}}).to_string());
    let requests: Vec<QuoteRequest> = ["R_75", "R_10", "NOPE"]
        .map(|name| QuoteRequest::plain(DataSource::Deriv, name))
        .into();
    let outcome = venue.fetch_quotes(Market::Spot, &requests).unwrap().outcome;
    assert_eq!(outcome.quotes["R_75"].price, 11.0);
    assert_eq!(outcome.quotes["R_75"].previous_day_price, Some(10.0));
    assert_eq!(outcome.quotes["R_10"].previous_day_price, None);
    assert!(outcome.rejected.contains("NOPE"));
    assert!(outcome.failed.is_empty());
    assert_eq!(rig.socket.asked()[0].message["count"], 97);
}

#[test]
fn a_refused_round_stops_and_keeps_what_it_had() {
    let (rig, venue) = venue();
    rig.socket.answer(&candles(&[NOW - 86_400, NOW]));
    rig.socket
        .answer(&json!({"error": {"code": "RateLimit", "message": "slow"}}).to_string());
    let requests: Vec<QuoteRequest> = ["R_75", "R_10", "R_25"]
        .map(|name| QuoteRequest::plain(DataSource::Deriv, name))
        .into();
    let outcome = venue.fetch_quotes(Market::Spot, &requests).unwrap().outcome;
    assert_eq!(outcome.quotes.len(), 1);
    assert_eq!(outcome.failed[0].0, ["R_10", "R_25"]);
    assert_eq!(rig.socket.asked().len(), 2);
}

#[test]
fn a_connection_subscribes_to_no_more_than_fifty_markets() {
    let (_, venue) = venue();
    let symbols: Vec<VenueSymbol> = (0..52).map(|n| symbol(&format!("R_{n}"))).collect();
    let listing = Listing::spot(DataSource::Deriv);
    let sockets =
        CandleStream::open(&venue, listing, &symbols, Timeframe::HOUR_1).expect("a native length");
    let counts: Vec<usize> = sockets
        .sessions
        .iter()
        .map(|session| session.subscribe.len())
        .collect();
    assert_eq!(counts, [50, 2]);
    assert!(CandleStream::open(&venue, listing, &symbols, Timeframe::WEEK_1).is_none());
    let (ticks, _) = QuoteStream::open(&venue, &symbols);
    assert_eq!(ticks.subscribe.len(), 50);
}

#[test]
fn pushed_candles_and_ticks_are_read_and_nothing_else() {
    let (_, venue) = venue();
    let sockets = CandleStream::open(
        &venue,
        Listing::spot(DataSource::Deriv),
        &[symbol("R_75")],
        Timeframe::MINUTE_1,
    )
    .unwrap();
    let ohlc = r#"{"msg_type":"ohlc","ohlc":{"symbol":"R_75","granularity":60,"open_time":1797615060,"epoch":1797615086,"open":"40022.1603","high":"40051.3188","low":"40022.1603","close":"40047.1430"}}"#;
    let parsed = (sockets.parse)(Frame::Text(ohlc));
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].0, "R_75");
    assert_eq!(parsed[0].1.open_time, 1_797_615_060_000);
    assert_eq!(parsed[0].1.close, 40047.143);
    let (_, ticks) = QuoteStream::open(&venue, &[symbol("R_75")]);
    let tick =
        r#"{"msg_type":"tick","tick":{"symbol":"R_75","quote":39995.8074,"epoch":1797615320}}"#;
    let parsed = ticks(tick);
    assert_eq!(parsed[0].product_id, "R_75");
    assert_eq!(parsed[0].quote.price, 39995.8074);
    assert_eq!(parsed[0].quote.timestamp_ms, Some(1_797_615_320_000));
    for ignored in [
        r#"{"msg_type":"candles","candles":[]}"#,
        r#"{"msg_type":"tick","error":{"code":"SubscriptionLimitExceeded"}}"#,
        "not json",
    ] {
        assert!(
            (sockets.parse)(Frame::Text(ignored)).is_empty(),
            "{ignored}"
        );
        assert!(ticks(ignored).is_empty(), "{ignored}");
    }
}

#[test]
fn it_is_one_venue_with_a_lane_of_its_own() {
    let (_, venue) = venue();
    assert_eq!(venue.info().id, DataSource::Deriv);
    assert_eq!(venue.info().pace, Some(Pace::Deriv));
    assert!(venue.candles().serves_ranges());
}
