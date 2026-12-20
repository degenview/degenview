use super::Biquote;
use super::klines::bars_url;
use super::quotes::close_before;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::{NamedAssets, SymbolSearch};
use degenview_market_core::calendar::parse_iso8601;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

fn venue(rig: &Rig) -> Biquote {
    Biquote::new(&rig.context())
}

const BARS: &str = r#"{"symbol":"EURUSD","interval":"1h","bars":[
    {"openTime":"2026-11-16T11:00:00Z","open":1.2,"high":1.3,"low":1.1,"close":1.25,"volume":0,"tickVolume":9,"isOpen":true},
    {"openTime":"2026-11-16T10:00:00Z","open":1.1,"high":1.2,"low":1.0,"close":1.2,"volume":0,"tickVolume":9,"isOpen":false}
]}"#;

#[test]
fn candles_come_oldest_first_from_one_short_answer() {
    let rig = Rig::new();
    rig.http.on("/EURUSD/ohlc", BARS);
    let symbol = VenueSymbol::new(DataSource::Biquote, "eur/usd");
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 500))
        .expect("candles");
    assert_eq!(candles.len(), 2);
    assert_eq!(candles[0].close, 1.2);
    assert_eq!(candles[1].close_time - candles[1].open_time, 3_599_999);
    let urls = rig.http.urls();
    assert_eq!(urls.len(), 1, "a short page ends the history: {urls:?}");
    assert!(
        urls[0].starts_with("https://biquote.io/api/EURUSD/ohlc?interval=1h&limit="),
        "{urls:?}"
    );
}

#[test]
fn an_older_page_ends_before_the_cursor() {
    let rig = Rig::new();
    rig.http.on("/ohlc", r#"{"bars":[]}"#);
    let symbol = VenueSymbol::new(DataSource::Biquote, "EURUSD");
    let end = parse_iso8601("2026-11-16T10:00:00Z").unwrap();
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::HOUR_1,
            0,
            end,
            100,
        ))
        .expect("candles");
    assert!(candles.is_empty());
    assert!(
        rig.http.urls()[0].contains("&to=2026-11-16T09%3A59%3A59"),
        "{:?}",
        rig.http.urls()
    );
}

#[test]
fn only_markets_quoted_this_week_are_searched_by_id_and_description() {
    let rig = Rig::new();
    rig.http.on(
        "/symbols?quotedWithinDays=7",
        r#"[{"name":"XAUUSD","description":"Gold / US Dollar"},
            {"name":"AAPL","description":"Apple Inc."},
            {"name":"EURUSD","description":"Euro vs US Dollar"}]"#,
    );
    let biquote = venue(&rig);
    let gold = biquote.search_tickers("gold").expect("hits").hits;
    assert_eq!(gold.len(), 1);
    assert_eq!(gold[0].symbol, "XAUUSD");
    assert_eq!(gold[0].base.as_deref(), Some("XAU"));
    assert_eq!(gold[0].quote.as_deref(), Some("USD"));
    assert_eq!(gold[0].names.base.as_deref(), Some("Gold"));
    let apple = biquote.search_tickers("appl").expect("hits").hits;
    assert_eq!(apple[0].symbol, "AAPL");
    assert_eq!(apple[0].quote, None);
    assert_eq!(
        biquote.fetch_asset_names(),
        [("AAPL".to_owned(), "Apple Inc.".to_owned())]
    );
    assert_eq!(rig.http.sent().len(), 1, "one list for every search");
}

#[test]
fn quotes_say_what_is_shut_and_what_is_unknown() {
    let rig = Rig::new();
    rig.http.on(
        "/latest?symbols=EURUSD&symbols=NOPE",
        r#"{"EURUSD":{"mid":1.082775,"timestamp":"2026-11-16T11:58:30Z","marketState":"closed","dayDiffPercent":-9}}"#,
    );
    rig.http.on(
        "/EURUSD/ohlc",
        r#"{"bars":[
        {"openTime":"2026-11-16T00:00:00Z","open":1,"high":1,"low":1,"close":1.1},
        {"openTime":"2026-11-15T00:00:00Z","open":1,"high":1,"low":1,"close":1.05},
        {"openTime":"2026-11-13T00:00:00Z","open":1,"high":1,"low":1,"close":1.04}]}"#,
    );
    let biquote = venue(&rig);
    let asked = [
        QuoteRequest::plain(DataSource::Biquote, "EURUSD"),
        QuoteRequest::plain(DataSource::Biquote, "NOPE"),
    ];
    let first = biquote.fetch_quotes(Market::Spot, &asked).expect("quotes");
    let quote = first.outcome.quotes["EURUSD"].clone();
    assert_eq!(quote.price, 1.082775);
    assert!(quote.market_closed);
    assert_eq!(quote.previous_day_price, None);
    assert!(first.outcome.rejected.contains("NOPE"));
    first.background.expect("the close is read behind").run();

    rig.http.on(
        "/latest?symbols=EURUSD&symbols=NOPE",
        r#"{"EURUSD":{"mid":1.083,"timestamp":"2026-11-16T11:59:00Z","marketState":"open"}}"#,
    );
    let second = biquote.fetch_quotes(Market::Spot, &asked).expect("quotes");
    // Monday 16 November: Friday's close, past the Sunday bar.
    assert_eq!(
        second.outcome.quotes["EURUSD"].previous_day_price,
        Some(1.04)
    );
    assert!(second.background.is_none());
}

#[test]
fn only_a_market_said_to_be_open_is_not_shut() {
    for (state, shut) in [
        (r#","marketState":"open""#, false),
        (r#","marketState":"closed""#, true),
        (r#","marketState":"unknown""#, true),
        ("", true),
    ] {
        let rig = Rig::new();
        rig.http.on(
            "/latest?symbols=EURUSD",
            &format!(r#"{{"EURUSD":{{"mid":1.08{state}}}}}"#),
        );
        let asked = [QuoteRequest::plain(DataSource::Biquote, "EURUSD")];
        let answered = venue(&rig)
            .fetch_quotes(Market::Spot, &asked)
            .expect("quotes");
        assert_eq!(
            answered.outcome.quotes["EURUSD"].market_closed, shut,
            "{state}"
        );
    }
}

#[test]
fn the_previous_close_is_the_day_before_a_weekend_included() {
    let bar = |day: &str, close: f64| {
        let open_time = parse_iso8601(&format!("{day}T00:00:00Z")).unwrap();
        Kline {
            open_time,
            close_time: open_time,
            open: close,
            high: close,
            low: close,
            close,
            volume: 0.0,
        }
    };
    let day = |text: &str| bar(text, 0.0).open_time / 86_400_000;
    // A coin trades every day: Sunday's close is Monday's reference.
    let coin = [
        bar("2026-11-14", 1.0),
        bar("2026-11-15", 2.0),
        bar("2026-11-16", 3.0),
    ];
    assert_eq!(close_before(&coin, day("2026-11-16")), Some(2.0));
    // A share: Friday's close, nothing between.
    let share = [bar("2026-11-12", 1.0), bar("2026-11-13", 2.0)];
    assert_eq!(close_before(&share, day("2026-11-16")), Some(2.0));
    assert_eq!(close_before(&share, day("2026-11-12")), None);
}

#[test]
fn the_oldest_week_of_a_rolling_window_is_dropped_when_its_first_days_are_gone() {
    let rig = Rig::new();
    // Tuesday 29 April 2025 is the oldest day kept: its week began on Monday.
    let rows: Vec<String> = ["04-29", "04-30", "05-01", "05-02", "05-05", "05-06"]
        .iter()
        .map(|day| {
            format!(r#"{{"openTime":"2025-{day}T00:00:00Z","open":1,"high":1,"low":1,"close":1}}"#)
        })
        .collect();
    rig.http
        .on("/ohlc", &format!(r#"{{"bars":[{}]}}"#, rows.join(",")));
    rig.http
        .on("/ohlc", &format!(r#"{{"bars":[{}]}}"#, rows.join(",")));
    let symbol = VenueSymbol::new(DataSource::Biquote, "EURUSD");
    let monday = parse_iso8601("2025-05-05T00:00:00Z").unwrap();
    for request in [
        CandleRequest::latest(&symbol, Timeframe::WEEK_1, 50),
        CandleRequest::between(&symbol, Timeframe::WEEK_1, 0, monday + 7 * 86_400_000, 50),
    ] {
        let weeks = venue(&rig).fetch_candles(&request).expect("candles");
        let opens: Vec<i64> = weeks.iter().map(|week| week.open_time).collect();
        assert_eq!(opens, [monday]);
    }
}

#[test]
fn a_range_ending_just_after_a_bar_opens_asks_for_that_bar() {
    let midnight = parse_iso8601("2026-11-16T00:00:00Z").unwrap();
    let url = |before| bars_url("EURUSD", Timeframe::HOUR_1, 10, Some(before));
    assert!(url(midnight + 1).contains("&to=2026-11-16T00%3A00%3A00"));
    // A cursor at the open itself still leaves the bar out.
    assert!(url(midnight).contains("&to=2026-11-15T23%3A59%3A59"));
}

#[test]
fn volume_is_the_amount_traded_where_there_is_one_and_the_tick_count_elsewhere() {
    let rig = Rig::new();
    let bars = r#"{"bars":[{"openTime":"2026-11-16T10:00:00Z","open":1,"high":1,"low":1,"close":1,"volume":0,"tickVolume":9}]}"#;
    rig.http.on("/EURUSD/ohlc", bars);
    rig.http.on("/BTCUSDT/ohlc", bars);
    let volume = |symbol| {
        let symbol = VenueSymbol::new(DataSource::Biquote, symbol);
        venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 10))
            .expect("candles")[0]
            .volume
    };
    assert_eq!(volume("EURUSD"), 9.0);
    // Nothing traded is no volume, however often the price moved.
    assert_eq!(volume("BTCUSDT"), 0.0);
}

/// The daily candles of `symbol` when biquote answers `days` (date, open, high, low, close, ticks).
fn days_of(symbol: &str, days: &[(&str, [f64; 5])]) -> Vec<(i64, [f64; 5])> {
    let rows: Vec<String> = days
        .iter()
        .map(|(day, [o, h, l, c, v])| {
            format!(
                r#"{{"openTime":"{day}T00:00:00Z","open":{o},"high":{h},"low":{l},"close":{c},"volume":{v},"tickVolume":{v}}}"#
            )
        })
        .collect();
    let rig = Rig::new();
    rig.http
        .on("/ohlc", &format!(r#"{{"bars":[{}]}}"#, rows.join(",")));
    let symbol = VenueSymbol::new(DataSource::Biquote, symbol);
    venue(&rig)
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 50))
        .expect("candles")
        .iter()
        .map(|c| (c.open_time, [c.open, c.high, c.low, c.close, c.volume]))
        .collect()
}

fn midnight(day: &str) -> i64 {
    parse_iso8601(&format!("{day}T00:00:00Z")).unwrap()
}

#[test]
fn a_sunday_evening_is_the_start_of_mondays_candle() {
    // Friday, the two hours of Sunday 29 November, Monday, and the next Sunday evening.
    let days = [
        ("2026-11-27", [1.0, 1.2, 0.9, 1.1, 100.0]),
        ("2026-11-29", [1.3, 1.6, 1.25, 1.35, 5.0]),
        ("2026-11-30", [1.35, 1.5, 1.2, 1.4, 90.0]),
        ("2026-12-06", [1.7, 1.8, 1.65, 1.75, 3.0]),
    ];
    assert_eq!(
        days_of("EURUSD", &days),
        [
            (midnight("2026-11-27"), [1.0, 1.2, 0.9, 1.1, 100.0]),
            (midnight("2026-11-30"), [1.3, 1.6, 1.2, 1.4, 95.0]),
            // No Monday yet: the opening hours are already Monday's candle.
            (midnight("2026-12-07"), [1.7, 1.8, 1.65, 1.75, 3.0]),
        ]
    );
}

#[test]
fn a_sunday_stays_a_day_where_the_market_traded_the_saturday_or_never_shuts() {
    let days = [
        ("2026-11-28", [1.0, 1.0, 1.0, 1.0, 1.0]),
        ("2026-11-29", [2.0, 2.0, 2.0, 2.0, 1.0]),
        ("2026-11-30", [3.0, 3.0, 3.0, 3.0, 1.0]),
    ];
    assert_eq!(days_of("USDTRY_HKN", &days).len(), 3);
    assert_eq!(days_of("BTCUSD", &days[1..]).len(), 2);
}

#[test]
fn a_page_that_ends_on_a_monday_keeps_the_days_before_its_sunday_evening() {
    let rig = Rig::new();
    let day = |date: &str| {
        format!(
            r#"{{"openTime":"{date}T00:00:00Z","open":1.1,"high":1.2,"low":1.0,"close":1.15,"tickVolume":5}}"#
        )
    };
    rig.http.on(
        "/EURUSD/ohlc",
        &format!(
            r#"{{"bars":[{},{},{}]}}"#,
            day("2026-11-29"),
            day("2026-11-27"),
            day("2026-11-26")
        ),
    );
    let symbol = VenueSymbol::new(DataSource::Biquote, "EURUSD");
    let end = parse_iso8601("2026-11-30T00:00:00Z").unwrap();
    let candles = venue(&rig)
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            end,
            1,
        ))
        .expect("candles");
    let opens: Vec<i64> = candles.iter().map(|candle| candle.open_time).collect();
    assert_eq!(opens, [parse_iso8601("2026-11-27T00:00:00Z").unwrap()]);
}
