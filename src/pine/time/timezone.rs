//! Time zones for `hour(time, tz)`, `time(tf, session, tz)`, `timestamp(tz, …)` and
//! `str.format_time`. Named zones come from the IANA database compiled into the app (`jiff`'s bundled copy),
//! with each zone's own history of offsets and daylight-saving rules. Names compare
//! case-insensitively. Fixed offsets (`UTC+3`, `GMT+0530`, `Z`) work too. A name that is neither is
//! *unknown*: callers read it as UTC (`timestamp()` gives `na`), and `ignored_features` warns about
//! such a name wherever it appears as a string literal.

use std::sync::LazyLock;

use jiff::Timestamp;
use jiff::tz::{AmbiguousOffset, Offset, TimeZone, TimeZoneDatabase};

#[cfg(test)]
use super::calendar;

#[cfg(test)]
const HOUR: i64 = 3_600;

/// The compiled-in zones, never the system's. It keeps the ones it has read.
static ZONES: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);

/// A resolved zone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Zone {
    /// Always this many seconds east of UTC.
    Fixed(i64),
    Named(TimeZone),
}

/// The zone a name stands for: an IANA id, or a fixed offset (`UTC+3`, `GMT-05:30`).
pub fn resolve(name: &str) -> Option<Zone> {
    let name = name.trim();
    if name.eq_ignore_ascii_case("z") {
        return Some(Zone::Fixed(0));
    }
    if let Some(offset) = fixed_offset(name) {
        return Some(Zone::Fixed(offset));
    }
    ZONES.get(name).ok().map(Zone::Named)
}

/// `UTC+3`, `GMT-05:30`, `GMT+0530`, `utc - 5`: seconds east of UTC.
fn fixed_offset(name: &str) -> Option<i64> {
    // Most names are IANA ids, asked about on every bar: build nothing for one that cannot be an
    // offset.
    if !name.starts_with(['u', 'U', 'g', 'G']) {
        return None;
    }
    let compact: String = name.to_uppercase().chars().filter(|c| *c != ' ').collect();
    for prefix in ["UTC", "GMT"] {
        let Some(offset) = compact.strip_prefix(prefix) else {
            continue;
        };
        let mut chars = offset.chars();
        let sign = match chars.next() {
            Some('+') => 1,
            Some('-') => -1,
            _ => return None,
        };
        let digits = chars.as_str();
        let (hours, minutes) = match digits.split_once(':') {
            Some((hours, minutes)) => (hours.parse::<i64>().ok()?, minutes.parse().unwrap_or(0)),
            // Three or four digits are `hmm` or `hhmm`.
            None => match digits.parse::<i64>().ok()? {
                value if matches!(digits.len(), 3 | 4) => (value / 100, value % 100),
                hours => (hours, 0),
            },
        };
        let seconds = sign * (hours * 3600 + minutes * 60);
        return (seconds.abs() <= 18 * 3600).then_some(seconds);
    }
    None
}

/// Whether `text` is spelled like an IANA id (`Region/City`) — what scripts pass that may
/// name no zone.
pub fn looks_like_iana(text: &str) -> bool {
    let mut parts = text.split('/');
    let (Some(region), Some(city)) = (parts.next(), parts.next()) else {
        return false;
    };
    const REGIONS: [&str; 10] = [
        "Africa",
        "America",
        "Antarctica",
        "Asia",
        "Atlantic",
        "Australia",
        "Europe",
        "Indian",
        "Pacific",
        "Etc",
    ];
    REGIONS.contains(&region)
        && !city.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '-'))
}

impl Zone {
    /// Seconds east of UTC at the UTC instant `utc_ms`.
    pub fn offset_at(&self, utc_ms: i64) -> i64 {
        match self {
            Self::Fixed(seconds) => *seconds,
            Self::Named(zone) => Timestamp::from_millisecond(utc_ms)
                .map_or(0, |at| i64::from(zone.to_offset(at).seconds())),
        }
    }

    /// Seconds east of UTC for a wall-clock reading `local_ms` (the local time written as if it
    /// were UTC). As TradingView reads them: in the hour a spring-forward skips, the offset from
    /// before the change applies, and in the hour a fall-back repeats, the one from after it (the
    /// second reading).
    pub fn offset_for_local(&self, local_ms: i64) -> i64 {
        let zone = match self {
            Self::Fixed(seconds) => return *seconds,
            Self::Named(zone) => zone,
        };
        let Ok(local) = Timestamp::from_millisecond(local_ms) else {
            return 0;
        };
        let offset = match zone
            .to_ambiguous_timestamp(Offset::UTC.to_datetime(local))
            .offset()
        {
            AmbiguousOffset::Unambiguous { offset } => offset,
            AmbiguousOffset::Gap { before, .. } => before,
            AmbiguousOffset::Fold { after, .. } => after,
        };
        i64::from(offset.seconds())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(year: i64, month: i64, day: i64, hour: i64, minute: i64) -> i64 {
        calendar::make(year, month, day, hour, minute, 0, 0).unwrap()
    }

    fn offset(name: &str, at: i64) -> i64 {
        resolve(name).unwrap().offset_at(at) / HOUR
    }

    #[test]
    fn fixed_offsets_and_names_resolve() {
        assert_eq!(resolve("UTC+3").map(|z| z.offset_at(0)), Some(3 * HOUR));
        assert_eq!(resolve("utc - 5").map(|z| z.offset_at(0)), Some(-5 * HOUR));
        assert_eq!(
            resolve("GMT+05:30").map(|z| z.offset_at(0)),
            Some(5 * HOUR + 1_800)
        );
        for name in ["GMT+0530", "UTC+0530", "UTC+530"] {
            assert_eq!(
                resolve(name).map(|z| z.offset_at(0)),
                Some(5 * HOUR + 1_800),
                "{name}"
            );
        }
        assert_eq!(resolve("UTC+99"), None);
        assert_eq!(resolve("UTCX"), None);
        assert_eq!(resolve("Mars/Olympus"), None);
        assert_eq!(resolve("america/new_york"), resolve("America/New_York"));
    }

    #[test]
    fn the_united_states_changes_on_the_second_sunday_of_march_and_the_first_of_november() {
        // 2024: DST began Sunday March 10 at 07:00 UTC and ended Sunday November 3 at 06:00 UTC.
        assert_eq!(offset("America/New_York", utc(2024, 3, 10, 6, 59)), -5);
        assert_eq!(offset("America/New_York", utc(2024, 3, 10, 7, 0)), -4);
        assert_eq!(offset("America/New_York", utc(2024, 11, 3, 5, 59)), -4);
        assert_eq!(offset("America/New_York", utc(2024, 11, 3, 6, 0)), -5);
        assert_eq!(offset("America/Chicago", utc(2024, 7, 1, 12, 0)), -5);
        assert_eq!(offset("America/Los_Angeles", utc(2024, 1, 15, 12, 0)), -8);
        assert_eq!(offset("America/Phoenix", utc(2024, 7, 1, 12, 0)), -7);
        // Before 2007 the change was the first Sunday of April: 2006-03-20 was still winter.
        assert_eq!(offset("America/New_York", utc(2006, 3, 20, 12, 0)), -5);
        assert_eq!(offset("America/New_York", utc(2006, 4, 3, 12, 0)), -4);
    }

    #[test]
    fn europe_changes_at_one_utc_on_the_last_sundays_of_march_and_october() {
        // 2024: March 31 and October 27.
        assert_eq!(offset("Europe/London", utc(2024, 3, 31, 0, 59)), 0);
        assert_eq!(offset("Europe/London", utc(2024, 3, 31, 1, 0)), 1);
        assert_eq!(offset("Europe/Berlin", utc(2024, 10, 27, 0, 59)), 2);
        assert_eq!(offset("Europe/Berlin", utc(2024, 10, 27, 1, 0)), 1);
        assert_eq!(offset("Europe/Moscow", utc(2024, 7, 1, 0, 0)), 3);
    }

    #[test]
    fn the_southern_hemisphere_spans_the_new_year() {
        // Sydney: DST from the first Sunday of October to the first Sunday of April (2024-04-07).
        assert_eq!(offset("Australia/Sydney", utc(2024, 1, 15, 0, 0)), 11);
        assert_eq!(offset("Australia/Sydney", utc(2024, 7, 1, 0, 0)), 10);
        assert_eq!(offset("Australia/Sydney", utc(2024, 12, 1, 0, 0)), 11);
        assert_eq!(offset("Pacific/Auckland", utc(2024, 7, 1, 0, 0)), 12);
        assert_eq!(offset("Pacific/Auckland", utc(2024, 12, 1, 0, 0)), 13);
        assert_eq!(offset("Asia/Tokyo", utc(2024, 7, 1, 0, 0)), 9);
    }

    #[test]
    fn a_wall_clock_reading_maps_back_to_the_right_offset() {
        let new_york = resolve("America/New_York").unwrap();
        let local = |month, day, hour| calendar::make(2024, month, day, hour, 30, 0, 0).unwrap();
        // 09:30 on a winter and on a summer day.
        assert_eq!(new_york.offset_for_local(local(1, 15, 9)), -5 * HOUR);
        assert_eq!(new_york.offset_for_local(local(7, 15, 9)), -4 * HOUR);
        // The day DST starts: 09:30 is already summer time.
        assert_eq!(new_york.offset_for_local(local(3, 10, 9)), -4 * HOUR);
    }

    #[test]
    fn zones_beyond_the_major_exchanges_resolve_with_their_own_rules() {
        assert_eq!(offset("Asia/Bahrain", utc(2026, 1, 15, 12, 0)), 3);
        assert_eq!(offset("asia/bahrain", utc(2026, 7, 15, 12, 0)), 3);
        // Rules no hand-written table of ours modelled.
        assert_eq!(offset("Asia/Jerusalem", utc(2024, 7, 1, 12, 0)), 3);
        assert_eq!(offset("Africa/Cairo", utc(2024, 7, 1, 12, 0)), 3);
        assert_eq!(offset("America/Santiago", utc(2024, 7, 1, 12, 0)), -4);
        assert_eq!(offset("Asia/Beirut", utc(2024, 1, 1, 12, 0)), 2);
        // History: Moscow kept UTC+4 from 2011 to 2014, Istanbul changed its clocks until 2016.
        assert_eq!(offset("Europe/Moscow", utc(2012, 7, 1, 0, 0)), 4);
        assert_eq!(offset("Europe/Istanbul", utc(2015, 1, 15, 0, 0)), 2);
        assert_eq!(offset("Europe/Istanbul", utc(2015, 7, 15, 0, 0)), 3);
        // IANA counts the `Etc/GMT` zones' sign the other way round.
        assert_eq!(offset("Etc/GMT+5", 0), -5);
        assert_eq!(offset("US/Eastern", utc(2024, 7, 1, 0, 0)), -4);
        assert_eq!(offset("Z", 0), 0);
    }

    #[test]
    fn a_skipped_or_repeated_wall_clock_hour_still_has_an_offset() {
        let new_york = resolve("America/New_York").unwrap();
        let local = |month, day, hour| calendar::make(2024, month, day, hour, 30, 0, 0).unwrap();
        // 02:30 does not happen on March 10; 01:30 happens twice on November 3.
        assert_eq!(new_york.offset_for_local(local(3, 10, 2)), -5 * HOUR);
        assert_eq!(new_york.offset_for_local(local(11, 3, 1)), -5 * HOUR);
        let sydney = resolve("Australia/Sydney").unwrap();
        assert_eq!(sydney.offset_for_local(local(10, 6, 2)), 10 * HOUR);
        assert_eq!(sydney.offset_for_local(local(4, 7, 2)), 10 * HOUR);
        // Dublin counts its winter time as the daylight one; the order of the two is the same.
        let dublin = resolve("Europe/Dublin").unwrap();
        assert_eq!(dublin.offset_for_local(local(3, 31, 1)), 0);
        assert_eq!(dublin.offset_for_local(local(10, 27, 1)), 0);
    }

    #[test]
    fn iana_looking_names_are_told_from_other_text() {
        assert!(looks_like_iana("America/New_York"));
        assert!(looks_like_iana("Etc/GMT+5"));
        assert!(!looks_like_iana("BINANCE:BTCUSDT"));
        assert!(!looks_like_iana("a/b"));
        assert!(!looks_like_iana("Asia"));
    }
}
