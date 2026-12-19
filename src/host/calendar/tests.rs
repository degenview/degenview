use super::*;
use crate::model::calendar::Unit;

const NOW: i64 = 1_797_681_600_000;

fn release(at_ms: i64, forecast: Option<f64>, actual: Option<f64>) -> EconomicEvent {
    EconomicEvent {
        at_ms,
        country: "us".into(),
        name: "CPI".into(),
        actual,
        forecast,
        prior: None,
        unit: Unit::default(),
        digits: 1,
        exact_time: true,
        importance: Default::default(),
        sector: None,
    }
}

#[test]
fn a_release_that_is_due_is_asked_about_until_its_figure_is_in() {
    let out = [release(NOW - 60_000, Some(1.0), None)];
    assert_eq!(next_due(&out, NOW), NOW + AWAITING_MS);
    // In, or long past, or a speech with no figure to wait for.
    for events in [
        [release(NOW - 60_000, Some(1.0), Some(1.1))],
        [release(NOW - 2 * AWAITED_FOR_MS, Some(1.0), None)],
        [release(NOW - 60_000, None, None)],
    ] {
        assert_eq!(next_due(&events, NOW), NOW + FRESH_MS);
    }
    let soon = [release(NOW + 120_000, Some(1.0), None)];
    assert_eq!(next_due(&soon, NOW), NOW + 150_000);
    let tomorrow = [release(NOW + 86_400_000, Some(1.0), None)];
    assert_eq!(next_due(&tomorrow, NOW), NOW + FRESH_MS);
}

#[test]
fn a_failed_fetch_keeps_what_was_held() {
    let mut held: Held<Vec<EconomicEvent>> = Held::default();
    assert!(!held.calendar().answered);
    held.take(Ok(vec![release(NOW, None, None)]), NOW, releases_due);
    held.take(Err(Error::Unreadable), NOW, releases_due);
    let known = held.calendar();
    assert!(known.answered);
    assert_eq!(known.events.len(), 1);
    assert_eq!(known.error, Some(Error::Unreadable));
    assert_eq!(held.due_ms, NOW + RETRY_MS);
}
