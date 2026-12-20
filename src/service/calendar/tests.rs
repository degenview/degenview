use super::*;

#[test]
#[ignore = "asks biquote.io over the network"]
fn the_calendar_answers_with_releases() {
    let events = fetch(crate::clock::now_ms()).expect("the calendar answers");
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
