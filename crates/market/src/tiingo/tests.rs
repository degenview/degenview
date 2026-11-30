//! Tiingo on the test rig: what is downloaded, when, and what charts are drawn from.

use super::Tiingo;
use super::history::{CATCH_UP_AFTER, Filled, HISTORY_START_MS, WINDOW_DAYS, series};
use crate::error::ErrorKind;
use crate::ports::archive::CandleArchive;
use crate::ports::fakes::Rig;
use crate::venue::candles::{CandleRequest, CandleSource};
use crate::venue::quotes::{QuoteRequest, QuoteSource};
use crate::venue::search::SymbolSearch;
use crate::venue::streams::QuoteStream;
use degenview_market_core::calendar::days_from_civil;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const HALF_HOUR_MS: i64 = 1_800_000;

fn venue(rig: &Rig) -> Tiingo {
    rig.credentials.save_tiingo("t0k");
    Tiingo::new(&rig.context())
}

fn eurusd() -> VenueSymbol {
    VenueSymbol::new(DataSource::Tiingo, "EUR/USD")
}

fn at(year: i64, month: i64, date: i64, hour: i64) -> i64 {
    days_from_civil(year, month, date) * DAY_MS + hour * HOUR_MS
}

/// Tiingo's answer: a half hour every half hour from `start` for `count`, priced by index.
fn rows(start: i64, count: usize) -> String {
    let rows: Vec<String> = (0..count)
        .map(|index| {
            let open_time = start + index as i64 * HALF_HOUR_MS;
            let price = 1.0 + index as f64 / 1_000.0;
            format!(
                r#"{{"date":"{}","ticker":"eurusd","open":{price},"high":{},"low":{},"close":{price}}}"#,
                degenview_market_core::calendar::iso8601(open_time),
                price + 0.0005,
                price - 0.0005,
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
}

#[test]
fn without_a_token_nothing_is_asked_and_the_token_is_what_is_missing() {
    let rig = Rig::new();
    let tiingo = Tiingo::new(&rig.context());
    let error = tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::HOUR_1, 10))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::MissingKey);
    assert_eq!(
        tiingo.search_tickers("eur").unwrap_err().kind,
        ErrorKind::MissingKey
    );
    assert!(rig.http.urls().is_empty());
}

#[test]
fn a_first_look_downloads_the_newest_window_once_and_charts_draw_from_the_archive() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // The rig's clock is Monday 16 Nov 2026, noon UTC: the 24 hours before it.
    let since = Rig::NOON - 24 * HOUR_MS;
    rig.http.on("/eurusd/prices", &rows(since, 48));
    let hours = tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::HOUR_1, 5))
        .unwrap();
    assert_eq!(hours.len(), 5);
    assert_eq!(hours.last().unwrap().open_time, Rig::NOON - HOUR_MS);
    let sent = rig.http.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].url,
        "https://api.tiingo.com/tiingo/fx/eurusd/prices?startDate=2026-05-01&endDate=2026-11-16&resampleFreq=30min"
    );
    assert_eq!(
        sent[0].headers,
        [("Authorization".into(), "Token t0k".into())]
    );
    assert_eq!(sent[0].pace, Some(crate::ports::http::Pace::Tiingo));
    // Drawn again, at another length: from the archive, no request.
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::HOUR_4, 3))
        .unwrap();
    assert_eq!(rig.http.sent().len(), 1);
    let span = rig.archive.coverage(&series("eurusd")).unwrap().unwrap();
    assert_eq!(
        span.start_ms,
        (Rig::NOON / DAY_MS - WINDOW_DAYS + 1) * DAY_MS
    );
    assert_eq!(span.end_ms, Rig::NOON);
}

#[test]
fn a_pair_is_caught_up_only_once_its_download_is_old_and_not_more_often() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 4 * HOUR_MS, 8));
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    tiingo.fetch_candles(&chart).unwrap();
    rig.clock.advance(CATCH_UP_AFTER / 2);
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 1, "not yet old");
    rig.clock.advance(CATCH_UP_AFTER);
    rig.http.on("/eurusd/prices", "[]");
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 2, "caught up");
    assert!(
        rig.http.sent()[1]
            .url
            .contains("startDate=2026-11-16&endDate=2026-11-16")
    );
    rig.http.on("/eurusd/prices", "[]");
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 2, "the next try waits");
}

#[test]
fn a_failed_download_still_draws_what_is_kept() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 4 * HOUR_MS, 8));
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    tiingo.fetch_candles(&chart).unwrap();
    rig.clock.advance(CATCH_UP_AFTER * 2);
    rig.http
        .fail("/eurusd/prices", crate::ports::http::Error::Status(429));
    assert_eq!(tiingo.fetch_candles(&chart).unwrap().len(), 4);
}

#[test]
fn a_daily_chart_rolls_over_at_five_in_new_york_and_has_no_sunday_candle() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Friday 13 Nov 22:00 UTC is the close; Tiingo has nothing until Sunday 15 Nov 22:00 UTC.
    let mut candles: Vec<Kline> = Vec::new();
    for (start, hours) in [(at(2026, 11, 12, 22), 24), (at(2026, 11, 15, 22), 14)] {
        candles.extend(super::wire::parse_prices(&rows(start, hours * 2)).unwrap());
    }
    rig.archive
        .store(
            &series("eurusd"),
            &candles,
            Some(crate::ports::archive::Coverage {
                start_ms: at(2026, 11, 12, 0),
                end_ms: Rig::NOON,
            }),
        )
        .unwrap();
    let days = tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::DAY_1, 5))
        .unwrap();
    let opens: Vec<i64> = days.iter().map(|day| day.open_time).collect();
    assert_eq!(opens, [at(2026, 11, 12, 22), at(2026, 11, 15, 22)]);
    assert!(rig.http.sent().is_empty());
}

#[test]
fn half_hours_tiingo_quotes_while_the_market_is_closed_are_not_kept() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Saturday 14 Nov 2026 to Monday 16 Nov noon, every half hour: only Sunday 22:00 UTC on trades.
    let since = at(2026, 11, 14, 0);
    rig.http.on(
        "/eurusd/prices",
        &rows(since, ((Rig::NOON - since) / HALF_HOUR_MS) as usize),
    );
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::MINUTE_30, 4))
        .unwrap();
    let kept = rig
        .archive
        .candles(&series("eurusd"), 0, i64::MAX, 1_000)
        .unwrap();
    assert_eq!(kept.first().unwrap().open_time, at(2026, 11, 15, 22));
    assert_eq!(
        kept.len() as i64,
        (Rig::NOON - at(2026, 11, 15, 22)) / HALF_HOUR_MS
    );
}

#[test]
fn an_older_page_downloads_the_windows_it_needs_back_to_2020() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 2 * HOUR_MS, 4));
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::MINUTE_30, 4))
        .unwrap();
    let first_kept = rig
        .archive
        .coverage(&series("eurusd"))
        .unwrap()
        .unwrap()
        .start_ms;
    rig.http
        .on("/eurusd/prices", &rows(first_kept - 10 * HALF_HOUR_MS, 10));
    let older = tiingo
        .fetch_candles(&CandleRequest::between(
            &eurusd(),
            Timeframe::MINUTE_30,
            0,
            Rig::NOON - 2 * HOUR_MS,
            6,
        ))
        .unwrap();
    assert_eq!(older.len(), 6);
    assert_eq!(older.last().unwrap().open_time, first_kept - HALF_HOUR_MS);
    assert_eq!(rig.http.sent().len(), 2);
    let span = rig.archive.coverage(&series("eurusd")).unwrap().unwrap();
    assert_eq!(span.start_ms, first_kept - WINDOW_DAYS * DAY_MS);
    assert!(span.start_ms >= HISTORY_START_MS);
}

#[test]
fn the_background_fill_takes_the_core_pairs_first_and_stops_at_the_months_budget() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http.on("/prices", "[]");
    assert_eq!(
        tiingo.fill_history().unwrap(),
        Filled::Window {
            symbol: "eurusd".into()
        }
    );
    assert!(rig.http.urls()[0].contains("/eurusd/prices"));
    rig.archive
        .record_download(DataSource::Tiingo, Rig::NOON, 7_000_000)
        .unwrap();
    assert_eq!(tiingo.fill_history().unwrap(), Filled::MonthSpent);
    assert_eq!(rig.http.sent().len(), 1);
}

#[test]
fn the_fill_leaves_a_share_of_the_hour_to_what_a_person_opens() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    for minute in 0..30 {
        rig.archive
            .record_request(DataSource::Tiingo, Rig::NOON - minute * 60_000)
            .unwrap();
    }
    assert_eq!(tiingo.fill_history().unwrap(), Filled::HourSpent);
    assert!(rig.http.sent().is_empty());
}

#[test]
fn a_pair_whose_answer_cannot_be_read_is_set_aside_and_the_fill_goes_on() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http.on("/eurusd/prices", r#"[{"date":"broken"}]"#);
    rig.http.on("/gbpusd/prices", "[]");
    assert_eq!(
        tiingo.fill_history().unwrap(),
        Filled::Skipped {
            symbol: "eurusd".into()
        }
    );
    assert_eq!(
        tiingo.fill_history().unwrap(),
        Filled::Window {
            symbol: "gbpusd".into()
        }
    );
}

#[test]
fn the_hours_budget_is_the_archives_so_another_process_or_a_relaunch_counts_too() {
    let rig = Rig::new();
    // Another process (the alert agent, or this app before a relaunch) made 45 requests this hour.
    for minute in 0..45 {
        rig.archive
            .record_request(DataSource::Tiingo, Rig::NOON - minute * 60_000)
            .unwrap();
    }
    let tiingo = venue(&rig);
    let error = tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::HOUR_1, 5))
        .unwrap_err();
    assert!(error.is_rate_limited(), "refused at once, never waited for");
    assert!(rig.http.sent().is_empty());
    // An hour later the oldest have aged out.
    rig.clock.advance(std::time::Duration::from_secs(3_600));
    rig.http.on("/eurusd/prices", &rows(Rig::NOON, 4));
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::HOUR_1, 1))
        .unwrap();
    assert_eq!(rig.http.sent().len(), 1);
}

#[test]
fn a_quote_mid_half_hour_keeps_the_kept_open_and_range() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let open_time = Rig::NOON;
    rig.archive
        .store(
            &series("eurusd"),
            &[Kline {
                open_time,
                close_time: open_time + HALF_HOUR_MS - 1,
                open: 1.10,
                high: 1.12,
                low: 1.09,
                close: 1.11,
                volume: 0.0,
            }],
            None,
        )
        .unwrap();
    let candle = tiingo.ticks.take("eurusd", open_time + 10 * 60_000, 1.115);
    assert_eq!(
        (candle.open, candle.high, candle.low, candle.close),
        (1.10, 1.12, 1.09, 1.115)
    );
    let candle = tiingo.ticks.take("eurusd", open_time + 11 * 60_000, 1.125);
    assert_eq!(candle.high, 1.125);
}

#[test]
fn a_watchlist_quote_is_the_newest_close_against_the_close_a_day_before() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Wednesday 18 Nov 2026, noon: the day before traded all through.
    rig.clock
        .advance(std::time::Duration::from_secs(2 * 86_400));
    let start = Rig::NOON + 2 * DAY_MS - 26 * HOUR_MS;
    rig.http.on("/eurusd/prices", &rows(start, 52));
    let pairs = [QuoteRequest::plain(DataSource::Tiingo, "eurusd")];
    // A round never downloads: the pair it has nothing of is handed back, once.
    let first = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert!(first.outcome.quotes.is_empty());
    assert!(rig.http.sent().is_empty());
    let again = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert!(
        again.background.is_none(),
        "already being brought up to date"
    );
    first
        .background
        .expect("a download to run after the round")
        .run();
    assert_eq!(rig.http.sent().len(), 1);
    let fetched = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert!(fetched.background.is_none());
    let quote = &fetched.outcome.quotes["eurusd"];
    assert!((quote.price - 1.051).abs() < 1e-9);
    // A day before the newest half hour closed: the half hour that opened 24h30m before it.
    assert!((quote.previous_day_price.unwrap() - 1.003).abs() < 1e-9);
    let (_, parse) = tiingo.open(&[eurusd()]);
    let tick = parse(r#"{"service":"fx","messageType":"A","data":["Q","eurusd","2026-11-18T12:10:00.000000+00:00",1.0,1.2,1.2001,1.0,1.2002]}"#).remove(0);
    assert_eq!(tick.product_id, "eurusd");
    assert!(tick.quote.previous_day_price.is_some());
}

#[test]
fn a_pairs_failed_first_look_is_answered_from_memory_until_it_may_be_tried_again() {
    use super::history::FIRST_LOOK_RETRY;
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http.on("/eurusd/prices", r#"[{"date":"broken"}]"#);
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::HOUR_1, 5);
    for _ in 0..5 {
        let error = tiingo.fetch_candles(&chart).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{error:?}");
    }
    assert_eq!(rig.http.sent().len(), 1, "one request, not one a refresh");
    rig.clock.advance(FIRST_LOOK_RETRY);
    rig.http.on("/eurusd/prices", &rows(Rig::NOON - HOUR_MS, 2));
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn a_wrong_key_pauses_tiingo_once_for_every_pair_until_a_test_succeeds() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .fail("/prices", crate::ports::http::Error::Status(403));
    for symbol in ["eurusd", "gbpusd", "usdjpy", "audusd"] {
        let pair = VenueSymbol::new(DataSource::Tiingo, symbol);
        let error = tiingo
            .fetch_candles(&CandleRequest::latest(&pair, Timeframe::HOUR_1, 5))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unauthorized, "{symbol}");
    }
    assert_eq!(rig.http.sent().len(), 1, "one request for all of them");
    // The key is put right and tested: downloads go on at once.
    rig.http.on("/top", "[]");
    tiingo.test_connection().unwrap();
    rig.http.on("/gbpusd/prices", &rows(Rig::NOON - HOUR_MS, 2));
    let gbpusd = VenueSymbol::new(DataSource::Tiingo, "gbpusd");
    tiingo
        .fetch_candles(&CandleRequest::latest(&gbpusd, Timeframe::MINUTE_30, 1))
        .unwrap();
}

#[test]
fn a_watchlist_row_says_why_its_download_failed_and_names_a_pair_tiingo_does_not_have() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http.on("/eurusd/prices", r#"[{"date":"broken"}]"#);
    rig.http.on("/zzzusd/prices", "[]");
    let pairs = [
        QuoteRequest::plain(DataSource::Tiingo, "eurusd"),
        QuoteRequest::plain(DataSource::Tiingo, "zzzusd"),
    ];
    tiingo
        .fetch_quotes(Market::Spot, &pairs)
        .unwrap()
        .background
        .expect("downloads to run after the round")
        .run();
    let next = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert!(next.background.is_none(), "neither is asked again yet");
    assert_eq!(next.outcome.failed.len(), 1);
    assert_eq!(next.outcome.failed[0].0, ["eurusd"]);
    assert!(matches!(
        next.outcome.failed[0].1.kind,
        ErrorKind::Malformed(_)
    ));
    assert!(next.outcome.rejected.contains("zzzusd"));
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn a_glance_draws_what_is_kept_and_downloads_nothing() {
    use crate::venue::candles::KeptCandles;
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let symbol = eurusd();
    let glance = CandleRequest::latest(&symbol, Timeframe::DAY_1, 30);
    assert_eq!(
        tiingo.kept_candles(&glance).unwrap_err().kind,
        ErrorKind::NoData
    );
    assert!(rig.http.sent().is_empty());
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 4 * HOUR_MS, 8));
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::MINUTE_30, 2))
        .unwrap();
    assert!(!tiingo.kept_candles(&glance).unwrap().is_empty());
    assert_eq!(rig.http.sent().len(), 1);
}
