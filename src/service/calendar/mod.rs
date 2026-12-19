//! The economic calendar, from biquote's keyless `/api/calendar`: the important releases of every
//! economy, over the rolling window the provider keeps (about 90 days back and 90 ahead, measured
//! 2026-12-19). Through `service::net`, so the proxy setting applies.
//!
//! One answer holds at most [`PAGE`] events and names no next page, so the window is asked for in
//! stretches of [`STRETCH_DAYS`], and a stretch whose answer is full is halved and asked again.

#[cfg(test)]
mod tests;

use crate::model::calendar::{EconomicEvent, Unit};
use crate::service::net::http::{self, Retry};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use serde::Deserialize;
use std::collections::HashSet;

const URL: &str = "https://biquote.io/api/calendar";
/// The most the provider answers with.
const PAGE: usize = 500;
/// How far either side of today the provider keeps releases.
const WINDOW_DAYS: i64 = 92;
/// The days asked for at once: a month of important releases is well under a page.
const STRETCH_DAYS: i64 = 30;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Http(#[from] http::Error),
    #[error("the economic calendar answered something else")]
    Unreadable,
}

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
}

/// Every important release of the provider's window around `now_ms`, oldest first.
pub fn fetch(now_ms: i64) -> Result<Vec<EconomicEvent>, Error> {
    fetch_with(now_ms, &|url| {
        http::get_text(url, &[], Retry::Transient).map_err(Error::from)
    })
}

fn fetch_with(
    now_ms: i64,
    get: &dyn Fn(&str) -> Result<String, Error>,
) -> Result<Vec<EconomicEvent>, Error> {
    let today = now_ms.div_euclid(DAY_MS);
    let end = today + WINDOW_DAYS;
    let mut from = today - WINDOW_DAYS;
    let mut seen = HashSet::new();
    let mut events = Vec::new();
    while from < end {
        let to = (from + STRETCH_DAYS).min(end);
        stretch(from, to, get, &mut seen, &mut events)?;
        from = to;
    }
    events.sort_by_key(|event| event.at_ms);
    Ok(events)
}

/// The releases from day `from` to day `to`, both counted from 1970, into `events`.
fn stretch(
    from: i64,
    to: i64,
    get: &dyn Fn(&str) -> Result<String, Error>,
    seen: &mut HashSet<String>,
    events: &mut Vec<EconomicEvent>,
) -> Result<(), Error> {
    let url = format!(
        "{URL}?importance=high&limit={PAGE}&from={}&to={}",
        date(from),
        date(to)
    );
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&get(&url)?).map_err(|_| Error::Unreadable)?;
    // A full page may have left releases out; two days is as short as a stretch gets.
    if rows.len() >= PAGE && to - from > 2 {
        let half = from + (to - from) / 2;
        stretch(from, half, get, seen, events)?;
        return stretch(half, to, get, seen, events);
    }
    for row in rows {
        let Ok(row) = serde_json::from_value::<Row>(row) else {
            continue;
        };
        // Two stretches share their boundary day.
        if !seen.insert(row.id.clone()) {
            continue;
        }
        events.extend(event(row));
    }
    Ok(())
}

fn event(row: Row) -> Option<EconomicEvent> {
    if row.importance.as_deref() != Some("high") {
        return None;
    }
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
        exact_time: row.time_mode.as_deref().is_none_or(|mode| mode == "exact"),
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
