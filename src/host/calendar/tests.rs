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
