use super::*;
use crate::ports::fakes::Rig;
use crate::venue::candles::CandleSource;
use crate::venue::quotes::QuoteSource;
use crate::venue::search::SymbolSearch;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, VenueSymbol};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const NOON: i64 = Rig::NOON;

fn sample(time_ms: i64, value: f64) -> Sample {
    Sample { time_ms, value }
}

#[test]
fn a_candle_opens_and_closes_on_the_samples_at_its_two_ends() {
    let samples = [
        sample(NOON, 100.0),
        sample(NOON + 15 * MINUTE, 130.0),
        sample(NOON + 30 * MINUTE, 90.0),
        sample(NOON + HOUR, 110.0),
        sample(NOON + HOUR + 15 * MINUTE, 120.0),
    ];
    let candles = candles_of(&samples, Timeframe::HOUR_1);
    let ends: Vec<_> = candles
        .iter()
        .map(|c| (c.open_time, c.open, c.high, c.low, c.close))
        .collect();
    assert_eq!(
        ends,
        [
            (NOON, 100.0, 130.0, 90.0, 110.0),
            // Still forming: it closes at its newest sample.
            (NOON + HOUR, 110.0, 120.0, 110.0, 120.0),
        ]
    );
}

fn empty_pages(rig: &Rig, pages: usize) {
    for _ in 0..pages {
        rig.http.on("period=5m", "[]");
    }
}

fn binance_rows(rows: &[(i64, &str)]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|(time, value)| {
            format!(r#"{{"symbol":"BTCUSDT","sumOpenInterest":"{value}","timestamp":{time}}}"#)
        })
        .collect();
    format!("[{}]", rows.join(","))
}

#[test]
fn binance_candles_come_from_its_open_interest_history() {
    let rig = Rig::new();
    rig.http.on(
        "period=5m",
        &binance_rows(&[
            (NOON - HOUR, "100.5"),
            (NOON - 45 * MINUTE, "99"),
            (NOON, "101"),
        ]),
    );
    let venue = crate::binance::Binance::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let candles = venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::HOUR_1, 2))
        .expect("candles");
    assert_eq!(candles[0].open_time, NOON - HOUR);
    assert_eq!(
        (candles[0].open, candles[0].low, candles[0].close),
        (100.5, 99.0, 101.0)
    );
    let url = &rig.http.sent()[0].url;
    assert!(url.contains("symbol=BTCUSDT&period=5m&limit=500"), "{url}");
}

#[test]
fn bybit_reads_a_window_of_more_than_one_page() {
    let rig = Rig::new();
    let page = |first: i64, count: i64| {
        let rows: Vec<String> = (0..count)
            .map(|at| {
                format!(
                    r#"{{"openInterest":"10","singleOpenInterest":"5","timestamp":"{}"}}"#,
                    first + at * 5 * MINUTE
                )
            })
            .collect();
        format!(
            r#"{{"retCode":0,"result":{{"list":[{}]}}}}"#,
            rows.join(",")
        )
    };
    let from = NOON - 249 * 5 * MINUTE;
    let second = from + 200 * 5 * MINUTE;
    rig.http.on(&format!("startTime={from}&"), &page(from, 200));
    rig.http
        .on(&format!("startTime={second}&"), &page(second, 50));
    let venue = crate::bybit::Bybit::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Bybit, "BTCUSDT.P_OI");
    let candles = venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::MINUTE_5, 250))
        .expect("candles");
    assert_eq!(candles.len(), 250);
    assert_eq!(candles[0].close, 10.0, "both sides, as TradingView counts");
    assert!(rig.http.urls()[0].contains("intervalTime=5min"));
}

#[test]
fn a_watchlist_price_is_the_newest_count_against_a_day_before() {
    let rig = Rig::new();
    rig.http.on(
        "openInterestHist",
        &binance_rows(&[(NOON - 24 * HOUR, "200"), (NOON, "210")]),
    );
    let venue = crate::binance::Binance::new(&rig.context());
    let requests = [QuoteRequest::plain(DataSource::Binance, "BTCUSDT.P_OI")];
    let fetched = venue
        .fetch_quotes(Market::Perpetual, &requests)
        .expect("a price");
    let quote = &fetched.outcome.quotes["BTCUSDT.P_OI"];
    assert_eq!(
        (quote.price, quote.previous_day_price),
        (210.0, Some(200.0))
    );
    // No ticker was asked for: the history and the current reading of the one series.
    assert_eq!(rig.http.sent().len(), 2);
}

#[test]
fn a_query_ending_in_oi_finds_the_perpetuals_series() {
    let rig = Rig::new();
    let listed = r#"{"symbols":[{"symbol":"BTCUSDT","baseAsset":"BTC","quoteAsset":"USDT",
        "status":"TRADING","contractType":"PERPETUAL","filters":[]}]}"#;
    rig.http.on("api.binance.com", listed);
    rig.http.on("fapi.binance.com", listed);
    let venue = crate::binance::Binance::new(&rig.context());
    for query in ["btc_oi", "BTCUSDT.P_OI"] {
        let found = venue.search_tickers(query).expect(query);
        let symbols: Vec<_> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        assert_eq!(symbols, ["BTCUSDT.P_OI"], "{query}");
    }
}

#[test]
fn recent_candles_are_made_from_the_finest_samples_and_older_ones_from_coarser() {
    let rig = Rig::new();
    let now = rig.context().clock.now_ms();
    let today = now - now.rem_euclid(24 * HOUR);
    let fine_from = today - FINE_MS;
    rig.http
        .on("period=4h", &binance_rows(&[(fine_from - 24 * HOUR, "90")]));
    rig.http.on(
        "period=5m",
        &binance_rows(&[(today, "100"), (today + 5 * MINUTE, "140")]),
    );
    // The other pages of the month.
    empty_pages(&rig, 20);
    let venue = crate::binance::Binance::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let candles = venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 40))
        .expect("candles");
    assert_eq!(candles[0].close, 90.0);
    let last = candles.last().expect("today's");
    assert_eq!((last.open, last.high, last.close), (100.0, 140.0, 140.0));
}

#[test]
fn the_current_reading_moves_the_forming_candle_and_leaves_its_wick() {
    let rig = Rig::new();
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let request = CandleRequest::latest(&symbol, Timeframe::MINUTE_5, 1);
    let history = binance_rows(&[(NOON, "100")]);
    let reading = |time: i64, value: &str| {
        format!(r#"{{"openInterest":"{value}","symbol":"BTCUSDT","time":{time}}}"#)
    };
    rig.http.on("openInterestHist", &history);
    rig.http
        .on("fapi/v1/openInterest", &reading(NOON + MINUTE, "130"));
    let venue = crate::binance::Binance::new(&rig.context());
    let at = |venue: &crate::binance::Binance, now: i64| {
        let candle = candles(venue, now, &request).expect("candles").remove(0);
        (candle.open, candle.high, candle.close)
    };
    assert_eq!(at(&venue, NOON + MINUTE), (100.0, 130.0, 130.0));
    rig.http
        .on("fapi/v1/openInterest", &reading(NOON + 2 * MINUTE, "110"));
    assert_eq!(at(&venue, NOON + 2 * MINUTE), (100.0, 130.0, 110.0));
    // However many readings, one row holds what those five minutes reached.
    let series = seen_series(&kept_series(DataSource::Binance, "BTCUSDT.P_OI"));
    let rows = venue
        .archive()
        .candles(&series, 0, NOON + HOUR, usize::MAX)
        .expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].open, rows[0].high, rows[0].low),
        (130.0, 130.0, 110.0)
    );
    // A new run keeps the wick.
    rig.http.on("openInterestHist", &history);
    let relaunched = crate::binance::Binance::new(&rig.context());
    assert_eq!(at(&relaunched, NOON + 3 * MINUTE).1, 130.0);
}

#[test]
fn a_reading_seen_while_a_candle_formed_stays_in_it() {
    let cache = SampleCache::default();
    let asked = std::cell::RefCell::new(Vec::new());
    let read = |now: i64| {
        cache
            .read(
                "BTCUSDT.P",
                Timeframe::MINUTE_5,
                (NOON, now),
                now,
                |from, to| {
                    asked.borrow_mut().push((from, to));
                    Ok(if from <= NOON {
                        vec![sample(NOON, 1.0), sample(NOON + 5 * MINUTE, 9.0)]
                    } else {
                        vec![sample(NOON + 10 * MINUTE, 2.0)]
                    })
                },
            )
            .expect("samples")
    };
    assert_eq!(read(NOON + 6 * MINUTE).len(), 2);
    // No new sample is due: nothing is asked.
    assert_eq!(read(NOON + 9 * MINUTE).len(), 2);
    let later = read(NOON + 11 * MINUTE);
    assert_eq!(later[1].value, 9.0);
    assert_eq!(later.len(), 3);
    assert_eq!(
        *asked.borrow(),
        [
            (NOON, NOON + 6 * MINUTE),
            (NOON + 5 * MINUTE + 1, NOON + 11 * MINUTE)
        ]
    );
}

#[test]
fn a_contract_bybit_does_not_list_is_that_rows_refusal_alone() {
    let rig = Rig::new();
    // Both pages of the day's history, asked side by side, are refused alike.
    for _ in 0..2 {
        rig.http.on(
            "open-interest",
            r#"{"retCode":10001,"retMsg":"params error: Symbol Is Invalid","result":{}}"#,
        );
    }
    let venue = crate::bybit::Bybit::new(&rig.context());
    let requests = [QuoteRequest::plain(DataSource::Bybit, "NOPEUSDT.P_OI")];
    let outcome = quotes(&venue, NOON, &requests);
    assert!(outcome.rejected.contains("NOPEUSDT.P_OI"));
    assert!(outcome.failed.is_empty());
}

#[test]
fn a_contract_binance_answers_with_nothing_is_refused() {
    let rig = Rig::new();
    rig.http.on("openInterestHist", "[]");
    let venue = crate::binance::Binance::new(&rig.context());
    let requests = [QuoteRequest::plain(DataSource::Binance, "NOPEUSDT.P_OI")];
    let outcome = venue
        .fetch_quotes(Market::Perpetual, &requests)
        .expect("a round")
        .outcome;
    assert!(outcome.rejected.contains("NOPEUSDT.P_OI") && outcome.complete);
}

#[test]
fn the_newest_samples_are_read_right_after_an_older_span() {
    let cache = SampleCache::default();
    let read = |span: (i64, i64)| {
        cache
            .read("BTCUSDT.P", Timeframe::MINUTE_5, span, NOON, |from, _| {
                Ok(vec![sample(from, 1.0)])
            })
            .expect("samples")
    };
    read((NOON - 2 * HOUR, NOON - HOUR));
    assert_eq!(read((NOON - 2 * HOUR, NOON)).len(), 2);
}

#[test]
fn a_candle_keeps_after_a_relaunch_what_was_seen_while_it_formed() {
    let rig = Rig::new();
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let request = CandleRequest::latest(&symbol, Timeframe::HOUR_1, 100);
    // A peak only the finest samples saw.
    rig.http.on(
        "period=5m",
        &binance_rows(&[(NOON - HOUR, "100"), (NOON - 55 * MINUTE, "130")]),
    );
    empty_pages(&rig, 2);
    let seen = candles(
        &crate::binance::Binance::new(&rig.context()),
        NOON,
        &request,
    )
    .expect("candles");
    assert_eq!(seen[0].high, 130.0);
    // Days later, in a new run, the venue no longer has the peak.
    empty_pages(&rig, 2);
    rig.http
        .on("period=5m", &binance_rows(&[(NOON - HOUR, "100")]));
    let relaunched = candles(
        &crate::binance::Binance::new(&rig.context()),
        NOON + 2 * 86_400_000,
        &request,
    )
    .expect("candles");
    assert_eq!(relaunched[0].high, 130.0);
}

/// A day's file as Binance publishes it: zipped, its rows in no order and some twice.
fn day_file(date: &str, rows: &[(&str, f64)]) -> (Vec<u8>, Vec<u8>) {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let mut text = "create_time,symbol,sum_open_interest,sum_open_interest_value,x\n".to_owned();
    for (clock, value) in rows {
        text.push_str(&format!("{date} {clock},BTCUSDT,{value}.0000,1,2\n"));
    }
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    writer
        .start_file("day.csv", zip::write::SimpleFileOptions::default())
        .expect("entry");
    writer.write_all(text.as_bytes()).expect("written");
    let packed = writer.finish().expect("zipped").into_inner();
    let digest: String = Sha256::digest(&packed)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let checksum = format!("{digest}  day.zip\n").into_bytes();
    (packed, checksum)
}

/// 2026-10-01, long before the thirty days the API keeps at the rig's noon.
fn old_day() -> i64 {
    degenview_market_core::calendar::days_from_civil(2026, 10, 1) * 24 * HOUR
}

fn old_candle(rig: &Rig) -> Vec<Kline> {
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let day = old_day();
    let request = CandleRequest::between(&symbol, Timeframe::DAY_1, day, day + 24 * HOUR, 10);
    crate::binance::Binance::new(&rig.context())
        .fetch_candles(&request)
        .expect("candles")
}

#[test]
fn a_day_older_than_the_api_keeps_is_read_from_its_file_once() {
    let rig = Rig::new();
    let (packed, checksum) = day_file(
        "2026-10-01",
        &[
            ("12:00:00", 150.0),
            ("00:00:00", 100.0),
            ("06:05:00", 90.0),
            ("06:10:00", 95.0),
            ("00:00:00", 100.0),
            ("23:55:00", 120.0),
        ],
    );
    rig.http.file("BTCUSDT-metrics-2026-10-01.zip", packed);
    rig.http
        .file("BTCUSDT-metrics-2026-10-01.zip.CHECKSUM", checksum);
    let candle = old_candle(&rig).remove(0);
    assert_eq!(
        (
            candle.open_time,
            candle.open,
            candle.high,
            candle.low,
            candle.close
        ),
        (old_day(), 100.0, 150.0, 90.0, 120.0)
    );
    let zips = |rig: &Rig| {
        let name = "2026-10-01.zip";
        rig.http
            .urls()
            .iter()
            .filter(|url| url.ends_with(name))
            .count()
    };
    assert_eq!(zips(&rig), 1);
    // A new run draws it from the archive.
    assert_eq!(old_candle(&rig).remove(0).high, 150.0);
    assert_eq!(zips(&rig), 1);
}

#[test]
fn a_file_is_kept_by_the_hour_which_is_too_coarse_for_shorter_candles() {
    let rig = Rig::new();
    let (packed, checksum) = day_file(
        "2026-10-01",
        &[
            ("06:00:00", 100.0),
            ("06:05:00", 90.0),
            ("06:10:00", 130.0),
            ("06:15:00", 110.0),
            ("07:00:00", 120.0),
        ],
    );
    rig.http.file("BTCUSDT-metrics-2026-10-01.zip", packed);
    rig.http
        .file("BTCUSDT-metrics-2026-10-01.zip.CHECKSUM", checksum);
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let day = old_day();
    let page = |length| {
        let request = CandleRequest::between(&symbol, length, day, day + 24 * HOUR, 500);
        crate::binance::Binance::new(&rig.context())
            .fetch_candles(&request)
            .expect("candles")
    };
    assert!(page(Timeframe::MINUTE_5).is_empty());
    assert!(rig.http.urls().iter().all(|url| !url.ends_with(".zip")));
    let candle = page(Timeframe::HOUR_1).remove(0);
    // It closes on the reading that opens the next hour.
    assert_eq!(
        (candle.open, candle.high, candle.low, candle.close),
        (100.0, 130.0, 90.0, 120.0)
    );
    let hours = rig.context().archive.candles(
        &crate::ports::archive::Series {
            source: DataSource::Binance,
            symbol: "BTCUSDT.P_OI#files".to_owned(),
            length: Timeframe::HOUR_1,
        },
        day,
        day + 24 * HOUR,
        usize::MAX,
    );
    assert_eq!(hours.expect("kept").len(), 2);
}

#[test]
fn a_file_that_fails_its_checksum_is_not_drawn_and_is_asked_again() {
    let rig = Rig::new();
    let (packed, _) = day_file("2026-10-01", &[("00:00:00", 100.0)]);
    rig.http.file("BTCUSDT-metrics-2026-10-01.zip", packed);
    rig.http.file(
        "BTCUSDT-metrics-2026-10-01.zip.CHECKSUM",
        b"00  day.zip\n".to_vec(),
    );
    let venue = crate::binance::Binance::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let day = old_day();
    let request = CandleRequest::between(&symbol, Timeframe::DAY_1, day, day + 24 * HOUR, 10);
    // Nothing to draw: the page failed, and asking again asks the host again.
    assert!(venue.fetch_candles(&request).is_err());
    assert!(venue.fetch_candles(&request).is_err());
    let asked = rig.http.urls();
    let zips = asked.iter().filter(|url| url.ends_with("2026-10-01.zip"));
    assert_eq!(zips.count(), 2);
}

#[test]
fn opening_a_chart_reads_no_file_and_shows_no_part_of_a_day() {
    let rig = Rig::new();
    let now = rig.context().clock.now_ms();
    let today = now - now.rem_euclid(24 * HOUR);
    // The API's history starts in the middle of a day, thirty days back.
    let edge = today - 30 * 24 * HOUR + 13 * HOUR;
    rig.http.on("period=4h", &binance_rows(&[(edge, "90")]));
    rig.http.on("period=5m", &binance_rows(&[(today, "100")]));
    empty_pages(&rig, 20);
    let venue = crate::binance::Binance::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let candles = venue
        .fetch_candles(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 500))
        .expect("candles");
    assert_eq!(candles[0].open_time, today);
    assert!(rig.http.urls().iter().all(|url| !url.ends_with(".zip")));
}

/// A file for each of the `days` from `first`, each with one row of `100 +` its place.
fn day_files(rig: &Rig, first: i64, days: i64) {
    for place in 0..days {
        let day = first / (24 * HOUR) + place;
        let (year, month, date) = degenview_market_core::calendar::civil_from_days(day);
        let date = format!("{year:04}-{month:02}-{date:02}");
        let (packed, checksum) = day_file(&date, &[("00:00:00", 100.0 + place as f64)]);
        let name = format!("BTCUSDT-metrics-{date}.zip");
        rig.http.file(&format!("{name}.CHECKSUM"), checksum);
        rig.http.file(&name, packed);
    }
}

#[test]
fn a_candle_longer_than_the_api_keeps_opens_with_its_first_day() {
    let rig = Rig::new();
    let now = rig.context().clock.now_ms();
    let quarter = Timeframe::parse("3M").expect("length");
    let opens = degenview_market_core::market::bucket::bucket_start_ms(quarter, now);
    let kept = now - 30 * 24 * HOUR;
    assert!(
        opens < kept - 24 * HOUR,
        "the quarter is older than the API"
    );
    day_files(&rig, opens, (kept - opens) / (24 * HOUR) + 1);
    rig.http.on("period=4h", &binance_rows(&[]));
    rig.http.on(
        "period=5m",
        &binance_rows(&[(now - now.rem_euclid(24 * HOUR), "500")]),
    );
    empty_pages(&rig, 40);
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let candles = crate::binance::Binance::new(&rig.context())
        .fetch_candles(&CandleRequest::latest(&symbol, quarter, 500))
        .expect("candles");
    let candle = candles.last().expect("the quarter");
    assert_eq!((candle.open_time, candle.open), (opens, 100.0));
}

#[test]
fn the_week_a_contract_was_listed_in_is_drawn() {
    let rig = Rig::new();
    day_files(&rig, old_day(), 4);
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let week = Timeframe::parse("1W").expect("length");
    let request = CandleRequest::between(&symbol, week, 0, old_day() + 4 * 24 * HOUR, 10);
    let candles = crate::binance::Binance::new(&rig.context())
        .fetch_candles(&request)
        .expect("candles");
    assert_eq!(candles.first().expect("the first week").open, 100.0);
}

/// Serves `samples` (ascending) as the daily files that hold them.
fn files_of(rig: &Rig, samples: &[Sample]) {
    for day in samples.chunk_by(|a, b| a.time_ms / (24 * HOUR) == b.time_ms / (24 * HOUR)) {
        let (year, month, date) =
            degenview_market_core::calendar::civil_from_days(day[0].time_ms / (24 * HOUR));
        let date = format!("{year:04}-{month:02}-{date:02}");
        let rows: Vec<(String, f64)> = day
            .iter()
            .map(|row| {
                let minutes = row.time_ms % (24 * HOUR) / MINUTE;
                let clock = format!("{:02}:{:02}:00", minutes / 60, minutes % 60);
                (clock, row.value)
            })
            .collect();
        let rows: Vec<(&str, f64)> = rows.iter().map(|(c, v)| (c.as_str(), *v)).collect();
        let (packed, checksum) = day_file(&date, &rows);
        let name = format!("BTCUSDT-metrics-{date}.zip");
        rig.http.file(&format!("{name}.CHECKSUM"), checksum);
        rig.http.file(&name, packed);
    }
}

#[test]
fn an_hour_closes_on_its_last_reading_beside_readings_kept_from_an_earlier_run() {
    let rig = Rig::new();
    let six = old_day() + 6 * HOUR;
    files_of(
        &rig,
        &[sample(six, 100.0), sample(six + 55 * MINUTE, 200.0)],
    );
    // A run that was closed early in the hour kept its first readings.
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let venue = crate::binance::Binance::new(&rig.context());
    keep(
        &venue,
        &kept_series(DataSource::Binance, symbol.as_str()),
        &[sample(six, 100.0), sample(six + 5 * MINUTE, 101.0)],
    );
    let request = CandleRequest::between(&symbol, Timeframe::HOUR_1, six, six + HOUR, 10);
    let candle = venue.fetch_candles(&request).expect("candles").remove(0);
    assert_eq!(candle.close, 200.0);
}

#[test]
fn hours_kept_from_files_draw_what_their_five_minute_rows_would() {
    let rig = Rig::new();
    // Ten weeks of uneven readings, with single rows, parts of hours and whole hours missing.
    let mut state = 7_u64;
    let mut random = move |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % below
    };
    let first = old_day() - 60 * 24 * HOUR;
    let mut samples = Vec::new();
    let mut time = first;
    while time < old_day() + 10 * 24 * HOUR {
        match random(200) {
            0 => time += (1 + random(30) as i64) * HOUR,
            1..10 => time += (1 + random(11) as i64) * 5 * MINUTE,
            _ => {}
        }
        samples.push(sample(time, 100.0 + random(1_000) as f64));
        time += 5 * MINUTE;
    }
    files_of(&rig, &samples);
    let end = time - time % (24 * HOUR);
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    for length in [
        "1h", "2h", "3h", "4h", "6h", "8h", "12h", "1D", "2D", "3D", "1W", "1M",
    ] {
        let length = Timeframe::parse(length).expect("length");
        let plan = crate::candles::market_plan(&symbol, length).expect("plan");
        let drawn = plan.shape(candles_of(&samples, plan.base()), 100_000, 100_000);
        // Page back as a chart does, a few candles at a time.
        let mut paged: Vec<Kline> = Vec::new();
        let mut before = end;
        loop {
            let request = CandleRequest::between(&symbol, length, 0, before, 37);
            let mut page = crate::binance::Binance::new(&rig.context())
                .fetch_candles(&request)
                .expect("page");
            let Some(oldest) = page.first().map(|candle| candle.open_time) else {
                break;
            };
            assert!(oldest < before, "{length:?} pages back");
            before = oldest;
            page.append(&mut paged);
            paged = page;
        }
        let ends = |candles: &[Kline]| -> Vec<_> {
            candles
                .iter()
                // A candle still running at `end` has not closed.
                .filter(|c| c.close_time < end)
                .map(|c| (c.open_time, c.open, c.high, c.low, c.close))
                .collect()
        };
        let (got, want) = (ends(&paged), ends(&drawn));
        let differs = got.iter().zip(&want).find(|(a, b)| a != b);
        assert_eq!(differs, None, "{length:?}");
        assert_eq!(got.len(), want.len(), "{length:?}");
    }
}

/// An archive on a full disk: it reads what it has and takes nothing more.
struct Full(std::sync::Arc<dyn CandleArchive>);

impl CandleArchive for Full {
    fn candles(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, crate::ports::archive::Error> {
        self.0.candles(series, start_ms, end_ms, max)
    }
    fn store(
        &self,
        _: &Series,
        _: &[Kline],
        _: Option<crate::ports::archive::Coverage>,
    ) -> Result<(), crate::ports::archive::Error> {
        Err(crate::ports::archive::Error("disk full".to_owned()))
    }
    fn merge(
        &self,
        _: &Series,
        _: i64,
        _: &mut crate::ports::archive::Merge<'_>,
    ) -> Result<(), crate::ports::archive::Error> {
        Err(crate::ports::archive::Error("disk full".to_owned()))
    }
    fn coverage(
        &self,
        series: &Series,
    ) -> Result<Option<crate::ports::archive::Coverage>, crate::ports::archive::Error> {
        self.0.coverage(series)
    }
}

#[test]
fn older_candles_draw_in_full_where_nothing_can_be_kept() {
    let rig = Rig::new();
    day_files(&rig, old_day(), 40);
    let mut context = rig.context();
    context.archive = std::sync::Arc::new(Full(context.archive.clone()));
    let symbol = VenueSymbol::new(DataSource::Binance, "BTCUSDT.P_OI");
    let request = CandleRequest::between(
        &symbol,
        Timeframe::DAY_1,
        0,
        old_day() + 10 * 24 * HOUR,
        100,
    );
    let candles = crate::binance::Binance::new(&context)
        .fetch_candles(&request)
        .expect("candles");
    assert_eq!(candles.len(), 10);
}
