//! Open interest older than Binance's API keeps: its public files, one a day for each contract
//! since it was listed (BTCUSDT's from September 2020), a row every five minutes. A day is read
//! once: the range of each of its hours and the fact that it was read stay in the candle archive,
//! a twelfth of the rows, which is all that a candle of an hour or longer is made of. A file takes
//! some 0.4 s to arrive, so they are read only as a chart pages back, or for a candle longer than
//! the API keeps.

use super::Binance;
use crate::error::ProviderError;
use crate::open_interest::Sample;
use crate::ports::archive::Series;
use crate::ports::http::{Error as HttpError, Request};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::{DataSource, Kline, Listing, Timeframe};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

const FILES_URL: &str = "https://data.binance.vision/data/futures/um/daily/metrics";
const DAY_MS: i64 = 86_400_000;
/// The first day Binance has a file of, for any contract.
const FIRST_DAY_MS: i64 = 1_598_918_400_000;
/// This many days in a row without a file, counted back from the newest asked for, are the end of
/// the contract's history: it was not listed yet.
const MISSING_IN_A_ROW: usize = 16;
/// A file that is not there this long after its day will not come.
const PUBLISHED_WITHIN_MS: i64 = 4 * DAY_MS;
const PARALLEL: usize = 32;
/// A day's file is some 12 KB packed and 36 KB unpacked.
const MOST_BYTES: u64 = 1_000_000;

/// The samples of `perpetual` in the files from `from_ms` to `to_ms`, both included, newest days
/// read first. A day that cannot be read fails the whole answer, so that no history has a hole;
/// the days that were read stay read.
pub(super) fn samples(
    venue: &Binance,
    perpetual: &str,
    (from_ms, to_ms): (i64, i64),
) -> Result<Vec<Sample>, ProviderError> {
    let series = |name: &str, length| Series {
        source: DataSource::Binance,
        symbol: format!("{perpetual}_OI#{name}"),
        length,
    };
    let (rows, days) = (
        series("files", Timeframe::HOUR_1),
        series("days", Timeframe::DAY_1),
    );
    let day_of = |ms: i64| ms - ms.rem_euclid(DAY_MS);
    let now_ms = venue.clock.now_ms();
    let first = day_of(from_ms.max(FIRST_DAY_MS));
    let last = day_of(to_ms).min(day_of(now_ms) - DAY_MS);
    if first > last {
        return Ok(Vec::new());
    }
    // How many rows each day read before had: none for one Binance has no file of.
    let mut read: HashMap<i64, f64> = venue
        .archive
        .candles(&days, first, last + 1, usize::MAX)
        .unwrap_or_default()
        .into_iter()
        .map(|day| (day.open_time, day.close))
        .collect();
    let newest_first: Vec<i64> = (0..=(last - first) / DAY_MS)
        .map(|back| last - back * DAY_MS)
        .collect();
    let mut missing = 0;
    // The hours this answer read itself, for an archive that cannot keep them (a full disk).
    let mut fetched_hours = Vec::new();
    let inherit = &venue.http.inherit();
    'days: for batch in newest_first.chunks(PARALLEL) {
        let fetched: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .filter(|day| !read.contains_key(day))
                .map(|&day| {
                    let handle = scope.spawn(move || {
                        inherit();
                        fetch(venue, perpetual, day)
                    });
                    (day, handle)
                })
                .collect();
            handles
                .into_iter()
                .map(|(day, handle)| {
                    let listing = Listing::BINANCE_PERPETUAL;
                    let outcome = handle
                        .join()
                        .unwrap_or_else(|_| Err(ProviderError::interrupted(listing)));
                    (day, outcome)
                })
                .collect()
        });
        let mut failure = None;
        for (day, outcome) in fetched {
            let samples = match outcome {
                Ok(samples) => samples,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            // What cannot be kept is read again the next time.
            if !samples.is_empty() || now_ms - day > PUBLISHED_WITHIN_MS {
                let _ = store(venue, &rows, &days, day, &samples);
            }
            read.insert(day, samples.len() as f64);
            fetched_hours.extend(hours(&samples));
        }
        if let Some(failure) = failure {
            return Err(failure);
        }
        for &day in batch {
            if read.get(&day).is_some_and(|&rows| rows > 0.0) {
                missing = 0;
            } else if now_ms - day > PUBLISHED_WITHIN_MS {
                missing += 1;
                if missing >= MISSING_IN_A_ROW {
                    break 'days;
                }
            }
        }
    }
    let kept = venue
        .archive
        .candles(&rows, from_ms, to_ms + 1, usize::MAX)
        .unwrap_or_default();
    let fetched_hours = fetched_hours
        .into_iter()
        .filter(|hour| (from_ms..=to_ms).contains(&hour.open_time));
    let by_time: BTreeMap<i64, Kline> = kept
        .into_iter()
        .chain(fetched_hours)
        .map(|hour| (hour.open_time, hour))
        .collect();
    Ok(by_time.values().flat_map(readings).collect())
}

/// Each hour of `samples` (ascending) as a candle that opens at its first reading.
fn hours(samples: &[Sample]) -> Vec<Kline> {
    let step = Timeframe::HOUR_1.nominal_ms();
    samples
        .chunk_by(|a, b| a.time_ms.div_euclid(step) == b.time_ms.div_euclid(step))
        .filter_map(|hour| {
            let (first, last) = (hour.first()?, hour.last()?);
            let values = || hour.iter().map(|sample| sample.value);
            Some(Kline {
                open_time: first.time_ms,
                close_time: last.time_ms,
                open: first.value,
                high: values().fold(first.value, f64::max),
                low: values().fold(first.value, f64::min),
                close: last.value,
                volume: 0.0,
            })
        })
        .collect()
}

/// The readings a kept hour stands for, each at a time that keeps them in order among those read
/// elsewhere: its open and close where they were taken, its range right after the open.
fn readings(hour: &Kline) -> impl Iterator<Item = Sample> + use<> {
    let at = |time_ms, value| Sample { time_ms, value };
    let opened = hour.open_time;
    [
        at(opened, hour.open),
        at(opened + 1, hour.low),
        at(opened + 2, hour.high),
        at(hour.close_time.max(opened + 3), hour.close),
    ]
    .into_iter()
}

/// Keeps a day's hours, and then that the day was read, with how many rows it had.
fn store(
    venue: &Binance,
    rows: &Series,
    days: &Series,
    day: i64,
    samples: &[Sample],
) -> Result<(), crate::ports::archive::Error> {
    venue.archive.store(rows, &hours(samples), None)?;
    let count = samples.len() as f64;
    let read = Kline {
        open_time: day,
        close_time: day + DAY_MS - 1,
        open: count,
        high: count,
        low: count,
        close: count,
        volume: 0.0,
    };
    venue.archive.store(days, &[read], None)
}

/// The rows of `day`'s file, checked against the checksum beside it; none where there is no file.
fn fetch(venue: &Binance, perpetual: &str, day: i64) -> Result<Vec<Sample>, ProviderError> {
    let listing = Listing::BINANCE_PERPETUAL;
    let pair = crate::url::encode_component(perpetual.trim_end_matches(".P"));
    let (year, month, date) = civil_from_days(day / DAY_MS);
    let url = format!("{FILES_URL}/{pair}/{pair}-metrics-{year:04}-{month:02}-{date:02}.zip");
    let get = |url: &str| {
        venue
            .http
            .get_bytes(&Request::get(url).max_body_bytes(MOST_BYTES))
    };
    let packed = match get(&url) {
        Ok(packed) => packed,
        Err(HttpError::Status(404)) => return Ok(Vec::new()),
        Err(error) => return Err(ProviderError::http_with(listing, &[], error)),
    };
    let checksum = get(&format!("{url}.CHECKSUM"))
        .map_err(|error| ProviderError::http_with(listing, &[], error))?;
    let malformed = |detail: &str| ProviderError::malformed(listing, detail);
    let digest: String = Sha256::digest(&packed)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if !checksum.starts_with(digest.as_bytes()) {
        return Err(malformed("the open interest file fails its checksum"));
    }
    parse(&unpack(&packed).ok_or_else(|| malformed("not an open interest file"))?)
        .ok_or_else(|| malformed("invalid open interest file row"))
}

fn unpack(packed: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(packed)).ok()?;
    let mut text = String::new();
    archive
        .by_index(0)
        .ok()?
        .take(MOST_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// `create_time,symbol,sum_open_interest,…`, the rows in no order and some twice.
fn parse(text: &str) -> Option<Vec<Sample>> {
    let mut lines = text.lines();
    if !lines
        .next()?
        .starts_with("create_time,symbol,sum_open_interest,")
    {
        return None;
    }
    let mut samples = lines
        .map(|line| {
            let mut fields = line.split(',');
            let time_ms = time_of(fields.next()?)?;
            let value: f64 = fields.nth(1)?.parse().ok()?;
            Some(Sample { time_ms, value })
        })
        .collect::<Option<Vec<_>>>()?;
    // A row without a count is left out.
    samples.retain(|sample| sample.value > 0.0);
    samples.sort_by_key(|sample| sample.time_ms);
    samples.dedup_by_key(|sample| sample.time_ms);
    Some(samples)
}

/// `2026-12-24 02:45:00`, in UTC.
fn time_of(written: &str) -> Option<i64> {
    let (date, clock) = written.split_once(' ')?;
    let mut date = date.split('-').map(str::parse::<i64>);
    let mut clock = clock.split(':').map(str::parse::<i64>);
    let days = days_from_civil(date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let seconds = clock.next()?.ok()? * 3_600 + clock.next()?.ok()? * 60 + clock.next()?.ok()?;
    Some(days * DAY_MS + seconds * 1_000)
}

/// Of each `period` of `samples` (ascending), the first, the lowest, the highest and the last: all
/// that a candle of that length or longer is made of.
pub(super) fn thinned(samples: Vec<Sample>, period: Timeframe) -> Vec<Sample> {
    let step = period.nominal_ms();
    let bucket = |sample: &Sample| sample.time_ms.div_euclid(step);
    let mut kept = Vec::new();
    for group in samples.chunk_by(|a, b| bucket(a) == bucket(b)) {
        let by_value = |a: &&Sample, b: &&Sample| a.value.total_cmp(&b.value);
        let mut picked: Vec<Sample> = [
            group.first(),
            group.iter().min_by(by_value),
            group.iter().max_by(by_value),
            group.last(),
        ]
        .into_iter()
        .flatten()
        .copied()
        .collect();
        picked.sort_by_key(|sample| sample.time_ms);
        picked.dedup_by_key(|sample| sample.time_ms);
        kept.extend(picked);
    }
    kept
}
