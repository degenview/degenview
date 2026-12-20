//! The calendar panel's rules: which week is shown, which day a release is listed under and what
//! the filters let through. TradingView's, seen on its Calendar panel on 2026-12-19: a week from
//! Monday, the G20 economies and every category and importance unless asked otherwise. Pure.

#[cfg(test)]
mod tests;

use crate::{EconomicEvent, Importance, Sector};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const DAY_MS: i64 = 86_400_000;

/// The G20's economies, TradingView's "Top 20 economies".
pub const TOP_ECONOMIES: [&str; 20] = [
    "ar", "au", "br", "ca", "cn", "de", "eu", "fr", "gb", "id", "in", "it", "jp", "kr", "mx", "ru",
    "sa", "tr", "us", "za",
];

/// The day `at_ms` falls on in the chart's time zone, counted from 1970. `offset_secs` says how far
/// that zone is from UTC at an instant.
pub fn local_day(at_ms: i64, offset_secs: impl Fn(i64) -> i64) -> i64 {
    let offset_ms = offset_secs(at_ms).saturating_mul(1_000);
    at_ms.saturating_add(offset_ms).div_euclid(DAY_MS)
}

/// The day `release` is listed under: its own date where only the date is known.
pub fn day_of(release: &EconomicEvent, offset_secs: impl Fn(i64) -> i64) -> i64 {
    if release.exact_time {
        local_day(release.at_ms, offset_secs)
    } else {
        release.at_ms.div_euclid(DAY_MS)
    }
}

/// The Monday of the week `day` is in.
pub fn monday_of(day: i64) -> i64 {
    // 1970-01-01 was a Thursday.
    day - (day + 3).rem_euclid(7)
}

/// What the panel lists. Kept between sessions.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Filters {
    pub high_only: bool,
    /// The [`TOP_ECONOMIES`], beside those picked in [`Self::countries`].
    pub top_economies: bool,
    /// Economies picked one by one. With none and no top economies, every economy.
    pub countries: BTreeSet<String>,
    /// The categories picked; with none, every one.
    pub sectors: BTreeSet<Sector>,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            high_only: false,
            top_economies: true,
            countries: BTreeSet::new(),
            sectors: BTreeSet::new(),
        }
    }
}

impl Filters {
    pub fn shows(&self, release: &EconomicEvent) -> bool {
        let country = release.country.as_str();
        let every_country = !self.top_economies && self.countries.is_empty();
        let of_country = every_country
            || (self.top_economies && TOP_ECONOMIES.contains(&country))
            || self.countries.contains(country);
        let of_sector = self.sectors.is_empty()
            || release
                .sector
                .is_some_and(|sector| self.sectors.contains(&sector));
        of_country && of_sector && (!self.high_only || release.importance == Importance::High)
    }
}

/// The releases of the week from `monday` that `filters` lets through, day by day.
pub fn days<'a>(
    releases: &'a [EconomicEvent],
    monday: i64,
    filters: &Filters,
    offset_secs: impl Fn(i64) -> i64,
) -> Vec<(i64, Vec<&'a EconomicEvent>)> {
    let mut listed: Vec<(i64, &EconomicEvent)> = releases
        .iter()
        .filter(|release| filters.shows(release))
        .map(|release| (day_of(release, &offset_secs), release))
        .filter(|(day, _)| (monday..monday + 7).contains(day))
        .collect();
    // Stable: releases of one time keep the provider's order.
    listed.sort_by_key(|(day, release)| (*day, release.at_ms));
    let mut days: Vec<(i64, Vec<&EconomicEvent>)> = Vec::new();
    for (day, release) in listed {
        match days.last_mut() {
            Some((last, rows)) if *last == day => rows.push(release),
            _ => days.push((day, vec![release])),
        }
    }
    days
}
