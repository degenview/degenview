//! A late copy that arrives after its record was deleted.

use super::apply::{layout_of, names_on, pair, put, put_layouts, rows, settle, watchlist};
use super::core::Mac;
use crate::model::portfolio::Portfolio;
use crate::sync::transport::mock::{Fault, MockCloud};
use crate::sync::transport::{ErrorKind, RawRecord, TransportEvent};

/// A list both Macs held, since deleted on Mac A, and its record as it was before that.
fn deleted() -> (MockCloud, Mac, Mac, RawRecord) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let old = cloud.record("watchlist.10").unwrap();
    put(&a, &[]);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
    (cloud, a, b, old)
}

/// Lists on Mac A, lists on Mac B, whether iCloud holds it.
fn state(cloud: &MockCloud, a: &Mac, b: &Mac) -> (usize, usize, bool) {
    (
        rows(a, "watchlist").len(),
        rows(b, "watchlist").len(),
        cloud.names().contains(&"watchlist.10".to_string()),
    )
}

fn deliver(mac: &mut Mac, records: Vec<RawRecord>, deletions: Vec<String>) {
    mac.deliver(TransportEvent::Fetched { records, deletions });
    mac.run();
}

fn deliver_late(mac: &mut Mac, old: RawRecord) {
    deliver(mac, vec![old], Vec::new());
}

#[test]
fn the_mac_that_deleted_is_not_brought_back_by_a_late_copy() {
    let (cloud, mut a, mut b, old) = deleted();
    deliver_late(&mut a, old);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
}

#[test]
fn a_mac_told_of_the_delete_is_not_brought_back_by_a_late_copy() {
    let (cloud, mut a, mut b, old) = deleted();
    deliver_late(&mut b, old);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
}

#[test]
fn a_copy_older_than_the_deleted_one_brings_nothing_back_either() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "First", &[], false)]);
    settle(&mut a, &mut b);
    let first = cloud.record("watchlist.10").unwrap();
    put(&a, &[watchlist(10, "Second", &[], false)]);
    settle(&mut a, &mut b);
    put(&a, &[]);
    settle(&mut a, &mut b);
    deliver_late(&mut a, first.clone());
    deliver_late(&mut b, first);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
}

#[test]
fn a_layout_its_drawing_and_a_portfolio_stay_deleted_too() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let save_portfolios = |mac: &Mac, portfolios: Vec<Portfolio>| {
        let store = mac.store.lock().unwrap();
        let mut snapshot = store.portfolio_ledger().unwrap();
        snapshot.portfolios = portfolios;
        store.save_portfolio_ledger(&snapshot).unwrap();
    };
    let held = |mac: &Mac| {
        let portfolios = mac.store.lock().unwrap().portfolio_ledger().unwrap();
        (rows(mac, "saved_view").len(), portfolios.portfolios.len())
    };
    put_layouts(
        &a,
        &[layout_of(10, "Layout", &[super::reupload::trend(1.0)])],
    );
    save_portfolios(&a, vec![Portfolio::new(1, "Held", 1_000)]);
    settle(&mut a, &mut b);
    assert_eq!((held(&a), held(&b)), ((1, 1), (1, 1)));
    let old: Vec<RawRecord> = cloud
        .names()
        .iter()
        .filter_map(|name| cloud.record(name))
        .collect();
    assert!(old.len() >= 3, "a layout, its drawing and a portfolio");

    put_layouts(&a, &[]);
    save_portfolios(&a, Vec::new());
    settle(&mut a, &mut b);
    assert_eq!((held(&a), held(&b)), ((0, 0), (0, 0)));
    let left = cloud.names();
    deliver(&mut a, old.clone(), Vec::new());
    deliver(&mut b, old, Vec::new());
    settle(&mut a, &mut b);
    assert_eq!((held(&a), held(&b)), ((0, 0), (0, 0)));
    assert_eq!(cloud.names(), left);
}

#[test]
fn a_record_uploaded_again_after_the_delete_is_taken() {
    let (cloud, mut a, mut b, old) = deleted();
    // The very same content and revision: only when iCloud saved it is new.
    cloud.put_from_elsewhere(old, "Mac C");
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (1, 1, true));
}

#[test]
fn an_item_made_again_here_is_not_replaced_by_a_late_copy() {
    let (cloud, mut a, mut b, old) = deleted();
    put(&a, &[watchlist(10, "Again", &[], false)]);
    deliver_late(&mut a, old);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (1, 1, true));
    assert_eq!(
        (names_on(&a), names_on(&b)),
        (names_on(&b), vec!["Again".to_string()])
    );
}

/// Mac B deletes the list Mac A uploaded: Mac A never fetched the version that comes late.
#[test]
fn the_mac_that_uploaded_is_not_brought_back_by_a_late_copy() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[], false)]);
    a.run();
    let old = cloud.record("watchlist.10").unwrap();
    b.core.request_sync();
    b.run();
    put(&b, &[]);
    b.run();
    // The first fetch since its upload tells it.
    a.core.request_sync();
    a.run();
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
    deliver_late(&mut a, old);
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (0, 0, false));
}

/// A deletion says nothing of when it was made. From a fetch that was out while an upload was
/// answered, it can be older than what was uploaded, which the next fetch then lists.
#[test]
fn an_upload_newer_than_the_deletion_that_reaches_it_comes_back() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[], false)]);
    settle(&mut a, &mut b);
    put(&a, &[watchlist(10, "Again", &[], false)]);
    // A fetch is out while the upload is sent and answered.
    a.core.transport_mut().manual = true;
    a.core.poll();
    assert!(a.core.transport_mut().has_queued());
    a.core.transport_mut().manual = false;
    a.run();
    let uploaded = cloud.record("watchlist.10").unwrap();
    deliver(&mut a, Vec::new(), vec!["watchlist.10".to_string()]);
    assert!(rows(&a, "watchlist").is_empty());
    deliver(&mut a, vec![uploaded], Vec::new());
    assert_eq!(names_on(&a), ["Again"]);
    assert!(a.core.transport_mut().run_command(), "the fetch answers");
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (1, 1, true));
}

/// Once the fetch that was out has ended, well or not, a deletion is newer than the upload.
#[test]
fn a_deletion_after_that_fetch_has_ended_keeps_a_late_copy_out() {
    for fails in [false, true] {
        let (cloud, mut a, mut b) = pair();
        a.core.start();
        b.core.start();
        settle(&mut a, &mut b);
        put(&a, &[watchlist(10, "List", &[], false)]);
        a.core.transport_mut().manual = true;
        a.core.poll();
        assert!(a.core.transport_mut().has_queued());
        a.core.transport_mut().manual = false;
        a.run();
        let old = cloud.record("watchlist.10").unwrap();
        if fails {
            cloud.inject(Fault::Fetch(ErrorKind::Network));
        }
        assert!(a.core.transport_mut().run_command(), "the fetch answers");
        a.run();
        deliver(&mut a, Vec::new(), vec!["watchlist.10".to_string()]);
        assert!(rows(&a, "watchlist").is_empty());
        deliver_late(&mut a, old);
        assert!(rows(&a, "watchlist").is_empty(), "fails: {fails}");
    }
}

/// What a fetch from the start lists is there, whatever this Mac was told of it before.
#[test]
fn a_catch_up_from_scratch_returns_what_icloud_still_holds() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[], false)]);
    settle(&mut a, &mut b);
    deliver(&mut b, Vec::new(), vec!["watchlist.10".to_string()]);
    assert_eq!(state(&cloud, &a, &b), (1, 0, true));
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: "expired".into(),
    });
    b.run();
    settle(&mut a, &mut b);
    assert_eq!(state(&cloud, &a, &b), (1, 1, true));
}
