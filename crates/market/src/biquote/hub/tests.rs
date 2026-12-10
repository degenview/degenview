use super::*;
use crate::ports::fakes::Rig;
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::socket::Frame;
use crate::venue::streams::CandleFeed;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::live::extend_live;

/// A record as the hub sends it (captured 2026-12-06, shortened).
fn tick(symbol: &str, mid: f64, timestamp: &str) -> String {
    format!(
        "{{\"type\":1,\"target\":\"ReceiveTick\",\"arguments\":[{{\"symbol\":\"{symbol}\",\"bid\":{mid},\"ask\":{mid},\"last\":0.00000,\"volume\":0,\"timestamp\":\"{timestamp}\",\"mid\":{mid}}}]}}\u{1e}"
    )
}

fn at(text: &str) -> i64 {
    parse_iso8601(text).unwrap()
}

fn symbols(texts: &[&str]) -> Vec<VenueSymbol> {
    texts
        .iter()
        .map(|text| VenueSymbol::new(DataSource::Biquote, text))
        .collect()
}

fn venue(rig: &Rig) -> Biquote {
    Biquote::new(&rig.context())
}

#[test]
fn the_handshake_and_the_subscription_go_out_together() {
    let session = session(&symbols(&["eur/usd", "BTCUSD"]));
    assert_eq!(session.url, "wss://biquote.io/hubs/tick");
    assert_eq!(
        session.subscribe,
        [
            "{\"protocol\":\"json\",\"version\":1}\u{1e}",
            "{\"arguments\":[[\"EURUSD\",\"BTCUSD\"]],\"target\":\"Subscribe\",\"type\":1}\u{1e}",
        ]
    );
}

#[test]
fn a_message_may_carry_several_records_and_only_quotes_are_read() {
    let message = format!(
        "{{}}\u{1e}{{\"type\":6}}\u{1e}{}{}{{\"type\":1,\"target\":\"ReceiveSubscriptionState\",\"arguments\":[[]]}}\u{1e}",
        tick("BTCUSD", 43283.81, "2026-12-06T00:35:58Z"),
        tick("USDTRY_HKN", 50.95, "2026-12-06T00:35:12.2167269Z"),
    );
    let ticks = parse_ticks(&message);
    assert_eq!(ticks.len(), 2);
    assert_eq!(ticks[0].product_id, "BTCUSD");
    assert_eq!(ticks[0].quote.price, 43283.81);
    assert_eq!(
        ticks[0].quote.timestamp_ms,
        Some(at("2026-12-06T00:35:58Z"))
    );
    assert_eq!(
        ticks[1].quote.timestamp_ms.map(|ms| ms / 1_000),
        Some(at("2026-12-06T00:35:12Z") / 1_000)
    );
    assert!(parse_ticks("{\"type\":7,\"error\":\"closed\"}\u{1e}").is_empty());
}

#[test]
fn a_tick_is_measured_from_the_close_the_polls_read() {
    let rig = Rig::new();
    rig.http.on(
        "/latest",
        r#"{"EURUSD":{"mid":1.08,"timestamp":"2026-12-04T21:58:30Z","marketState":"open"}}"#,
    );
    rig.http.on(
        "/EURUSD/ohlc",
        r#"{"bars":[{"openTime":"2026-12-03T00:00:00Z","open":1.0,"high":1.1,"low":0.9,"close":1.05,"tickVolume":1}]}"#,
    );
    let venue = venue(&rig);
    let finish = QuoteStream::finisher(&venue).expect("a finisher");
    let previous = || {
        let mut tick = parse_ticks(&tick("EURUSD", 1.08, "2026-12-04T21:58:30Z")).remove(0);
        finish(&mut tick);
        tick.quote.previous_day_price
    };
    assert_eq!(previous(), None, "not polled yet");

    let request = QuoteRequest {
        symbol: VenueSymbol::new(DataSource::Biquote, "EURUSD"),
        chain: None,
    };
    let fetched = venue
        .fetch_quotes(Market::Spot, &[request])
        .expect("quotes");
    fetched.background.expect("the close to read").run();
    assert_eq!(previous(), Some(1.05));
}

#[test]
fn only_what_changed_is_subscribed_or_dropped() {
    let rig = Rig::new();
    let venue = venue(&rig);
    let from = symbols(&["EURUSD", "BTCUSD"]);
    let to = symbols(&["BTCUSD", "XAUUSD"]);
    assert_eq!(
        venue.change(&from, &to),
        Some(vec![
            invocation("Unsubscribe", &["EURUSD"]),
            invocation("Subscribe", &["XAUUSD"]),
        ])
    );
    assert_eq!(venue.change(&from, &from), Some(Vec::new()));
}

#[test]
fn the_ticks_of_a_bar_make_what_was_seen_of_it() {
    let rig = Rig::new();
    let venue = venue(&rig);
    let sockets = CandleStream::open(
        &venue,
        LISTINGS[0],
        &symbols(&["BTCUSD"]),
        Timeframe::MINUTE_1,
    )
    .and_then(CandleFeed::sockets)
    .expect("one-minute bars");
    let see = |mid, time| (sockets.parse)(Frame::Text(&tick("BTCUSD", mid, time)));

    see(10.0, "2026-12-06T00:35:01Z");
    see(12.0, "2026-12-06T00:35:20Z");
    let (symbol, bar) = see(11.0, "2026-12-06T00:35:59Z").remove(0);
    assert_eq!(symbol, "BTCUSD");
    assert_eq!(bar.open_time, at("2026-12-06T00:35:00Z"));
    assert_eq!(bar.close_time, at("2026-12-06T00:36:00Z") - 1);
    assert_eq!(
        (bar.open, bar.high, bar.low, bar.close, bar.volume),
        (10.0, 12.0, 10.0, 11.0, 0.0)
    );

    let (_, next) = see(9.0, "2026-12-06T00:36:00Z").remove(0);
    assert_eq!((next.open, next.high), (9.0, 9.0));
    assert!(
        see(8.0, "2026-12-06T00:35:59Z").is_empty(),
        "an earlier bar"
    );
}

#[test]
fn a_sunday_evening_is_part_of_mondays_candle_where_the_history_joins_them() {
    let sunday = at("2026-12-06T22:30:00Z");
    let day = |symbol| day_of(symbol, sunday) * DAY_MS;
    assert_eq!(day("EURUSD"), at("2026-12-07T00:00:00Z"));
    assert_eq!(day("US500"), at("2026-12-07T00:00:00Z"));
    assert_eq!(day("BTCUSD"), at("2026-12-06T00:00:00Z"));
    assert_eq!(day("USDTRY_HKN"), at("2026-12-06T00:00:00Z"));
}

#[test]
fn a_sunday_tick_extends_the_monday_candle_the_history_holds() {
    let sunday = Tick {
        symbol: "EURUSD".to_owned(),
        price: 1.2,
        at_ms: at("2026-12-06T22:30:00Z"),
    };
    let (_, seen) = see(&mut HashMap::new(), Timeframe::DAY_1, sunday).expect("a bar");
    let monday = at("2026-12-07T00:00:00Z");
    let mut candles = vec![Kline {
        open_time: monday,
        close_time: monday + DAY_MS - 1,
        open: 1.1,
        high: 1.1,
        low: 1.1,
        close: 1.1,
        volume: 5.0,
    }];
    let grid = DataSource::Biquote.market_grid("EURUSD");
    assert_eq!(
        extend_live(grid, Timeframe::DAY_1, &mut candles, &seen),
        Some(monday)
    );
    assert_eq!((candles[0].high, candles[0].close), (1.2, 1.2));
}

#[test]
fn only_a_base_of_a_day_or_shorter_is_opened() {
    let rig = Rig::new();
    let venue = venue(&rig);
    let open = |base| CandleStream::open(&venue, LISTINGS[0], &symbols(&["BTCUSD"]), base);
    assert!(open(Timeframe::DAY_1).is_some());
    assert!(open(Timeframe::WEEK_1).is_none());
}
