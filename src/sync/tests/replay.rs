//! Records an earlier launch had to set aside (a kind it did not know, a schema newer than it) are
//! looked at again by a launch that may read them, and what is still unreadable is left alone.

use super::apply::{pair, settle};
use super::core::Mac;
use crate::model::annotation::asset::StoredAsset;
use crate::service::annotation::ingest;
use crate::store::sync::InboxRecord;
use crate::sync::engine::apply::{
    ApplyCtx, INVALID, INVALID_SEEN_BY, NEWER_SCHEMA, UNKNOWN_TYPE, apply_batch,
};
use crate::sync::engine::core::RemoteBatch;
use crate::sync::record::SCHEMA_VERSION;
use crate::sync::record::policy::EntityKind;
use crate::sync::record::scripts::NoScripts;
use crate::sync::transport::mock::name_of;

fn picture(seed: u8) -> StoredAsset {
    let image = image::RgbaImage::from_fn(30, 20, |x, y| {
        image::Rgba([seed, (x * 8) as u8, (y * 12) as u8, 255])
    });
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        image.as_raw(),
        30,
        20,
        image::ExtendedColorType::Rgba8,
    )
    .unwrap();
    ingest::ingest(&png).unwrap().stored()
}

/// A record as an inbox keeps it.
fn set_aside(name: &str, reason: &str, schema_version: u32, payload: Vec<u8>) -> InboxRecord {
    InboxRecord {
        record_name: name.to_owned(),
        entity_type: name.split('.').next().unwrap_or_default().to_owned(),
        schema_version,
        reason: reason.to_owned(),
        payload,
        system_fields: None,
        revision: 1,
        origin_device: "Mac C".into(),
        modified_ms: 5,
        server_modified_ms: None,
    }
}

fn waiting(mac: &Mac) -> Vec<(String, String)> {
    mac.store
        .lock()
        .unwrap()
        .inbox()
        .unwrap()
        .into_iter()
        .map(|entry| (entry.record_name, entry.reason))
        .collect()
}

#[test]
fn a_record_set_aside_as_an_unknown_kind_is_applied_once_a_launch_knows_the_kind() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    let kept = picture(1);
    let name = name_of(EntityKind::DrawingAsset, &kept.id);
    // What an older build left behind: the record, set aside as a kind it did not know.
    b.store
        .lock()
        .unwrap()
        .put_inbox(
            &set_aside(&name, UNKNOWN_TYPE, 1, serde_json::to_vec(&kept).unwrap()),
            1,
        )
        .unwrap();
    assert!(!b.store.lock().unwrap().has_asset(&kept.id).unwrap());
    b.core.start();
    settle(&mut a, &mut b);
    assert!(b.store.lock().unwrap().has_asset(&kept.id).unwrap());
    assert_eq!(waiting(&b), Vec::new(), "nothing is left waiting");
}

#[test]
fn a_record_set_aside_as_newer_is_applied_once_this_launch_reads_that_schema() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    let kept = picture(2);
    let name = name_of(EntityKind::DrawingAsset, &kept.id);
    // Written by a build with a schema this one now reads (the record's own version is not above it).
    b.store
        .lock()
        .unwrap()
        .put_inbox(
            &set_aside(
                &name,
                NEWER_SCHEMA,
                SCHEMA_VERSION,
                serde_json::to_vec(&kept).unwrap(),
            ),
            1,
        )
        .unwrap();
    b.core.start();
    settle(&mut a, &mut b);
    assert!(b.store.lock().unwrap().has_asset(&kept.id).unwrap());
    assert!(waiting(&b).is_empty());
}

#[test]
fn what_this_launch_still_cannot_read_stays_set_aside_untouched() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    let kept = picture(3);
    let known = name_of(EntityKind::DrawingAsset, &kept.id);
    let unknown_kind = b"{\"x\":1}".to_vec();
    let newer = set_aside(
        &known,
        NEWER_SCHEMA,
        SCHEMA_VERSION + 1,
        serde_json::to_vec(&kept).unwrap(),
    );
    {
        let store = b.store.lock().unwrap();
        store
            .put_inbox(
                &set_aside("hologram.3", UNKNOWN_TYPE, 1, unknown_kind.clone()),
                1,
            )
            .unwrap();
        store.put_inbox(&newer, 1).unwrap();
    }
    b.core.start();
    settle(&mut a, &mut b);
    assert!(!b.store.lock().unwrap().has_asset(&kept.id).unwrap());
    let kept_entries = b.store.lock().unwrap().inbox().unwrap();
    assert_eq!(kept_entries.len(), 2);
    let hologram = kept_entries
        .iter()
        .find(|entry| entry.record_name == "hologram.3")
        .unwrap();
    assert_eq!(hologram.payload, unknown_kind, "kept byte for byte");
    let still_newer = kept_entries
        .iter()
        .find(|entry| entry.record_name == known)
        .unwrap();
    assert_eq!(still_newer.schema_version, SCHEMA_VERSION + 1);
    assert_eq!(still_newer.payload, newer.payload);
}

#[test]
fn a_launch_with_nothing_set_aside_asks_for_no_extra_apply() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let effects = b.core.take_effects();
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, crate::sync::engine::core::Effect::RemoteChanges(_))),
        "{effects:?}"
    );
    settle(&mut a, &mut b);
}

/// A watchlist as a build with `source` writes it.
fn watchlist_with(source: &str) -> serde_json::Value {
    serde_json::json!({
        "id": 7,
        "name": "Euros",
        "is_favorites": false,
        "entries": [{"Instrument": {
            "id": 1,
            "instrument": {"source": source, "symbol": "BTC-EUR"},
            "name": "BTC/EUR",
            "label": "BTC-EUR"
        }}]
    })
}

fn watchlists(mac: &Mac) -> Vec<serde_json::Value> {
    mac.store.lock().unwrap().raw_rows("watchlist").unwrap()
}

/// A build without Bitvavo cannot make a row of a list that names it, and files the record as
/// invalid. The build it is updated to must apply it.
#[test]
fn a_record_an_older_version_could_make_no_row_of_is_applied_by_the_one_that_can() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    let payload = serde_json::to_vec(&watchlist_with("bitvavo")).unwrap();
    // What the older build left behind: no mark of a version having looked again.
    b.store
        .lock()
        .unwrap()
        .put_inbox(&set_aside("watchlist.7", INVALID, 1, payload), 1)
        .unwrap();
    b.core.start();
    settle(&mut a, &mut b);
    assert_eq!(watchlists(&b).len(), 1, "{:?}", waiting(&b));
    assert!(waiting(&b).is_empty());
}

#[test]
fn a_record_this_version_cannot_make_a_row_of_either_is_looked_at_only_once() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    let payload = serde_json::to_vec(&watchlist_with("an-exchange-to-come")).unwrap();
    b.store
        .lock()
        .unwrap()
        .put_inbox(&set_aside("watchlist.7", INVALID, 1, payload.clone()), 1)
        .unwrap();
    b.core.start();
    settle(&mut a, &mut b);
    assert!(watchlists(&b).is_empty());
    assert_eq!(
        waiting(&b),
        [("watchlist.7".to_owned(), INVALID.to_owned())]
    );
    assert_eq!(b.store.lock().unwrap().inbox().unwrap()[0].payload, payload);
    assert_eq!(
        b.store
            .lock()
            .unwrap()
            .setting::<String>(INVALID_SEEN_BY)
            .as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_newer_copy_of_a_record_drops_what_was_kept_of_it() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    let stale = serde_json::to_vec(&watchlist_with("an-exchange-to-come")).unwrap();
    b.store
        .lock()
        .unwrap()
        .put_inbox(&set_aside("watchlist.7", INVALID, 1, stale), 1)
        .unwrap();
    b.core.start();
    settle(&mut a, &mut b);
    cloud.put_from_elsewhere(
        super::core::raw("watchlist.7", &watchlist_with("bitvavo"), 2, 2, "Mac C"),
        "Mac C",
    );
    settle(&mut a, &mut b);
    assert_eq!(watchlists(&b).len(), 1);
    assert!(waiting(&b).is_empty(), "{:?}", waiting(&b));
}

/// Mac B with watchlist 7 synced from the cloud, so that it and the cloud have agreed on it.
fn synced_watchlist() -> (crate::sync::transport::mock::MockCloud, Mac, Mac) {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut current = watchlist_with("bitvavo");
    current["name"] = "Current".into();
    cloud.put_from_elsewhere(
        super::core::raw("watchlist.7", &current, 2, 2, "Mac C"),
        "Mac C",
    );
    settle(&mut a, &mut b);
    assert_eq!(watchlists(&b)[0]["name"], "Current");
    (cloud, a, b)
}

/// What a build that did not drop kept copies left beside a newer one: kept `received_ms`.
fn leave_kept(mac: &Mac, received_ms: i64) {
    let mut kept = watchlist_with("bitvavo");
    kept["name"] = "Kept".into();
    // A later revision than the copy applied, as one that arrived after it is.
    let record = InboxRecord {
        revision: 3,
        ..set_aside(
            "watchlist.7",
            INVALID,
            1,
            serde_json::to_vec(&kept).unwrap(),
        )
    };
    let store = mac.store.lock().unwrap();
    store.put_inbox(&record, received_ms).unwrap();
    // As after an update: this version has not looked at it yet.
    store.set_setting(INVALID_SEEN_BY, &"0.0.0").unwrap();
}

/// One apply with nothing fetched, as a launch with records waiting asks for.
fn apply_nothing(mac: &Mac) {
    let store = mac.store.lock().unwrap();
    let batch = RemoteBatch {
        id: 0,
        records: Vec::new(),
        deletions: Vec::new(),
    };
    let ctx = ApplyCtx {
        device_id: "Mac B".into(),
        device_name: "Mac B".into(),
        now_ms: 10,
        date: "2026-12-01".into(),
    };
    apply_batch(&store, &mut NoScripts, &batch, &ctx).unwrap();
}

#[test]
fn a_kept_record_the_cloud_has_moved_on_from_is_dropped_not_applied() {
    let (_cloud, _a, b) = synced_watchlist();
    // Kept before the copy that is applied now, and with an edit here still to be sent.
    leave_kept(&b, 1);
    let mut edited = watchlists(&b)[0].clone();
    edited["name"] = "Edited here".into();
    b.store
        .lock()
        .unwrap()
        .replace_documents("watchlist", &[super::core::Raw(edited)])
        .unwrap();
    apply_nothing(&b);
    assert_eq!(watchlists(&b)[0]["name"], "Edited here");
    assert!(waiting(&b).is_empty(), "{:?}", waiting(&b));
}

#[test]
fn a_kept_record_newer_than_the_last_agreement_is_still_applied() {
    let (_cloud, _a, b) = synced_watchlist();
    leave_kept(&b, i64::MAX / 2);
    apply_nothing(&b);
    assert_eq!(watchlists(&b)[0]["name"], "Kept");
    assert!(waiting(&b).is_empty(), "{:?}", waiting(&b));
}
