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
use degenview_market_core::market::crypto_cap::{CRYPTO_CAPS, CoinCap, Composition, Factors, Unit};
use degenview_market_core::market::crypto_cap::{History, Month, PastShares};
use std::time::Duration;

const NOW: i64 = Rig::NOON;
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

fn symbol(text: &str) -> VenueSymbol {
    VenueSymbol::new(DataSource::CryptoCap, text)
}

/// The venue of a rig that has asked for nothing, and will ask for the listing of coins when a
/// request needs it.
fn bare_venue(rig: &Rig) -> CryptoCap {
    let mut venue = CryptoCap::new(&rig.context());
    // A made-up market is scaled by what is measured of it, not by TradingView's months.
    venue.history = History::default();
    venue.past = PastShares::NONE;
    venue
}

/// A composition that counts the whole market (factors of one) and is older than any reading, so
/// that a test of the history sees the history: made again at every use, so it never goes stale
/// on a rig whose clock moves. The tests of the listing itself use [`bare_venue`].
fn venue(rig: &Rig) -> CryptoCap {
    let cache: &dyn CacheStore = &*rig.cache;
    cache.put(
        composition::NAMESPACE,
        composition::KEY,
        &Composition {
            time_ms: 0,
            counted_cap: 1e12,
            bitcoin_cap: 6e11,
            ether_cap: 1e11,
            tether_cap: None,
            leader_ids: [0; 10],
            leaders_cap: None,
        },
    );
    cache.put(
        composition::NAMESPACE,
        composition::FACTORS_KEY,
        &Factors {
            time_ms: 0,
            total: 1.0,
            bitcoin: 1.0,
            ether: 1.0,
        },
    );
    bare_venue(rig)
}

/// A busy answer to a request for `fragment` and to the second try at it.
fn busy(rig: &Rig, fragment: &str) {
    let body = error_body("500", "The system is busy, please try again later!");
    rig.http.on(fragment, &body).on(fragment, &body);
}

#[test]
fn ethers_share_comes_from_its_own_history_where_the_global_one_has_none() {
    let rig = Rig::new();
    let from = NOW - 40 * DAY_MS;
    let marks = (from.div_euclid(DAY_MS)..=NOW.div_euclid(DAY_MS)).map(|day| day * DAY_MS);
    let rows: Vec<String> = marks
        .clone()
        .map(|at| row_of(at, 1e12, 60.0, 0.0))
        .collect();
    for interval in Interval::ALL {
        for window in interval.windows(from, NOW) {
            let (start, _) = window.query_seconds();
            let fragment = format!("interval={}&timeStart={start}&", interval.query());
            rig.http.on(&fragment, &body_of(&rows));
        }
    }
    let points: Vec<String> = marks
        .map(|at| {
            format!(
                r#"{{"quote":{{"marketCap":2e11,"timestamp":"{}"}}}}"#,
                iso8601(at)
            )
        })
        .collect();
    let eth = body_of(&points);
    for _ in 0..4 {
        rig.http.on("cryptocurrency/historical?id=1027&", &eth);
    }
    let close = |index: &str| fetch(&rig, index, "1d", 20).unwrap().last().unwrap().close;
    assert!((close("ETH.D") - 20.0).abs() < 1e-9);
    assert!((close("TOTAL3") - 2e11).abs() < 1.0);
}

#[test]
fn a_chart_of_days_whose_share_is_held_asks_about_no_coin() {
    let rig = Rig::new();
    let from = NOW - 20 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let mut venue = venue(&rig);
    static SHARES: [u32; 4] = [10_000; 4];
    venue.past = PastShares::new(NOW / 86_400_000 - 2, &SHARES);
    let candles = latest(&venue, "OTHERS.D", Timeframe::MINUTE_5, 3).expect("candles");
    assert!(candles.iter().all(|candle| candle.close > 0.0));
    let asked = rig.http.urls();
    assert!(
        !asked
            .iter()
            .any(|url| url.contains("cryptocurrency/historical")),
        "{asked:?}"
    );
}

#[test]
fn ethers_previous_day_is_the_same_whatever_is_priced_before_it() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    let marks = (0..=(NOW - from) / 300_000).map(|step| from + step * 300_000);
    let rows: Vec<String> = marks.map(|at| row_of(at, 1e12, 60.0, 0.0)).collect();
    for window in Interval::Minutes5.windows(from, NOW) {
        let (start, _) = window.query_seconds();
        rig.http
            .on(&format!("interval=5m&timeStart={start}&"), &body_of(&rows));
    }
    let points: Vec<String> = (from.div_euclid(DAY_MS) - 1..=NOW.div_euclid(DAY_MS))
        .map(|day| {
            format!(
                r#"{{"quote":{{"marketCap":2e11,"timestamp":"{}"}}}}"#,
                iso8601(day * DAY_MS)
            )
        })
        .collect();
    for _ in 0..4 {
        rig.http
            .on("cryptocurrency/historical?id=1027&", &body_of(&points));
    }
    let requests = ["TOTAL", "ETH.D"].map(|id| QuoteRequest::plain(DataSource::CryptoCap, id));
    let quotes = venue(&rig)
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes")
        .outcome
        .quotes;
    assert_eq!(quotes["ETH.D"].previous_day_price, Some(20.0));
}

#[test]
fn a_kept_listing_with_no_leaders_does_not_hide_the_historys_figure() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_coins(&rig, 10e9);
    let venue = venue(&rig);
    // Kept by a build from before OTHERS, and newer than every reading of the history.
    let cache: &dyn CacheStore = &*rig.cache;
    cache.put(
        composition::NAMESPACE,
        composition::KEY,
        &Composition {
            time_ms: NOW + 1,
            counted_cap: 1e12,
            bitcoin_cap: 6e11,
            ether_cap: 1e11,
            tether_cap: None,
            leader_ids: [0; 10],
            leaders_cap: None,
        },
    );
    let quotes = venue
        .quotes()
        .unwrap()
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CryptoCap, "OTHERS.D")],
        )
        .expect("quotes")
        .outcome
        .quotes;
    assert!(quotes.contains_key("OTHERS.D"), "{quotes:?}");
}

#[test]
fn a_new_hourly_window_keeps_the_hours_of_the_one_before() {
    let rig = Rig::new();
    let window = Interval::Hour1.window_ms();
    let now = (NOW / window + 1) * window + 600_000;
    rig.clock.advance(Duration::from_millis((now - NOW) as u64));
    let from = now - 20 * 300_000;
    serve(&rig, Interval::Minutes5, from, now);
    // The new window has no point yet; the one before it has one from just before it ended.
    let [before, new] = Interval::Hour1.windows(now - window, now)[..] else {
        panic!("two windows");
    };
    let point = format!(
        r#"{{"quote":{{"marketCap":1e10,"timestamp":"{}"}}}}"#,
        iso8601(new.start_ms - HOUR_MS)
    );
    let (hours, empty) = (body_of(&[point]), body_of(&[]));
    // The whole market's own hours, which the shares are of.
    serve(&rig, Interval::Hour1, now - window, now);
    for _ in 0..40 {
        rig.http
            .on(&format!("timeStart={}&", before.query_seconds().0), &hours);
    }
    for _ in 0..40 {
        rig.http
            .on(&format!("timeStart={}&", new.query_seconds().0), &empty);
    }
    let candles = fetch(&rig, "OTHERS.D", "5m", 3).expect("candles");
    assert!(!candles.is_empty());
}

#[test]
fn a_site_that_stops_answering_is_not_asked_for_every_window() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_coins(&rig, 10e9);
    let venue = venue(&rig);
    let requests = ["TOTAL", "OTHERS.D"].map(|id| QuoteRequest::plain(DataSource::CryptoCap, id));
    let quotes = venue.quotes().unwrap();
    let price = || {
        let fetched = quotes
            .fetch_quotes(Market::Spot, &requests)
            .expect("quotes");
        fetched.outcome.quotes.len()
    };
    assert_eq!(price(), 2);
    // Every kept window is old enough to be asked for again, and nothing answers.
    rig.clock.advance(Duration::from_secs(2_000));
    let before = rig.http.urls().len();
    // Any reply left over would answer for the site.
    rig.http.forget();
    assert_eq!(price(), 2, "priced from what is kept");
    assert_eq!(rig.http.urls().len() - before, 6, "{:?}", rig.http.urls());
}

#[test]
fn the_first_round_after_a_start_is_priced_from_what_is_kept_without_asking() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_coins(&rig, 10e9);
    let requests = ["TOTAL", "OTHERS.D"].map(|id| QuoteRequest::plain(DataSource::CryptoCap, id));
    let round = |venue: &CryptoCap| {
        venue
            .fetch_quotes(Market::Spot, &requests)
            .expect("quotes")
            .outcome
    };
    // Nothing kept: the first round asks.
    let first = round(&venue(&rig));
    assert_eq!((first.quotes.len(), first.provisional), (2, false));
    // A start much later.
    rig.clock.advance(Duration::from_secs(2_000));
    let restarted = venue(&rig);
    let asked = rig.http.urls().len();
    let kept = round(&restarted);
    assert_eq!((kept.quotes.len(), kept.provisional), (2, true));
    assert_eq!(rig.http.urls().len(), asked, "{:?}", rig.http.urls());
    // The round after it asks.
    let next = round(&restarted);
    assert!(!next.provisional);
    assert!(rig.http.urls().len() > asked);
}

#[test]
fn a_round_that_keeps_only_part_of_what_is_asked_goes_to_the_website() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    let round = |ids: &[&str]| {
        let requests: Vec<_> = ids
            .iter()
            .map(|id| QuoteRequest::plain(DataSource::CryptoCap, id))
            .collect();
        venue(&rig).fetch_quotes(Market::Spot, &requests)
    };
    round(&["TOTAL"]).expect("quotes");
    rig.clock.advance(Duration::from_secs(2_000));
    // Nothing of Tether's was ever kept.
    let asked = rig.http.urls().len();
    let outcome = round(&["TOTAL", "USDT.D"]).expect("quotes").outcome;
    assert!(!outcome.provisional);
    assert!(rig.http.urls().len() > asked);
}

#[test]
fn a_round_from_what_is_kept_does_not_put_off_the_next_listing() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_listing(&rig, 6e12, 0.5, NOW - 60_000);
    serve_listing(&rig, 6e12, 0.5, NOW - 60_000);
    let requests = [QuoteRequest::plain(DataSource::CryptoCap, "TOTAL")];
    bare_venue(&rig)
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    rig.clock.advance(Duration::from_secs(2_000));
    let restarted = bare_venue(&rig);
    let round = || {
        restarted
            .fetch_quotes(Market::Spot, &requests)
            .expect("quotes")
    };
    assert!(round().outcome.provisional);
    assert_eq!(listing_urls(&rig).len(), 1);
    round();
    assert_eq!(listing_urls(&rig).len(), 2);
}

#[test]
fn a_coin_history_that_cannot_be_read_does_not_hide_the_listings_price() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_listing(&rig, 6e12, 0.5, NOW - 60_000);
    // No coin and no hourly history answers.
    let fetched = bare_venue(&rig)
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CryptoCap, "OTHERS.D")],
        )
        .expect("quotes");
    let quote = &fetched.outcome.quotes["OTHERS.D"];
    assert_eq!(quote.timestamp_ms, Some(NOW - 60_000));
    assert_eq!(quote.previous_day_price, None);
    assert!(fetched.outcome.failed.is_empty());
}

#[test]
fn the_coin_histories_are_read_behind_the_round_for_the_reference() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_listing(&rig, 6e12, 0.5, NOW - 60_000);
    // Every coin's history has a point before the reference and one since.
    let points = [NOW - 25 * HOUR_MS, NOW - 2 * HOUR_MS].map(|time| {
        format!(
            r#"{{"quote":{{"marketCap":1e10,"timestamp":"{}"}}}}"#,
            iso8601(time)
        )
    });
    for _ in 0..100 {
        rig.http
            .on("cryptocurrency/historical?id=", &body_of(&points));
    }
    serve(&rig, Interval::Hour1, NOW - 4 * DAY_MS, NOW);
    serve(&rig, Interval::Day1, NOW - 40 * DAY_MS, NOW);
    let venue = bare_venue(&rig);
    let round = || {
        venue
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(DataSource::CryptoCap, "OTHERS.D")],
            )
            .expect("quotes")
    };
    let first = round();
    assert!(
        !rig.http.urls().iter().any(|url| url.contains("?id=")),
        "the price does not wait for a coin"
    );
    first.background.expect("work behind the round").run();
    assert!(rig.http.urls().iter().any(|url| url.contains("?id=")));
    let quote = &round().outcome.quotes["OTHERS.D"];
    assert!(quote.previous_day_price.is_some());
}

#[test]
fn a_price_made_with_coin_figures_that_could_not_be_renewed_says_how_old_they_are() {
    let rig = Rig::new();
    let from = NOW - 2 * DAY_MS;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_coins(&rig, 10e9);
    // With no listing to price it, the price is the history's.
    let venue = venue(&rig);
    let round = || {
        venue
            .fetch_quotes(
                Market::Spot,
                &[QuoteRequest::plain(DataSource::CryptoCap, "OTHERS.D")],
            )
            .expect("quotes")
            .outcome
    };
    round();
    // Hours on, the global history goes on and no coin answers.
    let later = NOW + 5 * HOUR_MS;
    rig.clock
        .advance(Duration::from_millis((later - NOW) as u64));
    rig.http.forget();
    serve(&rig, Interval::Minutes5, later - 2 * DAY_MS, later);
    let time = round().quotes["OTHERS.D"].timestamp_ms.expect("a time");
    // The coins' last points are from two hours before the first round.
    assert!(time <= NOW - HOUR_MS, "{}", (time - NOW) / HOUR_MS);
}

#[test]
fn a_coins_share_is_the_same_on_every_timeframe() {
    let rig = Rig::new();
    let from = NOW - 30 * DAY_MS;
    serve_all(&rig, from, NOW);
    serve_coins(&rig, 10e9);
    let close = |timeframe| {
        fetch(&rig, "OTHERS.D", timeframe, 3)
            .expect("candles")
            .last()
            .unwrap()
            .close
    };
    // Both end on the newest reading, and leave out the same shares of it.
    assert_eq!(close("5m"), close("1D"));
}

/// A month end ten days before [`NOW`] at which the history counted half of the global feed.
const HALVED: History = History {
    narrow: &[],
    months: &[Month {
        day: NOW / DAY_MS - 10,
        total: 0.5,
        bitcoin: 1.0,
        ether: 1.0,
        leaders: 1.0,
    }],
};

#[test]
fn a_chart_of_the_past_is_scaled_by_the_table_of_month_ends() {
    let rig = Rig::new();
    let from = NOW - 30 * DAY_MS;
    serve_all(&rig, from, NOW);
    let mut venue = venue(&rig);
    venue.history = HALVED;
    let candles = latest(&venue, "TOTAL", Timeframe::parse("1h").unwrap(), 20).expect("candles");
    // The factors measured live are older than the month, which holds.
    assert_eq!(candles.last().unwrap().close, total_at(NOW) / 2.0);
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

#[test]
fn an_answer_with_holes_is_asked_again_and_is_not_kept_for_good() {
    let rig = Rig::new();
    let interval = Interval::Day1;
    // A window long over, so what is kept of it would otherwise stand for ever.
    let window = interval.windows(NOW - 3_000 * DAY_MS, NOW)[0];
    let rows = |step: usize| {
        let days = (0..100).step_by(step);
        body_of(
            &days
                .map(|day| row(window.start_ms + day * DAY_MS, 1e12))
                .collect::<Vec<_>>(),
        )
    };
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let read = || {
        windows::readings(&*rig.cache, interval, &[window], NOW, |interval, window| {
            rest::fetch_window(&site, interval, window)
        })
        .expect("readings")
        .len()
    };
    let address = "interval=1d";
    rig.http.on(address, &rows(2)).on(address, &rows(2));
    assert_eq!(read(), 50);
    let encodings: Vec<bool> = rig
        .http
        .sent()
        .iter()
        .map(|sent| sent.headers.iter().any(|(_, value)| value == "identity"))
        .collect();
    assert_eq!(encodings, [false, true]);

    rig.clock.advance(Duration::from_secs(31 * 60));
    rig.http.on(address, &rows(1));
    assert_eq!(read(), 100);
    rig.clock.advance(Duration::from_secs(31 * 60));
    assert_eq!(read(), 100);
    assert_eq!(rig.http.urls().len(), 3);
}

#[test]
fn a_coins_answer_with_a_long_gap_is_asked_again_and_is_not_kept_for_good() {
    let rig = Rig::new();
    let interval = Interval::Day1;
    let window = interval.windows(NOW - 3_000 * DAY_MS, NOW)[0];
    // Thinned as the website thins: a point every third day is whole, a month without one is not.
    let body = |gap: std::ops::Range<i64>| {
        let rows: Vec<String> = (0..300)
            .step_by(3)
            .filter(|day| !gap.contains(day))
            .map(|day| {
                format!(
                    r#"{{"quote":{{"timestamp":"{}","marketCap":1e9}}}}"#,
                    iso8601(window.start_ms + day * DAY_MS)
                )
            })
            .collect();
        body_of(&rows)
    };
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let read = || {
        windows::coin_caps(
            &*rig.cache,
            2,
            interval,
            &[window],
            NOW,
            |interval, window| rest::fetch_coin_window(&site, 2, interval, window),
        )
        .expect("caps")
        .len()
    };
    let address = "interval=1d";
    rig.http
        .on(address, &body(90..120))
        .on(address, &body(90..120));
    assert_eq!(read(), 90);
    rig.clock.advance(Duration::from_secs(31 * 60));
    rig.http.on(address, &body(0..0));
    assert_eq!(read(), 100);
    rig.clock.advance(Duration::from_secs(31 * 60));
    assert_eq!(read(), 100);
    assert_eq!(rig.http.urls().len(), 3);
}

#[test]
fn a_holed_answer_never_makes_a_window_final_however_little_it_adds() {
    let rig = Rig::new();
    let interval = Interval::Day1;
    let window = interval.windows(NOW - 3_000 * DAY_MS, NOW)[0];
    let rows = |days: i64, step: usize| {
        let rows: Vec<String> = (0..days)
            .step_by(step)
            .map(|day| row(window.start_ms + day * DAY_MS, 1e12))
            .collect();
        body_of(&rows)
    };
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let read = |now_ms: i64| {
        windows::readings(
            &*rig.cache,
            interval,
            &[window],
            now_ms,
            |interval, window| rest::fetch_window(&site, interval, window),
        )
        .expect("readings")
        .len()
    };
    let address = "interval=1d";
    // Kept while the window was filling.
    let filling = window.start_ms + 100 * DAY_MS;
    rig.http.on(address, &rows(100, 1));
    assert_eq!(read(filling), 100);
    // Asked again once it is over: a holed answer with nothing the kept copy lacks.
    let over = window.end_ms + 2 * DAY_MS;
    let wait = |ms: i64| Duration::from_millis(u64::try_from(ms).expect("later"));
    rig.clock.advance(wait(over - filling));
    rig.http.on(address, &rows(100, 2));
    assert_eq!(read(over), 100);
    // However whole the copy then looks, it is asked again only a while later.
    let asked = rig.http.urls().len();
    assert_eq!(read(over), 100);
    assert_eq!(rig.http.urls().len(), asked);
    rig.clock.advance(wait(DAY_MS));
    rig.http.on(address, &rows(2_000, 1));
    assert_eq!(read(over + DAY_MS), 2_000);
}

#[test]
fn a_coins_whole_answer_is_not_dropped_for_a_holed_one_with_as_many_points() {
    let rig = Rig::new();
    let interval = Interval::Day1;
    let window = interval.windows(NOW - 3_000 * DAY_MS, NOW)[0];
    let body = |days: Vec<i64>| {
        let rows: Vec<String> = days
            .iter()
            .map(|day| {
                format!(
                    r#"{{"quote":{{"timestamp":"{}","marketCap":1e9}}}}"#,
                    iso8601(window.start_ms + day * DAY_MS)
                )
            })
            .collect();
        body_of(&rows)
    };
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let address = "interval=1d";
    // The compressed answer: 100 points and a month's gap. The plain one: 100 and none.
    let holed: Vec<i64> = (0..50).chain(80..130).collect();
    let whole: Vec<i64> = (0..300).step_by(3).collect();
    rig.http.on(address, &body(holed)).on(address, &body(whole));
    let caps = rest::fetch_coin_window(&site, 2, interval, &window).expect("caps");
    assert!(!interval.coin_holed(caps.iter().map(|cap| cap.time_ms)));
    assert_eq!(
        caps.last().map(|cap| cap.time_ms),
        Some(window.start_ms + 297 * DAY_MS)
    );
}

#[test]
fn an_empty_plain_answer_takes_nothing_from_the_holed_one() {
    let rig = Rig::new();
    let interval = Interval::Day1;
    let window = interval.windows(NOW - 3_000 * DAY_MS, NOW)[0];
    let rows: Vec<String> = (0..100)
        .step_by(2)
        .map(|day| row(window.start_ms + day * DAY_MS, 1e12))
        .collect();
    let address = "interval=1d";
    rig.http
        .on(address, &body_of(&rows))
        .on(address, &body_of(&[]));
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let readings = rest::fetch_window(&site, interval, &window).expect("readings");
    assert_eq!(readings.len(), 50);
}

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

#[test]
fn a_busy_answer_is_asked_again_once_and_a_rate_limit_is_not() {
    let window = Interval::Hour1.windows(NOW, NOW)[0];
    let busy = error_body("500", "The system is busy, please try again later!");
    let good = body_of(&[row(NOW, 1e12)]);
    let ask = |answers: &[&str]| {
        let rig = Rig::new();
        for answer in answers {
            rig.http.on("global-metrics", answer);
        }
        let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
        let read = rest::fetch_window(&site, Interval::Hour1, &window);
        (read.map(|readings| readings.len()), rig.http.urls().len())
    };
    assert_eq!(ask(&[&busy, &good]), (Ok(1), 2));
    let (twice_busy, asked) = ask(&[&busy, &busy, &good]);
    assert!(twice_busy.is_err() && asked == 2);
    let limit = error_body("429", "Too many requests");
    let (limited, asked) = ask(&[&limit, &good]);
    assert!(limited.unwrap_err().is_rate_limited() && asked == 1);
}

#[test]
fn a_reading_with_no_share_for_bitcoin_is_left_out() {
    let rig = Rig::new();
    let window = Interval::Hour1.windows(NOW, NOW)[0];
    let rows = [
        row_of(NOW - 2 * HOUR_MS, 1e12, 0.0, 8.0),
        // Seen on 2025-11-01: not zero, and no share either.
        row_of(NOW - HOUR_MS, 1e12, 0.0011, 0.0002),
        row_of(NOW, 1e12, 60.0, 8.0),
    ];
    rig.http.on("global-metrics", &body_of(&rows));
    let site = rest::Site::new(rig.http.clone(), rig.clock.clone());
    let readings = windows::readings(&*rig.cache, Interval::Hour1, &[window], NOW, |i, w| {
        rest::fetch_window(&site, i, w)
    })
    .unwrap();
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].time_ms, NOW);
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
    let start = window.start_ms.max(HISTORY_START_MS);
    let rows: Vec<String> = (start + offset..window.end_ms.min(until_ms + 1))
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
    latest(
        &venue(rig),
        text,
        Timeframe::parse(timeframe).unwrap(),
        count,
    )
}

fn latest(
    venue: &CryptoCap,
    text: &str,
    timeframe: Timeframe,
    count: usize,
) -> Result<Vec<Kline>, ProviderError> {
    venue.fetch_candles(&CandleRequest::latest(&symbol(text), timeframe, count))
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

/// Records the answers to every spacing's windows over `[from_ms, until_ms]`: whatever a chart of
/// any length asks of the website, for a rig to answer.
fn serve_all(rig: &Rig, from_ms: i64, until_ms: i64) {
    for interval in Interval::ALL {
        serve(rig, interval, from_ms, until_ms);
    }
}

/// The candles of a chart of `timeframe` at `now`, on a rig that has nothing of an earlier run:
/// an app just started.
fn chart_at(text: &str, timeframe: &str, count: usize, now: i64) -> Vec<Kline> {
    let (rig, _) = rig_at((now - NOW) / 60_000);
    serve_all(&rig, now - 500 * DAY_MS, now);
    if text.starts_with("USDT") {
        serve_tether(&rig, now - 500 * DAY_MS, now);
    }
    fetch(&rig, text, timeframe, count).expect("candles")
}

fn candle_opening(candles: &[Kline], open_time: i64) -> Kline {
    candles
        .iter()
        .find(|candle| candle.open_time == open_time)
        .cloned()
        .unwrap_or_else(|| panic!("a candle opening at {open_time}"))
}

#[test]
fn a_chart_inside_the_five_minute_stretch_is_made_of_five_minutes_whatever_its_length() {
    // 12:20: an hourly chart of four days. Closed hours and the open one are the five-minute
    // readings', so the hour that closed at 12:00 ends on the 12:00 reading.
    let (rig, now) = rig_at(20);
    let from = now - 100 * HOUR_MS;
    serve_all(&rig, from, now);
    let candles = fetch(&rig, "TOTAL", "1h", 100).expect("candles");
    assert!(
        rig.http
            .urls()
            .iter()
            .all(|url| url.contains("interval=5m&"))
    );
    let closed = &candles[candles.len() - 2];
    assert_eq!(
        (closed.open_time, closed.close),
        (NOW - HOUR_MS, total_at(NOW))
    );
    let open = candles.last().unwrap();
    assert_eq!(
        (open.open_time, open.open, open.close),
        (NOW, total_at(NOW), total_at(now))
    );
    assert_eq!(candles.len(), 100);
}

#[test]
fn a_day_is_the_same_while_it_is_open_when_it_closes_and_after_a_restart() {
    // The 03:00 reading spikes. The day noon is in: whole at 23:55 (open; the reading that closes
    // it, the midnight one, is not there yet), and the same, with its close, whenever it is asked
    // for after: at 00:10, 00:45, 03:00 and the next evening, each time by an app just started.
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let open = candle_opening(&chart_at("TOTAL", "1D", 20, day + DAY_MS - 5 * 60_000), day);
    assert_eq!(
        open.high,
        total_at(day + 3 * HOUR_MS),
        "the spike is in an open day's high"
    );
    let closed = candle_opening(
        &chart_at("TOTAL", "1D", 20, day + DAY_MS + 10 * 60_000),
        day,
    );
    assert_eq!(closed.close, total_at(day + DAY_MS));
    assert_eq!(
        (closed.open, closed.high, closed.low),
        (open.open, open.high, open.low)
    );
    for later in [45, 3 * 60, 20 * 60, 5 * 24 * 60] {
        let again = candle_opening(
            &chart_at("TOTAL", "1D", 20, day + DAY_MS + later * 60_000),
            day,
        );
        assert_eq!(again, closed, "{later} minutes on");
    }
}

#[test]
fn an_hour_is_the_same_while_it_is_open_when_it_closes_and_after_a_restart() {
    let hour = bucket_start_ms(Timeframe::HOUR_1, NOW);
    let open = candle_opening(
        &chart_at("TOTAL", "1h", 60, hour + HOUR_MS - 5 * 60_000),
        hour,
    );
    let closed = candle_opening(&chart_at("TOTAL", "1h", 60, hour + HOUR_MS + 60_000), hour);
    assert_eq!(closed.close, total_at(hour + HOUR_MS));
    // The reading that closes the hour is its close, and so its high where the market rose.
    assert_eq!((closed.open, closed.low), (open.open, open.low));
    assert!(closed.high >= open.high);
    for later in [10, 50, 3 * 60, 24 * 60] {
        let again = candle_opening(
            &chart_at("TOTAL", "1h", 60, hour + HOUR_MS + later * 60_000),
            hour,
        );
        assert_eq!(again, closed, "{later} minutes on");
    }
}

#[test]
fn the_candle_of_today_covers_every_reading_since_midnight() {
    // Noon: the spike of the 03:00 reading is in today's high, and its low is where it opened.
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let candles = chart_at("TOTAL", "1D", 30, NOW);
    let today = candles.last().unwrap();
    assert_eq!(today.open_time, day);
    assert_eq!(today.high, total_at(day + 3 * HOUR_MS));
    assert_eq!(today.close, total_at(NOW));
    assert_eq!(today.low, today.open);
    assert_eq!(candles[candles.len() - 2].open_time, day - DAY_MS);
}

#[test]
fn a_chart_of_days_reads_each_candle_at_the_resolution_of_its_stretch() {
    // Five months of days at noon on the 16th: the newest week from five-minute readings, the
    // months before from hourly ones, the rest from the daily readings (taken at 10:10, which
    // never see the 03:00 spike).
    let rig = Rig::new();
    serve_all(&rig, NOW - 500 * DAY_MS, NOW);
    let candles = fetch(&rig, "TOTAL", "1D", 400).expect("candles");
    let spike = |age_days: i64| {
        let day = NOW - NOW.rem_euclid(DAY_MS) - age_days * DAY_MS;
        let candle = candle_opening(&candles, day);
        candle.high >= total_at(day + 3 * HOUR_MS)
    };
    for fresh in [0, 1, 3, 6] {
        assert!(spike(fresh), "{fresh} days old: five minutes");
    }
    for middle in [20, 40, 80] {
        assert!(spike(middle), "{middle} days old: hours");
    }
    for old in [200, 300, 390] {
        assert!(!spike(old), "{old} days old: days");
    }
    // And the stretches are asked in as few windows as they take: a chart of days asks every
    // spacing of the fixed grid, none of them more than twice over.
    let urls = rig.http.urls();
    let asked = |interval: Interval| {
        urls.iter()
            .filter(|url| url.contains(&format!("interval={}&", interval.query())))
            .count()
    };
    assert!(asked(Interval::Minutes5) <= 2);
    assert!(asked(Interval::Hour1) <= 2);
    assert!(asked(Interval::Day1) <= MAX_WINDOWS);
}

#[test]
fn a_candle_of_a_week_is_open_from_monday_and_made_of_hours_never_of_five_minutes() {
    // Thursday noon, three days into the week of Monday 2026-11-16.
    let now = NOW + 3 * DAY_MS;
    let monday = bucket_start_ms(Timeframe::parse("1W").unwrap(), now);
    assert_eq!(monday, NOW - NOW.rem_euclid(DAY_MS));
    // A week is longer than a window of five-minute readings holds, so it is read hourly whole.
    let (rig, _) = rig_at((now - NOW) / 60_000);
    serve_all(&rig, now - 500 * DAY_MS, now);
    fetch(&rig, "TOTAL", "1W", 4).expect("candles");
    // Five-minute readings only for the newest figure, which the week closes on.
    let fine = rig
        .http
        .urls()
        .into_iter()
        .filter(|url| url.contains("interval=5m&"))
        .count();
    assert!(fine <= 2, "{fine} five-minute requests");
    let candles = chart_at("TOTAL", "1W", 4, now);
    let week = candles.last().unwrap();
    assert_eq!(week.open_time, monday);
    assert_eq!(week.close, total_at(now));
    // The highest reading since Monday: the spike of Thursday's 03:00 reading.
    assert_eq!(week.high, total_at(monday + 3 * DAY_MS + 3 * HOUR_MS));
    assert_eq!(candles[candles.len() - 2].open_time, monday - 7 * DAY_MS);
}

/// How many requests a chart asks of a cold start, and then of a refresh a minute and a half on.
fn requests_of(text: &str, timeframe: &str, count: usize) -> (usize, usize) {
    let rig = Rig::new();
    let from = NOW - (count as i64 + 2) * Timeframe::parse(timeframe).unwrap().nominal_ms();
    serve_all(&rig, from, NOW);
    serve_tether(&rig, from, NOW);
    serve_tether_days(&rig, from, NOW, 170e9);
    fetch(&rig, text, timeframe, count).expect("candles");
    let cold = rig.http.urls().len();
    rig.clock.advance(Duration::from_secs(90));
    serve_all(&rig, from, NOW + 90_000);
    serve_tether(&rig, from, NOW + 90_000);
    serve_tether_days(&rig, from, NOW + 90_000, 170e9);
    fetch(&rig, text, timeframe, count).expect("candles");
    (cold, rig.http.urls().len() - cold)
}

#[test]
fn a_cold_chart_asks_a_handful_of_windows_and_a_refresh_only_the_one_still_filling() {
    // Counted 2026-12-08, of 500 candles. At one request a second the cold figure is the seconds a
    // chart waits for its first picture; USDT.D adds Tether's windows, and a week the five-minute
    // window its open candle closes on.
    for (text, timeframe, cold) in [
        ("TOTAL", "5m", 1),
        ("TOTAL", "1h", 3),
        ("TOTAL", "1D", 5),
        ("TOTAL", "1W", 6),
        ("USDT.D", "1D", 8),
    ] {
        let (asked, again) = requests_of(text, timeframe, 500);
        assert_eq!(asked, cold, "{text} {timeframe}");
        assert!(again <= 1, "{text} {timeframe}: {again} on refresh");
    }
}

#[test]
fn a_stretch_that_cannot_be_read_is_left_to_the_coarser_one_whole_and_the_oldest_is_the_error() {
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let from = NOW - 30 * DAY_MS;
    // No five-minute reading to be had (the rig answers nothing to them): today's candle is the
    // hourly readings', up to the one at noon, and no error is told.
    let rig = Rig::new();
    serve(&rig, Interval::Hour1, from, NOW);
    let candles = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
    let today = candles.last().unwrap();
    assert_eq!((today.open_time, today.close), (day, total_at(NOW)));
    // An answer with no readings at all is the same.
    let rig = Rig::new();
    serve(&rig, Interval::Hour1, from, NOW);
    for window in Interval::Minutes5.windows(from, NOW) {
        let (start, _) = window.query_seconds();
        rig.http
            .on(&format!("interval=5m&timeStart={start}&"), &body_of(&[]));
    }
    let candles = fetch(&rig, "TOTAL", "1D", 30).expect("candles");
    assert_eq!(candles.last().unwrap().open_time, day);
    // The oldest stretch failing is the chart's error, whatever the newer ones had.
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, from, NOW);
    let error = fetch(&rig, "TOTAL", "1D", 30).unwrap_err();
    assert!(matches!(
        error.kind,
        ErrorKind::Transport(http::Error::Network(_))
    ));
}

#[test]
fn a_candle_older_than_every_fine_stretch_is_built_from_the_coarse_readings() {
    let rig = Rig::new();
    serve_all(&rig, NOW - 3 * 366 * DAY_MS, NOW);
    let candles = fetch(&rig, "TOTAL", "1Y", 3).expect("candles");
    assert!(!candles.is_empty());
    // Daily readings, and the newest five-minute one the open year closes on.
    let urls = rig.http.urls();
    let fine: Vec<_> = urls
        .iter()
        .filter(|url| !url.contains("interval=1d&"))
        .collect();
    assert!(
        fine.iter().all(|url| url.contains("interval=5m&")) && fine.len() <= 2,
        "{urls:?}"
    );
}

#[test]
fn the_open_candle_closes_on_the_newest_reading_whatever_its_spacing() {
    // Noon, after the daily reading of 10:10: a quarter is made of days, a month of hours.
    let now = NOW + 7 * 60_000;
    for timeframe in ["1M", "3M", "12M"] {
        let (rig, _) = rig_at(7);
        serve_all(&rig, now - 4 * 366 * DAY_MS, now);
        let candles = fetch(&rig, "TOTAL", timeframe, 3).expect("candles");
        let open = candles.last().unwrap();
        assert_eq!(
            open.close,
            total_at(now - now.rem_euclid(300_000)),
            "{timeframe}"
        );
        assert!(
            open.high >= open.close && open.low <= open.close,
            "{timeframe}"
        );
        // The closed candles before it are their spacing's alone.
        let closed = &candles[candles.len() - 2];
        assert_eq!(closed.close, open.open, "{timeframe}");
    }
}

#[test]
fn an_open_candle_whose_newest_reading_cannot_be_read_closes_on_its_spacings() {
    let (rig, now) = rig_at(7);
    serve(&rig, Interval::Day1, now - 500 * DAY_MS, now);
    let candles = fetch(&rig, "TOTAL", "3M", 3).expect("candles");
    let daily = NOW - NOW.rem_euclid(DAY_MS) + DAILY_AT_MS;
    assert_eq!(candles.last().unwrap().close, total_at(daily));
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
    // the range across one more; then the newest five minutes, whose older window the rig does
    // not answer, so it is asked twice.
    assert!(
        (4..=MAX_WINDOWS + 2).contains(&sent.len()),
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
    serve_all(&rig, from, NOW);
    fetch(&rig, "TOTAL", "1D", count as usize).unwrap();
    let first = rig.http.urls();
    // Two hours on, only windows that were not over are asked again.
    rig.clock.advance(Duration::from_secs(7_200));
    let now = NOW + 7_200_000;
    serve_all(&rig, from, now);
    fetch(&rig, "TOTAL", "1D", count as usize).unwrap();
    let urls = rig.http.urls();
    assert!(
        urls.len() > first.len() && urls.len() < 2 * first.len(),
        "{urls:?}"
    );
    // A window that ended a day before the first ask is the same request for ever.
    let start_of = |url: &String| -> i64 {
        let tail = url.split("timeStart=").nth(1).unwrap();
        tail.split('&').next().unwrap().parse::<i64>().unwrap() * 1_000
    };
    let interval_of = |url: &String| {
        Interval::ALL
            .into_iter()
            .find(|interval| url.contains(&format!("interval={}&", interval.query())))
            .unwrap()
    };
    let settled: Vec<&String> = first
        .iter()
        .filter(|url| start_of(url) + interval_of(url).window_ms() + DAY_MS <= NOW)
        .collect();
    assert!(settled.len() >= 3, "{first:?}");
    for url in settled {
        assert_eq!(
            urls.iter().filter(|other| *other == url).count(),
            1,
            "{url}"
        );
    }
}

#[test]
fn the_open_window_is_kept_for_a_minute_and_a_failure_keeps_what_was_read() {
    let (rig, now) = rig_at(20);
    let from = now - 100 * HOUR_MS;
    serve(&rig, Interval::Minutes5, from, now);
    let first = fetch(&rig, "TOTAL", "1h", 100).unwrap();
    let asked = rig.http.urls().len();
    rig.clock.advance(Duration::from_secs(30));
    assert_eq!(fetch(&rig, "TOTAL", "1h", 100).unwrap(), first);
    assert_eq!(rig.http.urls().len(), asked);
    // Once the minute is up the window still filling is asked again, and only it; a failing
    // request is no reason to fail the chart, and what was kept of it stands.
    rig.clock.advance(Duration::from_secs(120));
    assert_eq!(fetch(&rig, "TOTAL", "1h", 100).unwrap(), first);
    assert_eq!(rig.http.urls().len(), asked + 2, "and once more");
}

#[test]
fn a_failed_request_falls_back_on_what_was_kept_however_old() {
    let rig = Rig::new();
    let from = NOW - 50 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    let first = fetch(&rig, "TOTAL", "5m", 50).unwrap();
    rig.clock.advance(Duration::from_secs(3_600));
    busy(&rig, "interval=5m");
    assert_eq!(fetch(&rig, "TOTAL", "5m", 50).unwrap(), first);
    assert_eq!(rig.http.urls().len(), 3, "it was asked twice, and failed");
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
    busy(&rig, "interval=5m");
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
fn the_venue_serves_ranges_on_its_own_lane() {
    let rig = Rig::new();
    let venue = venue(&rig);
    assert!(venue.candles().serves_ranges());
    assert_eq!(venue.info().id, DataSource::CryptoCap);
    assert_eq!(venue.info().pace, Some(Pace::CryptoCap));
    assert!(Pace::CryptoCap.spaces_requests());
}

#[test]
fn older_pages_go_back_to_the_start_of_the_history_with_the_same_candles() {
    let rig = Rig::new();
    serve_all(&rig, HISTORY_START_MS, NOW);
    let venue = venue(&rig);
    let day = Timeframe::parse("1D").unwrap();
    let total = symbol("TOTAL");
    let page = |end_ms: i64, max: usize| {
        let request = CandleRequest::between(&total, day, 0, end_ms, max);
        venue.fetch_candles(&request).expect("page")
    };
    let newest = latest(&venue, "TOTAL", day, 500).expect("candles");
    let held = newest[0].open_time;
    let older = page(held, 1_000);
    assert_eq!(older.len(), 1_000);
    assert_eq!(older.last().unwrap().open_time, held - DAY_MS);
    // The same candles as one long chart has.
    let long = latest(&venue, "TOTAL", day, 1_500).expect("candles");
    assert_eq!([older, newest].concat(), long);
    // Page after page, down to the first day of the history and no further.
    let mut oldest = held;
    loop {
        let candles = page(oldest, 1_000);
        let Some(first) = candles.first() else {
            break;
        };
        assert!(first.open_time < oldest);
        oldest = first.open_time;
    }
    assert_eq!(oldest, HISTORY_START_MS);
}

#[test]
fn a_page_the_website_has_no_readings_for_is_the_start_of_the_history() {
    // Seen on 2026-12-31: a range that ends before late December 2013 is answered with nothing,
    // though the history is held from April on.
    let rig = Rig::new();
    rig.http.on("interval=1d", &body_of(&[]));
    let total = symbol("TOTAL");
    let end = HISTORY_START_MS + 100 * DAY_MS;
    let page = venue(&rig).fetch_candles(&CandleRequest::between(
        &total,
        Timeframe::DAY_1,
        0,
        end,
        1_000,
    ));
    assert_eq!(page.expect("an empty page"), []);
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
            format!("OTHERS{NAME_SEPARATOR}Crypto Total Market Cap Excluding Top 10"),
        ]
    );
    let ids: Vec<_> = found
        .hits
        .iter()
        .map(|hit| hit.full_symbol.as_str())
        .collect();
    assert_eq!(ids, ["TOTAL", "TOTAL2", "TOTAL3", "OTHERS"]);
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
    let total2 = outcome.quotes["TOTAL2"].clone();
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
            Unit::Percent,
            Unit::Dollars,
            Unit::Percent,
        ]
    );
}

// ---- what TradingView counts ----------------------------------------------------------------

/// A listing as the website answers it, trimmed to the fields that are read: each coin's id and
/// its cap in dollars (`None` is a coin with no cap), in this order, with a rank that means
/// nothing, all updated at `updated` (`None` for a listing that says not).
fn listing_body(coins: &[(u64, Option<f64>)], updated: Option<i64>) -> String {
    let stamp = updated.map_or(String::new(), |time| {
        format!(r#","lastUpdated":"{}""#, iso8601(time))
    });
    let rows: Vec<String> = coins
        .iter()
        .enumerate()
        .map(|(rank, (id, cap))| {
            let cap = cap.map_or("null".to_owned(), |cap| cap.to_string());
            format!(
                r#"{{"id":{id},"symbol":"C{id}","cmcRank":{}{stamp},"quotes":[{{"name":"USD","price":1.0,"marketCap":{cap}{stamp}}}]}}"#,
                500 - rank
            )
        })
        .collect();
    format!(
        r#"{{"data":{{"cryptoCurrencyList":[{}],"totalCount":7752}},"status":{{"error_code":"0"}}}}"#,
        rows.join(",")
    )
}

/// What the counted coins are worth `counted` together, Bitcoin holding `bitcoin` of it: Ether a
/// tenth and Tether a tenth, 122 others the rest, then thirty smaller coins and two with no cap,
/// in an order that is nobody's ranking.
fn coins_worth(counted: f64, bitcoin: f64) -> Vec<(u64, Option<f64>)> {
    let mut coins = vec![
        (1, Some(counted * bitcoin)),
        (1027, Some(counted * 0.1)),
        (825, Some(counted * 0.1)),
    ];
    let others = 1.0 - bitcoin - 0.2;
    coins.extend((0..122).map(|index| (100 + index, Some(counted * others / 122.0))));
    coins.extend((0..30).map(|index| (500 + index, Some(1e6 + index as f64))));
    coins.extend([(900, None), (901, Some(0.0))]);
    coins.reverse();
    coins
}

/// Records the listing of `counted` made at `updated`, once.
fn serve_listing(rig: &Rig, counted: f64, bitcoin: f64, updated: i64) {
    rig.http.on(
        "cryptocurrency/listing?",
        &listing_body(&coins_worth(counted, bitcoin), Some(updated)),
    );
}

fn listing_urls(rig: &Rig) -> Vec<String> {
    rig.http
        .urls()
        .into_iter()
        .filter(|url| url.contains("cryptocurrency/listing"))
        .collect()
}

fn fetch_bare(
    rig: &Rig,
    text: &str,
    timeframe: &str,
    count: usize,
) -> Result<Vec<Kline>, ProviderError> {
    latest(
        &bare_venue(rig),
        text,
        Timeframe::parse(timeframe).unwrap(),
        count,
    )
}

/// The factors the venue has kept.
fn kept_factors(rig: &Rig) -> Option<Factors> {
    let cache: &dyn CacheStore = &*rig.cache;
    cache
        .get::<Factors>(
            composition::NAMESPACE,
            composition::FACTORS_KEY,
            Duration::ZERO,
        )
        .map(|hit| hit.value)
}

/// A reading of `total` with Bitcoin's dominance `btc` and Ether's `eth`.
fn row_of(time_ms: i64, total: f64, btc: f64, eth: f64) -> String {
    format!(
        r#"{{"timestamp":"{}","btcDominance":{btc},"ethDominance":{eth},
            "quote":[{{"totalMarketCap":{total},"altcoinMarketCap":{}}}]}}"#,
        iso8601(time_ms),
        total * (1.0 - btc / 100.0)
    )
}

/// Records the five-minute readings of `[from_ms, until_ms]` that `market` has, as the open window
/// is answered again: the readings up to `until_ms`, and nothing newer, as the history is
/// published late.
fn serve_market(rig: &Rig, from_ms: i64, until_ms: i64, market: impl Fn(i64) -> (f64, f64, f64)) {
    for window in Interval::Minutes5.windows(from_ms, until_ms) {
        let (start, _) = window.query_seconds();
        let rows: Vec<String> = (window.start_ms..window.end_ms.min(until_ms + 1))
            .step_by(300_000)
            .map(|time| {
                let (total, btc, eth) = market(time);
                row_of(time, total, btc, eth)
            })
            .collect();
        rig.http
            .on(&format!("interval=5m&timeStart={start}&"), &body_of(&rows));
    }
}

/// A market that moves two tenths of a percent in five minutes (a quick one), its Bitcoin
/// dominance, of the feed's basis, a flat 55 %.
fn moving(time_ms: i64) -> (f64, f64, f64) {
    let minutes = (time_ms - NOW) as f64 / 60_000.0;
    (1.7e12 * (1.0 + 0.002 * minutes / 5.0), 55.0, 10.0)
}

#[test]
fn a_listing_is_read_as_the_coins_what_each_is_worth_and_the_instant_it_was_made_at() {
    let at = NOW - 90_000;
    let body = listing_body(
        &[(1, Some(9e11)), (2, None), (3, Some(0.0)), (4, Some(5e10))],
        Some(at),
    );
    let listing = parse::listing(&body).unwrap();
    assert_eq!(listing.coins, [(1, 9e11), (4, 5e10)]);
    assert_eq!(listing.time_ms, Some(at));
    // A listing that does not say when has no instant of its own.
    let undated = listing_body(&[(1, Some(9e11))], None);
    assert_eq!(parse::listing(&undated).unwrap().time_ms, None);
    // The coin's own `lastUpdated` stands in for its quote's.
    let coin_only = r#"{"data":{"cryptoCurrencyList":[
        {"id":1,"lastUpdated":"2026-12-08T16:25:02.039Z","quotes":[{"name":"USD","marketCap":5}]}]}}"#;
    assert!(parse::listing(coin_only).unwrap().time_ms.is_some());
    // A coin priced only in another currency has no cap in dollars.
    let euros = r#"{"data":{"cryptoCurrencyList":[
        {"id":1,"quotes":[{"name":"EUR","marketCap":5}]},
        {"id":2,"quotes":[{"name":"USD","marketCap":7}]}]}}"#;
    assert_eq!(parse::listing(euros).unwrap().coins, [(2, 7.0)]);
    for body in [
        "",
        r#"{"data":{}}"#,
        r#"{"data":{"cryptoCurrencyList":{}}}"#,
    ] {
        let error = parse::listing(body).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{body}");
    }
    let busy = parse::listing(&error_body("500", "The system is busy")).unwrap_err();
    assert_eq!(busy.kind, ErrorKind::Transport(http::Error::Status(500)));
}

#[test]
fn the_composition_is_the_125_coins_of_the_greatest_cap_asked_unkeyed_on_the_lane() {
    let rig = Rig::new();
    // The snapshot is a minute and a half older than the time it is asked for.
    serve_listing(&rig, 1.7e12, 0.5, NOW - 90_000);
    let composition = bare_venue(&rig).composition().expect("a composition");
    // Not the 125 the listing ranks first: the thirty small coins are not counted, nor the two with
    // no cap, whatever order they come in.
    assert!(
        (composition.counted_cap - 1.7e12).abs() < 1.0,
        "{composition:?}"
    );
    assert_eq!(composition.bitcoin_cap, 1.7e12 * 0.5);
    // Its own instant, not the clock's.
    assert_eq!(composition.time_ms, NOW - 90_000);
    let sent = rig.http.sent();
    assert_eq!(sent.len(), 1, "the listing is all it asks");
    assert!(sent[0].url.contains(
        "data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD"
    ));
    assert_eq!(sent[0].pace, Some(Pace::CryptoCap));
    assert_eq!(sent[0].retry, Retry::Never);
    assert_eq!(
        sent[0].headers,
        [("Accept".to_owned(), "application/json".to_owned())]
    );
    // A listing that says no time is of the time it was asked for.
    let rig = Rig::new();
    rig.http.on(
        "cryptocurrency/listing?",
        &listing_body(&coins_worth(1e12, 0.5), None),
    );
    assert_eq!(bare_venue(&rig).composition().unwrap().time_ms, NOW);
}

/// 16:20 on the rig's clock (a mark) and what is counted at 16:24, a minute before the next
/// mark: the listing's snapshot, the history published up to the first mark and the market of
/// [`moving`].
fn snapshot_between_marks() -> (Rig, i64, i64) {
    let mark = NOW;
    let snapshot = mark + 240_000;
    // Half a minute after the snapshot is made, the history has the mark before it and not yet
    // the one after.
    let (rig, now) = rig_at(0);
    rig.clock.advance(Duration::from_secs(270));
    let now = now + 270_000;
    serve_market(&rig, now - 3 * HOUR_MS, mark, moving);
    // The market's true cap at the snapshot, of which the counted coins are 99 %.
    serve_listing(&rig, 0.99 * moving(snapshot).0, 0.5, snapshot);
    (rig, mark, snapshot)
}

#[test]
fn a_snapshot_waits_for_the_history_to_reach_its_instant_and_is_then_measured_there() {
    let (rig, mark, snapshot) = snapshot_between_marks();
    let first = fetch_bare(&rig, "TOTAL", "5m", 12).expect("candles");
    // The history has the mark before the snapshot and not the one after: nothing can be measured
    // at the instant, so the newest reading stands in, as far off as the market moved since: here
    // four minutes, 0.16 %.
    assert_eq!(kept_factors(&rig), None);
    let fallback = 0.99 * moving(snapshot).0 / moving(mark).0;
    let open = first.last().unwrap().close;
    assert!((open - 0.99 * moving(snapshot).0).abs() < 1.0);
    let before = first[first.len() - 2].close;
    assert!(
        (before - fallback * moving(mark).0).abs() < 1.0,
        "the history was made the share of the newest reading"
    );
    // Five minutes on the mark after the snapshot is published: the snapshot is measured against
    // the line between the marks either side of it, which is where the market was.
    rig.clock.advance(Duration::from_secs(300));
    let now = rig.clock.now_ms();
    serve_market(&rig, now - 3 * HOUR_MS, mark + 300_000, moving);
    let second = fetch_bare(&rig, "TOTAL", "5m", 12).expect("candles");
    let factors = kept_factors(&rig).expect("measured");
    assert_eq!(factors.time_ms, snapshot);
    assert!(
        (factors.total - 0.99).abs() < 1e-12,
        "{} is not the share at the instant",
        factors.total
    );
    // The history is now the share of the instant, at every mark.
    for candle in &second[second.len() - 3..] {
        let mark = candle.open_time + 300_000;
        if mark <= NOW + 300_000 {
            assert!(
                (candle.close - 0.99 * moving(mark).0).abs() < 1.0,
                "{} {}",
                candle.close,
                0.99 * moving(mark).0
            );
        }
    }
    // And it is kept for a venue made after, without the history asked again.
    assert_eq!(kept_factors(&rig), Some(factors));
}

#[test]
fn a_snapshot_half_way_between_marks_is_not_measured_and_the_next_near_a_mark_is() {
    let mark = NOW;
    let (rig, now) = rig_at(0);
    // Two and a half minutes after the mark: as far from both as a snapshot can be.
    let far = mark + 150_000;
    rig.clock.advance(Duration::from_secs(900));
    let now = now + 900_000;
    serve_market(&rig, now - 3 * HOUR_MS, mark + 600_000, moving);
    serve_listing(&rig, 0.99 * moving(far).0, 0.5, far);
    fetch_bare(&rig, "TOTAL", "5m", 12).expect("candles");
    assert_eq!(
        kept_factors(&rig),
        None,
        "the history has reached it and it is not measured: a market moves between two marks"
    );
    // Six minutes on a snapshot five seconds after a mark is read, and measured.
    rig.clock.advance(Duration::from_secs(360));
    let now = rig.clock.now_ms();
    let near = mark + 905_000;
    serve_market(&rig, now - 3 * HOUR_MS, mark + 1_200_000, moving);
    serve_listing(&rig, 0.985 * moving(near).0, 0.5, near);
    fetch_bare(&rig, "TOTAL", "5m", 12).expect("candles");
    let factors = kept_factors(&rig).expect("measured");
    assert_eq!(factors.time_ms, near);
    assert!((factors.total - 0.985).abs() < 1e-12, "{}", factors.total);
}

#[test]
fn every_index_of_the_history_is_the_snapshots_at_its_own_instant_and_none_steps_at_the_join() {
    // A market that does not move, so that the only step there could be is the joining's own:
    // the whole market 1.7T, Bitcoin 55 % of the feed's basis and 55.2 % of what is counted.
    let still = |_: i64| (1.7e12, 55.0, 10.0);
    let rig = Rig::new();
    let mark = NOW;
    rig.clock.advance(Duration::from_secs(900));
    let now = NOW + 900_000;
    // The snapshot at the mark itself, counted 0.99 of the market and Bitcoin 55.2 of it; asked
    // after, so it waits, and is paired with the history of the marks that come.
    serve_market(&rig, now - 3 * HOUR_MS, now - 600_000, still);
    serve_tether(&rig, now - 3 * HOUR_MS, now);
    serve_listing(&rig, 0.99 * 1.7e12, 0.552, mark + 60_000);
    fetch_bare(&rig, "TOTAL", "5m", 12).expect("the first");
    rig.clock.advance(Duration::from_secs(600));
    let now = NOW + 1_500_000;
    serve_market(&rig, now - 3 * HOUR_MS, now - 120_000, still);
    for (text, listing) in [
        ("TOTAL", 0.99 * 1.7e12_f64),
        ("TOTAL2", 0.99 * 1.7e12 * (1.0 - 0.552)),
        ("TOTAL3", 0.99 * 1.7e12 * (1.0 - 0.552 - 0.1)),
        ("BTC.D", 55.2),
        ("ETH.D", 10.0),
    ] {
        let candles = fetch_bare(&rig, text, "5m", 12).expect(text);
        let open = candles.last().unwrap();
        let closed = &candles[candles.len() - 2];
        // The history, measured at the snapshot's instant, says what the snapshot says.
        let bound = listing.abs() * 1e-9;
        assert!(
            (closed.close - listing).abs() <= bound,
            "{text}: history {} against {listing}",
            closed.close
        );
        assert!(
            (open.close - listing).abs() <= bound,
            "{text}: listing {} against {listing}",
            open.close
        );
        assert!(
            (open.close - closed.close).abs() <= bound,
            "{text}: the join steps {} to {}",
            closed.close,
            open.close
        );
    }
    // Tether's cap is its own, from its own history held across the hour: its dominance is that
    // over the counted market.
    let candles = fetch_bare(&rig, "USDT.D", "5m", 12).expect("USDT.D");
    let tether = tether_in_hour((NOW + 1_200_000) / HOUR_MS - 1);
    let closed = &candles[candles.len() - 2];
    assert!((closed.close - tether / (0.99 * 1.7e12) * 100.0).abs() < 1e-9);
}

#[test]
fn a_dominance_of_the_feeds_basis_is_made_the_listings_by_its_own_factor() {
    let still = |_: i64| (1.7e12, 55.0, 10.0);
    let rig = Rig::new();
    rig.clock.advance(Duration::from_secs(900));
    let now = NOW + 900_000;
    serve_market(&rig, now - 3 * HOUR_MS, now, still);
    serve_listing(&rig, 0.99 * 1.7e12, 0.552, NOW + 600_000);
    // The listing's Bitcoin is 55.2 % of the counted sum, the feed's dominance 55.0, of the whole
    // market's: the factors are the cap's 0.99 and Bitcoin's 55.2 / 55.0, not the dominance
    // divided by the cap's, which would be 55.56.
    fetch_bare(&rig, "BTC.D", "5m", 12).unwrap();
    let factors = kept_factors(&rig).expect("measured");
    assert!((factors.total - 0.99).abs() < 1e-12);
    assert!((factors.bitcoin - 55.2 / 55.0).abs() < 1e-9);
    assert!(
        (factors.ether - 10.0 / 10.0).abs() < 1e-9,
        "{}",
        factors.ether
    );
    let btc = fetch_bare(&rig, "BTC.D", "5m", 12).unwrap();
    assert!(
        btc.iter()
            .rev()
            .skip(1)
            .all(|candle| (candle.close - 55.2).abs() < 1e-9),
        "{:?}",
        btc.iter().map(|candle| candle.close).collect::<Vec<_>>()
    );
}

#[test]
fn the_open_candle_of_every_spacing_closes_on_the_listing_and_so_does_the_quote() {
    let (rig, mark, snapshot) = snapshot_between_marks();
    let counted = 0.99 * moving(snapshot).0;
    serve_all(&rig, NOW - 4 * 366 * DAY_MS, NOW);
    for timeframe in ["5m", "1h", "1D", "1W"] {
        let candles = fetch_bare(&rig, "TOTAL", timeframe, 3).expect(timeframe);
        let close = candles.last().unwrap().close;
        assert!((close - counted).abs() < 1.0, "{timeframe}: {close}");
    }
    // The watchlist's price is the same figure.
    let quotes = bare_venue(&rig)
        .quotes()
        .unwrap()
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CryptoCap, "TOTAL")],
        )
        .unwrap()
        .outcome;
    let total = quotes.quotes["TOTAL"].clone();
    assert!(
        (total.price - counted).abs() < 1.0,
        "{} {counted}",
        total.price
    );
    assert_eq!(total.timestamp_ms, Some(snapshot));
    let _ = mark;
    // Still one listing for the charts and the quotes.
    assert_eq!(listing_urls(&rig).len(), 1);
}

#[test]
fn the_listing_is_asked_at_most_once_in_five_minutes_whatever_is_charted() {
    let rig = Rig::new();
    let from = NOW - 40 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_all(&rig, from - 400 * DAY_MS, NOW);
    serve_listing(&rig, 6e12, 0.5, NOW - 60_000);
    let asked = |rig: &Rig| listing_urls(rig).len();
    fetch_bare(&rig, "TOTAL", "5m", 30).unwrap();
    assert_eq!(asked(&rig), 1, "a cold chart");
    // Another index, another timeframe, a quote, a minute and four minutes on: nothing more.
    fetch_bare(&rig, "ETH.D", "1h", 30).unwrap();
    rig.clock.advance(Duration::from_secs(60));
    fetch_bare(&rig, "TOTAL2", "1D", 30).unwrap();
    rig.clock.advance(Duration::from_secs(180));
    bare_venue(&rig)
        .quotes()
        .unwrap()
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CryptoCap, "BTC.D")],
        )
        .unwrap();
    assert_eq!(asked(&rig), 1, "inside five minutes");
    // Past five minutes it is read once more, by whichever asks first.
    serve_listing(&rig, 6.1e12, 0.5, NOW + 200_000);
    rig.clock.advance(Duration::from_secs(70));
    fetch_bare(&rig, "TOTAL", "1h", 30).unwrap();
    assert_eq!(asked(&rig), 2);
    fetch_bare(&rig, "TOTAL3", "5m", 30).unwrap();
    assert_eq!(asked(&rig), 2);
}

#[test]
fn a_cold_chart_asks_the_listing_besides_its_windows() {
    // Counted 2026-12-08, of 500 candles: the one request of the listing on top of the windows.
    for (text, timeframe, cold) in [("TOTAL", "5m", 2), ("TOTAL", "1h", 4), ("TOTAL", "1D", 6)] {
        let rig = Rig::new();
        let from = NOW - 502 * Timeframe::parse(timeframe).unwrap().nominal_ms();
        serve_all(&rig, from, NOW);
        serve_listing(&rig, 6e12, 0.5, NOW - 30_000);
        fetch_bare(&rig, text, timeframe, 500).expect("candles");
        assert_eq!(rig.http.urls().len(), cold, "{text} {timeframe}");
        // A refresh a minute and a half on asks no more of the listing.
        let before = listing_urls(&rig).len();
        rig.clock.advance(Duration::from_secs(90));
        serve_all(&rig, from, NOW + 90_000);
        fetch_bare(&rig, text, timeframe, 500).expect("candles");
        assert_eq!(listing_urls(&rig).len(), before, "{text} {timeframe}");
    }
}

#[test]
fn a_failed_listing_keeps_the_factors_last_measured_and_is_not_asked_again_for_five_minutes() {
    let (rig, mark, snapshot) = snapshot_between_marks();
    fetch_bare(&rig, "TOTAL", "5m", 12).unwrap();
    // The mark after the snapshot is published: it is measured.
    rig.clock.advance(Duration::from_secs(290));
    serve_market(
        &rig,
        rig.clock.now_ms() - 3 * HOUR_MS,
        mark + 300_000,
        moving,
    );
    fetch_bare(&rig, "TOTAL", "5m", 12).unwrap();
    let factors = kept_factors(&rig).expect("measured");
    assert_eq!(factors.time_ms, snapshot);
    // Eight minutes on, past the five: the website says it is busy.
    rig.clock.advance(Duration::from_secs(480));
    let now = rig.clock.now_ms();
    serve_market(&rig, now - 3 * HOUR_MS, now - 120_000, moving);
    rig.http
        .fail("cryptocurrency/listing?", http::Error::Status(500))
        .fail("cryptocurrency/listing?", http::Error::Status(500));
    let candles = fetch_bare(&rig, "TOTAL", "5m", 12).expect("the kept factors stand");
    // The history is the share of the instant measured, and the old listing's figure is older than
    // the history, so it does not close the chart.
    let newest = (now - 120_000) - (now - 120_000).rem_euclid(300_000);
    let last = candles.last().unwrap();
    assert!(
        (last.close - 0.99 * moving(newest).0).abs() < 1.0,
        "{} {}",
        last.close,
        0.99 * moving(newest).0
    );
    let asked = listing_urls(&rig).len();
    assert_eq!(
        asked, 3,
        "the first read and the two tries of the one that failed"
    );
    // A minute later, and a refresh of every chart: the website is left alone.
    rig.clock.advance(Duration::from_secs(60));
    fetch_bare(&rig, "TOTAL", "5m", 12).expect("still the kept factors");
    fetch_bare(&rig, "ETH.D", "1h", 12).expect("still the kept factors");
    assert_eq!(listing_urls(&rig).len(), asked);
    // Five minutes after the failed attempt it is tried again, and read.
    serve_listing(&rig, 6e12, 0.5, now + 300_000);
    rig.clock.advance(Duration::from_secs(300));
    fetch_bare(&rig, "TOTAL", "5m", 12).unwrap();
    assert_eq!(listing_urls(&rig).len(), asked + 1);
}

#[test]
fn with_the_five_minute_window_failing_a_cold_chart_of_days_is_estimated_from_its_own_readings() {
    // The listing is read, no factor was ever measured and the five-minute window cannot be:
    // the factors are estimated against the daily readings in hand, never taken as one.
    let rig = Rig::new();
    serve(&rig, Interval::Day1, NOW - 4 * 366 * DAY_MS, NOW);
    let counted = 0.9 * total_at(NOW);
    serve_listing(&rig, counted, 0.5, NOW - 30_000);
    // A quarter is made of daily readings, and its open candle would close on a five-minute one.
    let candles = fetch_bare(&rig, "TOTAL", "3M", 3).expect("an estimate, not an error");
    // Every closed candle is the whole market made the counted share of its newest reading, and
    // the newest figure is the listing's: no value is the whole market's own.
    let daily = NOW - NOW.rem_euclid(DAY_MS) + DAILY_AT_MS;
    let share = counted / total_at(daily);
    assert!((share - 0.9).abs() < 1e-3, "{share}");
    for candle in &candles[..candles.len() - 1] {
        assert!(candle.close < 0.95 * total_at(NOW), "{}", candle.close);
    }
    assert!((candles.last().unwrap().close - counted).abs() < 1.0);
    assert_eq!(kept_factors(&rig), None, "an estimate is not kept");
}

#[test]
fn with_no_reading_to_estimate_against_the_factors_are_an_error_and_never_one() {
    let rig = Rig::new();
    serve_listing(&rig, 1.7e12, 0.5, NOW - 30_000);
    let venue = bare_venue(&rig);
    let composition = venue.composition().expect("a composition");
    // The five-minute window is not served and there are no readings in hand.
    let error = venue.counted(&composition, &[]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::NoData);
    assert_eq!(kept_factors(&rig), None);
    // Nor is it a chart: the windows failing is the chart's error, with the listing read.
    let rig = Rig::new();
    serve_listing(&rig, 1.7e12, 0.5, NOW - 30_000);
    assert!(fetch_bare(&rig, "TOTAL", "3M", 3).is_err());
}

#[test]
fn with_no_listing_ever_read_a_failed_one_fails_the_chart_and_nothing_is_invented() {
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, NOW - 30 * 300_000, NOW);
    rig.http
        .fail("cryptocurrency/listing?", http::Error::Status(500))
        .fail("cryptocurrency/listing?", http::Error::Status(500));
    let error = fetch_bare(&rig, "TOTAL", "5m", 24).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Transport(http::Error::Status(500)));
    // Nor a listing that is not the definition (fewer than the 125 coins counted).
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, NOW - 30 * 300_000, NOW);
    rig.http.on(
        "cryptocurrency/listing?",
        &listing_body(&coins_worth(1e12, 0.5)[..100], Some(NOW)),
    );
    let error = fetch_bare(&rig, "TOTAL", "5m", 24).unwrap_err();
    assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{error:?}");
    // Quotes are the same.
    let rig = Rig::new();
    serve(&rig, Interval::Minutes5, NOW - DAY_MS - 7_200_000, NOW);
    rig.http
        .fail("cryptocurrency/listing?", http::Error::Status(500))
        .fail("cryptocurrency/listing?", http::Error::Status(500));
    let quoted = bare_venue(&rig).quotes().unwrap().fetch_quotes(
        Market::Spot,
        &[QuoteRequest::plain(DataSource::CryptoCap, "TOTAL")],
    );
    assert!(quoted.is_err());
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
        let (start, end) = window.query_seconds();
        rig.http.on(
            &format!("id=825&convertId=2781&timeStart={start}&timeEnd={end}&interval=1h"),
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
        let url = rest::coin_url(825, interval, &window);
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
    let caps = parse::coin_caps(body).unwrap();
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
    let error = parse::coin_caps(&error_body(
        "500",
        "The system is busy, please try again later!",
    ))
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Transport(http::Error::Status(500)));
    assert!(
        parse::coin_caps(&error_body("429", "Too many requests"))
            .unwrap_err()
            .is_rate_limited()
    );
    for body in ["", "<html></html>", r#"{"data":{}}"#] {
        let error = parse::coin_caps(body).unwrap_err();
        assert!(matches!(error.kind, ErrorKind::Malformed(_)), "{body}");
    }
    assert_eq!(
        parse::coin_caps(r#"{"data":{"quotes":[]},"status":{"error_code":"0"}}"#),
        Ok(Vec::<CoinCap>::new())
    );
}

#[test]
fn tethers_dominance_is_its_cap_over_the_whole_markets_held_across_the_hour() {
    let rig = Rig::new();
    let from = NOW - 100 * HOUR_MS;
    serve_all(&rig, from, NOW);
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

/// Records, for every coin but Tether that could be asked, one window's history of `cap` dollars
/// at the hour before noon; Tether's is its own ([`serve_tether`]).
fn serve_coins(rig: &Rig, cap: f64) {
    let body = format!(
        r#"{{"data":{{"quotes":[{{"quote":{{"marketCap":{cap},"timestamp":"{}"}}}}]}},"status":{{"error_code":"0"}}}}"#,
        iso8601(NOW - 2 * HOUR_MS)
    );
    // The whole market at the spacing of their points, which their shares are of.
    serve(rig, Interval::Hour1, NOW - 4 * DAY_MS, NOW);
    serve(rig, Interval::Day1, NOW - 40 * DAY_MS, NOW);
    // A reply each for more requests than the coins of a chart make.
    for _ in 0..100 {
        rig.http.on("cryptocurrency/historical?id=", &body);
    }
}

#[test]
fn others_is_the_market_without_the_biggest_coins_of_the_day() {
    let rig = Rig::new();
    let from = NOW - 20 * 300_000;
    serve(&rig, Interval::Minutes5, from, NOW);
    serve_coins(&rig, 10e9);
    let dominance = fetch(&rig, "OTHERS.D", "5m", 3).expect("candles");
    let dollars = fetch(&rig, "OTHERS", "5m", 3).expect("candles");
    // Seven of the coins of the day beside Bitcoin and Ether, each 10 bn of the market as it
    // stood at their point, are left out with Bitcoin's 60 % and Ether's 10 %.
    let at_point = total_at(NOW - 2 * HOUR_MS);
    let percent = 100.0 - 60.0 - 10.0 - 7.0 * 10e9 / at_point * 100.0;
    let last = dominance.last().unwrap();
    assert!((last.close - percent).abs() < 0.2, "{}", last.close);
    let total = total_at(NOW);
    let expected = total * last.close / 100.0;
    assert!((dollars.last().unwrap().close / expected - 1.0).abs() < 1e-9);
}

/// Tether's daily history as the website answers it: one point a day, `cap` dollars, stamped at
/// the end of its day.
fn serve_tether_days(rig: &Rig, from_ms: i64, until_ms: i64, cap: f64) {
    for window in Interval::Day1.windows(from_ms - DAY_MS, until_ms) {
        let (start, end) = window.query_seconds();
        let rows: Vec<String> = (window.start_ms / DAY_MS..until_ms / DAY_MS)
            .map(|day| {
                let close = iso8601((day + 1) * DAY_MS - 1);
                format!(
                    r#"{{"timeOpen":"{}","timeClose":"{close}","quote":{{"marketCap":{cap},"timestamp":"{close}"}}}}"#,
                    iso8601(day * DAY_MS)
                )
            })
            .collect();
        rig.http.on(
            &format!("id=825&convertId=2781&timeStart={start}&timeEnd={end}&interval=1d"),
            &body_of(&rows),
        );
    }
}

#[test]
fn the_forming_candle_and_a_quote_pair_one_global_reading_with_the_same_tether_cap() {
    // Noon: a daily chart's forming candle ends on the 12:00 reading, as the price the watchlist
    // shows is that same reading. Both pair it with the hourly cap, not the daily one.
    let rig = Rig::new();
    let from = NOW - 30 * DAY_MS;
    serve_all(&rig, from, NOW);
    serve_tether(&rig, from, NOW);
    serve_tether_days(&rig, from, NOW, 170e9);
    let chart = fetch(&rig, "USDT.D", "1D", 30).expect("candles");
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let last = chart.last().unwrap();
    assert_eq!(last.open_time, day);
    let hourly = tether_in_hour(NOW / HOUR_MS - 1) / total_at(NOW) * 100.0;
    assert!(
        (last.close - hourly).abs() < 1e-9,
        "{} {hourly}",
        last.close
    );
    let quote = venue(&rig)
        .quotes()
        .unwrap()
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::CryptoCap, "USDT.D")],
        )
        .expect("quotes")
        .outcome
        .quotes["USDT.D"]
        .clone();
    assert_eq!(quote.price, last.close);
    // The daily history was not needed for a chart this short.
    assert!(
        tether_urls(&rig)
            .iter()
            .all(|url| url.ends_with("interval=1h"))
    );
}

#[test]
fn a_reading_older_than_the_hourly_history_is_paired_with_the_daily_cap() {
    // A chart of ten months: its newest readings hold hourly caps, its oldest a daily one.
    let rig = Rig::new();
    let from = NOW - 300 * DAY_MS;
    serve_all(&rig, from, NOW);
    serve_tether(&rig, from, NOW);
    serve_tether_days(&rig, from, NOW, 170e9);
    let chart = fetch(&rig, "USDT.D", "1D", 300).expect("candles");
    assert!(
        tether_urls(&rig)
            .iter()
            .any(|url| url.ends_with("interval=1d"))
    );
    let day = NOW - NOW.rem_euclid(DAY_MS);
    let old_day = day - 200 * DAY_MS;
    let old = candle_opening(&chart, old_day);
    let expected = 170e9 / total_at(old_day + DAILY_AT_MS) * 100.0;
    assert!(
        (old.close - expected).abs() < 1e-9,
        "{} {expected}",
        old.close
    );
    let recent = chart.last().unwrap();
    let hourly = tether_in_hour(NOW / HOUR_MS - 1) / total_at(NOW) * 100.0;
    assert!((recent.close - hourly).abs() < 1e-9);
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
    serve_all(&rig, from, NOW);
    busy(&rig, "id=825&convertId=2781");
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
    let usdt = outcome.quotes["USDT.D"].clone();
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
