//! A delete made on one Mac meeting an edit made on another: the edit wins, and both Macs and the
//! cloud end up holding the same thing.

use super::apply::{layout_of, outbox_len, pair, put, put_layouts, rows, settle, watchlist};
use super::core::Mac;
use crate::model::{Anchor, Drawing, DrawingStyle, Tool};
use crate::sync::engine::core::Phase;
use crate::sync::transport::mock::{Fault, MockCloud};
use crate::sync::transport::{ErrorKind, SentDeleted, TransportCommand, TransportEvent};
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
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    // A fetch the replaced engine was running reports its end before the new engine is ready.
    b.deliver(TransportEvent::FetchComplete);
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
            .filter(|command| matches!(command, TransportCommand::Fetch))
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
