//! The readings of each window (and single coins' caps, for the indices made of them), kept on disk through the
//! `CacheStore` port (so Settings ▸ Storage clears them).
//!
//! A window that is over is kept for good; the one still filling is asked again after a while; and
//! when a request fails the kept readings are used however old, so an outage or a "system is busy"
//! costs a chart nothing it already had. An answer with holes ([`Interval::holed`],
//! [`Interval::coin_holed`]) is never kept for good: it is asked again, and its points are added
//! to the kept ones ([`merged`]).

use super::interval::{Interval, Window};
use crate::error::ProviderError;
use crate::ports::cache::CacheStore;
use degenview_market_core::market::crypto_cap::{CoinCap, Reading, TETHER_ID};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Bitcoin's share of the whole market, in percent, has never been near this low: below it the
/// website did not have the figure. It states zero there (daily and hourly readings of 2019 and
/// 2020), and once 0.0011 (2025-11-01 21:00).
const LEAST_BITCOIN_SHARE: f64 = 1.0;

/// The readings of every window, oldest first. `fetch` asks the network for one window.
///
/// A reading without Bitcoin's share would make `TOTAL2` the whole market and `OTHERS.D` 76 %. It
/// is left out here, so from windows already kept as well.
pub(super) fn readings(
    cache: &dyn CacheStore,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<Reading>, ProviderError>,
) -> Result<Vec<Reading>, ProviderError> {
    let mut readings = kept(
        cache,
        namespace(interval),
        "",
        interval,
        windows,
        now_ms,
        fetch,
    )?;
    readings.retain(|reading| reading.btc_dominance >= LEAST_BITCOIN_SHARE);
    Ok(readings)
}

/// One coin's market caps of every window, oldest first, kept as the readings are, apart from them.
pub(super) fn coin_caps(
    cache: &dyn CacheStore,
    id: u64,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<CoinCap>, ProviderError>,
) -> Result<Vec<CoinCap>, ProviderError> {
    // Tether's were kept before any other coin's and keep their place.
    let coin = if id == TETHER_ID {
        String::new()
    } else {
        format!("{id}:")
    };
    kept(
        cache,
        coin_namespace(id, interval),
        &coin,
        interval,
        windows,
        now_ms,
        fetch,
    )
}

/// What a window holds, and whether an answer of it lacks steps it should have.
pub(super) trait Point: Sized {
    fn time_ms(&self) -> i64;
    fn holed(interval: Interval, points: &[Self]) -> bool;
}

impl Point for Reading {
    fn time_ms(&self) -> i64 {
        self.time_ms
    }

    fn holed(interval: Interval, readings: &[Self]) -> bool {
        interval.holed(readings.iter().map(|reading| reading.time_ms))
    }
}

impl Point for CoinCap {
    fn time_ms(&self) -> i64 {
        self.time_ms
    }

    fn holed(interval: Interval, caps: &[Self]) -> bool {
        interval.coin_holed(caps.iter().map(|cap| cap.time_ms))
    }
}

/// The points of both answers of one window, oldest first, `newer`'s where both have a time. Holed
/// answers lack different steps, and a count does not say which lacks fewer: the website thins a
/// coin's history, so a whole answer of it can have fewer points than a holed one.
pub(super) fn merged<T: Point>(older: Vec<T>, newer: Vec<T>) -> Vec<T> {
    let points: BTreeMap<i64, T> = older
        .into_iter()
        .chain(newer)
        .map(|point| (point.time_ms(), point))
        .collect();
    points.into_values().collect()
}

/// The kept copy of one window. A doubtful one holds the points of a holed answer: it is never
/// final, however whole it looks with what was kept before, and is dated by when it was last asked
/// for like any other. A whole one is written as the list alone, as copies always were.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum Kept<T> {
    Whole(Vec<T>),
    Doubtful { doubtful: Vec<T> },
}

impl<T> Kept<T> {
    fn into_points(self) -> Vec<T> {
        match self {
            Self::Whole(points) | Self::Doubtful { doubtful: points } => points,
        }
    }
}

/// The points of every window, each kept under `namespace`.
fn kept<T: Point + Serialize + DeserializeOwned + Clone>(
    cache: &dyn CacheStore,
    namespace: &'static str,
    prefix: &str,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<T>, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let mut points = Vec::new();
    for window in windows {
        points.extend(window_points(
            cache, namespace, prefix, interval, window, now_ms, &fetch,
        )?);
    }
    Ok(points)
}

fn window_points<T: Point + Serialize + DeserializeOwned + Clone>(
    cache: &dyn CacheStore,
    namespace: &'static str,
    prefix: &str,
    interval: Interval,
    window: &Window,
    now_ms: i64,
    fetch: &impl Fn(Interval, &Window) -> Result<Vec<T>, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let key = format!("{prefix}{}", window.index);
    let kept = cache.get::<Kept<T>>(namespace, &key, Duration::ZERO);
    // The many coins `OTHERS` leaves out move slowly against the market: asked half as often.
    let ttl = if prefix.is_empty() {
        open_window_ttl(interval)
    } else {
        open_window_ttl(Interval::Day1)
    };
    if let Some(hit) = &kept
        && is_current(window, ttl, hit.age, now_ms)
    {
        // One not to be taken as final stands only a while, however long the window is over.
        let sure = match &hit.value {
            Kept::Whole(points) => !T::holed(interval, points),
            Kept::Doubtful { .. } => false,
        };
        if sure || hit.age < open_window_ttl(Interval::Day1) {
            return Ok(hit.value.clone().into_points());
        }
    }
    let kept = kept.map(|hit| hit.value.into_points());
    match fetch(interval, window) {
        Ok(answer) => {
            let entry = if T::holed(interval, &answer) {
                Kept::Doubtful {
                    doubtful: merged(kept.unwrap_or_default(), answer),
                }
            } else {
                Kept::Whole(answer)
            };
            cache.put(namespace, &key, &entry);
            Ok(entry.into_points())
        }
        Err(error) => kept.ok_or(error),
    }
}

/// Whether readings fetched `age` ago still stand: they were fetched once the window had settled,
/// or (for the window still filling) not long ago.
fn is_current(window: &Window, ttl: Duration, age: Duration, now_ms: i64) -> bool {
    let fetched_at = now_ms.saturating_sub(i64::try_from(age.as_millis()).unwrap_or(i64::MAX));
    window.is_settled(fetched_at) || age < ttl
}

/// How long the readings of the window still filling are used: a fraction of the spacing, so a
/// chart that refreshes every few seconds asks the network about once per new reading.
fn open_window_ttl(interval: Interval) -> Duration {
    match interval {
        Interval::Minutes5 => Duration::from_secs(60),
        Interval::Hour1 => Duration::from_secs(300),
        Interval::Day1 => Duration::from_secs(1_800),
    }
}

/// One namespace per spacing, so keeping a window rewrites only the readings of its own spacing.
/// Never renamed: that would discard users' kept readings.
fn namespace(interval: Interval) -> &'static str {
    match interval {
        Interval::Minutes5 => "crypto_cap_5m",
        Interval::Hour1 => "crypto_cap_1h",
        Interval::Day1 => "crypto_cap_1d",
    }
}

/// The same for a coin's history, which has no five-minute points. Never renamed either.
fn coin_namespace(id: u64, interval: Interval) -> &'static str {
    match (id == TETHER_ID, interval) {
        (true, Interval::Day1) => "crypto_cap_tether_1d",
        (true, _) => "crypto_cap_tether_1h",
        (false, Interval::Day1) => "crypto_cap_coin_1d",
        (false, _) => "crypto_cap_coin_1h",
    }
}
