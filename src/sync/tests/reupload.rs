//! A record deleted and uploaded again while a Mac was not looking: its revisions start low
//! again, so only when iCloud saved each version says which is the newer one.

use super::apply::{layout_of, pair, put, put_layouts, rows, settle, symbols, watchlist};
use super::core::{Mac, mac_with};
use crate::model::{Anchor, Drawing, DrawingStyle, Tool};
use crate::store::sync::CloudVersion;
use crate::sync::record::SCHEMA_VERSION;
use crate::sync::record::policy::EntityKind;
use crate::sync::transport::mock::MockCloud;
use crate::sync::transport::{RawRecord, SentSaved, TransportEvent};
use serde_json::{Value, json};

/// Two Macs holding a list, a layout with a drawing and a portfolio, each edited a few times so
/// that their revisions are well above one.
fn edited() -> (MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    for round in 1..=4 {
        let name = format!("v{round}");
        put(&a, &[watchlist(10, &name, &[], false)]);
        put_layouts(&a, &[layout_of(10, &name, &[trend(f64::from(round))])]);
        save_portfolio(&a, &name);
        settle(&mut a, &mut b);
    }
    (cloud, a, b)
}

pub(super) fn trend(price: f64) -> Drawing {
    let at = |time_ms| Anchor { time_ms, price };
    let anchors = [at(1), at(2)];
    Drawing::build(Tool::TrendLine, 1, &anchors, DrawingStyle::default()).unwrap()
}

fn save_portfolio(mac: &Mac, name: &str) {
    let store = mac.store.lock().unwrap();
    let mut snapshot = store.portfolio_ledger().unwrap();
    snapshot.portfolios = vec![crate::model::portfolio::Portfolio::new(1, name, 1_000)];
    store.save_portfolio_ledger(&snapshot).unwrap();
}

fn record_name(cloud: &MockCloud, prefix: &str) -> String {
    cloud
        .names()
        .into_iter()
        .find(|name| name.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix} record"))
}

/// Another Mac deletes the record and uploads it again, changed, as a new one.
fn upload_again(cloud: &MockCloud, name: &str, change: impl FnOnce(&mut Value)) {
    let old = cloud.record(name).unwrap();
    assert!(old.revision > 1, "{name} has been edited");
    let mut value: Value = serde_json::from_slice(&old.payload).unwrap();
    change(&mut value);
    cloud.delete_from_elsewhere(name, "Mac C");
    cloud.put_from_elsewhere(
        RawRecord {
            revision: 1,
            origin_device: "Mac C".into(),
            payload: serde_json::to_vec(&value).unwrap(),
            ..old
        },
        "Mac C",
    );
}

fn list_name(mac: &Mac) -> Value {
    rows(mac, "watchlist")[0]["name"].clone()
}

#[test]
fn a_list_uploaded_again_replaces_what_a_mac_that_missed_the_delete_holds() {
    let (cloud, mut a, mut b) = edited();
    upload_again(&cloud, "watchlist.10", |list| list["name"] = json!("again"));
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        assert_eq!(list_name(mac), "again");
        assert!(mac.outbox().is_empty(), "{:?}", mac.outbox());
    }
}

#[test]
fn a_layout_and_drawing_uploaded_again_replace_the_ones_held() {
    let (cloud, mut a, mut b) = edited();
    upload_again(&cloud, "layout.10", |layout| {
        layout["name"] = json!("again")
    });
    let drawing = record_name(&cloud, "layoutdrawing.");
    let other = serde_json::to_value(trend(99.0)).unwrap();
    upload_again(&cloud, &drawing, |value| value["drawing"] = other.clone());
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let layout = &rows(mac, "saved_view")[0];
        assert_eq!(layout["name"], "again");
        let price =
            layout["charts"][0]["drawings"][0].pointer("/Shape/geometry/trend_line/a/price");
        assert_eq!(price, Some(&json!(99.0)));
        assert!(mac.outbox().is_empty(), "{:?}", mac.outbox());
    }
}

#[test]
fn a_portfolio_uploaded_again_replaces_the_one_held() {
    let (cloud, mut a, mut b) = edited();
    let name = record_name(&cloud, "portfolio.");
    upload_again(&cloud, &name, |portfolio| {
        portfolio["name"] = json!("again")
    });
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let names: Vec<String> = mac
            .store
            .lock()
            .unwrap()
            .portfolio_ledger()
            .unwrap()
            .portfolios
            .into_iter()
            .map(|portfolio| portfolio.name)
            .collect();
        assert!(names.contains(&"again".to_string()), "{names:?}");
        assert!(mac.outbox().is_empty(), "{:?}", mac.outbox());
    }
}

/// What a Mac agreed on with an older build has no server time.
fn forget_server_time(mac: &Mac, id: &str) {
    let store = mac.store.lock().unwrap();
    let kind = EntityKind::Watchlist;
    let meta = store.entity_meta(kind, id).unwrap().unwrap();
    let untimed = CloudVersion {
        system_fields: &meta.system_fields.unwrap(),
        server_modified_ms: None,
    };
    store.set_system_fields(kind, id, untimed).unwrap();
}

#[test]
fn a_mac_that_synced_before_server_times_were_kept_takes_the_new_record() {
    let (cloud, mut a, mut b) = edited();
    forget_server_time(&b, "10");
    b.relaunch(&cloud, "Mac B");
    b.start();
    upload_again(&cloud, "watchlist.10", |list| list["name"] = json!("again"));
    settle(&mut a, &mut b);
    assert_eq!(list_name(&b), "again");
}

#[test]
fn a_late_copy_does_not_roll_back_what_was_synced_before_server_times_were_kept() {
    let (cloud, _a, mut b, old) = with_a_late_copy();
    forget_server_time(&b, "10");
    b.relaunch(&cloud, "Mac B");
    b.start();
    deliver_late(&mut b, old);
    b.run();
    assert_eq!(symbols(&rows(&b, "watchlist")[0]), ["AAA", "BBB"]);
}

/// One Mac uploads what it holds; the others are not looking.
fn upload(mac: &mut Mac) {
    for _ in 0..3 {
        mac.core.request_sync();
        mac.run();
    }
}

#[test]
fn a_late_copy_does_not_roll_back_a_newer_save_with_the_same_content() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let first = [watchlist(10, "List", &[(1, "AAA")], false)];
    put(&a, &first);
    settle(&mut a, &mut b);
    let agreed = cloud.record("watchlist.10").unwrap();
    put(
        &a,
        &[watchlist(10, "List", &[(1, "AAA"), (2, "BBB")], false)],
    );
    upload(&mut a);
    let between = cloud.record("watchlist.10").unwrap();
    put(&a, &first);
    upload(&mut a);
    assert_eq!(
        cloud.record("watchlist.10").unwrap().payload,
        agreed.payload
    );
    // Mac B is told of the latest save only, then of the one before it, late.
    upload(&mut b);
    deliver_late(&mut b, between);
    b.run();
    assert_eq!(symbols(&rows(&b, "watchlist")[0]), ["AAA"]);
}

#[test]
fn a_late_copy_of_the_deleted_record_does_not_replace_the_new_one() {
    let (cloud, mut a, mut b) = edited();
    let old = cloud.record("watchlist.10").unwrap();
    upload_again(&cloud, "watchlist.10", |list| list["name"] = json!("again"));
    settle(&mut a, &mut b);
    b.deliver(TransportEvent::Fetched {
        records: vec![old],
        deletions: Vec::new(),
    });
    b.run();
    assert_eq!(list_name(&b), "again");
}

/// Two Macs holding a list whose first version, `AAA` alone, has since gained `BBB`; and that
/// first version, to be delivered once more.
fn with_a_late_copy() -> (MockCloud, Mac, Mac, RawRecord) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let old = cloud.record("watchlist.10").unwrap();
    put(
        &a,
        &[watchlist(10, "List", &[(1, "AAA"), (2, "BBB")], false)],
    );
    settle(&mut a, &mut b);
    (cloud, a, b, old)
}

fn deliver_late(mac: &mut Mac, old: RawRecord) {
    mac.deliver(TransportEvent::Fetched {
        records: vec![old],
        deletions: Vec::new(),
    });
}

#[test]
fn a_late_copy_does_not_withdraw_a_queued_delete() {
    let (cloud, mut a, mut b, old) = with_a_late_copy();
    put(&b, &[]);
    deliver_late(&mut b, old);
    settle(&mut a, &mut b);
    assert!(!cloud.names().contains(&"watchlist.10".to_string()));
    for mac in [&a, &b] {
        assert!(rows(mac, "watchlist").is_empty());
    }
}

#[test]
fn a_late_copy_does_not_take_back_what_a_waiting_edit_builds_on() {
    let (_cloud, mut a, mut b, old) = with_a_late_copy();
    let edited = [(1, "AAA"), (2, "BBB"), (3, "CCC")];
    put(&b, &[watchlist(10, "List", &edited, false)]);
    deliver_late(&mut b, old);
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        assert_eq!(symbols(&rows(mac, "watchlist")[0]), ["AAA", "BBB", "CCC"]);
    }
}

/// As a newer version of the app would have written it.
fn newer_schema(mut record: RawRecord) -> RawRecord {
    record.schema_version = SCHEMA_VERSION + 1;
    record
}

#[test]
fn a_late_copy_of_a_newer_schema_does_not_withdraw_a_queued_delete() {
    let (cloud, mut a, mut b, old) = with_a_late_copy();
    put(&b, &[]);
    deliver_late(&mut b, newer_schema(old));
    settle(&mut a, &mut b);
    assert!(!cloud.names().contains(&"watchlist.10".to_string()));
    for mac in [&a, &b] {
        assert!(rows(mac, "watchlist").is_empty());
    }
}

/// Two versions of a list, the second newer than the first.
fn two_versions() -> (MockCloud, Mac, Mac, RawRecord) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "List", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(
        &a,
        &[watchlist(10, "List", &[(1, "AAA"), (2, "BBB")], false)],
    );
    upload(&mut a);
    let second = cloud.record("watchlist.10").unwrap();
    (cloud, a, b, second)
}

#[test]
fn a_late_copy_does_not_replace_a_newer_record_still_waiting() {
    let (cloud, _a, mut b, second) = two_versions();
    cloud.put_from_elsewhere(newer_schema(second.clone()), "Mac C");
    upload(&mut b);
    deliver_late(&mut b, second);
    b.run();
    let waiting = b.store.lock().unwrap().inbox().unwrap();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].schema_version, SCHEMA_VERSION + 1);
    assert_eq!(symbols(&rows(&b, "watchlist")[0]), ["AAA"]);
}

#[test]
fn a_late_copy_does_not_replace_a_newer_record_before_the_first_merge() {
    let (cloud, mut a, _b, old) = with_a_late_copy();
    let mut c = mac_with(&cloud, "Mac C", "acct", Some("acct"), false);
    c.start();
    let newest = cloud.record("watchlist.10").unwrap();
    deliver_late(&mut c, old);
    let waiting = c.store.lock().unwrap().inbox().unwrap();
    let held = waiting
        .iter()
        .find(|entry| entry.record_name == "watchlist.10")
        .unwrap();
    assert_eq!(held.server_modified_ms, newest.server_modified_ms);
    upload(&mut a);
}

#[test]
fn a_late_acknowledgement_does_not_move_back_what_is_held() {
    let (_cloud, _a, mut b, old) = with_a_late_copy();
    b.deliver(TransportEvent::Sent {
        saved: vec![SentSaved {
            outbox_seq: 999,
            name: old.name.clone(),
            system_fields: old.system_fields.clone(),
            server_modified_ms: old.server_modified_ms,
        }],
        deleted: Vec::new(),
        failed: Vec::new(),
    });
    deliver_late(&mut b, old);
    b.run();
    assert_eq!(symbols(&rows(&b, "watchlist")[0]), ["AAA", "BBB"]);
}
