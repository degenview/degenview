//! Time zones for `hour(time, tz)`, `time(tf, session, tz)`, `timestamp(tz, …)` and
//! `str.format_time`. Named zones come from the IANA database compiled into the app (`jiff`'s bundled copy),
//! with each zone's own history of offsets and daylight-saving rules. Fixed offsets (`UTC+3`,
//! `GMT+0530`, `Z`) work too. The names are TradingView's ([`resolve`]); `ignored_features` warns
//! about another one written as a string literal.

use std::sync::LazyLock;

use degenview_market_core::market::bucket::ZoneRules;
use degenview_market_core::market::metatrader;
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
    /// A broker's server clock, as its bars are cut.
    Broker(&'static ZoneRules),
}

/// The zone a name stands for, taking the names TradingView takes: an IANA id in its own letter
/// case, or `UTC`, `GMT` or `UT` with an offset (`UTC+3`, `GMT-05:30`), or `Z`; and the name of a
/// broker's server clock, which is what `syminfo.timezone` says on its markets. Anything else is
/// no zone, and stops a script that passes it.
pub fn resolve(name: &str) -> Option<Zone> {
    // UTC under names the database does not have.
    if matches!(name, "Z" | "UT" | "UTC0") {
        return Some(Zone::Fixed(0));
    }
    if let Some(offset) = fixed_offset(name) {
        return Some(Zone::Fixed(offset));
    }
    if let Some(clock) = metatrader::clock_named(name) {
        return Some(Zone::Broker(clock));
    }
    // In the database, but TradingView has no zone of these names.
    if matches!(
        name,
        "EST" | "MST" | "HST" | "ROC" | "Factory" | "Etc/Unknown"
    ) {
        return None;
    }
    // The database finds a name in any letter case.
    let zone = ZONES.get(name).ok()?;
    (zone.iana_name() == Some(name)).then_some(Zone::Named(zone))
}

/// `UTC+3`, `GMT-05:30`, `UT+0530`: seconds east of UTC. The digits are `h`, `hh`, `hmm`, `hhmm`,
/// `hhmmss`, `h:mm`, `hh:mm` or `hh:mm:ss`, up to 18 hours.
fn fixed_offset(name: &str) -> Option<i64> {
    let offset = ["UTC", "GMT", "UT"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))?;
    let sign = match offset.bytes().next()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let number = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| text.parse::<i64>().ok())
            .flatten()
    };
    let mut parts = offset[1..].split(':');
    let first = parts.next()?;
    let (hours, minutes, seconds) = match (parts.next(), parts.next(), parts.next()) {
        (None, ..) => {
            let value = number(first)?;
            match first.len() {
                1 | 2 => (value, 0, 0),
                3 | 4 => (value / 100, value % 100, 0),
                6 => (value / 10_000, value / 100 % 100, value % 100),
                _ => return None,
            }
        }
        (Some(minutes), None, _) if first.len() <= 2 && minutes.len() == 2 => {
            (number(first)?, number(minutes)?, 0)
        }
        (Some(minutes), Some(seconds), None)
            if [first, minutes, seconds].iter().all(|part| part.len() == 2) =>
        {
            (number(first)?, number(minutes)?, number(seconds)?)
        }
        _ => return None,
    };
    let total = hours * 3600 + minutes * 60 + seconds;
    (minutes < 60 && seconds < 60 && total <= 18 * 3600).then_some(sign * total)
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
            Self::Broker(clock) => clock.offset_ms(utc_ms) / 1_000,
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
            Self::Broker(clock) => return broker_offset_for_local(clock, local_ms),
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

/// [`Zone::offset_for_local`] for a broker's clock: the offset from before a skipped hour, and the
/// one from after a repeated hour, as for a named zone.
fn broker_offset_for_local(clock: &ZoneRules, local_ms: i64) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    let before = clock.offset_ms(local_ms - DAY_MS);
    let after = clock.offset_ms(local_ms + DAY_MS);
    let reads = |offset: i64| clock.offset_ms(local_ms - offset) == offset;
    let offset = if reads(after) { after } else { before };
    offset / 1_000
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

    /// The market crate works New York's clock out by rule, without a zone database. Every hour
    /// since the first daylight time, it must agree with the database scripts read.
    #[test]
    fn the_markets_new_york_clock_is_the_databases() {
        use degenview_market_core::market::session::eastern_offset_ms;
        let zone = resolve("America/New_York").unwrap();
        let mut at = utc(1918, 1, 1, 0, 0);
        while at < utc(2100, 1, 1, 0, 0) {
            assert_eq!(
                eastern_offset_ms(at),
                zone.offset_at(at) * 1_000,
                "at {at} ms"
            );
            at += HOUR * 1_000;
        }
    }

    #[test]
    fn fixed_offsets_and_names_resolve() {
        assert_eq!(resolve("UTC+3").map(|z| z.offset_at(0)), Some(3 * HOUR));
        assert_eq!(resolve("UTC-5").map(|z| z.offset_at(0)), Some(-5 * HOUR));
        for name in ["GMT+05:30", "GMT+0530", "UTC+0530"] {
            assert_eq!(
                resolve(name).map(|z| z.offset_at(0)),
                Some(5 * HOUR + 1_800),
                "{name}"
            );
        }
        assert_eq!(resolve("UTC+99"), None);
        assert_eq!(resolve("UTCX"), None);
        assert_eq!(resolve("Mars/Olympus"), None);
    }

    #[test]
    fn only_the_names_tradingview_takes_are_zones() {
        // Compared with TradingView, which stops a script that passes one of the second list.
        for (name, offset) in [
            ("Z", 0),
            ("UT", 0),
            ("UTC0", 0),
            ("GMT0", 0),
            ("GMT+0", 0),
            ("GMT-0", 0),
            ("UT-3", -3 * HOUR),
            ("UT+0530", 5 * HOUR + 1_800),
            ("UTC+05", 5 * HOUR),
            ("UTC+005", 300),
            ("UTC+530", 5 * HOUR + 1_800),
            ("GMT+0:00", 0),
            ("UTC+05:30:15", 5 * HOUR + 1_815),
            ("UTC+053000", 5 * HOUR + 1_800),
            ("UTC+1800", 18 * HOUR),
            ("GMT-18", -18 * HOUR),
        ] {
            assert_eq!(
                resolve(name).map(|z| z.offset_at(0)),
                Some(offset),
                "{name}"
            );
        }
        for name in [
            "Zulu",
            "UCT",
            "GMT",
            "UTC",
            "Etc/UTC",
            "Etc/UCT",
            "Etc/GMT0",
            "Etc/GMT+0",
            "Etc/GMT+12",
            "Etc/GMT-14",
            "US/Eastern",
            "US/East-Indiana",
            "EST5EDT",
            "MST7MDT",
            "PST8PDT",
            "CET",
            "EET",
            "MET",
            "WET",
            "Japan",
            "PRC",
            "ROK",
            "Cuba",
            "Eire",
            "NZ",
            "GB-Eire",
            "W-SU",
            "Navajo",
            "Universal",
            "Greenwich",
            "Mexico/General",
            "Canada/Pacific",
            "Antarctica/Troll",
            "Pacific/Kanton",
            "America/Nuuk",
            "Asia/Calcutta",
            "Asia/Rangoon",
            "Europe/Kyiv",
            "America/Argentina/Salta",
        ] {
            assert!(resolve(name).is_some(), "{name}");
        }
        for name in [
            "asia/bahrain",
            "ASIA/BAHRAIN",
            "Asia/bahrain",
            "america/new_york",
            "Etc/utc",
            "gmt",
            "utc",
            "utc0",
            "utc+3",
            "Ut+5",
            "z",
            "est",
            "EST",
            "MST",
            "HST",
            "ROC",
            "Factory",
            "Etc/Unknown",
            "UT0",
            "UTC00",
            "UTC5",
            "GMT5",
            "UTC530",
            "UTC05:30",
            "UCT+1",
            "Etc/GMT+5:30",
            "GMT +5",
            "UTC+3 ",
            "UTC+",
            "UTC++5",
            "UTC+19",
            "UTC+24",
            "UTC+18:01",
            "UTC+05:60",
            "UTC+5:75",
            "UTC+5:5",
            "UTC+5:00:00",
            "UTC+5305",
            "UTC+00005",
            "+03:00",
            "+0300",
            "+0200",
            "-5",
            "Asia/Olympus",
            "",
        ] {
            assert_eq!(resolve(name), None, "{name:?}");
        }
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
        assert_eq!(offset("Asia/Bahrain", utc(2026, 7, 15, 12, 0)), 3);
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
