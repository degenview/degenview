use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Runs `frames` of a window asking for the releases through `fetch`, until an answer is held.
fn ask(
    host: &CalendarHost,
    asked: &mut Asked<Vec<EconomicEvent>>,
    calls: &Arc<AtomicUsize>,
) -> Calendar {
    let ctx = egui::Context::default();
    let count = Arc::clone(calls);
    host.ask(&ctx, now_ms(), asked, releases_due, move || {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    })
}

#[test]
fn one_request_is_under_way_at_a_time_and_a_fresh_answer_is_not_asked_again() {
    let host = CalendarHost::default();
    let mut asked = Asked::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let started = std::time::Instant::now();
    while !ask(&host, &mut asked, &calls).answered {
        assert!(started.elapsed() < Duration::from_secs(10), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..3 {
        let known = ask(&host, &mut asked, &calls);
        assert!(known.answered && known.error.is_none());
    }
    assert!(asked.pending.is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_chart_marking_medium_releases_widens_the_one_list_for_good() {
    let mut state = State::default();
    state.marks.held.due_ms = i64::MAX;
    assert_eq!(state.marked_from(Importance::High), Importance::High);
    assert_eq!(state.marks.held.due_ms, i64::MAX);

    // The first one asks at once, whatever is still fresh.
    assert_eq!(state.marked_from(Importance::Medium), Importance::Medium);
    assert_eq!(state.marks.held.due_ms, 0);

    // Charts of either kind then share that list, without asking again for each.
    state.marks.held.due_ms = i64::MAX;
    for at_least in [Importance::High, Importance::Medium] {
        assert_eq!(state.marked_from(at_least), Importance::Medium);
    }
    assert_eq!(state.marks.held.due_ms, i64::MAX);
}
