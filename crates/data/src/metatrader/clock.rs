//! MetaTrader stamps every bar with the broker's server time, written as if it were UTC. Brokers
//! differ in what that clock is, and nothing in the terminal says which.

use degenview_data_core::zone_rules;
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

const HOUR: i64 = 3_600;
/// The furthest any clock is from UTC.
const MAX_HOURS: f64 = 14.0;

/// Whose daylight saving time a server clock follows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Daylight {
    Us,
    Eu,
}

impl Daylight {
    /// A zone that changes its clocks on these dates, and its offset from UTC outside them.
    fn zone(self) -> (&'static str, i64) {
        match self {
            Self::Us => ("America/New_York", -5 * HOUR),
            Self::Eu => ("Europe/London", 0),
        }
    }
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
#[error("unknown server clock {0:?}: use utc, ny-close, eu, us:+N, eu:+N or +N")]
pub struct ClockError(pub String);

/// How a broker's server clock relates to UTC:
///
/// - `utc`: server time is UTC.
/// - `ny-close`: GMT+2, GMT+3 while the US is on daylight saving time, so that 17:00 in New York
///   is midnight. Most currency brokers.
/// - `eu`: GMT+2, GMT+3 while Europe is on daylight saving time (EET/EEST).
/// - `us:+N`, `eu:+N`: GMT+N, one hour more while the US or Europe is on daylight saving time.
/// - `+N`, `-N`: GMT+N all year; N may be fractional.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerClock {
    standard_secs: i64,
    daylight: Option<Daylight>,
}

impl ServerClock {
    pub const UTC: Self = Self {
        standard_secs: 0,
        daylight: None,
    };
    pub const NEW_YORK_CLOSE: Self = Self {
        standard_secs: 2 * HOUR,
        daylight: Some(Daylight::Us),
    };
    pub const EUROPE: Self = Self {
        standard_secs: 2 * HOUR,
        daylight: Some(Daylight::Eu),
    };

    pub fn parse(text: &str) -> Result<Self, ClockError> {
        let spec = text.trim().to_ascii_lowercase();
        match spec.as_str() {
            "utc" => return Ok(Self::UTC),
            "ny-close" => return Ok(Self::NEW_YORK_CLOSE),
            "eu" => return Ok(Self::EUROPE),
            _ => {}
        }
        let (daylight, hours) = match spec.split_once(':') {
            Some(("us", hours)) => (Some(Daylight::Us), hours),
            Some(("eu", hours)) => (Some(Daylight::Eu), hours),
            Some(_) => return Err(ClockError(text.to_owned())),
            None => (None, spec.as_str()),
        };
        hours
            .parse::<f64>()
            .ok()
            .filter(|hours| hours.abs() <= MAX_HOURS)
            .map(|hours| Self {
                standard_secs: (hours * HOUR as f64).round() as i64,
                daylight,
            })
            .ok_or_else(|| ClockError(text.to_owned()))
    }

    /// Seconds the server clock is ahead of UTC at a moment given in UTC.
    pub fn offset_at_utc(self, utc_s: i64) -> i64 {
        let saving = self.daylight.is_some_and(|daylight| {
            let (zone, standard) = daylight.zone();
            zone_rules(zone)
                .is_ok_and(|rules| rules.offset_ms(utc_s.saturating_mul(1_000)) / 1_000 > standard)
        });
        self.standard_secs + if saving { HOUR } else { 0 }
    }

    /// UTC seconds of a server timestamp. An hour a clock change repeats is read as the first, and
    /// one it skips as standard time; bars are not made then, with markets shut.
    pub fn to_utc(self, server_s: i64) -> i64 {
        [self.standard_secs + HOUR, self.standard_secs]
            .into_iter()
            .map(|offset| (server_s - offset, offset))
            .find(|(utc_s, offset)| self.offset_at_utc(*utc_s) == *offset)
            .map_or(server_s - self.standard_secs, |(utc_s, _)| utc_s)
    }

    pub fn to_server(self, utc_s: i64) -> i64 {
        utc_s + self.offset_at_utc(utc_s)
    }
}

impl fmt::Display for ServerClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hours = self.standard_secs as f64 / HOUR as f64;
        match self.daylight {
            _ if *self == Self::UTC => f.write_str("utc"),
            _ if *self == Self::NEW_YORK_CLOSE => f.write_str("ny-close"),
            _ if *self == Self::EUROPE => f.write_str("eu"),
            Some(Daylight::Us) => write!(f, "us:{hours:+}"),
            Some(Daylight::Eu) => write!(f, "eu:{hours:+}"),
            None => write!(f, "{hours:+}"),
        }
    }
}

impl TryFrom<String> for ServerClock {
    type Error = ClockError;

    fn try_from(text: String) -> Result<Self, ClockError> {
        Self::parse(&text)
    }
}

impl From<ServerClock> for String {
    fn from(clock: ServerClock) -> String {
        clock.to_string()
    }
}

/// How far a live tick may be from a clock and still fit it, in seconds.
const TOLERANCE: i64 = 1_800;

/// The usual clocks that agree with the newest of `ticks` (server seconds) at `now` (UTC
/// seconds), the likeliest first. None when the market looks closed, since an old tick reads as
/// some other clock, or when the broker's is none of them.
///
/// `ny-close` and `eu` agree except for some weeks around the clock changes, so for most of the
/// year both fit and the first is a guess.
pub fn detect(ticks: &[i64], now: i64) -> Vec<ServerClock> {
    let Some(newest) = ticks.iter().max() else {
        return Vec::new();
    };
    let measured = newest - now;
    [
        ServerClock::NEW_YORK_CLOSE,
        ServerClock::EUROPE,
        ServerClock::UTC,
    ]
    .into_iter()
    .filter(|clock| (clock.offset_at_utc(now) - measured).abs() < TOLERANCE)
    .collect()
}
