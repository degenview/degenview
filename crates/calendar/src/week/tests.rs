use super::*;
use crate::Unit;

/// Monday 2026-12-21, in days from 1970.
const MONDAY: i64 = 20_808;

fn release(day: i64, country: &str, importance: Importance) -> EconomicEvent {
    EconomicEvent {
        // Noon UTC: the same day in any time zone the app may be in while testing.
        at_ms: day * DAY_MS + DAY_MS / 2,
        country: country.into(),
        name: "CPI".into(),
        actual: None,
        forecast: None,
        prior: None,
        unit: Unit::default(),
        digits: 1,
        exact_time: true,
        importance,
        sector: Some(Sector::Prices),
    }
}

#[test]
fn a_week_starts_on_monday() {
    for day in MONDAY..MONDAY + 7 {
        assert_eq!(monday_of(day), MONDAY);
    }
    assert_eq!(monday_of(MONDAY - 1), MONDAY - 7);
}

#[test]
fn the_filters_pick_economies_categories_and_importance() {
    let swiss = release(MONDAY, "ch", Importance::Low);
    let american = release(MONDAY, "us", Importance::High);
    let mut filters = Filters::default();
    assert!(filters.shows(&american) && !filters.shows(&swiss));
    // A pick adds to the top economies; alone it is the only one.
    filters.countries.insert("ch".into());
    assert!(filters.shows(&american) && filters.shows(&swiss));
    filters.top_economies = false;
    assert!(!filters.shows(&american) && filters.shows(&swiss));
    filters.countries.clear();
    assert!(filters.shows(&american) && filters.shows(&swiss));
    filters.high_only = true;
    assert!(filters.shows(&american) && !filters.shows(&swiss));
    filters.sectors.insert(Sector::Jobs);
    assert!(!filters.shows(&american));
    filters.sectors.insert(Sector::Prices);
    assert!(filters.shows(&american));
}

#[test]
fn releases_are_listed_day_by_day_within_the_week() {
    let releases = [
        release(MONDAY + 2, "us", Importance::Low),
        release(MONDAY, "us", Importance::Low),
        release(MONDAY + 2, "de", Importance::Low),
        release(MONDAY - 1, "us", Importance::Low),
        release(MONDAY + 7, "us", Importance::Low),
    ];
    let listed = days(&releases, MONDAY, &Filters::default(), |_| 0);
    let shape: Vec<(i64, usize)> = listed
        .iter()
        .map(|(day, rows)| (*day, rows.len()))
        .collect();
    assert_eq!(shape, [(MONDAY, 1), (MONDAY + 2, 2)]);
}

/// Sunday 23:30 UTC is Monday an hour east, and a release of a date alone keeps its date anywhere.
#[test]
fn a_release_is_listed_on_its_day_in_the_charts_zone() {
    let at_ms = (MONDAY - 1) * DAY_MS + DAY_MS - 1_800_000;
    let timed = EconomicEvent {
        at_ms,
        ..release(MONDAY, "us", Importance::Low)
    };
    let dated = EconomicEvent {
        exact_time: false,
        ..timed.clone()
    };
    let east = |_| 3_600;
    assert_eq!(day_of(&timed, |_| 0), MONDAY - 1);
    assert_eq!(day_of(&timed, east), MONDAY);
    assert_eq!(day_of(&dated, east), MONDAY - 1);
}

#[test]
fn a_days_releases_are_listed_by_time_and_those_of_one_time_as_held() {
    let at = |hour: i64, country: &str| EconomicEvent {
        at_ms: MONDAY * DAY_MS + hour * 3_600_000,
        ..release(MONDAY, country, Importance::Low)
    };
    let held = [at(14, "us"), at(8, "jp"), at(14, "de"), at(9, "gb")];
    let listed = days(&held, MONDAY, &Filters::default(), |_| 0);
    let order: Vec<&str> = listed[0].1.iter().map(|one| one.country.as_str()).collect();
    assert_eq!(order, ["jp", "gb", "us", "de"]);
}
