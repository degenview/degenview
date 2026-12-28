//! Tiingo on the test rig: what is downloaded, when, and what charts are drawn from.

use super::Tiingo;
use super::history::{CATCH_UP_RETRY, Filled, HISTORY_START_MS, WINDOW_DAYS, series};
use crate::error::ErrorKind;
use crate::ports::archive::{CandleArchive, Coverage};
use crate::ports::clock::Clock;
use crate::ports::fakes::Rig;
use crate::ports::http::{Answer, Http, Request};
use crate::ports::ledger::RequestLedger;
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
    rig.clock.advance(CATCH_UP_RETRY / 2);
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 1, "not yet old");
    rig.clock.advance(CATCH_UP_RETRY);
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
    rig.clock.advance(CATCH_UP_RETRY * 2);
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
        candles.extend(super::wire::parse_prices("eurusd", &rows(start, hours * 2)).unwrap());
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
fn a_watchlist_round_over_the_weekend_fetches_the_close_an_hour_short() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Friday 27 Nov 2026, the market closing at 22:00 UTC.
    let close = at(2026, 11, 27, 22);
    let downloaded_to = close - HOUR_MS;
    rig.archive
        .store(
            &series("eurusd"),
            &[],
            Some(Coverage {
                start_ms: downloaded_to - DAY_MS,
                end_ms: downloaded_to,
            }),
        )
        .unwrap();
    let to = |now_ms: i64| {
        rig.clock.advance(std::time::Duration::from_millis(
            (now_ms - rig.clock.now_ms()) as u64,
        ));
        tiingo.history.is_due(&series("eurusd")).unwrap()
    };
    // Trading, an hour is within what a watchlist price tolerates.
    assert!(!to(downloaded_to + HOUR_MS - 60_000));
    assert!(to(close + HOUR_MS));
}

#[test]
fn over_the_weekend_a_pair_that_stopped_early_stands_at_the_close() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Friday 27 Nov 2026, closing at 22:00 UTC; the pair's last half hour is at 19:00.
    let close = at(2026, 11, 27, 22);
    let last = Kline {
        open_time: close - 3 * HOUR_MS,
        close_time: close - 3 * HOUR_MS + HALF_HOUR_MS - 1,
        open: 1.1,
        high: 1.1,
        low: 1.1,
        close: 1.1,
        volume: 0.0,
    };
    rig.archive
        .store(
            &series("eurusd"),
            std::slice::from_ref(&last),
            Some(Coverage {
                start_ms: close - 3 * DAY_MS,
                end_ms: close + HOUR_MS,
            }),
        )
        .unwrap();
    let saturday = close + DAY_MS / 2;
    rig.clock.advance(std::time::Duration::from_millis(
        (saturday - rig.clock.now_ms()) as u64,
    ));
    let pairs = [QuoteRequest::plain(DataSource::Tiingo, "eurusd")];
    let fetched = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert_eq!(fetched.outcome.quotes["eurusd"].timestamp_ms, Some(close));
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
    rig.ledger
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
        rig.ledger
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
        rig.ledger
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
    let mut tick = parse(r#"{"service":"fx","messageType":"A","data":["Q","eurusd","2026-11-18T12:10:00.000000+00:00",1.0,1.2,1.2001,1.0,1.2002]}"#).remove(0);
    tiingo.finisher().expect("Tiingo finishes its ticks")(&mut tick);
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

/// Queues `body` as the answer to the next `count` price requests.
fn feed(rig: &Rig, count: usize, body: &str) {
    for _ in 0..count {
        rig.http.on("/eurusd/prices", body);
    }
}

fn kept(rig: &Rig, open_time: i64) -> Kline {
    rig.archive
        .candles(&series("eurusd"), open_time, open_time + 1, 1)
        .unwrap()
        .pop()
        .unwrap()
}

#[test]
fn opening_a_daily_chart_and_its_first_older_page_costs_two_requests() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 96 * HOUR_MS, 192));
    rig.http.on("/eurusd/prices", &rows(at(2026, 4, 6, 0), 96));
    feed(&rig, 20, "[]");
    let symbol = eurusd();
    let first = tiingo
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 500))
        .unwrap();
    let end = first[0].open_time;
    let older = tiingo
        .fetch_candles(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            end,
            1_000,
        ))
        .unwrap();
    assert!(!older.is_empty());
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn a_range_that_names_its_start_is_downloaded_back_to_it() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 96 * HOUR_MS, 192));
    feed(&rig, 20, "[]");
    let start = Rig::NOON - 500 * DAY_MS;
    tiingo
        .fetch_candles(&CandleRequest::between(
            &eurusd(),
            Timeframe::DAY_1,
            start,
            Rig::NOON,
            1_000,
        ))
        .unwrap();
    let covered = rig.archive.coverage(&series("eurusd")).unwrap().unwrap();
    assert!(covered.start_ms <= start);
    assert_eq!(rig.http.sent().len(), 3, "the newest window and two older");
}

#[test]
fn scrolling_back_with_a_refused_key_costs_one_request() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let start = Rig::NOON - 4 * HOUR_MS;
    rig.http.on("/eurusd/prices", &rows(start, 8));
    let symbol = eurusd();
    tiingo
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4))
        .unwrap();
    for _ in 0..5 {
        rig.http
            .fail("/eurusd/prices", crate::ports::http::Error::Status(401));
    }
    for _ in 0..5 {
        let older = CandleRequest::between(&symbol, Timeframe::MINUTE_30, 0, start, 1_000);
        let error = tiingo.fetch_candles(&older).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unauthorized);
        rig.clock.advance(std::time::Duration::from_secs(15));
    }
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn quotes_never_take_a_downloaded_half_hours_place() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let open = Rig::NOON;
    // The first quote of the half hour is written, the second is not yet.
    tiingo.ticks.take("eurusd", open + 60_000, 1.10);
    tiingo.ticks.take("eurusd", open + 61_000, 1.11);
    // A later download covers it whole.
    let downloaded = Kline {
        open_time: open,
        close_time: open + HALF_HOUR_MS - 1,
        open: 1.10,
        high: 1.20,
        low: 1.00,
        close: 1.15,
        volume: 0.0,
    };
    rig.archive
        .store(
            &series("eurusd"),
            std::slice::from_ref(&downloaded),
            Some(Coverage {
                start_ms: open - DAY_MS,
                end_ms: open + HOUR_MS,
            }),
        )
        .unwrap();
    // Hours later the socket is back.
    tiingo.ticks.take("eurusd", open + 5 * HOUR_MS, 1.30);
    assert_eq!(kept(&rig, open), downloaded);
}

#[test]
fn quotes_are_merged_into_a_half_hour_downloaded_in_part() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let open = Rig::NOON;
    tiingo.ticks.take("eurusd", open + 60_000, 1.10);
    tiingo.ticks.take("eurusd", open + 61_000, 1.05);
    let downloaded = Kline {
        open_time: open,
        close_time: open + HALF_HOUR_MS - 1,
        open: 1.10,
        high: 1.20,
        low: 1.08,
        close: 1.15,
        volume: 0.0,
    };
    rig.archive
        .store(
            &series("eurusd"),
            std::slice::from_ref(&downloaded),
            Some(Coverage {
                start_ms: open - DAY_MS,
                end_ms: open + 600_000,
            }),
        )
        .unwrap();
    tiingo.ticks.take("eurusd", open + HALF_HOUR_MS, 1.30);
    let merged = kept(&rig, open);
    assert_eq!((merged.high, merged.low), (1.20, 1.05));
    assert_eq!(merged.close, 1.15, "the download is newer than the quote");
}

#[test]
fn the_last_quote_before_a_silence_is_what_a_read_finds() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let open = Rig::NOON;
    // The first quote is written at once, the second is held back for the next write.
    tiingo.ticks.take("eurusd", open + 60_000, 1.10);
    tiingo.ticks.take("eurusd", open + 61_000, 1.11);
    let read = tiingo
        .history
        .stored(&series("eurusd"), open, open + 1, 1)
        .unwrap();
    assert_eq!(read[0].close, 1.11);
}

#[test]
fn a_day_before_the_close_ends_at_the_half_hour_before_it() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let then = at(2026, 11, 26, 22);
    let candle = |open_time: i64, price: f64| Kline {
        open_time,
        close_time: open_time + HALF_HOUR_MS - 1,
        open: price,
        high: price,
        low: price,
        close: price,
        volume: 0.0,
    };
    rig.archive
        .store(
            &series("eurusd"),
            &[candle(then - HALF_HOUR_MS, 107.0), candle(then, 108.0)],
            None,
        )
        .unwrap();
    // Within the half hour that opens at `then`, and then on its boundary: the second must not
    // be answered with what was remembered for the first.
    assert_eq!(
        tiingo.ticks.day_ago("eurusd", then + DAY_MS + 1),
        Some(108.0)
    );
    assert_eq!(tiingo.ticks.day_ago("eurusd", then + DAY_MS), Some(107.0));
}

#[test]
fn a_read_does_not_hide_the_silence_after_it_from_the_next_quote() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let open = Rig::NOON;
    tiingo.ticks.take("eurusd", open + 60_000, 1.10);
    tiingo.ticks.take("eurusd", open + 61_000, 1.11);
    tiingo.ticks.flush("eurusd");
    let downloaded = Kline {
        open_time: open,
        close_time: open + HALF_HOUR_MS - 1,
        open: 1.05,
        high: 1.20,
        low: 1.00,
        close: 1.11,
        volume: 0.0,
    };
    rig.archive
        .store(
            &series("eurusd"),
            std::slice::from_ref(&downloaded),
            Some(Coverage {
                start_ms: open - DAY_MS,
                end_ms: open + 120_000,
            }),
        )
        .unwrap();
    let candle = tiingo.ticks.take("eurusd", open + 10 * 60_000, 1.12);
    assert_eq!((candle.open, candle.high, candle.low), (1.05, 1.20, 1.00));
}

#[test]
fn quotes_after_a_weekend_continue_what_was_followed_to_its_close() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let close = at(2026, 11, 27, 22);
    rig.archive
        .store(
            &series("eurusd"),
            &[],
            Some(Coverage {
                start_ms: close - DAY_MS,
                end_ms: close - 60_000,
            }),
        )
        .unwrap();
    let sunday_open = at(2026, 11, 29, 22);
    tiingo.ticks.take("eurusd", sunday_open + 30_000, 1.10);
    assert_eq!(
        tiingo.ticks.followed_to("eurusd"),
        Some(sunday_open + 30_000)
    );
}

#[test]
fn a_kept_price_is_stamped_with_when_it_was_got() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 4 * HOUR_MS, 9));
    tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::MINUTE_30, 4))
        .unwrap();
    rig.clock.advance(std::time::Duration::from_secs(25 * 60));
    let pairs = [QuoteRequest::plain(DataSource::Tiingo, "eurusd")];
    let fetched = tiingo.fetch_quotes(Market::Spot, &pairs).unwrap();
    assert_eq!(
        fetched.outcome.quotes["eurusd"].timestamp_ms,
        Some(Rig::NOON)
    );
}

#[test]
fn a_chart_is_not_left_with_a_hole_and_a_followed_pair_is_not_asked_again() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    feed(&rig, 10, &rows(Rig::NOON - 4 * HOUR_MS, 8));
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    tiingo.fetch_candles(&chart).unwrap();
    // The socket follows the pair without a break for an hour.
    for minute in 0..60 {
        rig.clock.advance(std::time::Duration::from_secs(60));
        tiingo
            .ticks
            .take("eurusd", Rig::NOON + (minute + 1) * 60_000, 1.1);
    }
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 1, "nothing is missing");
    // It falls silent, and ten minutes of trading are missing.
    rig.clock.advance(std::time::Duration::from_secs(10 * 60));
    tiingo.fetch_candles(&chart).unwrap();
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn the_plans_bytes_count_the_rows_that_are_not_kept() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    // Saturday: Tiingo quotes it, the archive does not keep it.
    rig.http
        .on("/eurusd/prices", &rows(at(2026, 11, 14, 0), 48));
    let _ = tiingo.fetch_candles(&CandleRequest::latest(&eurusd(), Timeframe::MINUTE_30, 4));
    assert_eq!(
        rig.ledger.downloaded_since(DataSource::Tiingo, 0).unwrap(),
        48
    );
}

#[test]
fn a_price_from_long_before_is_no_price_a_day_ago() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    let candle = Kline {
        open_time: Rig::NOON - 7 * DAY_MS,
        close_time: Rig::NOON - 7 * DAY_MS + HALF_HOUR_MS - 1,
        open: 1.0,
        high: 1.0,
        low: 1.0,
        close: 1.0,
        volume: 0.0,
    };
    rig.archive
        .store(&series("eurusd"), std::slice::from_ref(&candle), None)
        .unwrap();
    assert_eq!(tiingo.ticks.day_ago("eurusd", Rig::NOON), None);
}

/// The rig's HTTP, answering late and saying when it was first asked.
struct SlowHttp {
    inner: std::sync::Arc<crate::ports::fakes::FakeHttp>,
    asked: std::sync::mpsc::SyncSender<()>,
}

impl Http for SlowHttp {
    fn get(&self, request: &Request<'_>) -> Result<String, crate::ports::http::Error> {
        let _ = self.asked.try_send(());
        std::thread::sleep(std::time::Duration::from_millis(100));
        self.inner.get(request)
    }

    fn get_bytes(&self, request: &Request<'_>) -> Result<Vec<u8>, crate::ports::http::Error> {
        self.inner.get_bytes(request)
    }

    fn get_raw(&self, request: &Request<'_>) -> Result<Answer, crate::ports::http::Error> {
        self.inner.get_raw(request)
    }

    fn post_json(
        &self,
        request: &Request<'_>,
        body: &str,
    ) -> Result<Answer, crate::ports::http::Error> {
        self.inner.post_json(request, body)
    }
}

#[test]
fn whoever_asks_during_a_first_look_waits_for_it() {
    let rig = Rig::new();
    rig.credentials.save_tiingo("t0k");
    rig.http
        .on("/eurusd/prices", &rows(Rig::NOON - 4 * HOUR_MS, 8));
    let (asked, first_asked) = std::sync::mpsc::sync_channel(1);
    let mut context = rig.context();
    context.http = std::sync::Arc::new(SlowHttp {
        inner: rig.http.clone(),
        asked,
    });
    let tiingo = Tiingo::new(&context);
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| tiingo.fetch_candles(&chart));
        first_asked.recv().unwrap();
        assert_eq!(tiingo.fetch_candles(&chart).unwrap().len(), 4);
        assert_eq!(first.join().unwrap().unwrap().len(), 4);
    });
    assert_eq!(rig.http.sent().len(), 1);
}

#[test]
fn a_failed_download_is_written_down_once() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    rig.http
        .fail("/eurusd/prices", crate::ports::http::Error::Status(401));
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    tiingo.fetch_candles(&chart).unwrap_err();
    tiingo.fetch_candles(&chart).unwrap_err();
    let lines = rig.diagnostics.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("eurusd"), "{lines:?}");
    assert!(!lines[0].contains("t0k"), "no credential: {lines:?}");
}

#[test]
fn a_deleted_history_is_downloaded_again_at_once() {
    let rig = Rig::new();
    let tiingo = venue(&rig);
    feed(&rig, 2, &rows(Rig::NOON - 4 * HOUR_MS, 8));
    let symbol = eurusd();
    let chart = CandleRequest::latest(&symbol, Timeframe::MINUTE_30, 4);
    tiingo.fetch_candles(&chart).unwrap();
    rig.archive.clear();
    tiingo.history_deleted();
    assert_eq!(tiingo.fetch_candles(&chart).unwrap().len(), 4);
    assert_eq!(rig.http.sent().len(), 2);
}
