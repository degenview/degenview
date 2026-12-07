use super::interval::{Interval, MAX_WINDOWS, WINDOW_POINTS, Window};
use super::*;
use crate::error::ErrorKind;
use crate::ports::fakes::Rig;
use crate::ports::http::{self, Retry};
use crate::venue::candles::{CandleRequest, TAIL_LIMIT};
use crate::venue::quotes::QuoteRequest;
use crate::venue::search::{Cut, NAME_SEPARATOR, Order};
use degenview_market_core::calendar::iso8601;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::bucket::bucket_start_ms;
use degenview_market_core::market::crypto_cap::{CRYPTO_CAPS, TetherCap, Unit};
use std::time::Duration;

const NOW: i64 = Rig::NOON;
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::CryptoCap, text)
}

fn venue(rig: &Rig) -> CryptoCap {
    CryptoCap::new(&rig.context())
}

// ---- what a response says -------------------------------------------------------------------

/// Two readings as the website answers them (2026-11-21), trimmed to the fields that are read.
const BODY: &str = r#"{"data":{"quotes":[
  {"timestamp":"2026-11-21T07:10:00.000Z","searchInterval":"5","btcDominance":58.4893,"ethDominance":9.9848,
   "activeCryptocurrencies":7952,
   "quote":[{"name":"USD","timestamp":"2026-11-21T07:10:00.000Z","totalMarketCap":2002891524988.97000000,
             "totalVolume24H":147854065217.62,"altcoinMarketCap":831413723206.62000000}]},
  {"timestamp":"2026-11-21T07:15:00.000Z","searchInterval":"5","btcDominance":58.4433,"ethDominance":9.9741,
   "quote":[{"name":"USD","timestamp":"2026-11-21T07:15:00.000Z","totalMarketCap":1999149660677.21000000,
             "altcoinMarketCap":830781546903.87000000}]}
 ],"totalCryptocurrencies":40244},
 "status":{"timestamp":"2026-11-21T08:07:39.787Z","error_code":"0","error_message":"SUCCESS","elapsed":"14","credit_count":0}}"#;

fn error_body(code: &str, message: &str) -> String {
    format!(r#"{{"status":{{"error_code":"{code}","error_message":"{message}"}}}}"#)
}

#[test]
fn a_response_is_read_into_readings_oldest_first() {
    let readings = parse::readings(BODY).unwrap();
    assert_eq!(readings.len(), 2);
    assert_eq!(readings[0].time_ms, 1_795_245_000_000);
    assert_eq!(readings[1].time_ms - readings[0].time_ms, 300_000);
    assert!((readings[0].total_cap - 2_002_891_524_988.97).abs() < 1.0);
    assert!((readings[0].altcoin_cap - 831_413_723_206.62).abs() < 1.0);
    assert_eq!(readings[0].btc_dominance, 58.4893);
    assert_eq!(readings[0].eth_dominance, 9.9848);
}

#[test]
fn readings_arrive_in_any_order_and_once() {
    let body = r#"{"data":{"quotes":[
      {"timestamp":"2026-11-21T07:15:00.000Z","btcDominance":58.0,"quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]},
      {"timestamp":"2026-11-21T07:10:00.000Z","btcDominance":58.1,"quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]},
      {"timestamp":"2026-11-21T07:10:00.000Z","btcDominance":58.1,"quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]}
    ]}}"#;
    let readings = parse::readings(body).unwrap();
    assert_eq!(readings.len(), 2);
    assert!(readings[0].time_ms < readings[1].time_ms);
    // The history starts before Ether: no dominance is none.
    assert_eq!(readings[0].eth_dominance, 0.0);
}

#[test]
fn a_reading_without_its_figures_is_left_out_and_none_is_still_an_answer() {
    let body = r#"{"data":{"quotes":[
      {"timestamp":"not a time","btcDominance":58.0,"quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]},
      {"timestamp":"2026-11-21T07:10:00.000Z","quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]},
      {"timestamp":"2026-11-21T07:15:00.000Z","btcDominance":58.0,"quote":[]},
      {"timestamp":"2026-11-21T07:20:00.000Z","btcDominance":58.0,"quote":[{"totalMarketCap":null,"altcoinMarketCap":8e11}]},
      {"timestamp":"2026-11-21T07:25:00.000Z","btcDominance":58.0,"quote":[{"totalMarketCap":2e12,"altcoinMarketCap":8e11}]}
    ]}}"#;
    assert_eq!(parse::readings(body).unwrap().len(), 1);
    assert_eq!(parse::readings(r#"{"data":{"quotes":[]}}"#).unwrap(), []);
}

#[test]
fn a_busy_system_is_a_failed_request_and_a_429_a_rate_limit() {
    // HTTP 200, and the failure is in the body.
    let busy = parse::readings(&error_body(
        "500",
        "The system is busy, please try again later!",
    ))
    .unwrap_err();
    assert_eq!(busy.kind, ErrorKind::Transport(http::Error::Status(500)));
    assert!(busy.is_transient() && !busy.is_rate_limited());
    let limited = parse::readings(&error_body("429", "Too many requests")).unwrap_err();
    assert!(limited.is_rate_limited());
    // The window cap is a refusal too, not an empty chart.
    assert!(
        parse::readings(&error_body(
            "500",
            "Too many items requested. Limit is 2200"
        ))
        .is_err()
    );
}

#[test]
fn a_code_outside_http_keeps_the_apis_own_words() {
    for body in [
        error_body("1008", "Rate limit reached"),
        error_body("399", "Rate limit reached"),
        error_body("600", "Rate limit reached"),
    ] {
        assert_eq!(
            parse::readings(&body).unwrap_err(),
            ProviderError::refused(DataSource::CryptoCap, "Rate limit reached")
        );
    }
    // A number where a string is documented is read as the code it is; no words, no reason.
    assert_eq!(
        parse::readings(r#"{"status":{"error_code":1008}}"#).unwrap_err(),
        ProviderError::refused_because(DataSource::CryptoCap, None)
    );
    assert_eq!(
        parse::readings(r#"{"status":{"error_code":"0"},"data":{"quotes":[]}}"#),
        Ok(Vec::new())
    );
}

#[test]
fn a_body_that_is_not_the_history_is_malformed() {
    for body in [
        "",
        "<html>blocked</html>",
        r#"{"data":{}}"#,
        r#"{"data":{"quotes":{}}}"#,
        &error_body("soon", "?"),
    ] {
        let error = parse::readings(body).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{body}");
        assert_eq!(error.venue.source, DataSource::CryptoCap);
    }
}

// ---- what a request asks ---------------------------------------------------------------------

#[test]
fn a_window_is_asked_for_by_whole_seconds_inside_the_request_cap() {
    for interval in Interval::ALL {
        let window = interval.windows(1_795_248_600_000, 1_795_248_600_000)[0];
        let url = rest::url(interval, &window);
        assert!(url.starts_with(
            "https://api.coinmarketcap.com/data-api/v3/global-metrics/quotes/historical?format=chart_altcoin&"
        ));
        assert!(url.contains(&format!("interval={}", interval.query())));
        let (from, to) = window.query_seconds();
        assert!(url.ends_with(&format!("timeStart={from}&timeEnd={to}")));
        let readings = (to - from) / (interval.spacing_ms() / 1_000) + 1;
        assert!(readings <= WINDOW_POINTS && WINDOW_POINTS < 2_200);
    }
}

/// A reading as the website writes it: the market's cap is `total`, Bitcoin holds 60 % and Ether
/// 10 % of it, and the altcoins (everything but Bitcoin) the other 40 %.
fn row(time_ms: i64, total: f64) -> String {
    format!(
        r#"{{"timestamp":"{}","btcDominance":60.0,"ethDominance":10.0,
            "quote":[{{"totalMarketCap":{total},"altcoinMarketCap":{}}}]}}"#,
        iso8601(time_ms),
        total * 0.4
    )
}

fn body_of(rows: &[String]) -> String {
    format!(
        r#"{{"data":{{"quotes":[{}]}},"status":{{"error_code":"0"}}}}"#,
        rows.join(",")
    )
}

/// The market's cap at `time_ms`: one reading apart is a million dollars more.
fn total_at(time_ms: i64) -> f64 {
    // A spike at 03:00 UTC of every day, which only a reading taken then can show.
    let spike = if time_ms.rem_euclid(DAY_MS) == 3 * HOUR_MS {
        50e9
    } else {
        0.0
    };
    1e12 + (time_ms / 300_000) as f64 * 1e6 + spike
}

/// When in the day the daily reading is taken: 10:10 UTC (stamped so on 2026-11-18 to 20).
const DAILY_AT_MS: i64 = 36_600_000;

/// The answer to a request for `window`: every reading of it that exists at `until_ms`.
fn window_body(interval: Interval, window: &Window, until_ms: i64) -> String {
    let offset = if interval == Interval::Day1 {
        DAILY_AT_MS
    } else {
        0
    };
    let rows: Vec<String> = (window.start_ms + offset..window.end_ms.min(until_ms + 1))
        .step_by(interval.spacing_ms() as usize)
        .map(|time| row(time, total_at(time)))
        .collect();
    body_of(&rows)
}

/// Records the answers to the requests a chart of `interval` over `[from_ms, until_ms]` makes.
fn serve(rig: &Rig, interval: Interval, from_ms: i64, until_ms: i64) {
    for window in interval.windows(from_ms, until_ms) {
        let (start, _) = window.query_seconds();
        rig.http.on(
            &format!("interval={}&timeStart={start}&", interval.query()),
            &window_body(interval, &window, until_ms),
        );
    }
}

/// Records the answers to the requests for the fine readings of the candle of `timeframe` that is
/// still open at `until_ms`: the five-minute windows from where its bucket began.
fn serve_open(rig: &Rig, timeframe: &str, until_ms: i64) {
    let open = bucket_start_ms(Timeframe::parse(timeframe).unwrap(), until_ms);
    serve(rig, Interval::Minutes5, open, until_ms);
}

fn fetch(
    rig: &Rig,
    text: &str,
    timeframe: &str,
    count: usize,
) -> Result<Vec<Kline>, ProviderError> {
    venue(rig).fetch_newest(&symbol(text), Timeframe::parse(timeframe).unwrap(), count)
}

#[test]
fn a_five_minute_chart_is_a_paced_unkeyed_request_per_window() {
    let rig = Rig::new();
    let from = NOW - 500 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let candles = fetch(&rig, "TOTAL", "5m", 500).expect("candles");
    let sent = rig.http.sent();
    assert_eq!(
        sent.len(),
        Interval::Minutes5.windows(from, NOW).len(),
        "one request per window, none for the newest readings of the finest spacing"
    );
    for request in &sent {
        assert_eq!(request.pace, INFO.pace);
        assert_eq!(request.pace, Some(Pace::CryptoCap));
        assert_eq!(request.retry, Retry::Never);
        assert_eq!(
            request.headers,
            [("Accept".to_owned(), "application/json".to_owned())],
            "no key is sent: the endpoint needs none"
        );
        assert!(request.url.contains("format=chart_altcoin&interval=5m&"));
    }
    assert_eq!(candles.len(), 500);
    // The reading on a boundary closes the candle that ends there.
    let last = candles.last().unwrap();
    assert_eq!(last.open_time, NOW - 300_000);
    assert_eq!(last.close, total_at(NOW));
    assert_eq!(last.volume, 0.0);
    assert!(
        candles
            .windows(2)
            .all(|pair| pair[0].open_time + 300_000 == pair[1].open_time)
    );
}

#[test]
fn each_index_is_read_from_the_same_readings() {
    let rig = Rig::new();
    let from = NOW - 24 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve(&rig, Interval::Minutes5, from, NOW);
    serve(&rig, Interval::Minutes5, from, NOW);
    let close = |text| fetch(&rig, text, "5m", 24).unwrap().last().unwrap().close;
    let total = total_at(NOW);
    assert_eq!(close("TOTAL"), total);
    assert!((close("TOTAL2") - total * 0.4).abs() < 1.0);
    // Without Bitcoin's 60 % and Ether's 10 %.
    assert!((close("total3") - total * 0.3).abs() < 1.0);
}

#[test]
fn a_dominance_is_a_percent() {
    let rig = Rig::new();
    let from = NOW - 24 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve(&rig, Interval::Minutes5, from, NOW);
    for (text, percent) in [("BTC.D", 60.0), ("eth.d", 10.0)] {
        let candles = fetch(&rig, text, "5m", 24).unwrap();
        assert!(
            candles.iter().all(|candle| candle.close == percent),
            "{text}"
        );
    }
}

/// A rig whose clock stands `minutes` past noon, and the time it says.
fn rig_at(minutes: i64) -> (Rig, i64) {
    let rig = Rig::new();
    rig.clock.advance(Duration::from_secs(minutes as u64 * 60));
    (rig, NOW + minutes * 60_000)
}

fn five_minute_windows(from_ms: i64, to_ms: i64) -> Vec<Window> {
    Interval::Minutes5.windows(from_ms, to_ms)
}

#[test]
fn an_hourly_chart_closes_its_hours_on_hourly_readings_and_builds_the_open_one_from_five_minutes() {
    // 12:20: the hours up to the 12:00 reading are closed, and 12:00 to 12:20 is the hour open.
    let (rig, now) = rig_at(20);
    let from = now - 100 * HOUR_MS;
    serve(&rig, Interval::Hour1, from, NOW);
    serve_open(&rig, "1h", now);
    let candles = fetch(&rig, "TOTAL", "1h", 100).expect("candles");
    let urls = rig.http.urls();
    let windows = Interval::Hour1.windows(from, now).len();
    assert_eq!(urls.len(), windows + 1);
    assert!(
        urls[..windows]
            .iter()
            .all(|url| url.contains("interval=1h&"))
    );
    // One window of five-minute readings, the one holding the open hour, from where it began.
    let fine = five_minute_windows(NOW, now);
    assert_eq!(fine.len(), 1);
    assert!(urls[windows].contains(&format!(
        "interval=5m&timeStart={}&",
        fine[0].query_seconds().0
    )));
    // The hour that closed at 12:00 is the hourly reading's.
    let closed = &candles[candles.len() - 2];
    assert_eq!(closed.open_time, NOW - HOUR_MS);
    assert_eq!(closed.close, total_at(NOW));
    // The open one runs from the reading that closed it to the newest, every reading between.
    let open = candles.last().unwrap();
    assert_eq!(open.open_time, NOW);
    assert_eq!(open.open, total_at(NOW));
    assert_eq!(open.close, total_at(now));
    assert_eq!(candles.len(), 100);
}

#[test]
fn a_closed_candle_never_changes_as_the_next_one_goes_on() {
    // Day D is the day noon is in. Its candle is closed by the daily readings alone, however the
    // five-minute readings of the next day come and go: at 00:10, at 00:45 and at 03:00.
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let candle_of_the_day = |minutes_into_the_next_day: i64| {
        let now = day + DAY_MS + minutes_into_the_next_day * 60_000;
        let rig = Rig::new();
        rig.clock.advance(Duration::from_millis((now - NOW) as u64));
        serve(&rig, Interval::Day1, now - 30 * DAY_MS, now);
        serve_open(&rig, "1D", now);
        let candles = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
        let closed = candles.iter().find(|candle| candle.open_time == day);
        (
            closed.cloned().expect("the day's candle"),
            candles.last().cloned().unwrap(),
        )
    };
    let (at_10, open_at_10) = candle_of_the_day(10);
    let (at_45, open_at_45) = candle_of_the_day(45);
    let (at_3h, open_at_3h) = candle_of_the_day(180);
    assert_eq!(at_10, at_45);
    assert_eq!(at_10, at_3h);
    // Its close is the day's own daily reading, not the midnight reading that follows it.
    assert_eq!(at_10.close, total_at(day + DAILY_AT_MS));
    // The next candle opens where it closed, and goes on with the readings since midnight.
    for (open, minutes) in [(open_at_10, 10), (open_at_45, 45), (open_at_3h, 180)] {
        assert_eq!(open.open_time, day + DAY_MS);
        assert_eq!(open.open, at_10.close);
        assert_eq!(open.close, total_at(day + DAY_MS + minutes * 60_000));
    }
}

#[test]
fn the_candle_of_today_covers_every_reading_since_midnight() {
    // Noon: the spike of the 03:00 reading is in today's high, and its low is where it opened.
    let rig = Rig::new();
    let day = NOW - NOW.rem_euclid(DAY_MS);
    serve(&rig, Interval::Day1, NOW - 30 * DAY_MS, NOW);
    serve_open(&rig, "1D", NOW);
    let candles = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
    let today = candles.last().unwrap();
    assert_eq!(today.open_time, day);
    assert_eq!(today.high, total_at(day + 3 * HOUR_MS));
    assert_eq!(today.close, total_at(NOW));
    assert_eq!(today.low, today.open);
    // No daily reading of today's own is in it: it is made of the fine ones alone.
    assert_eq!(candles[candles.len() - 2].open_time, day - DAY_MS);
}

#[test]
fn a_candle_of_a_week_is_open_from_monday_and_made_of_five_minutes() {
    // Thursday noon, three days into the week of Monday 2026-11-16.
    let (rig, now) = rig_at(3 * 24 * 60);
    let monday = bucket_start_ms(Timeframe::parse("1W").unwrap(), now);
    assert_eq!(monday, NOW - NOW.rem_euclid(DAY_MS));
    serve(&rig, Interval::Day1, now - 30 * DAY_MS, now);
    serve_open(&rig, "1W", now);
    let candles = fetch(&rig, "TOTAL", "1W", 4).expect("candles");
    let week = candles.last().unwrap();
    assert_eq!(week.open_time, monday);
    assert_eq!(week.close, total_at(now));
    // The highest reading since Monday: the spike of Thursday's 03:00 reading.
    assert_eq!(week.high, total_at(monday + 3 * DAY_MS + 3 * HOUR_MS));
    // The week before is the daily readings', whole.
    assert_eq!(candles[candles.len() - 2].open_time, monday - 7 * DAY_MS);
}

#[test]
fn when_the_fine_readings_fail_the_open_candle_is_the_coarse_ones_and_nothing_is_an_error() {
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let from = NOW - 30 * DAY_MS;
    let rig = Rig::new();
    serve(&rig, Interval::Day1, from, day - DAY_MS + DAILY_AT_MS);
    rig.http.fail("interval=5m", http::Error::Status(500));
    let behind = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
    assert_eq!(behind.last().unwrap().open_time, day - DAY_MS);
    // A reply that is no readings at all is the same.
    let rig = Rig::new();
    serve(&rig, Interval::Day1, from, day - DAY_MS + DAILY_AT_MS);
    rig.http.on("interval=5m", &body_of(&[]));
    let behind = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
    assert_eq!(behind.last().unwrap().open_time, day - DAY_MS);
}

#[test]
fn a_candle_open_for_longer_than_two_windows_hold_is_built_from_the_coarse_readings() {
    let rig = Rig::new();
    serve(&rig, Interval::Day1, NOW - 3 * 366 * DAY_MS, NOW);
    let candles = fetch(&rig, "TOTAL", "1Y", 3).expect("candles");
    assert!(!candles.is_empty());
    assert!(
        rig.http
            .urls()
            .iter()
            .all(|url| url.contains("interval=1d&")),
        "{:?}",
        rig.http.urls()
    );
}

#[test]
fn a_length_the_readings_cannot_build_is_refused_before_any_request() {
    for timeframe in ["1m", "2m", "7m", "22m", "30s"] {
        let rig = Rig::new();
        let error = fetch(&rig, "TOTAL", timeframe, 500).unwrap_err();
        assert!(rig.http.urls().is_empty(), "{timeframe}");
        assert_eq!(
            error,
            ProviderError::unsupported(DataSource::CryptoCap, Timeframe::parse(timeframe).unwrap())
        );
        assert!(error.is_unsupported_interval());
    }
}

#[test]
fn what_the_data_source_serves_the_venue_builds() {
    for timeframe in [
        "1m", "5m", "7m", "10m", "1h", "90m", "4h", "1D", "2D", "1W", "1M", "1Y",
    ] {
        let timeframe = Timeframe::parse(timeframe).unwrap();
        assert_eq!(
            DataSource::CryptoCap.serves(timeframe),
            Interval::for_timeframe(timeframe).is_some(),
            "{timeframe}"
        );
    }
}

#[test]
fn a_symbol_that_is_no_index_is_unknown_and_asks_nothing() {
    let rig = Rig::new();
    let error = fetch(&rig, "TOTAL4", "1h", 100).unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
    assert!(rig.http.urls().is_empty());
}

#[test]
fn a_long_span_is_asked_for_in_a_few_windows_never_over_the_cap() {
    let rig = Rig::new();
    let from = NOW - 500 * 12 * 3_600_000;
    serve(&rig, Interval::Hour1, from, NOW);
    serve_open(&rig, "12h", NOW);
    let candles = fetch(&rig, "TOTAL", "12h", 500).expect("candles");
    let sent = rig.http.sent();
    // 500 candles of 12 hours are 6,000 hourly readings: three windows, four when the grid cuts
    // the range across one more; then the newest five minutes.
    assert!(
        (4..=MAX_WINDOWS + 1).contains(&sent.len()),
        "{}",
        sent.len()
    );
    for request in &sent {
        let span = |name: &str| -> i64 {
            let tail = request.url.split(name).nth(1).unwrap();
            tail.split('&').next().unwrap().parse().unwrap()
        };
        let readings = (span("timeEnd=") - span("timeStart=")) / 3_600;
        assert!(readings < 2_200, "{}", request.url);
    }
    assert_eq!(candles.len(), 500);
}

#[test]
fn a_series_does_not_start_with_the_candle_its_first_window_cut() {
    // The first window of a series that does not reach the start of the history holds only the
    // sample that closes the candle before it: that candle has no open, so it is left out and a
    // candle is the same whichever window it was asked in.
    let rig = Rig::new();
    let from = NOW - 400_000 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let all = fetch(&rig, "TOTAL", "5m", 100_000).expect("candles");
    let windows = Interval::Minutes5.windows(from, NOW);
    assert_eq!(windows.len(), MAX_WINDOWS);
    assert!(windows[0].start_ms > HISTORY_START_MS);
    assert_eq!(all[0].open_time, windows[0].start_ms);
    // A reading each five minutes from the window's start to now, the first of them dropped.
    let readings = (NOW - windows[0].start_ms) / 300_000 + 1;
    assert_eq!(all.len() as i64, readings - 1);
}

// ---- what a chart can count on ---------------------------------------------------------------

#[test]
fn a_chart_asked_again_inside_the_open_windows_time_asks_the_network_nothing() {
    let rig = Rig::new();
    let from = NOW - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let first = fetch(&rig, "TOTAL", "5m", 50).unwrap();
    let asked = rig.http.urls().len();
    rig.clock.advance(Duration::from_secs(59));
    assert_eq!(fetch(&rig, "TOTAL", "5m", 50).unwrap(), first);
    assert_eq!(rig.http.urls().len(), asked);
    // The tail a refresh asks for is the same series, from the kept window.
    assert_eq!(
        fetch(&rig, "TOTAL", "5m", TAIL_LIMIT as usize).unwrap(),
        first[first.len() - TAIL_LIMIT as usize..]
    );
    assert_eq!(rig.http.urls().len(), asked);
    // Once its time is up the open window is asked again, and the newer reading is in it.
    rig.clock.advance(Duration::from_secs(2));
    let later = NOW + 61_000;
    let from = later - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, later);
    fetch(&rig, "TOTAL", "5m", 50).unwrap();
    assert_eq!(rig.http.urls().len(), asked + 1);
}

#[test]
fn a_window_that_is_over_is_asked_once() {
    let rig = Rig::new();
    let count = 3_000;
    let from = NOW - count * DAY_MS;
    let until = NOW - 3_600_000;
    let windows = Interval::Day1.windows(from, NOW);
    assert_eq!(windows.len(), 3);
    assert!(
        windows[..2].iter().all(|window| window.is_settled(NOW)),
        "the older windows are long over"
    );
    serve(&rig, Interval::Day1, from, until);
    serve_open(&rig, "1D", NOW);
    fetch(&rig, "TOTAL", "1D", count as usize).unwrap();
    assert_eq!(rig.http.urls().len(), 4);
    // Two hours on, the open window and the newest readings are asked again, the settled window
    // is not.
    rig.clock.advance(Duration::from_secs(7_200));
    let now = NOW + 7_200_000;
    serve(&rig, Interval::Day1, from, now);
    serve_open(&rig, "1D", now);
    fetch(&rig, "TOTAL", "1D", count as usize).unwrap();
    let urls = rig.http.urls();
    assert_eq!(urls.len(), 6, "{urls:?}");
    for settled in &windows[..2] {
        let start = format!("timeStart={}&", settled.query_seconds().0);
        assert_eq!(urls.iter().filter(|url| url.contains(&start)).count(), 1);
    }
}

#[test]
fn the_fine_readings_of_the_open_candle_are_kept_for_a_minute_and_a_failure_keeps_what_was_read() {
    let (rig, now) = rig_at(20);
    let from = now - 100 * HOUR_MS;
    serve(&rig, Interval::Hour1, from, NOW);
    serve_open(&rig, "1h", now);
    let first = fetch(&rig, "TOTAL", "1h", 100).unwrap();
    let five_minute_requests = || {
        rig.http
            .urls()
            .iter()
            .filter(|url| url.contains("interval=5m"))
            .count()
    };
    assert_eq!(five_minute_requests(), 1);
    rig.clock.advance(Duration::from_secs(30));
    assert_eq!(fetch(&rig, "TOTAL", "1h", 100).unwrap(), first);
    assert_eq!(five_minute_requests(), 1);
    // Once their minute is up they are asked again; a failing request is no reason to fail the
    // chart, and the readings kept of the same window stand.
    rig.clock.advance(Duration::from_secs(120));
    rig.http.fail("interval=5m", http::Error::Status(500));
    assert_eq!(fetch(&rig, "TOTAL", "1h", 100).unwrap(), first);
    assert_eq!(five_minute_requests(), 2);
}

#[test]
fn a_failed_request_falls_back_on_what_was_kept_however_old() {
    let rig = Rig::new();
    let from = NOW - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let first = fetch(&rig, "TOTAL", "5m", 50).unwrap();
    rig.clock.advance(Duration::from_secs(3_600));
    rig.http.on(
        "interval=5m",
        &error_body("500", "The system is busy, please try again later!"),
    );
    assert_eq!(fetch(&rig, "TOTAL", "5m", 50).unwrap(), first);
    assert_eq!(rig.http.urls().len(), 2, "it was asked, and failed");
}

#[test]
fn a_failed_request_with_nothing_kept_is_the_error() {
    let rig = Rig::new();
    rig.http.fail("interval=5m", http::Error::Status(429));
    let error = fetch(&rig, "TOTAL", "5m", 50).unwrap_err();
    assert!(error.is_rate_limited());
    assert_eq!(error.venue.source, DataSource::CryptoCap);
    // Nothing is kept of a failure: the next refresh asks again.
    serve(&rig, Interval::Minutes5, NOW - 50 * 300_000, NOW);
    assert_eq!(fetch(&rig, "TOTAL", "5m", 50).unwrap().len(), 50);
}

#[test]
fn a_busy_system_is_the_charts_error() {
    let rig = Rig::new();
    rig.http.on(
        "interval=1h",
        &error_body("500", "The system is busy, please try again later!"),
    );
    let error = fetch(&rig, "TOTAL", "1h", 50).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Transport(http::Error::Status(500)));
}

#[test]
fn no_readings_is_no_data_not_an_empty_chart() {
    let rig = Rig::new();
    rig.http.on("interval=5m", &body_of(&[]));
    let error = fetch(&rig, "TOTAL", "5m", 50).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoData);
}

#[test]
fn the_venue_serves_the_newest_candles_only_on_its_own_lane() {
    let rig = Rig::new();
    let venue = venue(&rig);
    assert!(!venue.candles().serves_ranges());
    assert_eq!(venue.info().id, DataSource::CryptoCap);
    assert_eq!(venue.info().pace, Some(Pace::CryptoCap));
    assert!(Pace::CryptoCap.spaces_requests());
    // A span of time is not something it can be asked for.
    let symbol = symbol("TOTAL");
    let error = venue
        .candles()
        .fetch(&CandleRequest::between(
            &symbol,
            Timeframe::HOUR_1,
            0,
            NOW,
            10,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoTimeRange);
}

// ---- what is found and priced ----------------------------------------------------------------

#[test]
fn a_search_finds_the_listed_indices_and_asks_nobody() {
    let rig = Rig::new();
    let venue = venue(&rig);
    let found = venue.search_tickers(" total ").expect("hits");
    assert!(rig.http.urls().is_empty());
    let labels: Vec<_> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
    assert_eq!(
        labels,
        [
            format!("TOTAL{NAME_SEPARATOR}Crypto Total Market Cap"),
            format!("TOTAL2{NAME_SEPARATOR}Crypto Total Market Cap Excluding BTC"),
            format!("TOTAL3{NAME_SEPARATOR}Crypto Total Market Cap Excluding BTC and ETH"),
        ]
    );
    let ids: Vec<_> = found
        .hits
        .iter()
        .map(|hit| hit.full_symbol.as_str())
        .collect();
    assert_eq!(ids, ["TOTAL", "TOTAL2", "TOTAL3"]);
    assert!(
        found
            .hits
            .iter()
            .all(|hit| hit.source == DataSource::CryptoCap)
    );
    assert_eq!(found.order, Order::ranked("TOTAL"));
    assert_eq!(found.cut, Cut::All);
    assert_eq!(venue.known_tickers("total"), found);
    assert!(venue.search_tickers("  ").unwrap().hits.is_empty());
    assert!(venue.search_tickers("AAPL").unwrap().hits.is_empty());
}

#[test]
fn every_listed_index_is_found_by_its_own_ticker() {
    let rig = Rig::new();
    for cap in &CRYPTO_CAPS {
        let found = venue(&rig).search_tickers(cap.symbol).unwrap();
        assert!(
            found.hits.iter().any(|hit| hit.full_symbol == cap.symbol),
            "{}",
            cap.symbol
        );
    }
}

#[test]
fn a_watchlist_prices_every_index_from_one_round_of_readings() {
    let rig = Rig::new();
    let from = NOW - (DAY_MS + 7_200_000);
    serve(&rig, Interval::Minutes5, from, NOW);
    let requests: Vec<_> = [" total2 ", "BTC.D", "TOTAL4"]
        .map(|text| QuoteRequest::plain(DataSource::CryptoCap, text))
        .to_vec();
    let venue = venue(&rig);
    let fetched = venue
        .quotes()
        .expect("quotes")
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    let outcome = fetched.outcome;
    assert_eq!(rig.http.urls().len(), 1, "one round, one window");
    let total2 = outcome.quotes["TOTAL2"];
    assert!((total2.price - total_at(NOW) * 0.4).abs() < 1.0);
    // A day before the newest reading.
    assert!((total2.previous_day_price.unwrap() - total_at(NOW - DAY_MS) * 0.4).abs() < 1.0);
    assert_eq!(total2.timestamp_ms, Some(NOW));
    assert_eq!(outcome.quotes["BTC.D"].price, 60.0);
    assert_eq!(outcome.quotes["BTC.D"].previous_day_price, Some(60.0));
    assert!(outcome.rejected.contains("TOTAL4") && outcome.complete);
    assert!(venue.quotes().unwrap().batch_size(Market::Spot) >= CRYPTO_CAPS.len());
}

#[test]
fn the_units_of_the_list_are_what_the_figures_are() {
    let units: Vec<_> = CRYPTO_CAPS.iter().map(|cap| cap.unit).collect();
    assert_eq!(
        units,
        [
            Unit::Dollars,
            Unit::Dollars,
            Unit::Dollars,
            Unit::Percent,
            Unit::Percent,
            Unit::Percent
        ]
    );
}

// ---- Tether's dominance ----------------------------------------------------------------------

/// Tether's cap in the hour that ends at hour `hour` of the epoch.
fn tether_in_hour(hour: i64) -> f64 {
    160e9 + hour as f64 * 1e6
}

/// Tether's hourly history as the website answers it: the point of an hour is stamped at its end.
fn tether_body(from_ms: i64, until_ms: i64) -> String {
    let first = from_ms.div_euclid(HOUR_MS);
    let rows: Vec<String> = (first..)
        .take_while(|hour| (hour + 1) * HOUR_MS - 1 <= until_ms)
        .map(|hour| {
            format!(
                r#"{{"timeOpen":"{}","timeClose":"{}","quote":{{"name":"2781","close":0.999,"marketCap":{},"timestamp":"{}"}}}}"#,
                iso8601(hour * HOUR_MS),
                iso8601((hour + 1) * HOUR_MS - 1),
                tether_in_hour(hour),
                iso8601((hour + 1) * HOUR_MS - 1),
            )
        })
        .collect();
    format!(
        r#"{{"data":{{"id":825,"symbol":"USDT","quotes":[{}]}},"status":{{"error_code":"0"}}}}"#,
        rows.join(",")
    )
}

/// Records the answers to the requests for Tether's hourly history behind a chart whose readings
/// run from `from_ms` to `until_ms`.
fn serve_tether(rig: &Rig, from_ms: i64, until_ms: i64) {
    let tether = Interval::Hour1;
    for window in tether.windows(from_ms - tether.spacing_ms(), until_ms) {
        let (start, _) = window.query_seconds();
        rig.http.on(
            &format!("cryptocurrency/historical?id=825&convertId=2781&timeStart={start}&"),
            &tether_body(window.start_ms, until_ms),
        );
    }
}

fn tether_urls(rig: &Rig) -> Vec<String> {
    rig.http
        .urls()
        .into_iter()
        .filter(|url| url.contains("cryptocurrency/historical"))
        .collect()
}

#[test]
fn tethers_history_is_read_by_its_coin_hourly_or_daily_and_never_by_five_minutes() {
    for interval in [Interval::Hour1, Interval::Day1] {
        let window = interval.windows(NOW, NOW)[0];
        let url = rest::tether_url(interval, &window);
        let (from, to) = window.query_seconds();
        assert_eq!(
            url,
            format!(
                "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/historical?id=825&convertId=2781&timeStart={from}&timeEnd={to}&interval={}",
                interval.query()
            )
        );
        assert!(!url.contains("v3.1"), "that path ignores the time range");
    }
    assert!(
        Interval::ALL
            .map(Interval::tether)
            .iter()
            .all(|tether| *tether != Interval::Minutes5)
    );
}

#[test]
fn tethers_points_are_read_oldest_first_by_the_time_they_were_made() {
    let body = r#"{"data":{"quotes":[
      {"timeOpen":"2026-12-06T19:00:00.000Z","timeClose":"2026-12-06T19:59:59.999Z","quote":{"marketCap":172527875771.02,"timestamp":"2026-12-06T19:59:59.999Z"}},
      {"timeOpen":"2026-12-06T18:00:00.000Z","timeClose":"2026-12-06T18:59:59.999Z","quote":{"marketCap":172536756941.31,"timestamp":"2026-12-06T18:59:59.999Z"}},
      {"timeOpen":"2026-12-06T20:00:00.000Z","timeClose":"2026-12-06T20:59:59.999Z","quote":{"marketCap":172529773611.97}},
      {"timeOpen":"2026-12-06T21:00:00.000Z","timeClose":"2026-12-06T21:59:59.999Z","quote":{"marketCap":null,"timestamp":"2026-12-06T21:59:59.999Z"}},
      {"timeOpen":"2026-12-06T22:00:00.000Z","timeClose":"2026-12-06T22:59:59.999Z","quote":{"marketCap":0,"timestamp":"2026-12-06T22:59:59.999Z"}},
      {"timeOpen":"2026-12-06T23:00:00.000Z","timeClose":"2026-12-06T23:59:59.999Z","quote":{"marketCap":172e9,"timestamp":"not a time"}}
    ]},"status":{"error_code":"0"}}"#;
    let caps = parse::tether_caps(body).unwrap();
    let times: Vec<i64> = caps.iter().map(|cap| cap.time_ms).collect();
    assert_eq!(
        times,
        [
            1_796_583_599_999,
            1_796_587_199_999,
            // No `timestamp`: the point's own close stands for it.
            1_796_590_799_999
        ]
    );
    assert_eq!(caps[0].market_cap, 172_536_756_941.31);
}

#[test]
fn tethers_history_fails_as_the_global_one_does() {
    // Asked for five minutes it answers an error in its body, with no `data` at all.
    let error = parse::tether_caps(&error_body(
        "500",
        "The system is busy, please try again later!",
    ))
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Transport(http::Error::Status(500)));
    assert!(
        parse::tether_caps(&error_body("429", "Too many requests"))
            .unwrap_err()
            .is_rate_limited()
    );
    for body in ["", "<html></html>", r#"{"data":{}}"#] {
        let error = parse::tether_caps(body).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{body}");
    }
    assert_eq!(
        parse::tether_caps(r#"{"data":{"quotes":[]},"status":{"error_code":"0"}}"#),
        Ok(Vec::<TetherCap>::new())
    );
}

#[test]
fn tethers_dominance_is_its_cap_over_the_whole_markets_held_across_the_hour() {
    let rig = Rig::new();
    let from = NOW - 100 * HOUR_MS;
    serve(&rig, Interval::Hour1, from, NOW);
    serve_open(&rig, "1h", NOW);
    serve_tether(&rig, from, NOW);
    let candles = fetch(&rig, "usdt.d", "1h", 100).expect("candles");
    let last = candles.last().unwrap();
    assert_eq!(last.open_time, NOW - HOUR_MS);
    // The newest reading, at noon, holds the cap of the hour that ended at noon.
    let hour = NOW / HOUR_MS;
    let expected = tether_in_hour(hour - 1) / total_at(NOW) * 100.0;
    assert!(
        (last.close - expected).abs() < 1e-9,
        "{} {expected}",
        last.close
    );
    // Its share is a percent of the market, not a dollar sum.
    assert!(candles.iter().all(|candle| candle.close < 100.0));
    for request in rig.http.sent() {
        assert_eq!(request.pace, Some(Pace::CryptoCap));
        assert_eq!(request.retry, Retry::Never);
    }
    assert!(
        tether_urls(&rig)
            .iter()
            .all(|url| url.ends_with("&interval=1h"))
    );
}

#[test]
fn a_five_minute_chart_of_it_holds_the_hourly_cap_across_the_readings_of_the_hour() {
    let rig = Rig::new();
    let from = NOW - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_tether(&rig, from, NOW);
    let candles = fetch(&rig, "USDT.D", "5m", 50).expect("candles");
    assert!(
        tether_urls(&rig)
            .iter()
            .all(|url| url.contains("interval=1h"))
    );
    // Noon opens the hour: the readings of 11:05 to 12:00 hold the cap that closed at 11:00.
    for candle in &candles {
        let reading_at = candle.close_time + 1;
        let hour = reading_at.div_euclid(HOUR_MS);
        let expected = tether_in_hour(hour - 1) / total_at(reading_at) * 100.0;
        assert!(
            (candle.close - expected).abs() < 1e-9,
            "{reading_at}: {} {expected}",
            candle.close
        );
    }
}

#[test]
fn a_daily_chart_of_it_reads_tethers_daily_history() {
    let rig = Rig::new();
    let day_start = NOW - NOW.rem_euclid(DAY_MS);
    let from = NOW - 30 * DAY_MS;
    serve(&rig, Interval::Day1, from, day_start - DAY_MS + DAILY_AT_MS);
    serve_open(&rig, "1D", NOW);
    for window in Interval::Day1.windows(from - DAY_MS, NOW) {
        let (start, _) = window.query_seconds();
        let rows: Vec<String> = (window.start_ms / DAY_MS..NOW / DAY_MS)
            .map(|day| {
                let close = iso8601((day + 1) * DAY_MS - 1);
                format!(
                    r#"{{"timeOpen":"{}","timeClose":"{close}","quote":{{"marketCap":170e9,"timestamp":"{close}"}}}}"#,
                    iso8601(day * DAY_MS)
                )
            })
            .collect();
        rig.http.on(
            &format!("id=825&convertId=2781&timeStart={start}&"),
            &body_of(&rows),
        );
    }
    let candles = fetch(&rig, "USDT.D", "1D", 30).expect("candles");
    assert!(
        tether_urls(&rig)
            .iter()
            .all(|url| url.ends_with("&interval=1d"))
    );
    let last = candles.last().unwrap();
    assert_eq!(last.open_time, day_start);
    assert!((last.close - 170e9 / total_at(NOW) * 100.0).abs() < 1e-9);
}

#[test]
fn only_tethers_dominance_asks_for_tethers_history() {
    let rig = Rig::new();
    let from = NOW - 24 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve(&rig, Interval::Minutes5, from, NOW);
    serve(&rig, Interval::Minutes5, from, NOW);
    for text in ["TOTAL", "BTC.D", "ETH.D"] {
        fetch(&rig, text, "5m", 24).expect(text);
    }
    assert!(tether_urls(&rig).is_empty());
}

#[test]
fn readings_from_before_tethers_history_have_no_dominance_and_none_at_all_is_no_data() {
    let rig = Rig::new();
    let from = NOW - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    // Tether's history begins after the newest reading: nothing to hold.
    for window in Interval::Hour1.windows(from - HOUR_MS, NOW) {
        let (start, _) = window.query_seconds();
        rig.http.on(
            &format!("id=825&convertId=2781&timeStart={start}&"),
            &tether_body(NOW + HOUR_MS, NOW + 3 * HOUR_MS),
        );
    }
    let error = fetch(&rig, "USDT.D", "5m", 50).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoData);
    // Starting midway, the readings before its first point are left out, not held from nothing.
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, from, NOW);
    for window in Interval::Hour1.windows(from - HOUR_MS, NOW) {
        let (start, _) = window.query_seconds();
        rig.http.on(
            &format!("id=825&convertId=2781&timeStart={start}&"),
            &tether_body(NOW - 2 * HOUR_MS, NOW),
        );
    }
    let candles = fetch(&rig, "USDT.D", "5m", 50).expect("candles");
    assert!(candles.len() < 50);
    assert!(candles[0].open_time >= NOW - 2 * HOUR_MS - 300_000);
}

#[test]
fn tethers_history_is_kept_apart_and_a_failure_of_it_is_the_charts() {
    let rig = Rig::new();
    let from = NOW - 100 * HOUR_MS;
    serve(&rig, Interval::Hour1, from, NOW);
    serve_open(&rig, "1h", NOW);
    rig.http.on(
        "id=825&convertId=2781",
        &error_body("500", "The system is busy, please try again later!"),
    );
    let error = fetch(&rig, "USDT.D", "1h", 100).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Transport(http::Error::Status(500)));
    // The global readings it read are kept for the other indices; nothing of Tether's is.
    let candles = fetch(&rig, "TOTAL", "1h", 100).expect("candles");
    assert_eq!(candles.last().unwrap().close, total_at(NOW));
    // Once it answers, a later failure falls back on what was kept, however old.
    serve_tether(&rig, from, NOW);
    let first = fetch(&rig, "USDT.D", "1h", 100).expect("candles");
    rig.clock.advance(Duration::from_secs(7_200));
    rig.http
        .fail("id=825&convertId=2781", http::Error::Status(503));
    rig.http.fail("interval=1h", http::Error::Status(503));
    rig.http.fail("interval=5m", http::Error::Status(503));
    // The failing requests fell back on what was kept, however old.
    let again = fetch(&rig, "USDT.D", "1h", 100).expect("candles");
    assert_eq!(again, first);
}

#[test]
fn a_watchlist_prices_tethers_dominance_from_the_same_round() {
    let rig = Rig::new();
    let from = NOW - (DAY_MS + 7_200_000);
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_tether(&rig, from, NOW);
    let requests: Vec<_> = ["USDT.D", "TOTAL"]
        .map(|text| QuoteRequest::plain(DataSource::CryptoCap, text))
        .to_vec();
    let venue = venue(&rig);
    let outcome = venue
        .quotes()
        .expect("quotes")
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes")
        .outcome;
    let usdt = outcome.quotes["USDT.D"];
    let expected = |at: i64| tether_in_hour(at.div_euclid(HOUR_MS) - 1) / total_at(at) * 100.0;
    assert!((usdt.price - expected(NOW)).abs() < 1e-9);
    assert!((usdt.previous_day_price.unwrap() - expected(NOW - DAY_MS)).abs() < 1e-9);
    assert!(outcome.quotes.contains_key("TOTAL"));
    assert_eq!(
        tether_urls(&rig).len(),
        Interval::Hour1.windows(from - HOUR_MS, NOW).len()
    );

    // A round with no dominance of Tether's asks nothing of its history.
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, from, NOW);
    let venue = self::venue(&rig);
    venue
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests[1..])
        .expect("quotes");
    assert!(tether_urls(&rig).is_empty());
}

#[test]
fn a_failure_of_tethers_history_fails_its_dominance_and_not_the_other_prices() {
    let rig = Rig::new();
    let from = NOW - (DAY_MS + 7_200_000);
    serve(&rig, Interval::Minutes5, from, NOW);
    rig.http
        .fail("id=825&convertId=2781", http::Error::Status(429));
    let requests: Vec<_> = ["USDT.D", "BTC.D"]
        .map(|text| QuoteRequest::plain(DataSource::CryptoCap, text))
        .to_vec();
    let outcome = venue(&rig)
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes")
        .outcome;
    assert!(outcome.quotes.contains_key("BTC.D"));
    assert!(!outcome.quotes.contains_key("USDT.D"));
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].0, ["USDT.D"]);
    assert!(outcome.failed[0].1.is_rate_limited());
}
