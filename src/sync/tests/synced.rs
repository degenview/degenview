//! Drawings shared between charts across two Macs: the real core and apply layer.

use super::apply::{layout_of, outbox_len, pair, rows, settle};
use super::core::{Mac, Raw, raw};
use crate::model::drawings::synced::{FIRST_ID, Scope, SyncedDrawing};
use crate::model::{Anchor, Drawing, Tool};
use crate::store::sync::OutboxState;

fn shared(n: u64, scope: Scope, price: f64) -> SyncedDrawing {
    let id = FIRST_ID + n;
    let anchors = [(0, price), (10, price + 1.0)].map(|(time_ms, price)| Anchor { time_ms, price });
    SyncedDrawing {
        id,
        scope,
        market: "BINANCE:BTCUSDT".into(),
        z: n as i64,
        drawing: Drawing::build(
            Tool::Rectangle,
            id,
            &anchors,
            Tool::Rectangle.default_style(),
        )
        .expect("rectangle"),
    }
}

fn put(mac: &Mac, drawings: &[SyncedDrawing]) {
    mac.store
        .lock()
        .unwrap()
        .put_synced_drawings(drawings)
        .unwrap();
}

fn remove(mac: &Mac, drawings: &[SyncedDrawing]) {
    let ids: Vec<u64> = drawings.iter().map(|d| d.id).collect();
    mac.store
        .lock()
        .unwrap()
        .remove_synced_drawings(&ids)
        .unwrap();
}

/// What a Mac holds, in id order.
fn held(mac: &Mac) -> Vec<SyncedDrawing> {
    let mut drawings = mac.store.lock().unwrap().synced_drawings().unwrap();
    drawings.sort_by_key(|d| d.id);
    drawings
}

fn put_layouts(mac: &Mac, layouts: &[Raw]) {
    let views: Vec<crate::model::SavedView> = layouts
        .iter()
        .map(|layout| serde_json::from_value(layout.0.clone()).unwrap())
        .collect();
    mac.store
        .lock()
        .unwrap()
        .replace_saved_views(&views)
        .unwrap();
}

fn started() -> (crate::sync::transport::mock::MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    (cloud, a, b)
}

#[test]
fn shared_drawings_travel_change_and_go() {
    let (_cloud, mut a, mut b) = started();
    let global = shared(1, Scope::Global, 10.0);
    let mut local = shared(2, Scope::Layout(7), 20.0);
    put(&a, &[global.clone(), local.clone()]);
    settle(&mut a, &mut b);
    assert_eq!(held(&b), [global.clone(), local.clone()]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0, "nothing echoes back");

    local.drawing = shared(2, Scope::Layout(7), 25.0).drawing;
    put(&b, std::slice::from_ref(&local));
    settle(&mut a, &mut b);
    assert_eq!(held(&a), [global.clone(), local.clone()]);

    remove(&a, std::slice::from_ref(&global));
    settle(&mut a, &mut b);
    assert_eq!(held(&b), [local]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn an_edit_beats_a_delete() {
    let (_cloud, mut a, mut b) = started();
    let mut drawing = shared(1, Scope::Global, 10.0);
    put(&a, std::slice::from_ref(&drawing));
    settle(&mut a, &mut b);

    remove(&a, std::slice::from_ref(&drawing));
    drawing.z = 9;
    put(&b, std::slice::from_ref(&drawing));
    settle(&mut a, &mut b);

    assert_eq!(held(&a), std::slice::from_ref(&drawing));
    assert_eq!(held(&b), [drawing]);
}

#[test]
fn removing_many_shared_drawings_is_not_held_back() {
    let (cloud, mut a, mut b) = started();
    let drawings: Vec<_> = (1..=20).map(|n| shared(n, Scope::Global, 10.0)).collect();
    put(&a, &drawings);
    settle(&mut a, &mut b);

    remove(&a, &drawings);
    settle(&mut a, &mut b);

    assert!(held(&b).is_empty());
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
}

#[test]
fn deleting_a_layout_takes_what_was_shared_within_it_and_no_more() {
    let (_cloud, mut a, mut b) = started();
    put_layouts(
        &a,
        &[layout_of(7, "Seven", &[]), layout_of(8, "Eight", &[])],
    );
    let global = shared(1, Scope::Global, 10.0);
    let other = shared(2, Scope::Layout(8), 20.0);
    put(
        &a,
        &[
            global.clone(),
            shared(3, Scope::Layout(7), 30.0),
            other.clone(),
        ],
    );
    settle(&mut a, &mut b);
    assert_eq!(held(&b).len(), 3);

    put_layouts(&a, &[layout_of(8, "Eight", &[])]);
    assert_eq!(held(&a), [global.clone(), other.clone()]);
    settle(&mut a, &mut b);

    assert_eq!(rows(&b, "saved_view").len(), 1);
    assert_eq!(held(&b), [global, other]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_held_mass_delete_of_layouts_holds_their_shared_drawings_too() {
    let (_cloud, mut a, mut b) = started();
    let layouts: Vec<Raw> = (1..=6).map(|id| layout_of(id, "L", &[])).collect();
    put_layouts(&a, &layouts);
    put(&a, &[shared(1, Scope::Layout(3), 10.0)]);
    settle(&mut a, &mut b);

    put_layouts(&a, &[]);

    let outbox = a.outbox();
    assert_eq!(outbox.len(), 7);
    assert!(
        outbox.iter().all(|row| row.state == OutboxState::Held),
        "{outbox:?}"
    );
    settle(&mut a, &mut b);
    assert_eq!(held(&b).len(), 1);
}

#[test]
fn a_record_this_version_cannot_show_is_kept_aside() {
    let (cloud, mut a, mut b) = started();
    let row = shared(1, Scope::Global, 10.0);
    let mut value = serde_json::to_value(&row).unwrap();
    value["scope"] = serde_json::json!({"folder": 3});
    let name = format!("syncdrawing.{}", row.id);
    cloud.put_from_elsewhere(raw(&name, &value, 1, 1, "other"), "other");

    settle(&mut a, &mut b);

    assert!(held(&b).is_empty());
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].record_name, name);
}
