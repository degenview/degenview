//! Time zones by name, as the offsets [`Grid::Zoned`](degenview_market_core::market::bucket::Grid)
//! buckets on.

use degenview_market_core::market::bucket::ZoneRules;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use thiserror::Error;

/// 1850-01-01 and 2100-01-01 UTC in seconds: the span whose clock changes are kept.
const FROM: i64 = -3_786_825_600;
const UNTIL: i64 = 4_102_444_800;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ZoneError {
    #[error("unknown time zone {0:?}")]
    Unknown(String),
}

/// The rules of the zone `name` (`Europe/Berlin`), built once and kept for the life of the
/// program: there are only as many as there are zones asked for.
pub fn zone_rules(name: &str) -> Result<&'static ZoneRules, ZoneError> {
    static BUILT: Mutex<BTreeMap<String, &'static ZoneRules>> = Mutex::new(BTreeMap::new());
    let zone = TimeZone::get(name).map_err(|_| ZoneError::Unknown(name.to_owned()))?;
    // The database matches names in any case; its own spelling is the key.
    let canonical = zone.iana_name().unwrap_or(name).to_owned();
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(rules) = built.get(&canonical) {
        return Ok(rules);
    }
    let rules = build(&zone, canonical.clone())?;
    built.insert(canonical, rules);
    Ok(rules)
}

fn build(zone: &TimeZone, name: String) -> Result<&'static ZoneRules, ZoneError> {
    let from = Timestamp::from_second(FROM).map_err(|_| ZoneError::Unknown(name.clone()))?;
    let milliseconds = |seconds: i32| i64::from(seconds) * 1_000;
    let first_offset_ms = milliseconds(zone.to_offset(from).seconds());
    let mut held = first_offset_ms;
    let mut changes = Vec::new();
    for change in zone.following(from) {
        if change.timestamp().as_second() >= UNTIL {
            break;
        }
        let offset = milliseconds(change.offset().seconds());
        // A change of abbreviation alone moves no bucket.
        if offset != held {
            changes.push((change.timestamp().as_millisecond(), offset));
            held = offset;
        }
    }
    Ok(Box::leak(Box::new(ZoneRules {
        name: Box::leak(name.into_boxed_str()),
        first_offset_ms,
        changes: Box::leak(changes.into_boxed_slice()),
        week_starts_sunday: false,
        intraday_from_ms: 0,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR_MS: i64 = 3_600_000;

    fn at(text: &str) -> i64 {
        text.parse::<Timestamp>().unwrap().as_millisecond()
    }

    #[test]
    fn a_zones_clock_changes_are_its_own() {
        let berlin = zone_rules("Europe/Berlin").unwrap();
        assert_eq!(berlin.offset_ms(at("2026-01-15T00:00:00Z")), HOUR_MS);
        assert_eq!(berlin.offset_ms(at("2026-07-15T00:00:00Z")), 2 * HOUR_MS);
        assert_eq!(berlin.offset_ms(at("2026-03-29T00:59:59Z")), HOUR_MS);
        assert_eq!(berlin.offset_ms(at("2026-03-29T01:00:00Z")), 2 * HOUR_MS);
        let tokyo = zone_rules("Asia/Tokyo").unwrap();
        assert_eq!(tokyo.offset_ms(at("2026-07-15T00:00:00Z")), 9 * HOUR_MS);
    }

    #[test]
    fn one_zone_is_built_once_however_it_is_spelled() {
        let first = zone_rules("America/New_York").unwrap();
        let second = zone_rules("america/new_york").unwrap();
        assert!(std::ptr::eq(first, second));
        assert_eq!(
            zone_rules("Nowhere/City"),
            Err(ZoneError::Unknown("Nowhere/City".to_owned()))
        );
    }
}
