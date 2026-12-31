use super::*;
use degenview_market_core::news::NewsFeed;
use std::sync::Arc;

fn news(loading: bool, stories: &[(&str, i64)]) -> News {
    News {
        articles: Arc::new(
            stories
                .iter()
                .map(|(id, published_ms)| Article {
                    id: (*id).to_owned(),
                    feed: NewsFeed::Yahoo,
                    publisher: "p".to_owned(),
                    headline: (*id).to_owned(),
                    body: String::new(),
                    url: None,
                    published_ms: *published_ms,
                    tickers: Vec::new(),
                })
                .collect(),
        ),
        loading,
        ..News::default()
    }
}

#[test]
fn only_what_comes_after_the_first_complete_list_is_new() {
    let mut state = PanelState::default();
    let query = Query::Everything;
    state.note_arrivals(&query, &news(true, &[("a", 10)]), 0.0);
    // A slower feed's stories are not arrivals.
    state.note_arrivals(&query, &news(false, &[("b", 20), ("a", 10)]), 1.0);
    assert_eq!(state.flash("b", 1.0), None);
    let fresh = news(false, &[("c", 30), ("b", 20), ("a", 10), ("old", 5)]);
    state.note_arrivals(&query, &fresh, 2.0);
    assert!(state.flash("c", 2.3).is_some());
    assert_eq!(state.flash("old", 2.3), None);
    assert_eq!(state.flash("c", 2.0 + FLASH_SECS * FLASHES), None);
}

#[test]
fn another_list_starts_over() {
    let mut state = PanelState::default();
    state.note_arrivals(&Query::Everything, &news(false, &[("a", 10)]), 0.0);
    let other = Query::About(Vec::new());
    state.note_arrivals(&other, &news(false, &[("z", 99)]), 1.0);
    assert_eq!(state.flash("z", 1.0), None);
}

#[test]
fn older_stories_are_asked_for_once_until_the_end_is_come_back_to() {
    let mut state = PanelState::default();
    let mut held = news(false, &[("a", 10)]);
    held.more = true;
    assert!(state.wants_older(&held, 1, true));
    // The page added nothing listed.
    assert!(!state.wants_older(&held, 1, true));
    assert!(!state.wants_older(&held, 1, false));
    assert!(state.wants_older(&held, 1, true));
    // One that failed is asked for again where the end stays in sight.
    held.older_failed = true;
    assert!(state.wants_older(&held, 1, true));
    held.older_failed = false;
    assert!(state.wants_older(&held, 9, true));
    // A list that started over is shorter than when it was last asked for.
    assert!(state.wants_older(&held, 2, true));
}
