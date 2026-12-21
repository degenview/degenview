//! The pure part of `degenview_get_economic_events`: what a client asks of the economic calendar
//! and what it gets back. The releases are the ones charts mark and the calendar panel lists
//! (`degenview-calendar`); this filters them and writes them as a client reads them.

pub mod tools;

use degenview_calendar::{EconomicEvent, Importance, biquote};
use degenview_market_core::calendar::civil_from_days;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const DAY_MS: i64 = 86_400_000;

/// The least a release must be rated to be listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MinImportance {
    /// Only the releases charts mark.
    #[default]
    High,
    Medium,
    Low,
    /// Every row, holidays included.
    All,
}

impl MinImportance {
    fn admits(self, importance: Importance) -> bool {
        importance
            >= match self {
                Self::High => Importance::High,
                Self::Medium => Importance::Medium,
                Self::Low => Importance::Low,
                Self::All => Importance::None,
            }
    }
}

/// What a client asked, checked. Days are counted from 1970, in UTC.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub first: i64,
    pub last: i64,
    pub min_importance: MinImportance,
    /// The economies to list; `None` for every one.
    pub countries: Option<Vec<String>>,
    pub max_events: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EventOut {
    /// When it is published, `YYYY-MM-DDTHH:MM:SSZ` (UTC); only `YYYY-MM-DD` where the calendar
    /// knows no time of day.
    pub time: String,
    /// The economy's two-letter code: `us`, `eu`, `jp`.
    pub country: String,
    /// As the calendar names it.
    pub name: String,
    /// `high`, `medium`, `low` or `holiday`.
    pub importance: String,
    /// The calendar's category (`prices`, `jobs`, `money`, ...); null where it names none.
    pub category: Option<String>,
    /// Whether its time has passed. A release can be out and still lack its `actual`.
    pub released: bool,
    /// The figures as published (`2.9%`, `181K`); null where there is none.
    pub actual: Option<String>,
    pub forecast: Option<String>,
    /// The figure before this one, as last revised.
    pub prior: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EconomicEventsResult {
    /// The time of this answer, UTC.
    pub now: String,
    /// The first and last day listed, UTC, both whole.
    pub from: String,
    pub to: String,
    /// The economies listed; null for every one.
    pub countries: Option<Vec<String>>,
    /// Whether days asked for lie outside what the calendar holds, so their releases are missing.
    pub partial: bool,
    /// The first and last day the calendar holds whole, whatever was asked for.
    pub complete_from: String,
    pub complete_to: String,
    /// Oldest first.
    pub events: Vec<EventOut>,
    /// Releases that matched, which is more than `events` holds when it was cut short.
    pub matched: usize,
    pub notes: Vec<String>,
}

pub fn date(day: i64) -> String {
    let (year, month, day) = civil_from_days(day);
    format!("{year:04}-{month:02}-{day:02}")
}

fn instant(at_ms: i64) -> String {
    let secs = at_ms.rem_euclid(DAY_MS) / 1000;
    format!(
        "{}T{:02}:{:02}:{:02}Z",
        date(at_ms.div_euclid(DAY_MS)),
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

fn event_out(event: &EconomicEvent, now_ms: i64) -> EventOut {
    let figure = |value: Option<f64>| value.map(|value| event.figure(Some(value)));
    // A release of unknown time is not out until its date ends.
    let due = if event.exact_time {
        event.at_ms
    } else {
        (event.at_ms.div_euclid(DAY_MS) + 1) * DAY_MS
    };
    EventOut {
        time: if event.exact_time {
            instant(event.at_ms)
        } else {
            date(event.at_ms.div_euclid(DAY_MS))
        },
        country: event.country.clone(),
        name: event.name.clone(),
        importance: match event.importance {
            Importance::High => "high",
            Importance::Medium => "medium",
            Importance::Low => "low",
            Importance::None => "holiday",
        }
        .to_owned(),
        // The provider's own word for it, as serde writes it.
        category: event
            .sector
            .and_then(|sector| serde_json::to_value(sector).ok())
            .and_then(|word| word.as_str().map(str::to_owned)),
        released: due <= now_ms,
        actual: figure(event.actual),
        forecast: figure(event.forecast),
        prior: figure(event.prior),
    }
}

/// The answer to `query` from `releases`, which are oldest first.
pub fn result(query: &Query, releases: &[EconomicEvent], now_ms: i64) -> EconomicEventsResult {
    let matching: Vec<&EconomicEvent> = releases
        .iter()
        .filter(|event| query.min_importance.admits(event.importance))
        .filter(|event| {
            query
                .countries
                .as_ref()
                .is_none_or(|countries| countries.contains(&event.country))
        })
        .collect();
    let today = now_ms.div_euclid(DAY_MS);
    // The oldest day kept is kept only in part.
    let complete_from = today - biquote::HISTORY_DAYS + 1;
    let complete_to = today + biquote::SCHEDULE_DAYS;
    let mut notes = Vec::new();
    if query.first < complete_from {
        notes.push(format!(
            "The calendar keeps about {} days: releases before {} are missing here, which does \
             not mean there were none.",
            biquote::HISTORY_DAYS,
            date(complete_from)
        ));
    }
    if query.last > complete_to {
        notes.push(format!(
            "The schedule is not published that far ahead: days after {} may be missing releases.",
            date(complete_to)
        ));
    }
    // Cut at the far end from today: a range that starts in the past keeps what is still to come.
    let skipped = matching.len().saturating_sub(query.max_events);
    let start = matching
        .iter()
        .position(|event| event.at_ms >= now_ms)
        .unwrap_or(matching.len())
        .min(skipped);
    if skipped > 0 {
        notes.push(format!(
            "Only {} of {} releases are listed. Ask for fewer days, fewer countries or a higher \
             min_importance for the rest.",
            query.max_events,
            matching.len()
        ));
    }
    EconomicEventsResult {
        now: instant(now_ms),
        from: date(query.first),
        to: date(query.last),
        countries: query.countries.clone(),
        partial: query.first < complete_from || query.last > complete_to,
        complete_from: date(complete_from),
        complete_to: date(complete_to),
        events: matching
            .iter()
            .skip(start)
            .take(query.max_events)
            .map(|event| event_out(event, now_ms))
            .collect(),
        matched: matching.len(),
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_calendar::{Sector, Unit};

    fn release(at_ms: i64, country: &str, importance: Importance) -> EconomicEvent {
        EconomicEvent {
            at_ms,
            country: country.into(),
            name: "CPI YoY".into(),
            actual: None,
            forecast: Some(2.9),
            prior: Some(3.0),
            unit: Unit {
                percent: true,
                scale: None,
            },
            digits: 1,
            exact_time: true,
            importance,
            sector: Some(Sector::Prices),
        }
    }

    fn query() -> Query {
        Query {
            first: 0,
            last: 10,
            min_importance: MinImportance::High,
            countries: None,
            max_events: 100,
        }
    }

    #[test]
    fn rating_and_economy_narrow_the_list() {
        let releases = [
            release(0, "us", Importance::High),
            release(1, "eu", Importance::High),
            release(2, "us", Importance::Medium),
        ];
        assert_eq!(result(&query(), &releases, 0).matched, 2);
        let mut asked = query();
        asked.min_importance = MinImportance::Medium;
        asked.countries = Some(vec!["us".into()]);
        let answer = result(&asked, &releases, 0);
        assert_eq!(answer.events.len(), 2);
        assert!(answer.events.iter().all(|event| event.country == "us"));
    }

    #[test]
    fn a_release_is_written_as_published() {
        let answer = result(&query(), &[release(48_600_000, "us", Importance::High)], 0);
        let event = &answer.events[0];
        assert_eq!(event.time, "1970-01-01T13:30:00Z");
        assert_eq!(event.forecast.as_deref(), Some("2.9%"));
        assert_eq!(event.actual, None);
        assert!(!event.released);
    }

    #[test]
    fn a_release_of_unknown_time_is_out_only_when_its_date_ends() {
        let mut undated = release(DAY_MS, "us", Importance::High);
        undated.exact_time = false;
        let releases = [undated];
        let during = result(&query(), &releases, DAY_MS + 1);
        assert_eq!(during.events[0].time, "1970-01-02");
        assert!(!during.events[0].released);
        assert!(result(&query(), &releases, 2 * DAY_MS).events[0].released);
    }

    #[test]
    fn days_the_calendar_does_not_hold_are_said_to_be_missing() {
        let now = 1_000 * DAY_MS;
        let asked = |first, last| {
            let mut asked = query();
            (asked.first, asked.last) = (first, last);
            result(&asked, &[], now)
        };
        let whole = asked(911, 1_085);
        assert!(!whole.partial && whole.notes.is_empty(), "{whole:?}");
        let old = asked(910, 930);
        assert!(old.partial);
        assert_eq!(old.complete_from, date(911));
        assert!(old.notes[0].contains(&date(911)), "{old:?}");
        let far = asked(1_080, 1_086);
        assert!(far.partial);
        assert!(far.notes[0].contains(&date(1_085)), "{far:?}");
    }

    #[test]
    fn a_cut_list_keeps_what_is_still_to_come() {
        let releases: Vec<EconomicEvent> = (0..5)
            .map(|day| release(day * DAY_MS, "us", Importance::High))
            .collect();
        let mut asked = query();
        asked.max_events = 2;
        let listed = |now| {
            result(&asked, &releases, now)
                .events
                .into_iter()
                .map(|event| event.time)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            listed(2 * DAY_MS),
            [instant(2 * DAY_MS), instant(3 * DAY_MS)]
        );
        // Everything past: the newest two.
        assert_eq!(
            listed(9 * DAY_MS),
            [instant(3 * DAY_MS), instant(4 * DAY_MS)]
        );
        assert_eq!(result(&asked, &releases, 0).matched, 5);
    }
}
