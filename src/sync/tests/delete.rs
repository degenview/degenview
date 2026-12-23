//! A delete made on one Mac meeting an edit made on another: the edit wins, and both Macs and the
//! cloud end up holding the same thing.

use super::apply::{layout_of, outbox_len, pair, put, put_layouts, rows, settle, watchlist};
use super::core::{Mac, mac};
use crate::model::{Anchor, Drawing, DrawingStyle, Tool};
use crate::sync::engine::account::resolve_remote_deletion;
use crate::sync::engine::core::{PauseReason, Phase};
use crate::sync::transport::mock::{Fault, MockCloud};
use crate::sync::transport::{
    AccountChange, ErrorKind, SentDeleted, SentSaved, TransportCommand, TransportEvent,
};
use serde_json::Value;

fn trend(id: u64) -> Drawing {
    let at = |time_ms, price| Anchor { time_ms, price };
    let anchors = [at(1, 1.0), at(2, 2.0)];
    Drawing::build(Tool::TrendLine, id, &anchors, DrawingStyle::default()).unwrap()
}

fn names(mac: &Mac, table: &str) -> Vec<String> {
    rows(mac, table)
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_string())
        .collect()
}

fn drawing_count(mac: &Mac) -> usize {
    rows(mac, "saved_view")
        .iter()
        .flat_map(|row| row["charts"].as_array().unwrap())
        .filter_map(|chart| chart.get("drawings").and_then(Value::as_array))
        .map(Vec::len)
        .sum()
}

/// Two Macs that both hold one layout with a drawing, and have caught up.
fn with_a_layout() -> (MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout_of(10, "Main", &[trend(1)])]);
    settle(&mut a, &mut b);
    assert_eq!(names(&b, "saved_view"), ["Main"]);
    assert_eq!(drawing_count(&b), 1);
    (cloud, a, b)
}

fn assert_layout_everywhere(cloud: &MockCloud, a: &Mac, b: &Mac, name: &str) {
    for mac in [a, b] {
        assert_eq!(names(mac, "saved_view"), [name]);
        assert_eq!(drawing_count(mac), 1, "a layout brings its drawings back");
        assert_eq!(outbox_len(mac), 0);
    }
    assert_eq!(cloud.names().len(), 2, "{:?}", cloud.names());
}

#[test]
fn a_queued_delete_does_not_take_a_rename_this_mac_has_not_seen() {
    let (cloud, mut a, mut b) = with_a_layout();
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1)])]);
    a.run();
    put_layouts(&b, &[]);
    b.core.request_sync();
    b.run();
    assert_eq!(cloud.delete_attempts(), 0);
    settle(&mut a, &mut b);
    assert_layout_everywhere(&cloud, &a, &b, "Renamed");
}

#[test]
fn a_delete_looks_for_other_macs_edits_before_it_is_sent() {
    let (cloud, mut a, mut b) = with_a_layout();
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1)])]);
    a.run();
    put_layouts(&b, &[]);
    // No Sync Now and no poll: only the upload pass that follows the delete.
    b.run();
    assert_eq!(cloud.delete_attempts(), 0);
    settle(&mut a, &mut b);
    assert_layout_everywhere(&cloud, &a, &b, "Renamed");
}

#[test]
fn a_delete_waits_for_a_fetch_already_on_its_way() {
    let (cloud, mut a, mut b) = with_a_layout();
    b.core.poll();
    put_layouts(&b, &[]);
    // The upload pass runs before the poll's answer has been read.
    b.core.tick();
    assert_eq!(cloud.delete_attempts(), 0);
    b.run();
    assert_eq!(cloud.delete_attempts(), 2, "sent once caught up");
    settle(&mut a, &mut b);
    assert!(rows(&a, "saved_view").is_empty() && rows(&b, "saved_view").is_empty());
    assert!(cloud.names().is_empty());
}

#[test]
fn a_delete_of_something_nobody_edited_stands_when_its_record_is_fetched_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    // CloudKit may hand a Mac its own upload back.
    b.core.transport_mut().echo_own = true;
    put(&b, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    b.run();
    put(&b, &[]);
    settle(&mut a, &mut b);
    assert!(rows(&a, "watchlist").is_empty() && rows(&b, "watchlist").is_empty());
    assert!(cloud.names().is_empty());
}

#[test]
fn a_queued_delete_of_a_plain_row_is_withdrawn_by_an_edit() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(&a, &[watchlist(10, "Renamed", &[(1, "AAA")], false)]);
    a.run();
    put(&b, &[]);
    settle(&mut a, &mut b);
    assert_eq!(names(&a, "watchlist"), ["Renamed"]);
    assert_eq!(names(&b, "watchlist"), ["Renamed"]);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_delete_confirmed_after_the_row_came_back_uploads_it_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // A delete the engine was still holding goes out although the row is here again.
    cloud.delete_from_elsewhere("watchlist.10", "Mac B");
    b.deliver(TransportEvent::Sent {
        saved: Vec::new(),
        deleted: vec![SentDeleted {
            outbox_seq: 9_999,
            name: "watchlist.10".into(),
        }],
        failed: Vec::new(),
    });
    b.run();
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(outbox_len(&b), 0);
    settle(&mut a, &mut b);
    assert_eq!(names(&a, "watchlist"), ["Tech"]);
    assert_eq!(names(&b, "watchlist"), ["Tech"]);
}

#[test]
fn a_drawing_edit_alone_does_not_bring_back_a_deleted_layout_or_leave_a_stray_record() {
    let (cloud, mut a, mut b) = with_a_layout();
    let moved = {
        let at = |time_ms, price| Anchor { time_ms, price };
        let anchors = [at(1, 9.0), at(2, 9.0)];
        Drawing::build(Tool::TrendLine, 1, &anchors, DrawingStyle::default()).unwrap()
    };
    put_layouts(&a, &[layout_of(10, "Main", &[moved])]);
    a.run();
    put_layouts(&b, &[]);
    settle(&mut a, &mut b);
    assert!(rows(&a, "saved_view").is_empty() && rows(&b, "saved_view").is_empty());
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_record_from_a_newer_version_withdraws_the_queued_delete() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let mut newer = cloud.record("watchlist.10").unwrap();
    newer.schema_version += 1;
    cloud.put_from_elsewhere(newer, "Mac C");
    put(&b, &[]);
    b.core.request_sync();
    b.run();
    assert_eq!(cloud.delete_attempts(), 0);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn an_edit_after_a_withdrawn_delete_still_arrives() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // B's delete counts a revision of its own before it is withdrawn.
    put(&a, &[watchlist(10, "Second", &[(1, "AAA")], false)]);
    a.run();
    put(&b, &[watchlist(10, "Mine", &[(1, "AAA")], false)]);
    put(&b, &[]);
    settle(&mut a, &mut b);
    assert_eq!(names(&b, "watchlist"), ["Second"]);
    put(&a, &[watchlist(10, "Third", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(names(&b, "watchlist"), ["Third"]);
}

#[test]
fn the_end_of_an_old_fetch_does_not_make_a_catch_up_from_scratch_delete_anything() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    b.core.request_sync();
    let old = last_fetch(&mut b);
    b.core.transport_mut().take_events();
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // A fetch the replaced engine was running reports its end before the new engine is ready.
    b.deliver(TransportEvent::FetchComplete { id: old });
    assert_eq!(names(&b, "watchlist"), ["Tech"]);
    b.run();
    assert_eq!(names(&b, "watchlist"), ["Tech"]);
}

#[test]
fn results_arriving_do_not_start_a_second_fetch() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    let asked = |mac: &mut Mac| {
        let commands = &mac.core.transport_mut().commands;
        commands
            .iter()
            .filter(|command| matches!(command, TransportCommand::Fetch { .. }))
            .count()
    };
    let before = asked(&mut b);
    b.core.poll();
    b.deliver(TransportEvent::State(vec![0; 8]));
    b.core.poll();
    assert_eq!(asked(&mut b), before + 1);
}

#[test]
fn a_failed_catch_up_from_scratch_removes_nothing_until_one_succeeds() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Gone", &[(2, "BBB")], false),
        ],
    );
    settle(&mut a, &mut b);
    // Deleted elsewhere so long ago that only a catch-up from scratch can tell.
    cloud.delete_from_elsewhere("watchlist.11", "Mac C");
    cloud.compact_deletions();
    cloud.inject(Fault::Fetch(ErrorKind::Network));
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    b.run();
    assert_eq!(names(&b, "watchlist"), ["Kept", "Gone"]);
    b.core.request_sync();
    b.run();
    assert_eq!(names(&b, "watchlist"), ["Kept"]);
}

#[test]
fn fetches_that_keep_failing_are_shown_until_one_succeeds() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    for _ in 0..3 {
        cloud.inject(Fault::Fetch(ErrorKind::Unknown));
    }
    for attempt in 1..=3 {
        a.core.request_sync();
        a.run();
        let shown = matches!(a.phase(), Phase::Error(ErrorKind::Unknown));
        assert_eq!(shown, attempt == 3, "attempt {attempt}: {:?}", a.phase());
    }
    assert!(a.core.status().last_error.is_some());
    a.core.request_sync();
    a.run();
    assert_eq!(a.phase(), Phase::UpToDate);
    assert_eq!(a.core.status().last_error, None);
}

#[test]
fn an_upload_that_lands_does_not_hide_failing_fetches() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    cloud.inject(Fault::Fetch(ErrorKind::Permission));
    a.core.request_sync();
    a.run();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    a.run();
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(a.phase(), Phase::Error(ErrorKind::Permission));
}

#[test]
fn a_fetch_that_got_through_ends_the_wait_for_the_network() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    cloud.inject(Fault::Fetch(ErrorKind::Network));
    a.core.request_sync();
    a.run();
    assert_eq!(a.phase(), Phase::WaitingForNetwork);
    a.core.request_sync();
    a.run();
    assert_eq!(a.phase(), Phase::UpToDate);
}

#[test]
fn a_delete_waits_out_a_failed_fetch() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&b, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    cloud.inject(Fault::Fetch(ErrorKind::Network));
    put(&b, &[]);
    b.run();
    b.run();
    assert_eq!(cloud.delete_attempts(), 0);
    assert_eq!(outbox_len(&b), 1);
    settle(&mut a, &mut b);
    assert_eq!(cloud.delete_attempts(), 1);
    assert!(cloud.names().is_empty());
}

#[test]
fn quitting_before_a_revived_layout_is_fetched_again_does_not_lose_its_drawings() {
    let (cloud, mut a, mut b) = with_a_layout();
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1)])]);
    a.run();
    put_layouts(&b, &[]);
    b.core.request_sync();
    for event in b.core.transport_mut().take_events() {
        if matches!(event, TransportEvent::Fetched { .. }) {
            b.deliver(event);
        }
    }
    b.relaunch(&cloud, "Mac B");
    b.core.start();
    b.relaunch(&cloud, "Mac B");
    b.start();
    settle(&mut a, &mut b);
    assert_layout_everywhere(&cloud, &a, &b, "Renamed");
}

fn last_fetch(mac: &mut Mac) -> u64 {
    let commands = &mac.core.transport_mut().commands;
    commands
        .iter()
        .rev()
        .find_map(|command| match command {
            TransportCommand::Fetch { id } => Some(*id),
            _ => None,
        })
        .expect("a fetch was asked for")
}

#[test]
fn a_late_answer_to_an_earlier_fetch_does_not_let_a_newer_delete_go() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    b.core.request_sync();
    let earlier = last_fetch(&mut b);
    b.core.transport_mut().take_events();
    // The account signs in again while that fetch runs, and the list is deleted.
    put(&b, &[]);
    b.deliver(TransportEvent::AccountChange(AccountChange::SignIn {
        user_hash: "acct".into(),
    }));
    assert_ne!(last_fetch(&mut b), earlier);
    b.core.transport_mut().take_events();
    b.deliver(TransportEvent::FetchComplete { id: earlier });
    assert_eq!(cloud.delete_attempts(), 0);
    assert_eq!(outbox_len(&b), 1, "the delete still waits");
}

#[test]
fn a_replaced_engines_checkpoint_is_not_saved() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let saved = |mac: &Mac| {
        let store = mac.store.lock().unwrap();
        store.sync_state().unwrap().unwrap().engine_state
    };
    assert!(saved(&b).is_some());
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // Sent by the old engine before the new one is ready.
    b.deliver(TransportEvent::State(vec![0; 8]));
    assert_eq!(saved(&b), None);
}

#[test]
fn a_save_over_the_same_content_at_a_newer_revision_is_not_stale_elsewhere() {
    let (cloud, mut a, mut b) = with_a_layout();
    put_layouts(&b, &[layout_of(10, "Two", &[trend(1)])]);
    settle(&mut a, &mut b);
    // The same content again under a later revision, as the upload after a revival leaves it.
    for name in ["Other", "Two", "Other", "Two"] {
        put_layouts(&a, &[layout_of(10, name, &[trend(1)])]);
    }
    a.run();
    // B has not fetched that, so its next rename meets it as a conflict.
    put_layouts(&b, &[layout_of(10, "Three", &[trend(1)])]);
    b.run();
    settle(&mut a, &mut b);
    assert_layout_everywhere(&cloud, &a, &b, "Three");
}

#[test]
fn after_a_lost_acknowledgement_the_next_edit_from_elsewhere_still_arrives() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.start();
    put(&b, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    // The upload reaches iCloud; B is quit before it hears so.
    b.core.tick();
    b.relaunch(&cloud, "Mac B");
    put(&b, &[watchlist(10, "Other", &[(1, "AAA")], false)]);
    put(&b, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    b.start();
    settle(&mut a, &mut b);
    assert_eq!(names(&a, "watchlist"), ["One"]);
    put(&a, &[watchlist(10, "Two", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(names(&b, "watchlist"), ["Two"]);
}

#[test]
fn an_answer_to_a_send_the_core_gave_up_on_is_not_credited_to_the_next_one() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(&b, &[watchlist(10, "Two", &[(1, "AAA")], false)]);
    b.core.tick();
    let old = b.core.transport_mut().take_events();
    // A new engine: what was on its way is sent again.
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    for event in old {
        if matches!(event, TransportEvent::Sent { .. }) {
            b.deliver(event);
        }
    }
    assert_eq!(outbox_len(&b), 1, "the second send is still unanswered");
    settle(&mut a, &mut b);
    assert_eq!(names(&a, "watchlist"), ["Two"]);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn what_this_mac_uploads_during_a_catch_up_is_not_taken_for_deleted() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Old", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // The catch-up hands over what iCloud holds, then fails before its end.
    for event in b.core.transport_mut().take_events() {
        match event {
            TransportEvent::FetchComplete { id } => b.deliver(TransportEvent::FetchFailed {
                id,
                kind: ErrorKind::Network,
                message: String::new(),
            }),
            event => b.deliver(event),
        }
    }
    // Made and uploaded before the rest is fetched, so no fetch lists it.
    put(
        &b,
        &[
            watchlist(10, "Old", &[(1, "AAA")], false),
            watchlist(11, "New", &[(2, "BBB")], false),
        ],
    );
    b.run();
    b.core.request_sync();
    b.run();
    assert_eq!(cloud.names(), ["watchlist.10", "watchlist.11"]);
    assert_eq!(names(&b, "watchlist"), ["Old", "New"]);
}

#[test]
fn quitting_during_a_catch_up_does_not_forget_what_was_deleted() {
    // Quit before anything is answered, or with the removals worked out but not yet applied.
    for answered in [false, true] {
        let (cloud, mut a, mut b) = pair();
        a.core.start();
        b.core.start();
        put(
            &a,
            &[
                watchlist(10, "Kept", &[(1, "AAA")], false),
                watchlist(11, "Gone", &[(2, "BBB")], false),
            ],
        );
        settle(&mut a, &mut b);
        cloud.delete_from_elsewhere("watchlist.11", "Mac C");
        cloud.compact_deletions();
        b.deliver(TransportEvent::Error {
            kind: ErrorKind::ChangeTokenExpired,
            message: String::new(),
        });
        if answered {
            for event in b.core.transport_mut().take_events() {
                b.hold_applies |= matches!(event, TransportEvent::FetchComplete { .. });
                b.deliver(event);
            }
            assert_eq!(names(&b, "watchlist"), ["Kept", "Gone"]);
            b.hold_applies = false;
        }
        b.relaunch(&cloud, "Mac B");
        b.start();
        assert_eq!(names(&b, "watchlist"), ["Kept"], "answered: {answered}");
    }
}

#[test]
fn an_upload_confirmed_while_its_removal_waits_to_apply_is_kept() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Two", &[(2, "BBB")], false),
        ],
    );
    settle(&mut a, &mut b);
    cloud.delete_from_elsewhere("watchlist.11", "Mac C");
    cloud.compact_deletions();
    put(
        &b,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Edited", &[(2, "BBB")], false),
        ],
    );
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // The catch-up works out what to remove, and the edit is uploaded before that is applied.
    b.hold_applies = true;
    for _ in 0..3 {
        b.advance(60_000);
        b.run();
    }
    assert_eq!(cloud.names(), ["watchlist.10", "watchlist.11"]);
    b.apply_waiting();
    settle(&mut a, &mut b);
    assert_eq!(names(&b, "watchlist"), ["Kept", "Edited"]);
    assert_eq!(names(&a, "watchlist"), ["Kept", "Edited"]);
}

#[test]
fn a_replaced_engine_stays_unheard_until_the_newest_one_is_ready() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let saved = |mac: &Mac| {
        let store = mac.store.lock().unwrap();
        store.sync_state().unwrap().unwrap().engine_state
    };
    let expired = || TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    };
    // Expired twice before either new engine has answered.
    b.deliver(expired());
    b.deliver(expired());
    b.deliver(TransportEvent::Ready);
    // From the first replacement, itself replaced by now.
    b.deliver(TransportEvent::State(vec![0; 8]));
    assert_eq!(saved(&b), None);
}

#[test]
fn a_catch_up_also_covers_what_was_still_waiting_to_apply() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Kept", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(
        &a,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Gone", &[(2, "BBB")], false),
        ],
    );
    a.run();
    b.hold_applies = true;
    b.core.request_sync();
    b.run();
    cloud.delete_from_elsewhere("watchlist.11", "Mac C");
    cloud.compact_deletions();
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    b.run();
    b.apply_waiting();
    assert_eq!(names(&b, "watchlist"), ["Kept"]);
}

#[test]
fn what_a_replaced_engine_listed_does_not_count_for_the_catch_up() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Two", &[(2, "BBB")], false),
        ],
    );
    settle(&mut a, &mut b);
    put(
        &a,
        &[
            watchlist(10, "Kept", &[(1, "AAA")], false),
            watchlist(11, "Gone", &[(2, "BBB")], false),
        ],
    );
    a.run();
    b.core.request_sync();
    let old = b.core.transport_mut().take_events();
    cloud.delete_from_elsewhere("watchlist.11", "Mac C");
    cloud.compact_deletions();
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // What the old engine had fetched arrives before the new one is ready.
    for event in old {
        b.deliver(event);
    }
    b.run();
    assert_eq!(names(&b, "watchlist"), ["Kept"]);
}

/// Two Macs holding two lists, after which a third deletes all data in iCloud.
fn wiped() -> (MockCloud, Mac) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "One", &[(1, "AAA")], false),
            watchlist(11, "Two", &[(2, "BBB")], false),
        ],
    );
    settle(&mut a, &mut b);
    cloud.delete_zone();
    (cloud, b)
}

fn assert_kept_and_paused(b: &Mac, when: &str) {
    assert_eq!(names(b, "watchlist"), ["One", "Two"], "{when}");
    assert_eq!(
        b.phase(),
        Phase::Paused(PauseReason::RemoteDataDeleted),
        "{when}"
    );
}

#[test]
fn a_catch_up_that_finds_the_data_deleted_removes_nothing() {
    let (cloud, mut b) = wiped();
    // Away so long that it starts from scratch.
    b.advance(61 * 24 * 60 * 60 * 1_000);
    b.relaunch(&cloud, "Mac B");
    b.start();
    assert_kept_and_paused(&b, "at launch");
}

#[test]
fn deleted_cloud_data_is_still_asked_about_after_a_quit() {
    let (cloud, mut b) = wiped();
    b.core.request_sync();
    b.run();
    assert_kept_and_paused(&b, "when found");
    // The checkpoint has moved past the news; the question has not been answered.
    for launch in ["the next launch", "a launch after a long break"] {
        b.relaunch(&cloud, "Mac B");
        b.start();
        assert_kept_and_paused(&b, launch);
        assert!(cloud.names().is_empty(), "{launch}");
        b.advance(61 * 24 * 60 * 60 * 1_000);
    }
    resolve_remote_deletion(&b.store.lock().unwrap(), true).unwrap();
    b.relaunch(&cloud, "Mac B");
    b.start();
    assert_ne!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
}

#[test]
fn an_upload_does_not_quietly_bring_deleted_data_back() {
    for relaunched in [false, true] {
        let (cloud, mut b) = wiped();
        if relaunched {
            b.relaunch(&cloud, "Mac B");
            b.core.start();
        }
        // Edited before anything has been fetched since the data was deleted.
        put(
            &b,
            &[
                watchlist(10, "One", &[(1, "AAA")], false),
                watchlist(11, "Two", &[(2, "BBB")], false),
                watchlist(12, "Later", &[(3, "CCC")], false),
            ],
        );
        for _ in 0..3 {
            b.run();
            b.advance(60_000);
        }
        assert!(cloud.names().is_empty(), "relaunched: {relaunched}");
        assert_eq!(
            b.phase(),
            Phase::Paused(PauseReason::RemoteDataDeleted),
            "relaunched: {relaunched}"
        );
    }
}

#[test]
fn a_zone_that_was_never_made_is_made_for_the_first_upload() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    // Joined with nothing to send, so nothing ever created it.
    cloud.delete_zone_contents();
    put(&a, &[watchlist(10, "First", &[(1, "AAA")], false)]);
    for _ in 0..3 {
        a.run();
        a.advance(60_000);
    }
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(a.phase(), Phase::UpToDate);
}

#[test]
fn a_missing_zone_that_once_held_this_macs_items_was_deleted() {
    let (cloud, mut b) = wiped();
    b.core.request_sync();
    b.run();
    // As the previous version left it: the news fetched past, and the question not kept.
    b.store
        .lock()
        .unwrap()
        .remove_setting("sync.cloud_data_deleted")
        .unwrap();
    b.relaunch(&cloud, "Mac B");
    b.start();
    put(&b, &[watchlist(10, "Edited", &[(1, "AAA")], false)]);
    b.run();
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
    assert_eq!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
}

#[test]
fn an_answered_question_does_not_come_back_when_sync_is_turned_on_again() {
    let (_cloud, mut b) = wiped();
    b.core.request_sync();
    b.run();
    assert_kept_and_paused(&b, "when found");
    resolve_remote_deletion(&b.store.lock().unwrap(), false).unwrap();
    b.core.stop();
    // Turned on again without quitting.
    b.store
        .lock()
        .unwrap()
        .execute_raw("UPDATE sync_state SET enabled = 1")
        .unwrap();
    b.core.start();
    assert_ne!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
}

#[test]
fn a_fetch_or_an_error_reporting_the_zone_missing_does_not_remake_it() {
    let missing = || "Zone does not exist".to_string();
    let events = [
        TransportEvent::Error {
            kind: ErrorKind::ZoneNotFound,
            message: missing(),
        },
        TransportEvent::FetchFailed {
            id: u64::MAX,
            kind: ErrorKind::ZoneNotFound,
            message: missing(),
        },
    ];
    for event in events {
        let (cloud, mut b) = wiped();
        b.deliver(event);
        b.run();
        assert!(cloud.names().is_empty(), "{:?}", cloud.names());
        assert_eq!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
    }
}

#[test]
fn a_mac_with_nothing_of_its_own_in_icloud_does_not_remake_deleted_data() {
    let (cloud, mut a, _b) = pair();
    a.core.start();
    a.run();
    cloud.delete_zone();
    put(&a, &[watchlist(10, "New", &[(1, "AAA")], false)]);
    for _ in 0..3 {
        a.run();
        a.advance(60_000);
    }
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
    assert_eq!(a.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
}

#[test]
fn an_encrypted_data_reset_met_first_by_an_upload_uploads_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut lists = vec![watchlist(10, "Kept", &[(1, "AAA")], false)];
    put(&a, &lists);
    settle(&mut a, &mut b);
    cloud.reset_encrypted_data();
    lists.push(watchlist(11, "Later", &[(2, "BBB")], false));
    put(&a, &lists);
    for _ in 0..4 {
        a.run();
        a.advance(60_000);
    }
    assert_eq!(a.phase(), Phase::UpToDate);
    assert_eq!(cloud.names(), ["watchlist.10", "watchlist.11"]);
}

#[test]
fn an_upload_that_goes_through_settles_that_the_zone_is_there() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // A refusal from before the zone was made, answered only after a later upload went through.
    let _ = a.core.handle(TransportEvent::SendFailed {
        kind: ErrorKind::ZoneNotFound,
        message: "Zone does not exist".into(),
    });
    a.deliver(TransportEvent::Sent {
        saved: vec![SentSaved {
            outbox_seq: -1,
            name: "watchlist.10".into(),
            system_fields: Vec::new(),
        }],
        deleted: Vec::new(),
        failed: Vec::new(),
    });
    a.run();
    assert_eq!(a.phase(), Phase::UpToDate);
}

/// As for a portfolio's transactions: a drawing the deleting Mac did not yet have stays in
/// iCloud, and a Mac that dropped its copy with the layout must get it back with the layout.
#[test]
fn a_drawing_dropped_with_a_deleted_layout_returns_with_it() {
    let (cloud, mut a, mut b) = with_a_layout();
    let mut c = mac(&cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    c.core.start();
    c.run();
    put_layouts(&b, &[layout_of(10, "Main", &[trend(1), trend(2)])]);
    settle(&mut a, &mut b);
    assert_eq!(drawing_count(&a), 2);

    // Mac A renames it while Mac C, which has not seen the new drawing, deletes it.
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1), trend(2)])]);
    put_layouts(&c, &[]);
    c.core.request_sync();
    c.run();
    b.core.request_sync();
    b.run();
    assert!(names(&b, "saved_view").is_empty());

    for _ in 0..2 {
        settle(&mut a, &mut b);
        c.core.request_sync();
        c.run();
    }
    for mac in [&a, &b, &c] {
        assert_eq!(names(mac, "saved_view"), ["Renamed"]);
        assert_eq!(drawing_count(mac), 2);
    }
}

/// An upload already on its way when a layout's deletion is applied still lands, so iCloud holds
/// a drawing this Mac has just dropped. Its own uploads are not sent back to it.
#[test]
fn a_drawing_that_lands_after_its_layout_was_dropped_returns_with_it() {
    let (cloud, mut a, mut b) = with_a_layout();
    let mut c = mac(&cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    c.core.start();
    c.run();
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1)])]);
    put_layouts(&c, &[]);
    c.core.request_sync();
    c.run();

    // Mac B draws, and hears of the deletion before it hears that the drawing was taken.
    put_layouts(&b, &[layout_of(10, "Main", &[trend(1), trend(2)])]);
    b.core.transport_mut().manual = true;
    b.core.request_sync();
    let mut events = Vec::new();
    loop {
        while b.core.transport_mut().run_command() {}
        while let Some(event) = b.core.transport_mut().take_event() {
            events.push(event);
        }
        if events.is_empty() {
            break;
        }
        events.sort_by_key(|event| matches!(event, TransportEvent::Sent { .. }));
        for event in events.drain(..) {
            b.deliver(event);
        }
    }
    b.core.transport_mut().manual = false;
    assert!(names(&b, "saved_view").is_empty());
    assert_eq!(outbox_len(&b), 0);

    for _ in 0..2 {
        settle(&mut a, &mut b);
        c.core.request_sync();
        c.run();
    }
    for mac in [&a, &b, &c] {
        assert_eq!(names(mac, "saved_view"), ["Renamed"]);
        assert_eq!(drawing_count(mac), drawing_count(&a));
    }
    assert_eq!(drawing_count(&b), 2);
}

#[test]
fn a_delete_stays_queued_when_an_earlier_upload_is_confirmed_after_it() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    a.core.transport_mut().manual = true;
    a.core.request_sync();
    while a.core.transport_mut().run_command() {}
    assert_eq!(cloud.names(), ["watchlist.10"]);
    // Deleted here before the engine reads that the upload was taken.
    put(&a, &[]);
    a.core.transport_mut().manual = false;
    a.run();
    settle(&mut a, &mut b);
    assert!(rows(&a, "watchlist").is_empty() && rows(&b, "watchlist").is_empty());
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
    assert_eq!(outbox_len(&a), 0);
}

/// The delete queued here stays queued when another Mac's deletion of the same item is applied.
/// It is only sent after a later look at iCloud, so what has been uploaded again since is seen
/// first and kept.
#[test]
fn a_deletion_met_by_the_same_delete_here_does_not_take_a_later_upload() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let record = cloud.record("watchlist.10").unwrap();
    put(&a, &[]);
    for _ in 0..3 {
        a.core.request_sync();
        a.run();
    }
    assert!(cloud.names().is_empty());
    // Mac B's answer with the deletion is on its way when it deletes the list itself, and the
    // list is uploaded again before Mac B reads it.
    b.core.poll();
    put(&b, &[]);
    cloud.put_from_elsewhere(record, "Mac C");
    b.run();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(names(&a, "watchlist"), ["Tech"]);
    assert_eq!(names(&b, "watchlist"), ["Tech"]);
    assert_eq!(outbox_len(&b), 0);
}

fn drawing_record(cloud: &MockCloud) -> String {
    cloud
        .names()
        .into_iter()
        .find(|name| name.starts_with("layoutdrawing."))
        .unwrap()
}

/// The upload may be answered only after the layout is back here, with nothing more to fetch.
#[test]
fn a_drawing_that_lands_after_its_layout_returned_is_applied_at_once() {
    let (cloud, mut a, mut b) = with_a_layout();
    let mut c = mac(&cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    c.core.start();
    c.run();
    put_layouts(&a, &[layout_of(10, "Renamed", &[trend(1)])]);
    put_layouts(&c, &[]);
    c.core.request_sync();
    c.run();

    put_layouts(&b, &[layout_of(10, "Main", &[trend(1), trend(2)])]);
    b.core.transport_mut().manual = true;
    let mut answers = Vec::new();
    let mut fetch = |b: &mut Mac| {
        b.core.request_sync();
        loop {
            while b.core.transport_mut().run_command() {}
            let mut events = Vec::new();
            while let Some(event) = b.core.transport_mut().take_event() {
                events.push(event);
            }
            if events.is_empty() {
                break;
            }
            for event in events {
                if matches!(event, TransportEvent::Sent { .. }) {
                    answers.push(event);
                } else {
                    b.deliver(event);
                }
            }
        }
    };
    fetch(&mut b);
    assert!(names(&b, "saved_view").is_empty());
    // Mac A's rename wins over the deletion, and reaches Mac B first.
    for _ in 0..2 {
        a.core.request_sync();
        a.run();
    }
    fetch(&mut b);
    assert_eq!(names(&b, "saved_view"), ["Renamed"]);

    b.core.transport_mut().manual = false;
    for answer in answers {
        b.deliver(answer);
    }
    assert_eq!(drawing_count(&b), 2);
}

/// What iCloud sent and this Mac cannot read yet is newer than its own copy of that drawing, and
/// keeps its place when the layout is deleted.
#[test]
fn a_dropped_drawing_does_not_replace_a_newer_copy_already_waiting() {
    let (cloud, _a, mut b) = with_a_layout();
    let mut newer = cloud.record(&drawing_record(&cloud)).unwrap();
    newer.schema_version = 99;
    cloud.put_from_elsewhere(newer, "Mac C");
    b.core.request_sync();
    b.run();
    cloud.delete_from_elsewhere("layout.10", "Mac C");
    b.core.request_sync();
    b.run();
    assert!(names(&b, "saved_view").is_empty());
    let waiting = b.store.lock().unwrap().inbox().unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].reason, "newer_schema");
}

/// A copy set aside is for a record iCloud still holds. A Mac catching up from the start is told
/// of no deletions, so a copy of what is no longer listed is dropped then.
#[test]
fn a_dropped_drawing_deleted_while_this_mac_was_away_does_not_return() {
    let (cloud, _a, mut b) = with_a_layout();
    let drawing = drawing_record(&cloud);
    let layout = cloud.record("layout.10").unwrap();
    cloud.delete_from_elsewhere("layout.10", "Mac C");
    b.core.request_sync();
    b.run();
    assert!(names(&b, "saved_view").is_empty());

    b.advance(61 * 24 * 60 * 60 * 1_000);
    cloud.delete_from_elsewhere(&drawing, "Mac A");
    cloud.compact_deletions();
    b.relaunch(&cloud, "Mac B");
    b.start();
    // The layout comes back after the catch-up has ended.
    cloud.put_from_elsewhere(layout, "Mac A");
    b.core.request_sync();
    b.run();
    assert_eq!(names(&b, "saved_view"), ["Main"]);
    assert_eq!(drawing_count(&b), 0);
}

/// Once another Mac's deletion is applied there is nothing left to delete. Left queued, the delete
/// goes out after that fetch and takes whatever has been uploaded since.
#[test]
fn a_delete_of_what_another_mac_deleted_does_not_take_a_later_upload() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let record = cloud.record("watchlist.10").unwrap();

    cloud.delete_from_elsewhere("watchlist.10", "Mac C");
    put(&b, &[]);
    b.core.transport_mut().manual = true;
    b.core.request_sync();
    while b.core.transport_mut().run_command() {}
    while let Some(event) = b.core.transport_mut().take_event() {
        b.deliver(event);
    }
    // Uploaded again before anything Mac B has staged since is carried out.
    cloud.put_from_elsewhere(record, "Mac C");
    while b.core.transport_mut().run_command() {}
    b.core.transport_mut().manual = false;
    b.run();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(names(&a, "watchlist"), ["Tech"]);
    assert_eq!(names(&b, "watchlist"), ["Tech"]);
    assert_eq!(outbox_len(&b), 0);
}

fn trend_at(id: u64, price: f64) -> Drawing {
    let at = |time_ms| Anchor { time_ms, price };
    let anchors = [at(1), at(2)];
    Drawing::build(Tool::TrendLine, id, &anchors, DrawingStyle::default()).unwrap()
}

fn prices(mac: &Mac) -> Vec<f64> {
    rows(mac, "saved_view")
        .iter()
        .flat_map(|row| row["charts"].as_array().unwrap())
        .filter_map(|chart| chart.get("drawings").and_then(Value::as_array))
        .flatten()
        .filter_map(|drawing| {
            drawing
                .pointer("/Shape/geometry/trend_line/a/price")?
                .as_f64()
        })
        .collect()
}

/// Puts `payload` in iCloud under `name` as something uploaded once: fewer changes counted than
/// what the Macs hold.
fn upload_counted_anew(cloud: &MockCloud, name: &str, payload: Value) {
    let mut record = cloud.record(name).unwrap();
    record.revision = 1;
    record.payload = serde_json::to_vec(&payload).unwrap();
    cloud.put_from_elsewhere(record, "Mac C");
}

/// Two Macs that have both moved one drawing twice, so its record counts three changes.
fn with_a_moved_drawing() -> (MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = with_a_layout();
    for price in [5.0, 6.0] {
        put_layouts(&a, &[layout_of(10, "Main", &[trend_at(1, price)])]);
        settle(&mut a, &mut b);
    }
    (cloud, a, b)
}

/// Older builds number a chart's drawings by counting, so another Mac can upload a different
/// drawing under a name this Mac holds. It counts fewer changes and is not applied, but deleting
/// the drawing shown here must not take it.
#[test]
fn a_delete_does_not_take_another_drawing_uploaded_under_its_name() {
    let (cloud, mut a, mut b) = with_a_moved_drawing();
    let other = serde_json::json!({ "drawing": trend_at(1, 9.0) });
    upload_counted_anew(&cloud, "layoutdrawing.10.1.1", other);
    a.core.request_sync();
    a.run();
    assert_eq!(
        prices(&a),
        [6.0],
        "the copy counting fewer changes is not applied"
    );

    put_layouts(&a, &[layout_of(10, "Main", &[])]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.delete_attempts(), 0);
    assert_eq!(
        prices(&a),
        [9.0],
        "the delete was withdrawn and the other one shown"
    );

    // B counts more changes as well, so it still shows its own. Deleting that one is no
    // different.
    assert_eq!(prices(&b), [6.0]);
    put_layouts(&b, &[layout_of(10, "Main", &[])]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.delete_attempts(), 0);
    assert_eq!(prices(&b), [9.0]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_delete_stands_when_the_copy_not_applied_was_only_an_old_one() {
    let (cloud, mut a, mut b) = with_a_moved_drawing();
    let current = cloud.record("layoutdrawing.10.1.1").unwrap();
    let old = serde_json::json!({ "drawing": trend_at(1, 1.0) });
    upload_counted_anew(&cloud, "layoutdrawing.10.1.1", old);
    a.core.request_sync();
    a.run();
    cloud.put_from_elsewhere(current, "Mac B");

    put_layouts(&a, &[layout_of(10, "Main", &[])]);
    settle(&mut a, &mut b);
    assert!(prices(&a).is_empty() && prices(&b).is_empty());
    assert_eq!(cloud.names(), ["layout.10"]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}
