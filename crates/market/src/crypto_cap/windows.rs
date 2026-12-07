//! The readings of each window (and Tether's caps, for its dominance), kept on disk through the
//! `CacheStore` port (so Settings ▸ Storage clears them).
//!
//! A window that is over is kept for good; the one still filling is asked again after a while; and
//! when a request fails the kept readings are used however old, so an outage or a "system is busy"
//! costs a chart nothing it already had.

use super::interval::{Interval, Window};
use crate::error::ProviderError;
use crate::ports::cache::CacheStore;
use degenview_market_core::market::crypto_cap::{Reading, TetherCap};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

/// The readings of every window, oldest first. `fetch` asks the network for one window.
pub(super) fn readings(
    cache: &dyn CacheStore,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<Reading>, ProviderError>,
) -> Result<Vec<Reading>, ProviderError> {
    kept(cache, namespace(interval), interval, windows, now_ms, fetch)
}

/// Tether's market caps of every window, oldest first, kept as the readings are, apart from them.
pub(super) fn tether_caps(
    cache: &dyn CacheStore,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<TetherCap>, ProviderError>,
) -> Result<Vec<TetherCap>, ProviderError> {
    kept(
        cache,
        tether_namespace(interval),
        interval,
        windows,
        now_ms,
        fetch,
    )
}

/// The points of every window, each kept under `namespace`.
fn kept<T: Serialize + DeserializeOwned + Clone>(
    cache: &dyn CacheStore,
    namespace: &'static str,
    interval: Interval,
    windows: &[Window],
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<T>, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let mut points = Vec::new();
    for window in windows {
        points.extend(window_points(
            cache, namespace, interval, window, now_ms, &fetch,
        )?);
    }
    Ok(points)
}

fn window_points<T: Serialize + DeserializeOwned + Clone>(
    cache: &dyn CacheStore,
    namespace: &'static str,
    interval: Interval,
    window: &Window,
    now_ms: i64,
    fetch: &impl Fn(Interval, &Window) -> Result<Vec<T>, ProviderError>,
) -> Result<Vec<T>, ProviderError> {
    let key = window.index.to_string();
    let kept = cache.get::<Vec<T>>(namespace, &key, Duration::ZERO);
    if let Some(hit) = &kept
        && is_current(window, interval, hit.age, now_ms)
    {
        return Ok(hit.value.clone());
    }
    match fetch(interval, window) {
        Ok(readings) => {
            cache.put(namespace, &key, &readings);
            Ok(readings)
        }
        Err(error) => kept.map(|hit| hit.value).ok_or(error),
    }
}

/// Whether readings fetched `age` ago still stand: they were fetched once the window had settled,
/// or (for the window still filling) not long ago.
fn is_current(window: &Window, interval: Interval, age: Duration, now_ms: i64) -> bool {
    let fetched_at = now_ms.saturating_sub(i64::try_from(age.as_millis()).unwrap_or(i64::MAX));
    window.is_settled(fetched_at) || age < open_window_ttl(interval)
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

/// How far back the newest readings reach: more than the few a request can be late by.
const NEWEST_SPAN_MS: i64 = 30 * 60_000;

/// How long the newest readings are used before the network is asked again: one reading's time at
/// the finest spacing is five minutes, so a chart that refreshes every few seconds asks about once a
/// minute.
const NEWEST_TTL: Duration = Duration::from_secs(60);

const NEWEST_NAMESPACE: &str = "crypto_cap_newest";

/// The readings of the last half hour at the finest spacing, kept for a minute under one key
/// (rewritten, never piling up). A failed request is no readings: they only add to a series that
/// stands without them, and an old copy would put a stale reading beside a newer one.
pub(super) fn newest(
    cache: &dyn CacheStore,
    now_ms: i64,
    fetch: impl Fn(Interval, &Window) -> Result<Vec<Reading>, ProviderError>,
) -> Vec<Reading> {
    let kept = cache.get::<Vec<Reading>>(NEWEST_NAMESPACE, "5m", Duration::ZERO);
    if let Some(hit) = kept
        && hit.age < NEWEST_TTL
    {
        return hit.value;
    }
    let window = Window {
        index: 0,
        start_ms: now_ms - NEWEST_SPAN_MS,
        end_ms: now_ms,
    };
    match fetch(Interval::Minutes5, &window) {
        Ok(readings) => {
            cache.put(NEWEST_NAMESPACE, "5m", &readings);
            readings
        }
        Err(_) => Vec::new(),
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

/// The same for Tether's history, which has no five-minute points. Never renamed either.
fn tether_namespace(interval: Interval) -> &'static str {
    match interval {
        Interval::Minutes5 | Interval::Hour1 => "crypto_cap_tether_1h",
        Interval::Day1 => "crypto_cap_tether_1d",
    }
}
