use super::*;

#[test]
#[ignore = "asks biquote.io over the network"]
fn the_calendar_answers_with_releases() {
    let events = fetch(crate::clock::now_ms(), Importance::High).expect("the calendar answers");
    assert!(events.len() > 100, "{} releases", events.len());
    assert!(events.is_sorted_by_key(|event| event.at_ms));
    assert!(events.iter().any(|event| event.country == "us"));
    assert!(events.iter().any(|event| event.actual.is_some()));
    assert!(
        events
            .iter()
            .any(|event| event.at_ms > crate::clock::now_ms())
    );
}

#[test]
#[ignore = "asks biquote.io over the network"]
fn asking_from_medium_answers_with_the_high_releases_too() {
    let events = fetch(crate::clock::now_ms(), Importance::Medium).expect("the calendar answers");
    for rating in [Importance::Medium, Importance::High] {
        assert!(events.iter().any(|event| event.importance == rating));
    }
    assert!(
        events
            .iter()
            .all(|event| event.importance >= Importance::Medium)
    );
}

#[test]
#[ignore = "asks biquote.io over the network"]
fn a_week_and_the_economies_are_answered() {
    let today = crate::clock::now_ms().div_euclid(86_400_000);
    let monday = degenview_calendar::week::monday_of(today);
    let week = fetch_week(monday).expect("a week");
    assert!(week.len() > 50, "{} releases", week.len());
    assert!(week.iter().any(|event| event.sector.is_some()));
    let countries = fetch_countries().expect("economies");
    assert!(countries.iter().any(|country| country.code == "us"));
}

#[test]
fn a_range_nobody_waits_for_asks_the_provider_for_nothing() {
    let given_up = fetch_range(20_000, 20_060, true, &|| true);
    assert!(matches!(given_up, Err(Error::Fetch(_))), "{given_up:?}");
}
