//! Reading timestamps. Every format is chosen, never guessed row by row: `01/02/2024` read two
//! ways in one file would put data on days it was not from.

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, fmt::strtime};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// How the data writes a time.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "format")]
pub enum TimeFormat {
    UnixSeconds,
    UnixMillis,
    UnixMicros,
    UnixNanos,
    /// `2024-03-05`, `2024-03-05 14:30:00.5` or `2024-03-05T14:30:00+01:00`. Without an offset the
    /// time is in the mapping's time zone.
    #[default]
    Iso8601,
    /// A `strptime` pattern, such as `%d.%m.%Y %H:%M`.
    Pattern {
        pattern: String,
    },
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum TimeError {
    #[error("there is no time")]
    Missing,
    #[error("not a time in the chosen format")]
    Unreadable,
    #[error("no time zone is called {0}")]
    UnknownZone(String),
    #[error("the clock showed this time twice or never in {0}: write the offset in the data")]
    Ambiguous(String),
    #[error("the time is out of range")]
    OutOfRange,
}

/// A format with the zone its local times are in, ready to read many values.
#[derive(Clone, Debug)]
pub struct TimeReader {
    format: TimeFormat,
    zone: TimeZone,
    zone_name: String,
}

impl TimeReader {
    pub fn new(format: TimeFormat, zone_name: &str) -> Result<Self, TimeError> {
        let zone =
            TimeZone::get(zone_name).map_err(|_| TimeError::UnknownZone(zone_name.to_owned()))?;
        Ok(Self {
            format,
            zone,
            zone_name: zone_name.to_owned(),
        })
    }

    /// Milliseconds since 1970 of `text`.
    pub fn read(&self, text: &str) -> Result<i64, TimeError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(TimeError::Missing);
        }
        match &self.format {
            TimeFormat::UnixSeconds => unix(text, 1_000, 1),
            TimeFormat::UnixMillis => unix(text, 1, 1),
            TimeFormat::UnixMicros => unix(text, 1, 1_000),
            TimeFormat::UnixNanos => unix(text, 1, 1_000_000),
            TimeFormat::Iso8601 => {
                if let Ok(instant) = text.parse::<Timestamp>() {
                    return Ok(instant.as_millisecond());
                }
                if let Ok(local) = text.parse::<DateTime>() {
                    return self.local(local);
                }
                let date: Date = text.parse().map_err(|_| TimeError::Unreadable)?;
                self.local(date.to_datetime(jiff::civil::Time::midnight()))
            }
            TimeFormat::Pattern { pattern } => {
                let parsed = strtime::parse(pattern, text).map_err(|_| TimeError::Unreadable)?;
                if parsed.offset().is_some() {
                    return parsed
                        .to_timestamp()
                        .map(Timestamp::as_millisecond)
                        .map_err(|_| TimeError::Unreadable);
                }
                if let Ok(local) = parsed.to_datetime() {
                    return self.local(local);
                }
                let date = parsed.to_date().map_err(|_| TimeError::Unreadable)?;
                self.local(date.to_datetime(jiff::civil::Time::midnight()))
            }
        }
    }

    fn local(&self, local: DateTime) -> Result<i64, TimeError> {
        self.zone
            .to_ambiguous_timestamp(local)
            .unambiguous()
            .map(Timestamp::as_millisecond)
            .map_err(|_| TimeError::Ambiguous(self.zone_name.clone()))
    }
}

/// `text` as a plain decimal count (`-1709596800.001`) of units of `multiply / divide`
/// milliseconds, rounded down to the millisecond. None when it is written another way.
fn decimal_count(text: &str, multiply: i64, divide: i64) -> Option<Result<i64, TimeError>> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, fraction) = digits.split_once('.')?;
    let plain = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() && fraction.is_empty() || !plain(whole) || !plain(fraction) {
        return None;
    }
    // Digits past the nanosecond change no millisecond.
    let fraction = &fraction[..fraction.len().min(18)];
    let scale = 10_i128.pow(fraction.len() as u32);
    let millis = format!("{whole}{fraction}")
        .parse::<i128>()
        .ok()
        .map(|count| if negative { -count } else { count })
        .and_then(|count| count.checked_mul(i128::from(multiply)))
        .map(|scaled| scaled.div_euclid(i128::from(divide) * scale))
        .and_then(|millis| i64::try_from(millis).ok());
    Some(millis.ok_or(TimeError::OutOfRange))
}

/// A count since 1970, in units of `multiply / divide` milliseconds. A fraction is kept as far as
/// milliseconds go.
fn unix(text: &str, multiply: i64, divide: i64) -> Result<i64, TimeError> {
    let millis = match text.parse::<i64>() {
        Ok(count) => count
            .checked_mul(multiply)
            .map(|scaled| scaled.div_euclid(divide))
            .ok_or(TimeError::OutOfRange)?,
        // A decimal is counted in whole digits: as a float, `1709596800.001` seconds is a hair
        // under its millisecond and would come out one early.
        Err(_) => match decimal_count(text, multiply, divide) {
            Some(millis) => millis?,
            None => {
                let count: f64 = text.parse().map_err(|_| TimeError::Unreadable)?;
                let scaled = (count * multiply as f64 / divide as f64).floor();
                if !scaled.is_finite() {
                    return Err(TimeError::Unreadable);
                }
                scaled as i64
            }
        },
    };
    // The same span a calendar time can name.
    Timestamp::from_millisecond(millis)
        .map(Timestamp::as_millisecond)
        .map_err(|_| TimeError::OutOfRange)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARCH_5: i64 = 1_709_596_800_000;
    const HOUR: i64 = 3_600_000;

    fn read(format: TimeFormat, zone: &str, text: &str) -> Result<i64, TimeError> {
        TimeReader::new(format, zone).unwrap().read(text)
    }

    #[test]
    fn counts_since_1970_in_each_unit() {
        for (format, text) in [
            (TimeFormat::UnixSeconds, "1709596800"),
            (TimeFormat::UnixSeconds, "1709596800.000"),
            (TimeFormat::UnixMillis, " 1709596800000 "),
            (TimeFormat::UnixMicros, "1709596800000000"),
            (TimeFormat::UnixNanos, "1709596800000000000"),
        ] {
            assert_eq!(read(format, "UTC", text), Ok(MARCH_5), "{text}");
        }
        assert_eq!(read(TimeFormat::UnixSeconds, "UTC", "-60"), Ok(-60_000));
        assert_eq!(
            read(TimeFormat::UnixSeconds, "UTC", "1709596800.001"),
            Ok(MARCH_5 + 1),
            "not a hair under its millisecond"
        );
        assert_eq!(
            read(TimeFormat::UnixSeconds, "UTC", "-0.0015"),
            Ok(-2),
            "rounded down, as a whole count is"
        );
        assert_eq!(
            read(TimeFormat::UnixMicros, "UTC", "1709596800000999.9"),
            Ok(MARCH_5)
        );
        assert_eq!(
            read(
                TimeFormat::UnixSeconds,
                "UTC",
                "999999999999999999999999999999999999.5"
            ),
            Err(TimeError::OutOfRange),
            "digits that fit a count but not its milliseconds"
        );
        assert_eq!(
            read(TimeFormat::UnixSeconds, "UTC", "soon"),
            Err(TimeError::Unreadable)
        );
        assert_eq!(
            read(TimeFormat::UnixSeconds, "UTC", "9223372036854775807"),
            Err(TimeError::OutOfRange)
        );
    }

    #[test]
    fn calendar_times_are_in_the_zone_unless_they_name_an_offset() {
        let iso = TimeFormat::Iso8601;
        assert_eq!(read(iso.clone(), "UTC", "2024-03-05"), Ok(MARCH_5));
        assert_eq!(
            read(iso.clone(), "America/New_York", "2024-03-05"),
            Ok(MARCH_5 + 5 * HOUR)
        );
        assert_eq!(
            read(iso.clone(), "America/New_York", "2024-03-05 09:30"),
            Ok(MARCH_5 + 14 * HOUR + HOUR / 2)
        );
        // The last is how PostgreSQL writes a time with a zone.
        for text in [
            "2024-03-05T01:00:00+01:00",
            "2024-03-05T00:00:00Z",
            "2024-03-05 01:00:00.000+01",
        ] {
            assert_eq!(read(iso.clone(), "Asia/Tokyo", text), Ok(MARCH_5), "{text}");
        }
        let pattern = TimeFormat::Pattern {
            pattern: "%d.%m.%Y %H:%M".to_owned(),
        };
        assert_eq!(read(pattern, "UTC", "05.03.2024 01:00"), Ok(MARCH_5 + HOUR));
    }

    #[test]
    fn a_time_the_clock_skipped_or_repeated_is_refused() {
        for text in ["2024-03-31 02:30", "2024-10-27 02:30"] {
            assert_eq!(
                read(TimeFormat::Iso8601, "Europe/Berlin", text),
                Err(TimeError::Ambiguous("Europe/Berlin".to_owned())),
                "{text}"
            );
        }
        assert!(TimeReader::new(TimeFormat::Iso8601, "Mars/Olympus").is_err());
    }
}
