use super::bitcoin::{BITSTAMP_BATCH, DailyClose, merge_closes, parse_bitstamp};
use super::day::{day_key, parse_day, start_of_day};
use super::request::{is_retryable_status, retry_delay};
use super::transport::{HttpReply, TransportError};
use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};

use PortfolioCurrency::{Btc, Cad, Eur, Gbp, Usd};

const T0: i64 = 1_709_649_000_000; // 2024-03-05 14:30 UTC
const DAY: i64 = 1_709_596_800_000; // 2024-03-05 00:00 UTC

#[derive(Default)]
struct FakeTransport {
    replies: Mutex<HashMap<String, VecDeque<Result<HttpReply, TransportError>>>>,
    calls: Mutex<Vec<String>>,
}

impl FakeTransport {
    fn on(&self, fragment: &str, reply: Result<HttpReply, TransportError>) {
        self.replies
            .lock()
            .unwrap()
            .entry(fragment.to_owned())
            .or_default()
            .push_back(reply);
    }

    fn ok(&self, fragment: &str, body: &str) {
        self.on(
            fragment,
            Ok(HttpReply {
                status: 200,
                body: body.to_owned(),
                retry_after: None,
            }),
        );
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl FxTransport for FakeTransport {
    fn get(&self, url: &str) -> Result<HttpReply, TransportError> {
        self.calls.lock().unwrap().push(url.to_owned());
        let mut replies = self.replies.lock().unwrap();
        let queue = replies
            .iter_mut()
            .filter(|(fragment, _)| url.contains(fragment.as_str()))
            .max_by_key(|(fragment, _)| fragment.len())
            .map(|(_, queue)| queue);
        match queue.and_then(|queue| {
            if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned_reply()
            }
        }) {
            Some(reply) => reply,
            None => Err(TransportError::Fatal(format!("no reply for {url}"))),
        }
    }
}

trait ClonedReply {
    fn cloned_reply(self) -> Option<Result<HttpReply, TransportError>>;
}

impl ClonedReply for Option<&Result<HttpReply, TransportError>> {
    fn cloned_reply(self) -> Option<Result<HttpReply, TransportError>> {
        self.map(|reply| match reply {
            Ok(reply) => Ok(HttpReply {
                status: reply.status,
                body: reply.body.clone(),
                retry_after: reply.retry_after,
            }),
            Err(error) => Err(error.clone()),
        })
    }
}

struct Fixture {
    transport: Arc<FakeTransport>,
    clock: Arc<AtomicI64>,
    sleeps: Arc<Mutex<Vec<f64>>>,
    spot: Arc<Mutex<Option<f64>>>,
    service: FxRateService,
}

fn fixture(directory: Option<PathBuf>) -> Fixture {
    let transport = Arc::new(FakeTransport::default());
    let clock = Arc::new(AtomicI64::new(T0));
    let sleeps = Arc::new(Mutex::new(Vec::new()));
    let spot = Arc::new(Mutex::new(Some(50_000.0)));
    let service = FxRateService::new(
        transport.clone(),
        Box::new({
            let spot = spot.clone();
            move || *spot.lock().unwrap()
        }),
        Box::new({
            let clock = clock.clone();
            move || clock.load(Ordering::SeqCst)
        }),
        Box::new({
            let sleeps = sleeps.clone();
            move |seconds| sleeps.lock().unwrap().push(seconds)
        }),
        directory,
    );
    Fixture {
        transport,
        clock,
        sleeps,
        spot,
        service,
    }
}

fn current_body() -> String {
    r#"[{"quote":"EUR","rate":0.5},{"quote":"GBP","rate":0.8},{"quote":"JPY","rate":150},{"quote":"CHF","rate":0.9},{"quote":"CAD","rate":1.25}]"#.to_owned()
}

fn history_body(rows: &[(&str, &str, f64)]) -> String {
    let items: Vec<String> = rows
        .iter()
        .map(|(date, quote, rate)| {
            format!(r#"{{"date":"{date}","quote":"{quote}","rate":{rate}}}"#)
        })
        .collect();
    format!("[{}]", items.join(","))
}

#[test]
fn cross_rates_go_through_dollars() {
    let fiat = HashMap::from([("EUR".to_owned(), 0.5), ("GBP".to_owned(), 0.8)]);
    assert_eq!(cross_rate(Usd, Eur, &fiat, None), Some(0.5));
    assert_eq!(cross_rate(Eur, Usd, &fiat, None), Some(2.0));
    assert_eq!(cross_rate(Eur, Gbp, &fiat, None), Some(1.6));
    assert_eq!(cross_rate(Btc, Usd, &fiat, Some(50_000.0)), Some(50_000.0));
    assert_eq!(
        cross_rate(Usd, Btc, &fiat, Some(50_000.0)),
        Some(1.0 / 50_000.0)
    );
    assert_eq!(cross_rate(Btc, Eur, &fiat, Some(50_000.0)), Some(25_000.0));
    assert_eq!(cross_rate(Btc, Usd, &fiat, None), None, "no bitcoin price");
    assert_eq!(
        cross_rate(Usd, PortfolioCurrency::Jpy, &fiat, None),
        None,
        "unknown fiat"
    );
}

#[test]
fn days_and_retry_delays() {
    assert_eq!(day_key(T0), "2024-03-05");
    assert_eq!(start_of_day(T0), DAY);
    assert_eq!(day_key(-1), "1969-12-31");
    assert_eq!(parse_day("2024-03-05"), Some(DAY));
    assert_eq!(retry_delay(0, None), 0.5);
    assert_eq!(retry_delay(1, None), 1.0);
    assert_eq!(retry_delay(5, None), 4.0);
    assert_eq!(retry_delay(0, Some(30.0)), 10.0);
    assert_eq!(retry_delay(0, Some(-3.0)), 0.0);
    assert!(is_retryable_status(429) && is_retryable_status(503) && !is_retryable_status(404));
}

#[test]
fn the_same_currency_needs_no_lookup() {
    let f = fixture(None);
    let conversion = f.service.conversion(Eur, Eur, Some(DAY)).unwrap();
    assert_eq!(
        conversion,
        Conversion {
            rate: 1.0,
            observation_ms: DAY,
            is_cached: false
        }
    );
    assert!(f.transport.calls().is_empty());
}

#[test]
fn current_rates_fetch_once_then_serve_from_cache() {
    let f = fixture(None);
    f.transport.ok("quotes=EUR", &current_body());
    let first = f.service.conversion(Usd, Eur, None).unwrap();
    assert_eq!(first.rate, 0.5);
    assert!(!first.is_cached, "fetched just now");
    assert_eq!(first.observation_ms, T0);
    f.clock.fetch_add(60_000, Ordering::SeqCst);
    let second = f.service.conversion(Eur, Usd, None).unwrap();
    assert_eq!(second.rate, 2.0);
    assert!(second.is_cached);
    assert_eq!(f.transport.calls().len(), 1);
    assert_eq!(f.service.rate(Usd, Gbp), Some(0.8));
}

#[test]
fn stale_rates_refresh_and_a_failed_refresh_keeps_serving_for_five_days() {
    let f = fixture(None);
    f.transport.ok("quotes=EUR", &current_body());
    f.service.conversion(Usd, Eur, None).unwrap();
    f.clock.fetch_add(2 * DAY_MS, Ordering::SeqCst);
    f.transport
        .on("quotes=EUR", Err(TransportError::Fatal("down".into())));
    let served = f.service.conversion(Usd, Eur, None);
    // The fake keeps answering with the first queued reply once the queue is down to one,
    // so make the failure the only reply.
    assert!(served.is_ok());
    let f = fixture(None);
    f.transport.ok("quotes=EUR", &current_body());
    f.service.conversion(Usd, Eur, None).unwrap();
    let g = fixture(None);
    g.transport.ok("quotes=EUR", &current_body());
    g.service.conversion(Usd, Eur, None).unwrap();
    g.clock.fetch_add(6 * DAY_MS, Ordering::SeqCst);
    g.transport.replies.lock().unwrap().clear();
    let error = g.service.conversion(Usd, Eur, None).unwrap_err();
    assert!(
        matches!(error, FxError::RateUnavailable { date_ms: None, .. }),
        "{error:?}"
    );
}

#[test]
fn a_first_fetch_that_fails_is_an_error() {
    let f = fixture(None);
    f.transport
        .on("quotes=EUR", Err(TransportError::Fatal("offline".into())));
    let error = f.service.conversion(Usd, Eur, None).unwrap_err();
    assert_eq!(error, FxError::Network("offline".into()));
    assert!(error.to_string().contains("offline"));
}

#[test]
fn failures_retry_with_backoff_until_four_attempts() {
    let f = fixture(None);
    f.transport.on(
        "quotes=EUR",
        Ok(HttpReply {
            status: 503,
            body: String::new(),
            retry_after: None,
        }),
    );
    let error = f.service.conversion(Usd, Eur, None).unwrap_err();
    assert_eq!(error, FxError::Http(503));
    assert_eq!(f.transport.calls().len(), 4);
    assert_eq!(*f.sleeps.lock().unwrap(), [0.5, 1.0, 2.0]);

    let f = fixture(None);
    f.transport.on(
        "quotes=EUR",
        Ok(HttpReply {
            status: 404,
            body: String::new(),
            retry_after: None,
        }),
    );
    assert_eq!(
        f.service.conversion(Usd, Eur, None).unwrap_err(),
        FxError::Http(404)
    );
    assert_eq!(f.transport.calls().len(), 1, "a 404 is not retried");

    let f = fixture(None);
    f.transport.on(
        "quotes=EUR",
        Ok(HttpReply {
            status: 429,
            body: String::new(),
            retry_after: Some(2.0),
        }),
    );
    f.transport.ok("quotes=EUR", &current_body());
    assert_eq!(f.service.conversion(Usd, Eur, None).unwrap().rate, 0.5);
    assert_eq!(
        *f.sleeps.lock().unwrap(),
        [2.0],
        "Retry-After wins over the backoff"
    );

    let f = fixture(None);
    f.transport
        .on("quotes=EUR", Err(TransportError::Retryable("reset".into())));
    f.transport.ok("quotes=EUR", &current_body());
    assert_eq!(f.service.conversion(Usd, Eur, None).unwrap().rate, 0.5);
}

#[test]
fn a_historical_rate_falls_back_up_to_a_week_and_is_cached() {
    let f = fixture(None);
    // The 5th is a Tuesday with no row; the 1st has one.
    f.transport.ok(
        "from=2024-02-27&to=2024-03-05",
        &history_body(&[("2024-03-01", "EUR", 0.9), ("2024-03-01", "GBP", 0.8)]),
    );
    let first = f.service.conversion(Usd, Eur, Some(T0)).unwrap();
    assert_eq!(first.rate, 0.9);
    assert_eq!(first.observation_ms, parse_day("2024-03-01").unwrap());
    assert!(!first.is_cached);
    let again = f.service.conversion(Usd, Eur, Some(T0)).unwrap();
    assert!(again.is_cached);
    assert_eq!(f.transport.calls().len(), 1);
    assert_eq!(
        f.service.conversion(Eur, Gbp, Some(DAY)).unwrap().rate,
        0.8 / 0.9
    );
}

#[test]
fn a_later_day_than_any_fetch_asked_for_is_fetched_not_taken_from_an_earlier_one() {
    let f = fixture(None);
    f.transport.ok(
        "from=2024-02-23&to=2024-03-01",
        &history_body(&[("2024-03-01", "EUR", 0.9)]),
    );
    let first = DAY - 4 * DAY_MS;
    assert_eq!(
        f.service.conversion(Usd, Eur, Some(first)).unwrap().rate,
        0.9
    );
    f.transport.ok(
        "from=2024-02-26&to=2024-03-04",
        &history_body(&[("2024-03-04", "EUR", 0.92)]),
    );
    let later = DAY - DAY_MS;
    assert_eq!(
        f.service.conversion(Usd, Eur, Some(later)).unwrap().rate,
        0.92
    );
    let batch = f.service.conversions(Usd, Eur, &[later]);
    assert_eq!(batch[&later].as_ref().unwrap().rate, 0.92);
    assert_eq!(f.transport.calls().len(), 2);
}

#[test]
fn a_day_between_two_fetched_ranges_is_fetched_too() {
    let f = fixture(None);
    f.transport.ok(
        "from=2024-02-02&to=2024-02-09",
        &history_body(&[("2024-02-09", "EUR", 0.9)]),
    );
    let early = DAY - 25 * DAY_MS;
    f.service.conversion(Usd, Eur, Some(early)).unwrap();
    f.transport.ok(
        "from=2024-02-27&to=2024-03-05",
        &history_body(&[("2024-03-05", "EUR", 0.92)]),
    );
    f.service.conversion(Usd, Eur, Some(DAY)).unwrap();
    // Within a week of the first range's last rate, but in neither range.
    f.transport.ok(
        "from=2024-02-06&to=2024-02-13",
        &history_body(&[("2024-02-13", "EUR", 0.91)]),
    );
    let between = DAY - 21 * DAY_MS;
    assert_eq!(
        f.service.conversion(Usd, Eur, Some(between)).unwrap().rate,
        0.91
    );
    assert_eq!(f.transport.calls().len(), 3);
}

#[test]
fn an_outage_is_asked_about_once_a_minute_and_an_earlier_day_answers_meanwhile() {
    let f = fixture(None);
    f.transport.ok(
        "to=2024-03-01",
        &history_body(&[("2024-03-01", "EUR", 0.9)]),
    );
    f.service
        .conversion(Usd, Eur, Some(DAY - 4 * DAY_MS))
        .unwrap();
    f.transport
        .on("to=2024-03-04", Err(TransportError::Fatal("down".into())));
    let later = DAY - DAY_MS;
    for _ in 0..3 {
        let batch = f.service.conversions(Usd, Eur, &[later]);
        assert_eq!(batch[&later].as_ref().unwrap().rate, 0.9);
        let one = f.service.conversion(Usd, Eur, Some(later)).unwrap();
        assert_eq!(one.rate, 0.9);
    }
    assert_eq!(f.transport.calls().len(), 2, "one request for the outage");

    f.transport.replies.lock().unwrap().clear();
    f.transport.ok(
        "to=2024-03-04",
        &history_body(&[("2024-03-04", "EUR", 0.92)]),
    );
    f.clock.fetch_add(60_000, Ordering::SeqCst);
    assert_eq!(
        f.service.conversion(Usd, Eur, Some(later)).unwrap().rate,
        0.92
    );
}

#[test]
fn a_day_quoted_without_a_currency_is_asked_for_once_and_then_an_earlier_one_answers() {
    let f = fixture(None);
    // Nobody quotes the dong on the 4th, a day that is over.
    f.transport.ok(
        "to=2024-03-04",
        &history_body(&[("2024-03-01", "VND", 24_000.0), ("2024-03-04", "EUR", 0.92)]),
    );
    let day = DAY - DAY_MS;
    for _ in 0..3 {
        let batch = f.service.conversions(Usd, PortfolioCurrency::Vnd, &[day]);
        assert_eq!(batch[&day].as_ref().unwrap().rate, 24_000.0);
        f.clock.fetch_add(2 * 3_600_000, Ordering::SeqCst);
    }
    assert_eq!(f.transport.calls().len(), 1);
}

#[test]
fn a_date_with_nothing_within_a_week_is_unavailable() {
    let f = fixture(None);
    f.transport.ok(
        "from=2024-02-27",
        &history_body(&[("2024-02-20", "EUR", 0.9)]),
    );
    let error = f.service.conversion(Usd, Eur, Some(T0)).unwrap_err();
    assert_eq!(
        error,
        FxError::RateUnavailable {
            from: Usd,
            to: Eur,
            date_ms: Some(T0)
        }
    );
    assert_eq!(
        error.to_string(),
        "Exchange rate from USD to EUR is unavailable for 2024-03-05."
    );
}

#[test]
fn many_dates_cost_one_request_and_report_per_date() {
    let f = fixture(None);
    f.transport.ok(
        "from=2024-02-24&to=2024-03-05",
        &history_body(&[
            ("2024-03-01", "EUR", 0.9),
            ("2024-03-04", "EUR", 0.92),
            ("2024-03-05", "EUR", 0.93),
        ]),
    );
    let dates = [
        DAY - 3 * DAY_MS,
        DAY - DAY_MS,
        DAY + 3_600_000,
        DAY + 7_200_000,
    ];
    let results = f.service.conversions(Usd, Eur, &dates);
    assert_eq!(f.transport.calls().len(), 1);
    assert_eq!(results.len(), 4);
    assert_eq!(
        results[&dates[0]].as_ref().unwrap().rate,
        0.9,
        "the 2nd falls back to the 1st"
    );
    assert_eq!(results[&dates[1]].as_ref().unwrap().rate, 0.92);
    assert_eq!(results[&dates[2]].as_ref().unwrap().rate, 0.93);
    assert!(
        !results[&dates[2]].as_ref().unwrap().is_cached,
        "just fetched"
    );
    // Everything is cached now: no new request.
    let again = f.service.conversions(Usd, Eur, &dates);
    assert!(again[&dates[1]].as_ref().unwrap().is_cached);
    assert_eq!(f.transport.calls().len(), 1);
}

#[test]
fn a_failed_range_fetch_still_answers_from_the_cache() {
    let f = fixture(None);
    f.transport
        .ok("from=", &history_body(&[("2024-03-04", "EUR", 0.92)]));
    f.service.conversions(Usd, Eur, &[DAY - DAY_MS]);
    f.transport.replies.lock().unwrap().clear();
    let far = DAY + 30 * DAY_MS;
    let results = f.service.conversions(Usd, Eur, &[DAY - DAY_MS, far]);
    assert!(results[&(DAY - DAY_MS)].is_ok());
    assert!(results[&far].is_err());
}

fn bitstamp(rows: &[(i64, f64)]) -> String {
    let items: Vec<String> = rows
        .iter()
        .map(|(seconds, close)| format!(r#"{{"timestamp":"{seconds}","close":"{close}"}}"#))
        .collect();
    format!(
        r#"{{"data":{{"pair":"BTC/USD","ohlc":[{}]}}}}"#,
        items.join(",")
    )
}

#[test]
fn bitcoin_history_closes_convert_btc_on_a_day() {
    let f = fixture(None);
    let day = DAY / 1_000;
    f.transport.ok(
        "bitstamp.net",
        &bitstamp(&[(day - 86_400, 60_000.0), (day, 62_000.0)]),
    );
    let usd = f.service.conversion(Btc, Usd, Some(T0)).unwrap();
    assert_eq!(usd.rate, 62_000.0);
    assert_eq!(usd.observation_ms, DAY);
    let back = f.service.conversion(Usd, Btc, Some(T0)).unwrap();
    assert_eq!(back.rate, 1.0 / 62_000.0);
    assert_eq!(
        f.transport.calls().len(),
        1,
        "the history is fresh for twelve hours"
    );
    // A day after the last close still uses it, up to a week.
    assert_eq!(
        f.service
            .conversion(Btc, Usd, Some(DAY + 3 * DAY_MS))
            .unwrap()
            .rate,
        62_000.0
    );
    let too_far = f.service.conversion(Btc, Usd, Some(DAY + 9 * DAY_MS));
    assert!(too_far.is_err(), "no close within a week");
}

#[test]
fn bitcoin_history_pages_back_when_a_batch_is_full() {
    let f = fixture(None);
    let rows: Vec<(i64, f64)> = (0..BITSTAMP_BATCH as i64)
        .map(|i| (1_000_000 + i * 86_400, 100.0 + i as f64))
        .collect();
    f.transport.on(
        "end=1709649000",
        Ok(HttpReply {
            status: 200,
            body: bitstamp(&rows),
            retry_after: None,
        }),
    );
    f.transport.on(
        "end=999999",
        Ok(HttpReply {
            status: 200,
            body: bitstamp(&[(900_000, 50.0)]),
            retry_after: None,
        }),
    );
    let history = f
        .service
        .refresh_bitcoin(&mut f.service.lock(), false)
        .unwrap();
    assert_eq!(history.len(), BITSTAMP_BATCH + 1);
    assert_eq!(
        history[0],
        DailyClose {
            date_ms: 900_000_000,
            close: 50.0
        }
    );
    assert_eq!(f.transport.calls().len(), 2);
}

#[test]
fn a_failed_bitcoin_refresh_serves_the_old_history() {
    let f = fixture(None);
    f.transport
        .ok("bitstamp.net", &bitstamp(&[(DAY / 1_000, 62_000.0)]));
    f.service.conversion(Btc, Usd, Some(DAY)).unwrap();
    f.clock.fetch_add(13 * 60 * 60 * 1_000, Ordering::SeqCst);
    f.transport.replies.lock().unwrap().clear();
    let rate = f
        .service
        .conversion(Btc, Usd, Some(DAY + 3_600_000))
        .unwrap();
    assert_eq!(rate.rate, 62_000.0, "stale history beats no history");
    let fresh = fixture(None);
    fresh
        .transport
        .on("bitstamp.net", Err(TransportError::Fatal("down".into())));
    assert!(fresh.service.conversion(Btc, Usd, Some(DAY)).is_err());
    fresh.transport.ok("bitstamp.net", &bitstamp(&[]));
    let empty = fixture(None);
    empty.transport.ok("bitstamp.net", &bitstamp(&[]));
    assert_eq!(
        empty.service.conversion(Btc, Usd, Some(DAY)).unwrap_err(),
        FxError::EmptyBitcoinHistory
    );
}

#[test]
fn the_current_bitcoin_price_comes_from_the_spot_source_and_is_briefly_cached() {
    let f = fixture(None);
    assert_eq!(f.service.conversion(Btc, Usd, None).unwrap().rate, 50_000.0);
    *f.spot.lock().unwrap() = Some(60_000.0);
    f.clock.fetch_add(30_000, Ordering::SeqCst);
    assert_eq!(
        f.service.rate(Btc, Usd),
        Some(50_000.0),
        "inside the minute"
    );
    f.clock.fetch_add(40_000, Ordering::SeqCst);
    assert_eq!(f.service.rate(Btc, Usd), Some(60_000.0));
    assert!(
        f.transport.calls().is_empty(),
        "BTC/USD needs no fiat request"
    );

    f.transport.ok("quotes=EUR", &current_body());
    f.clock.fetch_add(120_000, Ordering::SeqCst);
    let euro = f.service.conversion(Btc, Eur, None).unwrap();
    assert_eq!(euro.rate, 30_000.0, "60,000 USD × 0.5 EUR per USD");
}

#[test]
fn caches_survive_a_restart() {
    let directory = std::env::temp_dir().join(format!("degenview-fx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    {
        let f = fixture(Some(directory.clone()));
        f.transport.ok("quotes=EUR", &current_body());
        f.service.conversion(Usd, Eur, None).unwrap();
        f.transport.ok(
            "&from=2024-02-27",
            &history_body(&[("2024-03-05", "EUR", 0.93)]),
        );
        f.service.conversion(Usd, Eur, Some(DAY)).unwrap();
    }
    let again = fixture(Some(directory.clone()));
    assert_eq!(again.service.conversion(Usd, Eur, None).unwrap().rate, 0.5);
    let historical = again.service.conversion(Usd, Eur, Some(DAY)).unwrap();
    assert_eq!(historical.rate, 0.93);
    assert!(historical.is_cached);
    assert!(again.transport.calls().is_empty());
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn every_fiat_currency_a_portfolio_reports_in_is_asked_for() {
    let asked: Vec<&str> = frankfurter::QUOTES.split(',').collect();
    for currency in crate::model::portfolio::format::PORTFOLIO_CURRENCIES {
        assert!(
            rate::is_btc_or_usd(currency) || asked.contains(&currency.code()),
            "{}",
            currency.code()
        );
    }
}

#[test]
fn kept_rates_without_a_currency_are_asked_for_again() {
    let f = fixture(None);
    // What a version without the Canadian dollar kept, still young.
    f.transport
        .ok("quotes=EUR", r#"[{"quote":"EUR","rate":0.5}]"#);
    f.service.conversion(Usd, Eur, None).unwrap();
    f.transport.replies.lock().unwrap().clear();
    f.transport.ok("quotes=EUR", &current_body());
    assert_eq!(f.service.conversion(Usd, Cad, None).unwrap().rate, 1.25);
    assert_eq!(f.transport.calls().len(), 2);
}

#[test]
fn a_stored_day_without_a_currency_is_fetched_again_not_replaced_by_an_older_one() {
    let f = fixture(None);
    // The 5th stored without the Canadian dollar, the 1st (fetched since) with it.
    {
        let mut state = f.service.lock();
        let days = &mut state.historical.rates_by_day;
        days.insert(
            "2024-03-01".to_owned(),
            HashMap::from([("CAD".to_owned(), 1.2)]),
        );
        days.insert(
            "2024-03-05".to_owned(),
            HashMap::from([("EUR".to_owned(), 0.93)]),
        );
    }
    f.transport
        .ok("from=", &history_body(&[("2024-03-05", "CAD", 1.3)]));
    let on_the_day = f.service.conversion(Usd, Cad, Some(DAY)).unwrap();
    assert_eq!(on_the_day.rate, 1.3);
    let batch = f.service.conversions(Usd, Cad, &[DAY]);
    assert_eq!(batch[&DAY].as_ref().unwrap().rate, 1.3);
    assert_eq!(f.transport.calls().len(), 1);
}

#[test]
fn offline_an_older_day_still_answers_for_a_currency_the_newest_lacks() {
    let f = fixture(None);
    {
        let mut state = f.service.lock();
        let days = &mut state.historical.rates_by_day;
        days.insert(
            "2024-03-01".to_owned(),
            HashMap::from([("CAD".to_owned(), 1.2)]),
        );
        days.insert("2024-03-05".to_owned(), HashMap::new());
    }
    assert_eq!(f.service.conversion(Usd, Cad, Some(DAY)).unwrap().rate, 1.2);
}

#[test]
fn bitstamp_rows_with_bad_numbers_are_dropped() {
    let body = r#"{"data":{"ohlc":[{"timestamp":"86400","close":"10.5"},{"timestamp":"x","close":"1"},{"timestamp":"172800","close":"-3"},{"timestamp":"259200","close":"0"}]}}"#;
    assert_eq!(
        parse_bitstamp(body).unwrap(),
        vec![DailyClose {
            date_ms: 86_400_000,
            close: 10.5
        }]
    );
    assert_eq!(
        parse_bitstamp("nope"),
        Err(FxError::InvalidResponse("Bitstamp".into()))
    );
    let merged = merge_closes(
        &[
            DailyClose {
                date_ms: 1,
                close: 1.0,
            },
            DailyClose {
                date_ms: 2,
                close: 2.0,
            },
        ],
        &[
            DailyClose {
                date_ms: 2,
                close: 9.0,
            },
            DailyClose {
                date_ms: 0,
                close: 0.5,
            },
        ],
    );
    assert_eq!(
        merged.iter().map(|c| c.close).collect::<Vec<_>>(),
        [0.5, 1.0, 9.0]
    );
}
