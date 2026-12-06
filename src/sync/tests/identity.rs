//! Telling the data iCloud holds from other data under the same account: a marker record names
//! it, so data deleted and uploaded again is not taken for the data a Mac knew.

use super::apply::{pair, put, rows, settle, watchlist};
use super::core::{Mac, mac};
use crate::sync::engine::account::resolve_remote_deletion;
use crate::sync::engine::core::{PauseReason, Phase};
use crate::sync::transport::mock::MockCloud;
use serde_json::Value;

const MARKER: &str = "setting.sync.dataset";
const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

fn dataset(mac: &Mac) -> Option<String> {
    mac.store
        .lock()
        .unwrap()
        .sync_state()
        .unwrap()
        .unwrap()
        .dataset_id
}

fn forget_dataset(mac: &Mac) {
    mac.store.lock().unwrap().set_dataset_id(None).unwrap();
}

fn lists(mac: &Mac) -> Vec<String> {
    rows(mac, "watchlist")
        .iter()
        .map(|row: &Value| row["name"].as_str().unwrap().to_string())
        .collect()
}

/// Two Macs of one account, each with the lists, the way an install before this version left
/// them: no id yet. Both then agree on one.
fn old_pair() -> (MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = pair();
    forget_dataset(&a);
    forget_dataset(&b);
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
    (cloud, a, b)
}

/// Another Mac uploads data again after it was deleted: a new Mac with one of the lists.
fn uploaded_again(cloud: &MockCloud) -> Mac {
    cloud.delete_zone_silently();
    let mut c = mac(cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    forget_dataset(&c);
    c.core.start();
    put(&c, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    for _ in 0..4 {
        c.run();
        c.advance(60_000);
    }
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert!(cloud.record(MARKER).is_some());
    c
}

#[test]
fn macs_without_an_id_make_one_and_agree_on_it() {
    let (cloud, a, b) = old_pair();
    assert!(cloud.record(MARKER).is_some());
    assert!(dataset(&a).is_some());
    assert_eq!(dataset(&a), dataset(&b));
}

#[test]
fn the_marker_is_no_item_and_is_not_kept_as_unreadable() {
    let (_cloud, a, b) = old_pair();
    for mac in [&a, &b] {
        assert_eq!(mac.store.lock().unwrap().inbox().unwrap().len(), 0);
        assert_eq!(lists(mac), ["One", "Two"]);
        assert_eq!(mac.phase(), Phase::UpToDate);
    }
}

#[test]
fn a_mac_that_comes_back_after_the_data_was_uploaded_again_removes_nothing() {
    let (cloud, a, mut b) = old_pair();
    drop(a);
    let _c = uploaded_again(&cloud);
    b.advance(61 * DAY_MS);
    // Twice: as found, then as remembered over a quit.
    for _ in 0..2 {
        b.relaunch(&cloud, "Mac B");
        b.start();
        b.run();
        assert_eq!(lists(&b), ["One", "Two"]);
        assert_eq!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
    }
}

#[test]
fn a_running_mac_is_asked_too_when_the_data_was_uploaded_again() {
    let (cloud, a, mut b) = old_pair();
    drop(a);
    let _c = uploaded_again(&cloud);
    b.core.request_sync();
    b.run();
    assert_eq!(lists(&b), ["One", "Two"]);
    assert_eq!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
    assert_eq!(cloud.names(), ["watchlist.10"]);
}

#[test]
fn answering_to_upload_again_takes_up_the_new_data() {
    let (cloud, a, mut b) = old_pair();
    drop(a);
    let c = uploaded_again(&cloud);
    b.core.request_sync();
    b.run();
    resolve_remote_deletion(&b.store.lock().unwrap(), true).unwrap();
    assert_eq!(dataset(&b), None);
    b.relaunch(&cloud, "Mac B");
    b.start();
    b.run();
    assert_ne!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
    assert_eq!(lists(&b), ["One", "Two"]);
    assert!(dataset(&c).is_some());
}

#[test]
fn two_macs_that_make_an_id_at_once_end_with_one() {
    let (_cloud, mut a, mut b) = pair();
    forget_dataset(&a);
    forget_dataset(&b);
    a.core.start();
    b.core.start();
    // Both stage before either has heard of the other's.
    put(&a, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    put(&b, &[watchlist(11, "Two", &[(2, "BBB")], false)]);
    a.core.tick();
    b.core.tick();
    for _ in 0..3 {
        a.run();
        b.run();
    }
    settle(&mut a, &mut b);
    assert!(dataset(&a).is_some());
    assert_eq!(dataset(&a), dataset(&b));
    for mac in [&a, &b] {
        assert_eq!(mac.phase(), Phase::UpToDate);
    }
}

#[test]
fn an_upload_whose_answer_was_lost_is_recognised_as_this_macs_own() {
    let (cloud, mut a, _b) = pair();
    forget_dataset(&a);
    a.core.start();
    a.run();
    put(&a, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    // The upload goes through; the app quits before it hears.
    a.core.tick();
    let _lost = a.core.transport_mut().take_events();
    a.relaunch(&cloud, "Mac A");
    a.start();
    for _ in 0..3 {
        a.run();
        a.advance(60_000);
    }
    assert!(dataset(&a).is_some());
    assert_eq!(a.phase(), Phase::UpToDate);
}

#[test]
fn a_reset_of_encrypted_data_leads_to_a_new_id_and_a_mac_not_told_of_it_asks() {
    let (cloud, mut a, mut b) = old_pair();
    let before = dataset(&a);
    cloud.reset_encrypted_data();
    put(&a, &[watchlist(12, "Three", &[(3, "CCC")], false)]);
    for _ in 0..4 {
        a.advance(60_000);
        b.advance(60_000);
        settle(&mut a, &mut b);
    }
    // The Mac that heard of the reset uploads everything again under a new id.
    assert!(dataset(&a).is_some());
    assert_ne!(dataset(&a), before);
    assert_eq!(a.phase(), Phase::UpToDate);
    assert!(cloud.record(MARKER).is_some());
    // One that was not told sees other data, and asks; nothing of its own is removed.
    let paused = b.phase() == Phase::Paused(PauseReason::RemoteDataDeleted);
    assert!(paused || dataset(&a) == dataset(&b));
    assert_eq!(lists(&b)[..2], ["One", "Two"]);
}

#[test]
fn data_uploaded_again_by_a_version_without_ids_is_not_noticed() {
    // Said so in the documentation: nothing in such data tells it from the data before it.
    let (cloud, a, mut b) = old_pair();
    drop(a);
    cloud.delete_zone_silently();
    // Joined, with the id such a build never makes.
    let mut c = mac(&cloud, "Mac C", "acct", Some("acct"));
    c.apply = true;
    c.core.start();
    put(&c, &[watchlist(10, "One", &[(1, "AAA")], false)]);
    for _ in 0..4 {
        c.run();
        c.advance(60_000);
    }
    b.core.request_sync();
    b.run();
    assert_ne!(b.phase(), Phase::Paused(PauseReason::RemoteDataDeleted));
}
