//! biquote's keyless `/api/calendar`: releases of every economy, over the rolling window the
//! provider keeps (about 90 days back and 90 ahead, measured 2026-12-19). Charts ask for the
//! important ones of the whole window (and the medium ones, where a chart marks those), the
//! calendar panel for all of one week.
//!
//! One answer holds at most [`PAGE`] events and names no next page, so the window is asked for in
//! stretches of [`STRETCH_DAYS`], and a stretch whose answer is full is halved and asked again.

#[cfg(test)]
mod tests;

use crate::{Country, EconomicEvent, Error, Importance, Sector, Unit};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use serde::Deserialize;
use serde::de::IntoDeserializer;
use serde::de::value::{Error as NameError, StrDeserializer};
use std::collections::HashSet;

const URL: &str = "https://biquote.io/api/calendar";
/// The most the provider answers with.
const PAGE: usize = 500;
/// How far either side of today releases are asked for: a little past what the provider keeps.
pub const WINDOW_DAYS: i64 = 92;
/// How far back the provider keeps releases, to the hour: older ones are gone.
pub const HISTORY_DAYS: i64 = 90;
/// How far ahead its schedule can be counted on to be whole (87 to 90 days, as measured).
pub const SCHEDULE_DAYS: i64 = 85;
/// The days asked for at once: a month of important releases is well under a page.
const STRETCH_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

/// One row of an answer. Anything it lacks is `None`; a row that names no time, economy or title is
/// left out.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    time: String,
    country_code: String,
    name: String,
    importance: Option<String>,
    unit: Option<String>,
    multiplier: Option<String>,
    digits: Option<u8>,
    actual: Option<f64>,
    forecast: Option<f64>,
    previous: Option<f64>,
    revised_previous: Option<f64>,
    time_mode: Option<String>,
    sector: Option<String>,
}

/// Fetches the page at a URL.
pub type Get<'a> = dyn Fn(&str) -> Result<String, Error> + 'a;

/// Every release of the provider's window around `now_ms` rated `at_least`, oldest first.
pub fn fetch(now_ms: i64, at_least: Importance, get: &Get) -> Result<Vec<EconomicEvent>, Error> {
    let today = now_ms.div_euclid(DAY_MS);
    days(today - WINDOW_DAYS, today + WINDOW_DAYS, at_least, get)
}

/// Every release of the week from `monday` (a day counted from 1970), whatever its rating, oldest
/// first. A day either side comes too: a time zone moves releases across midnight.
pub fn fetch_week(monday: i64, get: &Get) -> Result<Vec<EconomicEvent>, Error> {
    // The provider's `to` takes its first midnight only: the Monday after the week is wholly
    // asked for with the day after it.
    days(monday - 1, monday + 8, Importance::None, get)
}

/// Every release from day `first` to day `last`, both whole and counted from 1970 in UTC, oldest
/// first: the important ones only with `high_only`.
pub fn fetch_range(
    first: i64,
    last: i64,
    high_only: bool,
    get: &Get,
) -> Result<Vec<EconomicEvent>, Error> {
    let at_least = if high_only {
        Importance::High
    } else {
        Importance::None
    };
    // The provider's `to` takes its first midnight only.
    let mut events = days(first, last + 1, at_least, get)?;
    events.retain(|event| (first..=last).contains(&event.at_ms.div_euclid(DAY_MS)));
    Ok(events)
}

/// The economies the calendar carries, by name.
pub fn fetch_countries(get: &Get) -> Result<Vec<Country>, Error> {
    countries_of(&get(&format!("{URL}/countries"))?)
}

fn countries_of(answer: &str) -> Result<Vec<Country>, Error> {
    let mut countries: Vec<Country> =
        serde_json::from_str(answer).map_err(|_| Error::Unreadable)?;
    for country in &mut countries {
        country.code.make_ascii_lowercase();
    }
    countries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(countries)
}

/// The releases from day `first` to day `end`, asked for a stretch at a time.
fn days(
    first: i64,
    end: i64,
    at_least: Importance,
    get: &Get,
) -> Result<Vec<EconomicEvent>, Error> {
    let mut from = first;
    let mut seen = HashSet::new();
    let mut events = Vec::new();
    while from < end {
        let to = (from + STRETCH_DAYS).min(end);
        stretch(from, to, at_least, get, &mut seen, &mut events)?;
        from = to;
    }
    events.sort_by_key(|event| event.at_ms);
    Ok(events)
}

/// The releases from day `from` to day `to`, both counted from 1970, into `events`.
fn stretch(
    from: i64,
    to: i64,
    at_least: Importance,
    get: &Get,
    seen: &mut HashSet<String>,
    events: &mut Vec<EconomicEvent>,
) -> Result<(), Error> {
    // The provider's filter is a threshold: `medium` answers with the high ones too.
    let only = match at_least {
        Importance::High => "importance=high&",
        Importance::Medium => "importance=medium&",
        Importance::Low => "importance=low&",
        Importance::None => "",
    };
    let url = format!(
        "{URL}?{only}limit={PAGE}&from={}&to={}",
        date(from),
        date(to)
    );
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&get(&url)?).map_err(|_| Error::Unreadable)?;
    // A full page may have left releases out; two days is as short as a stretch gets.
    if rows.len() >= PAGE && to - from > 2 {
        let half = from + (to - from) / 2;
        stretch(from, half, at_least, get, seen, events)?;
        return stretch(half, to, at_least, get, seen, events);
    }
    for row in rows {
        let Ok(row) = serde_json::from_value::<Row>(row) else {
            continue;
        };
        // Two stretches share their boundary day.
        if !seen.insert(row.id.clone()) {
            continue;
        }
        events.extend(event(row).filter(|event| event.importance >= at_least));
    }
    Ok(())
}

fn event(row: Row) -> Option<EconomicEvent> {
    let importance = match row.importance.as_deref() {
        Some("high") => Importance::High,
        Some("medium") => Importance::Medium,
        Some("low") => Importance::Low,
        _ => Importance::None,
    };
    let sector = row.sector.as_deref().and_then(|name| {
        let name: StrDeserializer<NameError> = name.into_deserializer();
        Sector::deserialize(name).ok()
    });
    let scale = match row.multiplier.as_deref() {
        Some("thousands") => Some('K'),
        Some("millions") => Some('M'),
        Some("billions") => Some('B'),
        Some("trillions") => Some('T'),
        _ => None,
    };
    Some(EconomicEvent {
        at_ms: instant(&row.time)?,
        country: row.country_code.to_ascii_lowercase(),
        name: row.name,
        actual: row.actual,
        forecast: row.forecast,
        prior: row.revised_previous.or(row.previous),
        unit: Unit {
            percent: row.unit.as_deref() == Some("percent"),
            scale,
        },
        digits: row.digits.unwrap_or(2),
        // A `tentative` time is the one expected, and a real one; a `date` is stamped at midnight.
        exact_time: row.time_mode.as_deref() != Some("date"),
        importance,
        sector,
    })
}

fn date(day: i64) -> String {
    let (year, month, day) = civil_from_days(day);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The epoch milliseconds of `2026-12-16T13:30:00Z`, the one form the provider writes.
fn instant(text: &str) -> Option<i64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut date = date.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.split(':').map(|part| part.parse::<f64>().ok());
    let (hour, minute, second) = (time.next()??, time.next()??, time.next()??);
    let of_day = ((hour * 3600.0 + minute * 60.0 + second) * 1000.0) as i64;
    Some(days_from_civil(year, month, day) * DAY_MS + of_day)
}
