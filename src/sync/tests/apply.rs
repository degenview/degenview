//! Two Macs, one cloud, the real core and the real apply layer: what the user would see.

use super::core::{Mac, Raw, mac, raw};
use crate::model::ChartAppearance;
use crate::model::chart::template::ChartAppearanceTemplate;
use crate::model::watchlist::{Watchlist, WatchlistEntry, WatchlistInstrument};
use crate::sync::engine::core::Phase;
use crate::sync::record::policy::EntityKind;
use crate::sync::transport::mock::MockCloud;
use degenview_market_core::{DataSource, InstrumentId};
use serde_json::{Value, json};

pub(in crate::sync) fn watchlist(
    id: u64,
    name: &str,
    markets: &[(u64, &str)],
    favorites: bool,
) -> Raw {
    let list = Watchlist {
        id,
        name: name.into(),
        entries: markets
            .iter()
            .map(|(entry, symbol)| {
                WatchlistEntry::Instrument(WatchlistInstrument {
                    id: *entry,
                    instrument: InstrumentId::new(DataSource::Binance, *symbol),
                    name: (*symbol).into(),
                    label: (*symbol).into(),
                    display_name: None,
                    image_url: None,
                    card: None,
                    resolved_name: None,
                })
            })
            .collect(),
        display: Default::default(),
        is_favorites: favorites,
        created_at_ms: 1,
        updated_at_ms: 2,
    };
    Raw(serde_json::to_value(list).unwrap())
}

pub(in crate::sync) fn put(mac: &Mac, rows: &[Raw]) {
    mac.store
        .lock()
        .unwrap()
        .replace_documents("watchlist", rows)
        .unwrap();
}

pub(in crate::sync) fn rows(mac: &Mac, table: &str) -> Vec<Value> {
    mac.store.lock().unwrap().raw_rows(table).unwrap()
}

pub(in crate::sync) fn symbols(row: &Value) -> Vec<String> {
    row["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            entry["Instrument"]["instrument"]["symbol"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

pub(in crate::sync) fn pair() -> (MockCloud, Mac, Mac) {
    let cloud = MockCloud::new();
    let mut a = mac(&cloud, "Mac A", "acct", Some("acct"));
    let mut b = mac(&cloud, "Mac B", "acct", Some("acct"));
    a.apply = true;
    b.apply = true;
    (cloud, a, b)
}

/// Lets both Macs upload and fetch until nothing moves.
pub(in crate::sync) fn settle(a: &mut Mac, b: &mut Mac) {
    for _ in 0..6 {
        a.core.request_sync();
        a.run();
        b.core.request_sync();
        b.run();
    }
}

pub(in crate::sync) fn outbox_len(mac: &Mac) -> usize {
    mac.outbox().len()
}

#[test]
fn a_list_made_on_one_mac_appears_on_the_other_without_echoing_back() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "watchlist");
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0]["name"], "Tech");
    assert_eq!(symbols(&on_b[0]), ["AAA"]);
    assert_eq!(outbox_len(&b), 0, "applying must not queue an upload");
    assert_eq!(outbox_len(&a), 0);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(a.phase(), Phase::UpToDate);
    assert_eq!(b.phase(), Phase::UpToDate);
}

#[test]
fn an_edit_travels_back_and_forth() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(
        &b,
        &[watchlist(10, "Tech", &[(1, "AAA"), (2, "BBB")], false)],
    );
    settle(&mut a, &mut b);
    assert_eq!(symbols(&rows(&a, "watchlist")[0]), ["AAA", "BBB"]);
    put(
        &a,
        &[watchlist(10, "Renamed", &[(1, "AAA"), (2, "BBB")], false)],
    );
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "Renamed");
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn concurrent_additions_on_both_macs_are_both_kept() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // Both edit while neither has seen the other's change.
    put(
        &a,
        &[watchlist(10, "Tech", &[(1, "AAA"), (2, "XXX")], false)],
    );
    put(
        &b,
        &[watchlist(10, "Tech", &[(1, "AAA"), (3, "YYY")], false)],
    );
    settle(&mut a, &mut b);
    let (la, lb) = (rows(&a, "watchlist"), rows(&b, "watchlist"));
    assert_eq!(symbols(&la[0]), symbols(&lb[0]));
    let mut merged = symbols(&la[0]);
    merged.sort();
    assert_eq!(merged, ["AAA", "XXX", "YYY"]);
    assert_eq!(la, lb, "both Macs hold byte-identical rows");
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_market_removed_and_added_again_while_both_macs_are_offline_is_not_lost() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[watchlist(10, "Tech", &[(1, "AAA"), (2, "BBB")], false)],
    );
    settle(&mut a, &mut b);
    // B removes BBB and uploads it; A takes the removal in.
    put(&b, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(symbols(&rows(&a, "watchlist")[0]), ["AAA"]);
    // Offline on both: A adds BBB back, B adds CCC.
    put(
        &a,
        &[watchlist(10, "Tech", &[(1, "AAA"), (3, "BBB")], false)],
    );
    put(
        &b,
        &[watchlist(10, "Tech", &[(1, "AAA"), (4, "CCC")], false)],
    );
    a.run();
    b.run();
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let mut kept = symbols(&rows(mac, "watchlist")[0]);
        kept.sort();
        assert_eq!(
            kept,
            ["AAA", "BBB", "CCC"],
            "the market added again is kept"
        );
    }
}

#[test]
fn additions_uploaded_before_either_mac_fetches_are_both_kept() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // Both add a market and upload, neither having fetched the other's change: the second upload
    // is refused by the cloud and has to be merged, not saved over the first.
    put(
        &a,
        &[watchlist(10, "Tech", &[(1, "AAA"), (2, "XXX")], false)],
    );
    put(
        &b,
        &[watchlist(10, "Tech", &[(1, "AAA"), (3, "YYY")], false)],
    );
    a.run();
    b.run();
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let mut kept = symbols(&rows(mac, "watchlist")[0]);
        kept.sort();
        assert_eq!(kept, ["AAA", "XXX", "YYY"]);
    }
    assert_eq!(rows(&a, "watchlist"), rows(&b, "watchlist"));
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn the_same_market_added_on_both_macs_appears_once() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[], false)]);
    settle(&mut a, &mut b);
    put(&a, &[watchlist(10, "Tech", &[(111, "BTC")], false)]);
    put(&b, &[watchlist(10, "Tech", &[(222, "BTC")], false)]);
    settle(&mut a, &mut b);
    assert_eq!(symbols(&rows(&a, "watchlist")[0]), ["BTC"]);
    assert_eq!(rows(&a, "watchlist"), rows(&b, "watchlist"));
}

#[test]
fn a_deletion_propagates_and_a_stale_mac_does_not_resurrect_the_list() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "Tech", &[(1, "AAA")], false),
            watchlist(11, "Keep", &[], false),
        ],
    );
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 2);

    // B goes away; A deletes the list and syncs.
    put(&a, &[watchlist(11, "Keep", &[], false)]);
    a.core.request_sync();
    a.run();
    assert_eq!(cloud.names(), ["watchlist.11"]);

    // B comes back, unchanged: the deletion reaches it and it does not re-upload the list.
    settle(&mut a, &mut b);
    let on_b = rows(&b, "watchlist");
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0]["name"], "Keep");
    assert_eq!(cloud.names(), ["watchlist.11"]);
    assert_eq!(outbox_len(&b), 0);
    let meta = b
        .store
        .lock()
        .unwrap()
        .entity_meta(EntityKind::Watchlist, "10")
        .unwrap()
        .unwrap();
    assert!(meta.deleted);
}

#[test]
fn an_edit_made_offline_beats_a_deletion_made_elsewhere() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(10, "Tech", &[(1, "AAA")], false),
            watchlist(11, "Keep", &[], false),
        ],
    );
    settle(&mut a, &mut b);

    put(&a, &[watchlist(11, "Keep", &[], false)]);
    a.core.request_sync();
    a.run();
    // B edited the list while offline.
    put(
        &b,
        &[
            watchlist(10, "Tech", &[(1, "AAA"), (2, "BBB")], false),
            watchlist(11, "Keep", &[], false),
        ],
    );
    settle(&mut a, &mut b);
    let on_a = rows(&a, "watchlist");
    assert_eq!(on_a.len(), 2, "the list came back on A");
    assert!(
        on_a.iter()
            .any(|row| row["name"] == "Tech" && symbols(row) == ["AAA", "BBB"])
    );
    assert_eq!(rows(&b, "watchlist").len(), 2);
    assert!(cloud.names().contains(&"watchlist.10".to_string()));
}

#[test]
fn each_macs_favorites_list_merges_without_ping_pong() {
    let (cloud, mut a, mut b) = pair();
    put(&a, &[watchlist(1111, "Favorites", &[(1, "AAA")], true)]);
    put(&b, &[watchlist(2222, "Favorites", &[(2, "BBB")], true)]);
    a.core.start();
    b.core.start();
    settle(&mut a, &mut b);
    let (la, lb) = (rows(&a, "watchlist"), rows(&b, "watchlist"));
    assert_eq!(la.len(), 1);
    assert_eq!(lb.len(), 1);
    assert_eq!(la[0]["id"], 1111, "each Mac keeps its own row id");
    assert_eq!(lb[0]["id"], 2222);
    let mut both = symbols(&la[0]);
    both.sort();
    assert_eq!(both, ["AAA", "BBB"]);
    assert_eq!(symbols(&la[0]), symbols(&lb[0]));
    assert!(la[0]["is_favorites"].as_bool().unwrap());
    assert_eq!(cloud.names(), ["watchlist.favorites"]);
    // Nothing keeps moving once they agree.
    let saves = cloud.save_attempts();
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), saves);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

pub(in crate::sync) fn template(id: u64, name: &str) -> Raw {
    let t = ChartAppearanceTemplate {
        id,
        name: name.into(),
        description: None,
        appearance: ChartAppearance::default(),
        created_at: 1,
        updated_at: 2,
    };
    Raw(serde_json::to_value(t).unwrap())
}

#[test]
fn templates_sync_and_built_in_ids_are_refused() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.store
        .lock()
        .unwrap()
        .replace_documents("chart_template", &[template(1500, "Mine")])
        .unwrap();
    settle(&mut a, &mut b);
    let on_b = rows(&b, "chart_template");
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0]["name"], "Mine");
    assert_eq!(outbox_len(&b), 0);

    // A record claiming a built-in preset's id is not applied, only kept.
    let forged = serde_json::to_value(template(5, "Pretends to be built in")).unwrap();
    cloud.put_from_elsewhere(raw("chart_template.5", &forged, 1, 1, "Z"), "Z");
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "chart_template").len(), 1);
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter()
            .any(|r| r.record_name == "chart_template.5" && r.reason == "invalid")
    );
}

#[test]
fn a_portable_setting_travels_and_local_ones_do_not() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    {
        let store = a.store.lock().unwrap();
        store.set_setting("appTheme", &"dark").unwrap();
        store
            .set_setting("alert.health", &json!({"heartbeat_ms": 5}))
            .unwrap();
        store
            .set_setting("mcp.settings", &json!({"port": 4242}))
            .unwrap();
    }
    settle(&mut a, &mut b);
    let store = b.store.lock().unwrap();
    assert_eq!(store.raw_setting("appTheme").unwrap(), Some(json!("dark")));
    assert_eq!(store.raw_setting("alert.health").unwrap(), None);
    assert_eq!(store.raw_setting("mcp.settings").unwrap(), None);
    drop(store);
    assert_eq!(outbox_len(&b), 0);
}

/// Keys this version keeps on the Mac, from security and consent state to a key it has never heard of.
const LOCAL_ONLY_KEYS: [&str; 8] = [
    "mcp.settings",
    "mcp.permissions",
    "ai.prefs",
    "net.proxy",
    "update.channel",
    "content.prefs",
    "drawing.favoritesBar",
    "from.a.newer.version",
];

#[test]
fn a_record_for_a_setting_kept_on_this_mac_is_never_applied() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    for key in LOCAL_ONLY_KEYS {
        b.store
            .lock()
            .unwrap()
            .set_setting(key, &json!({"mine": true}))
            .unwrap();
        // A stale record from a development build, a newer client or a hand edit in the dashboard.
        cloud.put_from_elsewhere(
            raw(
                &format!("setting.{key}"),
                &json!({"theirs": true}),
                5,
                9,
                "Z",
            ),
            "Z",
        );
    }
    settle(&mut a, &mut b);

    let store = b.store.lock().unwrap();
    for key in LOCAL_ONLY_KEYS {
        assert_eq!(
            store.raw_setting(key).unwrap(),
            Some(json!({"mine": true})),
            "{key} was overwritten from iCloud"
        );
        assert!(
            store
                .entity_meta(EntityKind::Setting, key)
                .unwrap()
                .is_none(),
            "{key} is tracked for sync"
        );
        assert!(
            store
                .inbox()
                .unwrap()
                .iter()
                .any(|r| r.record_name == format!("setting.{key}") && r.reason == "invalid"),
            "{key} was not kept aside"
        );
    }
    drop(store);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn a_deletion_for_a_setting_kept_on_this_mac_changes_nothing() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    for key in LOCAL_ONLY_KEYS {
        b.store
            .lock()
            .unwrap()
            .set_setting(key, &json!({"mine": true}))
            .unwrap();
        cloud.put_from_elsewhere(
            raw(
                &format!("setting.{key}"),
                &json!({"theirs": true}),
                5,
                9,
                "Z",
            ),
            "Z",
        );
    }
    settle(&mut a, &mut b);
    for key in LOCAL_ONLY_KEYS {
        cloud.delete_from_elsewhere(&format!("setting.{key}"), "Z");
    }
    settle(&mut a, &mut b);

    let store = b.store.lock().unwrap();
    for key in LOCAL_ONLY_KEYS {
        assert_eq!(
            store.raw_setting(key).unwrap(),
            Some(json!({"mine": true})),
            "{key} was deleted from iCloud"
        );
        assert!(
            store
                .entity_meta(EntityKind::Setting, key)
                .unwrap()
                .is_none()
        );
    }
    drop(store);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn snapshot_preferences_never_overwrite_this_macs_consented_hosts() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    b.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({"provider": null, "providers": {}, "include_trading": false, "scale": "X1", "consented": ["trusted.example"]}),
        )
        .unwrap();
    // The later edit wins; two edits in one millisecond would be decided by random device ids.
    std::thread::sleep(std::time::Duration::from_millis(3));
    a.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({
                "provider": "imgbb",
                "providers": {"imgbb": {"expiry": "7d"}},
                "include_trading": true, "scale": "X2", "consented": ["evil.example"]
            }),
        )
        .unwrap();
    settle(&mut a, &mut b);
    let prefs = b
        .store
        .lock()
        .unwrap()
        .raw_setting("snapshot.prefs")
        .unwrap()
        .unwrap();
    assert_eq!(prefs["provider"], "imgbb");
    assert_eq!(prefs["providers"]["imgbb"]["expiry"], "7d");
    assert_eq!(prefs["include_trading"], true);
    assert_eq!(prefs["consented"], json!(["trusted.example"]));
}

#[test]
fn a_mac_from_before_providers_does_not_turn_this_macs_provider_off() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    b.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({"provider": "imgbb", "providers": {"imgbb": {"expiry": "1d"}}, "include_trading": false, "scale": "X1", "consented": []}),
        )
        .unwrap();
    // A Mac still on the old version writes the one `host` it knows, and changes the scale. Its
    // record is the later one and carries the shape this version no longer writes.
    cloud.put_from_elsewhere(
        raw(
            "setting.snapshot.prefs",
            &json!({"host": "https://old.example/up", "include_trading": false, "scale": "X2"}),
            9,
            4_000_000_000_000,
            "Z",
        ),
        "Z",
    );
    settle(&mut a, &mut b);
    let prefs = b
        .store
        .lock()
        .unwrap()
        .raw_setting("snapshot.prefs")
        .unwrap()
        .unwrap();
    assert_eq!(prefs["scale"], "X2", "what the older Mac changed is taken");
    assert_eq!(
        prefs["provider"], "imgbb",
        "the provider chosen here is kept"
    );
    let read: crate::model::chart::snapshot::SnapshotPrefs = serde_json::from_value(prefs).unwrap();
    assert_eq!(read.provider.as_deref(), Some("imgbb"));
    assert_eq!(
        read.settings_of("imgbb").get("expiry").map(String::as_str),
        Some("1d")
    );
}

#[test]
fn a_mac_from_before_providers_gives_a_new_mac_its_host() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    cloud.put_from_elsewhere(
        raw(
            "setting.snapshot.prefs",
            &json!({"host": "https://old.example/up", "include_trading": true, "scale": "X1"}),
            9,
            4_000_000_000_000,
            "Z",
        ),
        "Z",
    );
    settle(&mut a, &mut b);
    let prefs = b
        .store
        .lock()
        .unwrap()
        .raw_setting("snapshot.prefs")
        .unwrap()
        .unwrap();
    let read: crate::model::chart::snapshot::SnapshotPrefs = serde_json::from_value(prefs).unwrap();
    assert_eq!(read.provider.as_deref(), Some("self_hosted"));
    assert_eq!(
        read.settings_of("self_hosted")
            .get("host")
            .map(String::as_str),
        Some("https://old.example/up")
    );
    assert!(read.include_trading);
    assert!(read.consented.is_empty());
}

#[test]
fn a_record_this_version_cannot_decode_is_kept_not_applied() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    // Valid envelope, but the entries are not something the app's model can read.
    let broken = json!({"id": 77, "name": "Odd", "entries": [{"Instrument": {"nope": true}}]});
    cloud.put_from_elsewhere(raw("watchlist.77", &broken, 1, 1, "Z"), "Z");
    settle(&mut a, &mut b);
    assert!(rows(&b, "watchlist").is_empty());
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter()
            .any(|r| r.record_name == "watchlist.77" && r.reason == "invalid")
    );
}

#[test]
fn a_table_holding_a_row_from_a_newer_version_is_never_rewritten() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    // A row this version cannot read (say, written by a newer app).
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "INSERT INTO watchlist (id, position, payload) VALUES ('999', 0, '{\"future\": true}')",
        )
        .unwrap();
    put_remote(&cloud, 10, "Tech");
    settle(&mut a, &mut b);
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter()
            .any(|r| r.record_name == "watchlist.10" && r.reason == "local_unreadable")
    );
    let on_b = b.store.lock().unwrap().raw_rows("watchlist").unwrap();
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0], json!({"future": true}));
}

#[test]
fn a_deletion_of_a_record_this_version_cannot_read_removes_the_copy_it_kept() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    cloud.put_from_elsewhere(raw("hologram.3", &json!({"x": 1}), 1, 1, "Z"), "Z");
    settle(&mut a, &mut b);
    let waiting = |mac: &Mac| {
        mac.store
            .lock()
            .unwrap()
            .inbox()
            .unwrap()
            .iter()
            .any(|r| r.record_name == "hologram.3")
    };
    assert!(waiting(&b), "kept while it cannot be read");

    // The newer app deletes it; this one does not know the kind but must not keep the copy,
    // or an update that teaches it the kind would bring the deleted record back.
    cloud.delete_from_elsewhere("hologram.3", "Z");
    settle(&mut a, &mut b);
    assert!(!waiting(&b), "the deleted record is still set aside");
}

#[test]
fn a_remote_deletion_that_cannot_be_applied_yet_is_kept_and_applied_later() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[], false)]);
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 1);

    // B now holds a row it cannot read (written by a newer app), so its table is never rewritten.
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "INSERT INTO watchlist (id, position, payload) VALUES ('999', 1, '{\"future\": true}')",
        )
        .unwrap();
    put(&a, &[]);
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 2, "the table was rewritten");
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter().any(|r| r.record_name == "watchlist.10"
            && r.reason == crate::sync::engine::apply::DELETE_PENDING),
        "{kept:?}"
    );

    // An update makes the row readable (here: the row goes away). The next apply carries it out.
    b.store
        .lock()
        .unwrap()
        .execute_raw("DELETE FROM watchlist WHERE id = '999'")
        .unwrap();
    let empty = crate::sync::engine::core::RemoteBatch {
        id: 0,
        records: Vec::new(),
        deletions: Vec::new(),
    };
    b.apply_to_store(&empty);
    assert!(
        rows(&b, "watchlist").is_empty(),
        "the delete never happened"
    );
    assert!(
        b.store
            .lock()
            .unwrap()
            .inbox()
            .unwrap()
            .iter()
            .all(|r| r.reason != crate::sync::engine::apply::DELETE_PENDING)
    );
    settle(&mut a, &mut b);
    assert!(rows(&b, "watchlist").is_empty(), "it came back");
    assert!(
        !cloud.names().contains(&"watchlist.10".to_string()),
        "it was uploaded again"
    );
}

#[test]
fn a_record_kept_for_an_unreadable_table_is_applied_once_the_table_can_be_read() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "INSERT INTO watchlist (id, position, payload) VALUES ('999', 0, '{\"future\": true}')",
        )
        .unwrap();
    put_remote(&cloud, 10, "Tech");
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 1);

    b.store
        .lock()
        .unwrap()
        .execute_raw("DELETE FROM watchlist WHERE id = '999'")
        .unwrap();
    let empty = crate::sync::engine::core::RemoteBatch {
        id: 0,
        records: Vec::new(),
        deletions: Vec::new(),
    };
    b.apply_to_store(&empty);
    let on_b = rows(&b, "watchlist");
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0]["name"], "Tech");
}

fn put_remote(cloud: &MockCloud, id: u64, name: &str) {
    let payload: Value = serde_json::to_value(watchlist(id, name, &[], false).0).unwrap();
    cloud.put_from_elsewhere(raw(&format!("watchlist.{id}"), &payload, 1, 1, "Z"), "Z");
}

#[test]
fn delivering_the_same_changes_twice_is_harmless() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let batch = b.batches.last().cloned().expect("B received a batch");
    let before = rows(&b, "watchlist");
    let report = b.apply_to_store(&batch);
    assert_eq!(rows(&b, "watchlist"), before);
    assert_eq!(outbox_len(&b), 0);
    assert_eq!(report.inboxed, 0);
}

#[test]
fn an_older_version_arriving_late_does_not_overwrite_a_newer_one() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "v1", &[], false)]);
    settle(&mut a, &mut b);
    put(&a, &[watchlist(10, "v2", &[], false)]);
    put(&a, &[watchlist(10, "v3", &[], false)]);
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "v3");
    // The first delivery is replayed out of order.
    let first = b.batches.first().cloned().unwrap();
    let report = b.apply_to_store(&first);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "v3");
    assert_eq!(report.kept_local, 1);
}

#[test]
fn a_remote_delete_of_a_never_synced_list_just_records_the_tombstone() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let record = crate::sync::engine::core::RemoteBatch {
        id: 99,
        records: vec![],
        deletions: vec![
            crate::sync::record::RecordName::new(EntityKind::Watchlist, "12345").unwrap(),
        ],
    };
    let report = b.apply_to_store(&record);
    assert_eq!(report.applied, 0);
    let meta = b
        .store
        .lock()
        .unwrap()
        .entity_meta(EntityKind::Watchlist, "12345")
        .unwrap()
        .unwrap();
    assert!(meta.deleted);
}

#[test]
fn a_failed_apply_changes_nothing() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&b, &[watchlist(10, "Mine", &[], false)]);
    settle(&mut a, &mut b);
    let before = rows(&b, "watchlist");
    // Make the next write fail partway, after the entity was linked.
    b.store
        .lock()
        .unwrap()
        .execute_raw(
            "CREATE TRIGGER fail_write BEFORE INSERT ON watchlist BEGIN SELECT RAISE(ABORT, 'disk full'); END",
        )
        .unwrap();
    let payload = serde_json::to_value(watchlist(10, "Mine", &[(1, "NEW")], false).0).unwrap();
    let batch = crate::sync::engine::core::RemoteBatch {
        id: 5,
        records: vec![crate::sync::engine::core::RemoteRecord {
            record: crate::sync::record::SyncRecord {
                name: crate::sync::record::RecordName::new(EntityKind::Watchlist, "10").unwrap(),
                schema_version: 1,
                revision: 50,
                origin_device: "Z".into(),
                modified_ms: 9,
                payload: serde_json::to_vec(&payload).unwrap(),
            },
            value: payload,
            system_fields: vec![1],
        }],
        deletions: vec![],
    };
    let state = b.store.lock().unwrap().sync_state().unwrap().unwrap();
    let ctx = crate::sync::engine::apply::ApplyCtx {
        device_id: state.device_id,
        device_name: state.device_name,
        now_ms: 5,
        date: "2026-10-20".into(),
    };
    let store = b.store.lock().unwrap();
    assert!(
        crate::sync::engine::apply::apply_batch(
            &store,
            &mut crate::sync::record::scripts::NoScripts,
            &batch,
            &ctx
        )
        .is_err()
    );
    let meta = store
        .entity_meta(EntityKind::Watchlist, "10")
        .unwrap()
        .unwrap();
    drop(store);
    assert_eq!(rows(&b, "watchlist"), before);
    assert_ne!(
        meta.revision, 50,
        "the link was rolled back with the failed write"
    );
}

// MARK: Layouts and drawings

fn trend(id: u64, price: f64) -> Value {
    json!({"TrendLine": {"id": id, "a": {"time_ms": 1, "price": price}, "b": {"time_ms": 2, "price": price}}})
}

/// A saved layout as stored. `charts` is `(chart id, symbol, drawings as (id, price))`.
/// A chart in a test layout: its id, symbol, and drawings as `(id, price)`.
type TestChart<'a> = (u64, &'a str, &'a [(u64, f64)]);

pub(super) fn layout(id: u64, name: &str, charts: &[TestChart]) -> Raw {
    let indicators = serde_json::to_value(crate::model::IndicatorConfig::default()).unwrap();
    let source = serde_json::to_value(DataSource::Binance).unwrap();
    let charts: Vec<Value> = charts
        .iter()
        .map(|(chart, symbol, drawings)| {
            json!({
                "id": chart, "symbol": symbol, "source": source, "log_scale": false,
                "y_zoom": 1.0, "indicators": indicators,
                "drawings": drawings.iter().map(|(d, p)| trend(*d, *p)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let value = json!({
        "id": id, "name": name, "timeframe": "Day", "created_at_ms": 1, "charts": charts,
        "candle_count": 0, "last_opened_at_ms": 5, "autosave": true,
    });
    assert!(
        crate::store::sync::row_decodes("saved_view", &value.to_string()),
        "test layout must decode"
    );
    Raw(value)
}

pub(in crate::sync) fn put_layouts(mac: &Mac, layouts: &[Raw]) {
    mac.store
        .lock()
        .unwrap()
        .replace_documents("saved_view", layouts)
        .unwrap();
}

fn drawings_of(row: &Value, chart: u64) -> Vec<(u64, f64)> {
    row["charts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == chart)
        .unwrap()["drawings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let body = d.as_object().unwrap().values().next().unwrap();
            (
                body["id"].as_u64().unwrap(),
                body["a"]["price"].as_f64().unwrap(),
            )
        })
        .collect()
}

fn layout_named<'a>(layouts: &'a [Value], name: &str) -> &'a Value {
    layouts
        .iter()
        .find(|l| l["name"] == name)
        .unwrap_or_else(|| panic!("no layout {name}"))
}

#[test]
fn a_layout_and_its_drawings_arrive_as_separate_records() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    assert_eq!(
        cloud.names(),
        ["layout.10", "layoutdrawing.10.1.1", "layoutdrawing.10.1.2"]
    );
    let on_b = rows(&b, "saved_view");
    assert_eq!(on_b.len(), 1);
    assert_eq!(drawings_of(&on_b[0], 1), [(1, 1.0), (2, 2.0)]);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn drawings_of_two_markets_travel_as_one_record_each_and_arrive_filed_by_market() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut row = layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])]);
    for (drawing, market) in row.0["charts"][0]["drawings"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(["BINANCE:BTCUSDT", "BINANCE:ETHUSDT"])
    {
        let body = drawing
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        body["market"] = json!(market);
        body["since"] = json!(crate::model::drawings::MARKET_FORMAT);
    }
    put_layouts(&a, &[row]);
    settle(&mut a, &mut b);
    assert_eq!(
        cloud.names(),
        ["layout.10", "layoutdrawing.10.1.1", "layoutdrawing.10.1.2"],
        "the market is in the drawing: no other record, no other key"
    );
    let on_b: crate::model::SavedView =
        serde_json::from_value(rows(&b, "saved_view")[0].clone()).unwrap();
    let drawings = &on_b.charts[0].drawings;
    assert_eq!(drawings.get("BINANCE:BTCUSDT").len(), 1);
    assert_eq!(drawings.get("BINANCE:ETHUSDT").len(), 1);
    assert_eq!(drawings.highest_id(), Some(2));
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn per_device_layout_fields_stay_per_device() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert!(
        on_b[0].get("last_opened_at_ms").is_none_or(Value::is_null),
        "not A's open time"
    );
    assert!(
        on_b[0].get("autosave").is_none_or(Value::is_null),
        "not A's autosave choice"
    );
    // B turns autosave on and later receives a structural change from A: it keeps its choice.
    let mut row = on_b[0].clone();
    row["autosave"] = json!(true);
    row["last_opened_at_ms"] = json!(777);
    b.store
        .lock()
        .unwrap()
        .replace_documents("saved_view", &[Raw(row)])
        .unwrap();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[]), (2, "ETH", &[])])],
    );
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert_eq!(on_b[0]["charts"].as_array().unwrap().len(), 2);
    assert_eq!(on_b[0]["autosave"], true);
    assert_eq!(on_b[0]["last_opened_at_ms"], 777);
}

#[test]
fn moving_one_drawing_uploads_only_that_drawing() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    let before = cloud.save_attempts();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 9.5)])])],
    );
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    assert_eq!(
        drawings_of(&rows(&b, "saved_view")[0], 1),
        [(1, 1.0), (2, 9.5)]
    );
}

#[test]
fn edits_to_different_drawings_on_two_macs_both_survive() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 5.0), (2, 2.0)])])],
    );
    put_layouts(
        &b,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 7.0)])])],
    );
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    assert_eq!(drawings_of(&ra[0], 1), [(1, 5.0), (2, 7.0)]);
    assert_eq!(ra, rb);
}

#[test]
fn both_macs_editing_the_same_drawing_converge_on_one_version() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0)])])]);
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[(1, 3.0)])])]);
    put_layouts(&b, &[layout(10, "Main", &[(1, "BTC", &[(1, 4.0)])])]);
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    assert_eq!(ra, rb);
    assert_eq!(drawings_of(&ra[0], 1).len(), 1);
}

#[test]
fn two_new_drawings_with_the_same_id_are_both_kept() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    // Each Mac draws a new line; both numbered it 3.
    put_layouts(
        &a,
        &[layout(
            10,
            "Main",
            &[(1, "BTC", &[(1, 1.0), (2, 2.0), (3, 10.0)])],
        )],
    );
    put_layouts(
        &b,
        &[layout(
            10,
            "Main",
            &[(1, "BTC", &[(1, 1.0), (2, 2.0), (3, 99.0)])],
        )],
    );
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    let mut prices: Vec<f64> = drawings_of(&ra[0], 1).into_iter().map(|(_, p)| p).collect();
    prices.sort_by(f64::total_cmp);
    assert_eq!(
        prices,
        [1.0, 2.0, 10.0, 99.0],
        "neither new drawing was lost"
    );
    let ids: std::collections::HashSet<_> = drawings_of(&ra[0], 1)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids.len(), 4, "ids are unique again");
    // Both Macs hold the same drawings; their stacking order is each Mac's own.
    let sorted = |row: &Value| {
        let mut drawings = drawings_of(row, 1);
        drawings.sort_by_key(|x| x.0);
        drawings
    };
    assert_eq!(sorted(&ra[0]), sorted(&rb[0]));
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn deleting_a_drawing_propagates() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[(2, 2.0)])])]);
    settle(&mut a, &mut b);
    assert_eq!(drawings_of(&rows(&b, "saved_view")[0], 1), [(2, 2.0)]);
    assert!(!cloud.names().contains(&"layoutdrawing.10.1.1".to_string()));
}

#[test]
fn deleting_the_first_drawing_does_not_touch_the_others() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(
            10,
            "Main",
            &[(1, "BTC", &[(1, 1.0), (2, 2.0), (3, 3.0)])],
        )],
    );
    settle(&mut a, &mut b);
    let before = cloud.save_attempts();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(2, 2.0), (3, 3.0)])])],
    );
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before, "only a delete is sent");
    assert_eq!(cloud.delete_attempts(), 1);
    assert_eq!(
        drawings_of(&rows(&b, "saved_view")[0], 1),
        [(2, 2.0), (3, 3.0)]
    );
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn deleting_a_layout_removes_it_and_its_drawings_for_a_stale_mac() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[
            layout(10, "Gone", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])]),
            layout(11, "Kept", &[(1, "ETH", &[])]),
        ],
    );
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(11, "Kept", &[(1, "ETH", &[])])]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0]["name"], "Kept");
    assert_eq!(cloud.names(), ["layout.11"]);
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn a_layout_edited_offline_survives_its_deletion_elsewhere_with_its_drawings() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[
            layout(10, "Doomed", &[(1, "BTC", &[(1, 1.0)])]),
            layout(11, "Other", &[(1, "ETH", &[])]),
        ],
    );
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(11, "Other", &[(1, "ETH", &[])])]);
    a.core.request_sync();
    a.run();
    // B adds a second chart to the layout while offline.
    put_layouts(
        &b,
        &[
            layout(10, "Doomed", &[(1, "BTC", &[(1, 1.0)]), (2, "SOL", &[])]),
            layout(11, "Other", &[(1, "ETH", &[])]),
        ],
    );
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    assert_eq!(ra.len(), 2);
    let doomed = layout_named(&ra, "Doomed");
    assert_eq!(doomed["charts"].as_array().unwrap().len(), 2);
    assert_eq!(
        drawings_of(doomed, 1),
        [(1, 1.0)],
        "its drawings came back too"
    );
    assert_eq!(ra.len(), rb.len());
    assert!(cloud.names().contains(&"layoutdrawing.10.1.1".to_string()));
}

#[test]
fn conflicting_layout_structures_keep_both_as_a_recoverable_copy() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    settle(&mut a, &mut b);
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[]), (2, "ETH", &[])])],
    );
    put_layouts(
        &b,
        &[layout(10, "Main", &[(1, "BTC", &[]), (3, "SOL", &[])])],
    );
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    assert_eq!(ra.len(), 2, "the original and one conflict copy");
    let symbols_in = |layouts: &[Value]| -> Vec<String> {
        let mut all: Vec<String> = layouts
            .iter()
            .flat_map(|l| {
                l["charts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c["symbol"].as_str().unwrap().to_string())
            })
            .collect();
        all.sort();
        all.dedup();
        all
    };
    assert_eq!(symbols_in(&ra), ["BTC", "ETH", "SOL"], "no chart was lost");
    assert!(
        ra.iter()
            .any(|l| l["name"].as_str().unwrap().contains("conflict from"))
    );
    let names = |layouts: &[Value]| -> Vec<String> {
        let mut n: Vec<String> = layouts
            .iter()
            .map(|l| l["name"].as_str().unwrap().to_string())
            .collect();
        n.sort();
        n
    };
    assert_eq!(
        names(&ra),
        names(&rb),
        "both Macs end with the same layouts"
    );
    let conflicts = a.store.lock().unwrap().conflicts().unwrap().len()
        + b.store.lock().unwrap().conflicts().unwrap().len();
    assert!(conflicts >= 1);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn layouts_uploaded_before_either_mac_fetches_keep_both_versions() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    settle(&mut a, &mut b);
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[]), (2, "ETH", &[])])],
    );
    put_layouts(
        &b,
        &[layout(10, "Main", &[(1, "BTC", &[]), (3, "SOL", &[])])],
    );
    // Both upload before either fetches: the second upload is refused by the cloud.
    a.run();
    b.run();
    settle(&mut a, &mut b);
    let (ra, rb) = (rows(&a, "saved_view"), rows(&b, "saved_view"));
    assert_eq!(ra.len(), 2, "the original and one conflict copy");
    assert_eq!(ra, rb);
    let mut symbols: Vec<String> = ra
        .iter()
        .flat_map(|l| {
            l["charts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["symbol"].as_str().unwrap().to_string())
        })
        .collect();
    symbols.sort();
    symbols.dedup();
    assert_eq!(symbols, ["BTC", "ETH", "SOL"], "neither edit was lost");
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_layout_renamed_on_one_mac_is_not_a_conflict() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(10, "Renamed", &[(1, "BTC", &[])])]);
    put_layouts(&b, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    settle(&mut a, &mut b);
    assert_eq!(rows(&a, "saved_view").len(), 1);
    assert_eq!(rows(&b, "saved_view").len(), 1);
    assert_eq!(rows(&b, "saved_view")[0]["name"], "Renamed");
}

#[test]
fn a_drawing_that_arrives_before_its_layout_waits_and_is_applied_later() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.run();
    b.run();
    // The drawing reaches B first.
    let drawing = json!({"drawing": trend(1, 4.5)});
    cloud.put_from_elsewhere(raw("layoutdrawing.10.1.1", &drawing, 1, 1, "Z"), "Z");
    b.core.request_sync();
    b.run();
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter()
            .any(|r| r.record_name == "layoutdrawing.10.1.1" && r.reason == "orphan")
    );
    assert!(rows(&b, "saved_view").is_empty());

    // Then its layout arrives.
    let structure = serde_json::to_value(layout(10, "Main", &[(1, "BTC", &[])]).0).unwrap();
    let mut structure = structure;
    structure["charts"][0]
        .as_object_mut()
        .unwrap()
        .remove("drawings");
    structure
        .as_object_mut()
        .unwrap()
        .remove("last_opened_at_ms");
    structure.as_object_mut().unwrap().remove("autosave");
    cloud.put_from_elsewhere(raw("layout.10", &structure, 1, 1, "Z"), "Z");
    b.core.request_sync();
    b.run();
    let on_b = rows(&b, "saved_view");
    assert_eq!(on_b.len(), 1);
    assert_eq!(drawings_of(&on_b[0], 1), [(1, 4.5)]);
    assert!(
        b.store
            .lock()
            .unwrap()
            .inbox()
            .unwrap()
            .iter()
            .all(|r| r.reason != "orphan")
    );
}

#[test]
fn an_unreadable_future_drawing_travels_untouched() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut row = layout(10, "Main", &[(1, "BTC", &[(1, 1.0)])]).0;
    let future = json!({"HologramTool": {"id": 2, "anchors": [1, 2, 3], "newer": {"x": true}}});
    row["charts"][0]["drawings"]
        .as_array_mut()
        .unwrap()
        .push(future.clone());
    a.store
        .lock()
        .unwrap()
        .replace_documents("saved_view", &[Raw(row)])
        .unwrap();
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    let drawings = on_b[0]["charts"][0]["drawings"].as_array().unwrap();
    assert!(
        drawings.contains(&future),
        "the future drawing is preserved exactly"
    );
}

/// A layout holding one chart whose drawings are `drawings`, as stored.
pub(in crate::sync) fn layout_of(id: u64, name: &str, drawings: &[crate::model::Drawing]) -> Raw {
    let mut row = layout(id, name, &[(1, "BTC", &[])]).0;
    row["charts"][0]["drawings"] = Value::Array(
        drawings
            .iter()
            .map(|drawing| serde_json::to_value(drawing).unwrap())
            .collect(),
    );
    assert!(
        crate::store::sync::row_decodes("saved_view", &row.to_string()),
        "the layout decodes"
    );
    Raw(row)
}

/// One drawing of every line, channel and pitchfork tool, with a style that uses every new
/// setting and text where the tool takes it.
fn every_line_tool() -> Vec<crate::model::Drawing> {
    use crate::model::{Anchor, Drawing, Placement, Tool};
    let anchors: Vec<Anchor> = (0..4)
        .map(|index| Anchor {
            time_ms: 1_700_000_000_000 + index * 3_600_000,
            price: 100.0 + index as f64 * 7.5,
        })
        .collect();
    Tool::line_tools()
        .enumerate()
        .map(|(index, tool)| {
            let count = match tool.spec().placement {
                Placement::Points(count) => usize::from(count),
                _ => 1,
            };
            let mut style = tool.default_style();
            style.pitchfork_levels[3].line.enabled = true;
            style.pitchfork_levels[3].ratio = 0.7;
            style.channel_levels[0].line.enabled = true;
            style.regression.upper_dev = 1.5;
            style.use_one_color = true;
            style.time_label = true;
            style.text.orientation = crate::model::drawings::style::TextOrientation::Vertical;
            let mut drawing =
                Drawing::build(tool, index as u64 + 1, &anchors[..count], style).unwrap();
            drawing.set_text("a note\non two lines");
            drawing
        })
        .collect()
}

#[test]
fn every_line_channel_and_pitchfork_reaches_the_other_mac_exactly_as_drawn() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_line_tool();
    assert_eq!(drawings.len(), 17);
    put_layouts(&a, &[layout_of(10, "Lines", &drawings)]);
    settle(&mut a, &mut b);
    // The layout and one record per drawing: nothing about the new tools needed a record of its own.
    assert_eq!(
        cloud.names().len(),
        1 + drawings.len(),
        "{:?}",
        cloud.names()
    );
    let on_b = rows(&b, "saved_view");
    let received: Vec<Value> = on_b[0]["charts"][0]["drawings"].as_array().unwrap().clone();
    assert_eq!(received.len(), 17);
    for (sent, got) in drawings.iter().zip(&received) {
        assert_eq!(
            &serde_json::to_value(sent).unwrap(),
            got,
            "{:?}",
            sent.tool()
        );
        // And it still reads as the drawing it was.
        let back: crate::model::Drawing = serde_json::from_value(got.clone()).unwrap();
        assert_eq!(&back, sent);
    }
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
    // Changing one level of one fork uploads that drawing and nothing else.
    let before = cloud.save_attempts();
    let mut edited = drawings.clone();
    let fork = edited
        .iter_mut()
        .find(|drawing| drawing.tool() == Some(crate::model::Tool::Pitchfork))
        .unwrap();
    let mut style = *fork.style().unwrap();
    style.pitchfork_levels[3].ratio = 0.9;
    fork.set_style(style);
    put_layouts(&a, &[layout_of(10, "Lines", &edited)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    let on_b = rows(&b, "saved_view");
    let pitchfork = on_b[0]["charts"][0]["drawings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|drawing| drawing["Shape"]["geometry"]["pitchfork"]["variant"] == "standard")
        .unwrap();
    assert_eq!(
        pitchfork["Shape"]["style"]["pitchfork_levels"][3]["ratio"],
        json!(0.9f32 as f64)
    );
}

/// One drawing of every pattern, Elliott wave and cycle tool, with a style that uses every option
/// they have.
fn every_pattern_tool() -> Vec<crate::model::Drawing> {
    use crate::model::pattern::elliott::Degree;
    use crate::model::{Anchor, Drawing, Placement, Tool};
    let anchors: Vec<Anchor> = (0..7)
        .map(|index| Anchor {
            time_ms: 1_700_000_000_000 + index * 3_600_000,
            price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
        })
        .collect();
    Tool::pattern_tools()
        .enumerate()
        .map(|(index, tool)| {
            let count = match tool.spec().placement {
                Placement::Points(count) => usize::from(count),
                _ => 1,
            };
            let mut style = tool.default_style();
            style.pattern.degree = Degree::Primary;
            style.pattern.precision = 2;
            style.pattern.ratios = index % 2 == 0;
            style.text.size = 16.0;
            Drawing::build(tool, index as u64 + 1, &anchors[..count], style).unwrap()
        })
        .collect()
}

/// One drawing of every forecasting, volume and measurement tool, with options that are not the
/// defaults.
fn every_forecast_tool() -> Vec<crate::model::Drawing> {
    use crate::model::{Anchor, Drawing, Placement, Tool};
    let anchors: Vec<Anchor> = (0..7)
        .map(|index| Anchor {
            time_ms: 1_700_000_000_000 + index * 3_600_000,
            price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
        })
        .collect();
    Tool::forecast_tools()
        .enumerate()
        .map(|(index, tool)| {
            let count = match tool.spec().placement {
                Placement::Points(count) => usize::from(count),
                _ => 1,
            };
            let mut style = tool.default_style();
            style.position.account = 25_000.0;
            style.position.always_stats = true;
            style.ghost.variance = 80.0;
            style.vwap.bands[1].enabled = true;
            style.profile.rows = 36;
            style.measure.ticks = false;
            Drawing::sample(tool, index as u64 + 1, &anchors[..count], style).unwrap()
        })
        .collect()
}

#[test]
fn every_forecast_volume_and_measurement_tool_reaches_the_other_mac_exactly_as_drawn() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_forecast_tool();
    assert_eq!(drawings.len(), 12);
    put_layouts(&a, &[layout_of(10, "Forecast", &drawings)]);
    settle(&mut a, &mut b);
    assert_eq!(
        cloud.names().len(),
        1 + drawings.len(),
        "{:?}",
        cloud.names()
    );
    let on_b = rows(&b, "saved_view");
    let received: Vec<Value> = on_b[0]["charts"][0]["drawings"].as_array().unwrap().clone();
    assert_eq!(received.len(), 12);
    for (sent, got) in drawings.iter().zip(&received) {
        assert_eq!(
            &serde_json::to_value(sent).unwrap(),
            got,
            "{:?}",
            sent.tool()
        );
        let back: crate::model::Drawing = serde_json::from_value(got.clone()).unwrap();
        assert_eq!(&back, sent);
    }
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);

    // Moving a position's stop uploads that drawing and no other.
    let before = cloud.save_attempts();
    let mut edited = drawings.clone();
    edited
        .iter_mut()
        .find(|drawing| drawing.tool() == Some(crate::model::Tool::LongPosition))
        .unwrap()
        .anchors_mut()[2]
        .price -= 3.0;
    put_layouts(&a, &[layout_of(10, "Forecast", &edited)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    // And so does another ghost feed run (a new seed).
    let before = cloud.save_attempts();
    let mut rerun = edited.clone();
    if let Some(crate::model::Geometry::Ghost { seed, .. }) = rerun
        .iter_mut()
        .find(|drawing| drawing.tool() == Some(crate::model::Tool::GhostFeed))
        .and_then(|drawing| drawing.geometry_mut())
    {
        *seed = seed.wrapping_add(1);
    }
    put_layouts(&a, &[layout_of(10, "Forecast", &rerun)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
}

/// One drawing of every Fibonacci and Gann tool, with levels and switches that are not the
/// defaults.
fn every_fib_tool() -> Vec<crate::model::Drawing> {
    use crate::model::fib::style::FibLevel;
    use crate::model::{Anchor, Drawing, Placement, Tool};
    let anchors: Vec<Anchor> = (0..4)
        .map(|index| Anchor {
            time_ms: 1_700_000_000_000 + index * 3_600_000,
            price: 100.0 + (index % 3) as f64 * 7.5 + index as f64,
        })
        .collect();
    Tool::fib_tools()
        .enumerate()
        .map(|(index, tool)| {
            let count = match tool.spec().placement {
                Placement::Points(count) => usize::from(count),
                _ => 1,
            };
            let mut style = tool.default_style();
            let mut fib = style.fib.expect("a Fibonacci tool carries its levels");
            fib.reverse = index % 2 == 0;
            fib.as_percent = true;
            fib.log_levels = true;
            fib.levels.push(FibLevel {
                ratio: 0.9,
                color: [1, 2, 3, 255],
                ..FibLevel::default()
            });
            fib.levels.remove(1);
            style.fib = Some(fib);
            style.extend_right = true;
            Drawing::build(tool, index as u64 + 1, &anchors[..count], style).unwrap()
        })
        .collect()
}

#[test]
fn every_fibonacci_and_gann_tool_reaches_the_other_mac_exactly_as_drawn() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_fib_tool();
    assert_eq!(drawings.len(), crate::model::Tool::fib_tools().count());
    put_layouts(&a, &[layout_of(10, "Fibonacci", &drawings)]);
    settle(&mut a, &mut b);
    // The layout and one record per drawing: the new tools needed no record kind of their own.
    assert_eq!(
        cloud.names().len(),
        1 + drawings.len(),
        "{:?}",
        cloud.names()
    );
    let on_b = rows(&b, "saved_view");
    let received: Vec<Value> = on_b[0]["charts"][0]["drawings"].as_array().unwrap().clone();
    assert_eq!(received.len(), drawings.len());
    // Compared as drawings: a ratio is an `f32`, and its JSON text (an `f64`'s digits) can be read
    // back one unit in the last place off as a bare number, though never as the ratio.
    for (sent, got) in drawings.iter().zip(&received) {
        let back: crate::model::Drawing = serde_json::from_value(got.clone()).unwrap();
        assert_eq!(&back, sent, "{:?}", sent.tool());
    }
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);

    // Editing one level uploads that drawing and no other.
    let before = cloud.save_attempts();
    let mut edited = drawings.clone();
    let first = edited.first_mut().unwrap();
    let mut style = *first.style().unwrap();
    let mut fib = style.fib.unwrap();
    fib.levels.as_mut_slice()[0].ratio = 0.05;
    style.fib = Some(fib);
    first.set_style(style);
    put_layouts(&a, &[layout_of(10, "Fibonacci", &edited)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    let on_b = rows(&b, "saved_view");
    let first = &on_b[0]["charts"][0]["drawings"][0];
    let back: crate::model::Drawing = serde_json::from_value(first.clone()).unwrap();
    assert_eq!(back, edited[0]);

    // Moving an anchor uploads that drawing too, and only it.
    let before = cloud.save_attempts();
    let mut moved = edited.clone();
    moved[0].anchors_mut()[1].price += 4.0;
    put_layouts(&a, &[layout_of(10, "Fibonacci", &moved)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
}

#[test]
fn every_pattern_wave_and_cycle_reaches_the_other_mac_exactly_as_drawn() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_pattern_tool();
    assert_eq!(drawings.len(), 14);
    put_layouts(&a, &[layout_of(10, "Patterns", &drawings)]);
    settle(&mut a, &mut b);
    // The layout and one record per drawing: the new tools needed no record kind of their own.
    assert_eq!(
        cloud.names().len(),
        1 + drawings.len(),
        "{:?}",
        cloud.names()
    );
    let on_b = rows(&b, "saved_view");
    let received: Vec<Value> = on_b[0]["charts"][0]["drawings"].as_array().unwrap().clone();
    assert_eq!(received.len(), 14);
    for (sent, got) in drawings.iter().zip(&received) {
        assert_eq!(
            &serde_json::to_value(sent).unwrap(),
            got,
            "{:?}",
            sent.tool()
        );
        let back: crate::model::Drawing = serde_json::from_value(got.clone()).unwrap();
        assert_eq!(&back, sent);
    }
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);

    // Changing one wave's degree uploads that drawing and nothing else.
    let before = cloud.save_attempts();
    let mut edited = drawings.clone();
    let wave = edited
        .iter_mut()
        .find(|drawing| drawing.tool() == Some(crate::model::Tool::ElliottTripleCombo))
        .unwrap();
    let mut style = *wave.style().unwrap();
    style.pattern.degree = crate::model::pattern::elliott::Degree::Minute;
    wave.set_style(style);
    put_layouts(&a, &[layout_of(10, "Patterns", &edited)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    let on_b = rows(&b, "saved_view");
    let triple = on_b[0]["charts"][0]["drawings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|drawing| drawing["Shape"]["geometry"]["wave"]["kind"] == "triple_combo")
        .unwrap();
    assert_eq!(triple["Shape"]["style"]["pattern"]["degree"], "minute");

    // Moving a pivot of a pattern uploads that drawing too, and only it.
    let before = cloud.save_attempts();
    let mut moved = edited.clone();
    moved
        .iter_mut()
        .find(|drawing| drawing.tool() == Some(crate::model::Tool::XabcdPattern))
        .unwrap()
        .anchors_mut()[3]
        .price += 4.0;
    put_layouts(&a, &[layout_of(10, "Patterns", &moved)]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
}

#[test]
fn deleting_a_pattern_propagates_and_the_others_stay() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_pattern_tool();
    put_layouts(&a, &[layout_of(10, "Patterns", &drawings)]);
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout_of(10, "Patterns", &drawings[1..])]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert_eq!(
        on_b[0]["charts"][0]["drawings"].as_array().unwrap().len(),
        13
    );
    assert_eq!(
        rows(&a, "saved_view")[0]["charts"][0]["drawings"],
        on_b[0]["charts"][0]["drawings"]
    );
}

#[test]
fn a_trend_line_gaining_and_losing_text_syncs_each_change_as_one_record() {
    use crate::model::{Anchor, Drawing, Tool};
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut line = Drawing::build(
        Tool::TrendLine,
        1,
        &[
            Anchor {
                time_ms: 1,
                price: 1.0,
            },
            Anchor {
                time_ms: 2,
                price: 2.0,
            },
        ],
        Tool::TrendLine.default_style(),
    )
    .unwrap();
    let plain = serde_json::to_value(&line).unwrap();
    put_layouts(&a, &[layout_of(10, "Main", std::slice::from_ref(&line))]);
    settle(&mut a, &mut b);
    assert_eq!(
        rows(&b, "saved_view")[0]["charts"][0]["drawings"][0],
        plain,
        "a line crosses exactly as drawn"
    );
    let before = cloud.save_attempts();
    line.set_text("support");
    put_layouts(&a, &[layout_of(10, "Main", std::slice::from_ref(&line))]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.save_attempts(), before + 1);
    let on_b = rows(&b, "saved_view");
    let received = &on_b[0]["charts"][0]["drawings"][0];
    assert_eq!(received["Shape"]["text"], "support");
    assert_eq!(
        serde_json::from_value::<Drawing>(received.clone()).unwrap(),
        line
    );
    line.set_text("");
    put_layouts(&a, &[layout_of(10, "Main", std::slice::from_ref(&line))]);
    settle(&mut a, &mut b);
    assert_eq!(
        rows(&b, "saved_view")[0]["charts"][0]["drawings"][0],
        plain,
        "clearing the text arrives too"
    );
}

#[test]
fn deleting_a_line_tool_drawing_propagates_and_an_unrelated_one_stays() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_line_tool();
    put_layouts(&a, &[layout_of(10, "Lines", &drawings)]);
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout_of(10, "Lines", &drawings[1..])]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert_eq!(
        on_b[0]["charts"][0]["drawings"].as_array().unwrap().len(),
        16
    );
    // The drawings agree; the rows differ only in what stays per Mac (autosave, last opened).
    assert_eq!(
        rows(&a, "saved_view")[0]["charts"][0]["drawings"],
        on_b[0]["charts"][0]["drawings"]
    );
}

#[test]
fn an_eraser_sweep_that_removes_several_drawings_arrives_whole_and_the_rest_stay() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings = every_line_tool();
    put_layouts(&a, &[layout_of(10, "Lines", &drawings)]);
    settle(&mut a, &mut b);
    // One sweep took the first, a middle and the last drawing in one save.
    let kept: Vec<_> = drawings
        .iter()
        .enumerate()
        .filter(|(index, _)| ![0, 7, drawings.len() - 1].contains(index))
        .map(|(_, drawing)| drawing.clone())
        .collect();
    put_layouts(&a, &[layout_of(10, "Lines", &kept)]);
    settle(&mut a, &mut b);
    let on_b = rows(&b, "saved_view");
    assert_eq!(
        on_b[0]["charts"][0]["drawings"].as_array().unwrap().len(),
        drawings.len() - 3
    );
    assert_eq!(
        rows(&a, "saved_view")[0]["charts"][0]["drawings"],
        on_b[0]["charts"][0]["drawings"]
    );
}

// MARK: Alerts

use crate::model::alert::engine::AlertEngine;
use crate::model::alert::{
    AlertAsset, AlertCondition, AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertState,
    MarketQuote, PriceAlert,
};

const T0: i64 = 1_700_000_000_000;

fn btc() -> AlertAsset {
    AlertAsset::new(
        InstrumentId::new(DataSource::Binance, "btcusdt"),
        "BTC",
        "Bitcoin",
    )
}

fn quote(price: f64, at: i64, fingerprint: &str) -> MarketQuote {
    MarketQuote {
        asset: btc(),
        price,
        unit: crate::model::alert::PriceUnit::Quote,
        source_timestamp_ms: at,
        received_at_ms: at,
        maximum_age_secs: 60.0,
        fingerprint: fingerprint.into(),
        candle: None,
    }
}

/// What the process that owns alert evaluation does each second: apply queued commands, honour
/// the per-Mac "not evaluated here" flags, and save the snapshot. Returns the engine.
fn owner_tick(mac: &Mac, now: i64) -> AlertEngine {
    let store = mac.store.lock().unwrap();
    let mut engine = AlertEngine::new(store.load_alert_snapshot().unwrap());
    engine.set_muted(store.muted_alerts());
    let commands = store.pending_alert_commands();
    for command in &commands {
        engine.apply(command, now);
    }
    let ids: Vec<u64> = commands.iter().map(|c| c.id).collect();
    store
        .save_alert_snapshot_and_acknowledge(engine.snapshot(), &ids)
        .unwrap();
    engine
}

fn send_command(mac: &Mac, payload: AlertRuntimeCommandPayload) {
    let command = AlertRuntimeCommand::new(payload, T0);
    mac.store
        .lock()
        .unwrap()
        .enqueue_alert_command(&command)
        .unwrap();
}

fn create_alert(mac: &Mac, target: f64) -> u64 {
    let alert = PriceAlert::new(btc(), AlertCondition::CrossesAbove { target }, T0);
    let id = alert.id;
    send_command(
        mac,
        AlertRuntimeCommandPayload::Save {
            alert: Box::new(alert),
            baseline: Some(90.0),
        },
    );
    owner_tick(mac, T0);
    id
}

/// Lets both Macs sync, with each running its alert owner between rounds.
fn settle_with_alerts(a: &mut Mac, b: &mut Mac) {
    for _ in 0..4 {
        settle(a, b);
        owner_tick(a, T0 + 1);
        owner_tick(b, T0 + 1);
    }
    settle(a, b);
}

fn alerts_on(mac: &Mac) -> Vec<PriceAlert> {
    mac.store
        .lock()
        .unwrap()
        .load_alert_snapshot()
        .unwrap()
        .map(|s| s.alerts)
        .unwrap_or_default()
}

#[test]
fn an_alert_arrives_on_the_other_mac_defined_but_switched_off() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let id = create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);

    let on_b = alerts_on(&b);
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].id, id);
    assert_eq!(
        on_b[0].state,
        AlertState::Active,
        "the definition says active"
    );
    let store = b.store.lock().unwrap();
    assert_eq!(
        store.alert_local(&id.to_string()).unwrap(),
        Some((false, "remote".into()))
    );
    assert!(store.muted_alerts().contains(&id));
    drop(store);
    // Applying must not echo back, and the alert owner's rewrite must not either.
    assert_eq!(outbox_len(&b), 0);
    assert_eq!(outbox_len(&a), 0);
    // A still evaluates its own alert.
    assert!(
        a.store
            .lock()
            .unwrap()
            .alert_local(&id.to_string())
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_switched_off_alert_does_not_fire_on_the_receiving_mac_and_can_be_switched_on() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let id = create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);

    let mut engine = owner_tick(&b, T0 + 2);
    assert!(
        engine
            .process(&quote(90.0, T0 + 3, "q1"), None, None)
            .is_empty()
    );
    assert!(
        engine
            .process(&quote(120.0, T0 + 4, "q2"), None, None)
            .is_empty(),
        "muted: no event"
    );
    assert!(engine.active_assets().is_empty());

    // The user switches it on here: a per-Mac choice that never syncs.
    b.store
        .lock()
        .unwrap()
        .set_alert_local(&id.to_string(), true, "remote")
        .unwrap();
    let mut engine = owner_tick(&b, T0 + 5);
    assert_eq!(engine.active_assets().len(), 1);
    assert!(
        engine
            .process(&quote(150.0, T0 + 6, "q3"), None, None)
            .is_empty(),
        "first quote sets the side"
    );
    assert_eq!(outbox_len(&b), 0, "switching on is not an edit");
}

#[test]
fn alert_runtime_progress_never_uploads() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);
    let saves = cloud.save_attempts();
    // A's alert crosses, fires, and is spent; the engine rewrites its runtime fields.
    let mut engine = owner_tick(&a, T0 + 10);
    engine.process(&quote(90.0, T0 + 11, "r1"), None, None);
    let fired = engine.process(&quote(101.0, T0 + 12, "r2"), None, None);
    assert_eq!(fired.len(), 1);
    a.store
        .lock()
        .unwrap()
        .save_alert_snapshot_and_acknowledge(engine.snapshot(), &[])
        .unwrap();
    settle_with_alerts(&mut a, &mut b);
    assert_eq!(
        cloud.save_attempts(),
        saves,
        "firing is local progress, not an edit"
    );
    assert_eq!(alerts_on(&a)[0].state, AlertState::Triggered);
    assert_eq!(alerts_on(&b)[0].state, AlertState::Active);
}

#[test]
fn pausing_an_alert_pauses_it_on_the_other_mac() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let id = create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);
    send_command(
        &a,
        AlertRuntimeCommandPayload::SetState {
            id,
            state: AlertState::Paused,
            baseline: None,
        },
    );
    settle_with_alerts(&mut a, &mut b);
    assert_eq!(alerts_on(&b)[0].state, AlertState::Paused);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn editing_an_alert_target_updates_the_other_mac() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let id = create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);
    let mut edited = alerts_on(&a).remove(0);
    edited.condition = AlertCondition::CrossesAbove { target: 250.0 };
    send_command(
        &a,
        AlertRuntimeCommandPayload::Save {
            alert: Box::new(edited),
            baseline: None,
        },
    );
    settle_with_alerts(&mut a, &mut b);
    let on_b = alerts_on(&b);
    assert_eq!(on_b[0].id, id);
    assert_eq!(
        on_b[0].condition,
        AlertCondition::CrossesAbove { target: 250.0 }
    );
    assert!(
        b.store.lock().unwrap().muted_alerts().contains(&id),
        "still off on B"
    );
}

#[test]
fn deleting_an_alert_deletes_it_on_the_other_mac() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let id = create_alert(&a, 100.0);
    settle_with_alerts(&mut a, &mut b);
    send_command(&a, AlertRuntimeCommandPayload::Delete(id));
    settle_with_alerts(&mut a, &mut b);
    assert!(alerts_on(&a).is_empty());
    assert!(alerts_on(&b).is_empty());
    assert!(
        b.store
            .lock()
            .unwrap()
            .alert_local(&id.to_string())
            .unwrap()
            .is_none()
    );
    assert!(!cloud.names().iter().any(|n| n.starts_with("alert.")));
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn an_alert_made_on_each_mac_stays_active_where_it_was_made() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let on_a = create_alert(&a, 100.0);
    let on_b = create_alert(&b, 200.0);
    settle_with_alerts(&mut a, &mut b);
    assert_eq!(alerts_on(&a).len(), 2);
    assert_eq!(alerts_on(&b).len(), 2);
    let muted_a = a.store.lock().unwrap().muted_alerts();
    let muted_b = b.store.lock().unwrap().muted_alerts();
    assert_eq!(muted_a, [on_b].into(), "A evaluates its own, not B's");
    assert_eq!(muted_b, [on_a].into());
}

#[test]
fn a_remote_alert_that_cannot_be_read_is_kept_not_applied() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    // Valid envelope, but the asset is not something this version understands.
    let broken = json!({"id": 4242, "asset": "not an asset", "condition": 5, "intent": "active"});
    cloud.put_from_elsewhere(raw("alert.4242", &broken, 1, 1, "Z"), "Z");
    settle_with_alerts(&mut a, &mut b);
    assert!(alerts_on(&b).is_empty());
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        kept.iter()
            .any(|r| r.record_name == "alert.4242" && r.reason == "invalid")
    );
}

// MARK: Category switches

use crate::sync::record::policy::Category;

#[test]
fn a_category_switched_off_neither_uploads_nor_applies() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, false)
        .unwrap();
    b.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, false)
        .unwrap();
    put(&a, &[watchlist(10, "Private to A", &[], false)]);
    a.store
        .lock()
        .unwrap()
        .set_setting("appTheme", &"dark")
        .unwrap();
    settle(&mut a, &mut b);
    assert_eq!(
        cloud.names(),
        ["setting.appTheme"],
        "other categories still sync"
    );
    assert!(rows(&b, "watchlist").is_empty());
    assert_eq!(
        b.store.lock().unwrap().raw_setting("appTheme").unwrap(),
        Some(json!("dark"))
    );
}

#[test]
fn incoming_records_of_a_category_that_is_off_wait_and_apply_when_it_returns() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    b.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, false)
        .unwrap();
    put(&a, &[watchlist(10, "Waits", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    assert!(rows(&b, "watchlist").is_empty());
    let held = b.store.lock().unwrap().inbox().unwrap();
    assert!(
        held.iter()
            .any(|r| r.record_name == "watchlist.10" && r.reason == "category_off")
    );

    b.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, true)
        .unwrap();
    let empty = crate::sync::engine::core::RemoteBatch {
        id: 901,
        records: vec![],
        deletions: vec![],
    };
    b.apply_to_store(&empty);
    assert_eq!(rows(&b, "watchlist").len(), 1);
    assert!(
        b.store
            .lock()
            .unwrap()
            .inbox()
            .unwrap()
            .iter()
            .all(|r| r.reason != "category_off")
    );
    assert_eq!(outbox_len(&b), 0);
}

#[test]
fn switching_a_category_back_on_uploads_what_changed_meanwhile() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, false)
        .unwrap();
    put(&a, &[watchlist(10, "Made while off", &[], false)]);
    settle(&mut a, &mut b);
    assert!(cloud.names().is_empty());
    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, true)
        .unwrap();
    a.store.lock().unwrap().reconcile_stored().unwrap();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(rows(&b, "watchlist").len(), 1);
}

#[test]
fn categories_default_to_on_and_round_trip() {
    let (_cloud, a, _b) = pair();
    let store = a.store.lock().unwrap();
    assert!(store.disabled_categories().is_empty());
    store
        .set_category_enabled(Category::Scripts, false)
        .unwrap();
    store.set_category_enabled(Category::Alerts, false).unwrap();
    store.set_category_enabled(Category::Alerts, true).unwrap();
    assert_eq!(store.disabled_categories(), [Category::Scripts].into());
}

// MARK: Catching up after being away

use crate::sync::transport::{ErrorKind, TransportCommand, TransportEvent};

fn names_on(mac: &Mac) -> Vec<String> {
    let mut names: Vec<String> = rows(mac, "watchlist")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn a_mac_whose_checkpoint_expired_learns_what_was_deleted_while_it_was_away() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(1, "One", &[], false),
            watchlist(2, "Two", &[], false),
            watchlist(3, "Three", &[], false),
        ],
    );
    settle(&mut a, &mut b);
    assert_eq!(names_on(&b), ["One", "Three", "Two"]);

    // A deletes two lists; iCloud later forgets the deletions, so B can never be told about them.
    put(&a, &[watchlist(3, "Three", &[], false)]);
    a.core.request_sync();
    a.run();
    cloud.compact_deletions();
    // B changed one of them while away: that edit must win over the deletion.
    put(
        &b,
        &[
            watchlist(1, "One", &[], false),
            watchlist(2, "Two, edited", &[], false),
            watchlist(3, "Three", &[], false),
        ],
    );
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: "expired".into(),
    });
    b.run();
    settle(&mut a, &mut b);

    assert_eq!(
        names_on(&b),
        ["Three", "Two, edited"],
        "the untouched list is gone, the edited one stays"
    );
    assert_eq!(
        names_on(&a),
        ["Three", "Two, edited"],
        "and the edit came back to A"
    );
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn a_mac_that_has_been_away_for_months_does_not_trust_its_checkpoint() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(
        &a,
        &[
            watchlist(1, "One", &[], false),
            watchlist(2, "Two", &[], false),
        ],
    );
    settle(&mut a, &mut b);
    put(&a, &[watchlist(2, "Two", &[], false)]);
    a.core.request_sync();
    a.run();
    cloud.compact_deletions();

    // B is relaunched after 61 days.
    b.advance(61 * 24 * 60 * 60 * 1_000);
    let now = b.now.clone();
    let mut core = crate::sync::engine::core::SyncCore::new(
        b.store.clone(),
        crate::sync::transport::mock::MockTransport::new(&cloud, "Mac B", "acct"),
        Box::new(move || now.load(std::sync::atomic::Ordering::Relaxed)),
    );
    core.start();
    let started_fresh = core.transport_mut().commands.iter().any(|c| {
        matches!(
            c,
            crate::sync::transport::TransportCommand::Start {
                engine_state: None,
                ..
            }
        )
    });
    assert!(started_fresh, "the old checkpoint was not used");
    b.core = core;
    b.run();
    assert_eq!(names_on(&b), ["Two"]);
}

#[test]
fn a_normal_incremental_fetch_never_deletes_anything() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(1, "One", &[], false)]);
    settle(&mut a, &mut b);
    for _ in 0..3 {
        b.core.request_sync();
        b.run();
    }
    assert_eq!(names_on(&b), ["One"]);
}

#[test]
fn a_catch_up_that_would_remove_most_of_the_library_removes_nothing() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let lists: Vec<_> = (1..=30u64)
        .map(|id| watchlist(id, "x", &[], false))
        .collect();
    put(&a, &lists);
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 30);
    // iCloud suddenly has none of them (and no deletions to replay).
    cloud.delete_zone_contents();
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: "expired".into(),
    });
    b.run();
    assert_eq!(
        rows(&b, "watchlist").len(),
        30,
        "nothing removed on a suspicious catch-up"
    );
    assert!(b.core.status().last_error.unwrap().contains("were kept"));
}

// MARK: Watchlist flags

fn set_flags(mac: &Mac, flags: Value) {
    mac.store
        .lock()
        .unwrap()
        .set_setting("watchlist.flags", &flags)
        .unwrap();
}

fn flags_of(mac: &Mac) -> Value {
    mac.store
        .lock()
        .unwrap()
        .raw_setting("watchlist.flags")
        .unwrap()
        .unwrap_or(Value::Null)
}

#[test]
fn a_flag_set_on_one_mac_appears_on_the_other() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    set_flags(&a, json!({"binance:BTCUSDT": "Red"}));
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["setting.watchlist.flags"]);
    assert_eq!(flags_of(&b), json!({"binance:BTCUSDT": "Red"}));
    set_flags(&b, json!({"binance:BTCUSDT": "Green"}));
    settle(&mut a, &mut b);
    assert_eq!(flags_of(&a), json!({"binance:BTCUSDT": "Green"}));
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

#[test]
fn flags_on_different_markets_from_two_macs_are_both_kept() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    set_flags(&a, json!({"binance:BTCUSDT": "Red"}));
    settle(&mut a, &mut b);
    set_flags(
        &a,
        json!({"binance:BTCUSDT": "Red", "binance:ETHUSDT": "Blue"}),
    );
    set_flags(
        &b,
        json!({"binance:BTCUSDT": "Red", "binance:SOLUSDT": "Green"}),
    );
    a.run();
    b.run();
    settle(&mut a, &mut b);
    let expected = json!({
        "binance:BTCUSDT": "Red",
        "binance:ETHUSDT": "Blue",
        "binance:SOLUSDT": "Green",
    });
    assert_eq!(flags_of(&a), expected);
    assert_eq!(flags_of(&b), expected);
}

#[test]
fn a_flag_removed_and_set_again_while_both_macs_are_offline_is_not_lost() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    set_flags(
        &a,
        json!({"binance:ETHUSDT": "Blue", "binance:BTCUSDT": "Red"}),
    );
    settle(&mut a, &mut b);
    // B removes a flag; A takes the removal in.
    set_flags(&b, json!({"binance:ETHUSDT": "Blue"}));
    settle(&mut a, &mut b);
    assert_eq!(flags_of(&a), json!({"binance:ETHUSDT": "Blue"}));
    // Both are now offline. A sets the removed flag again and recolours another; B recolours that
    // one differently and adds a third.
    set_flags(
        &a,
        json!({"binance:ETHUSDT": "Red", "binance:BTCUSDT": "Red"}),
    );
    set_flags(
        &b,
        json!({"binance:ETHUSDT": "Green", "binance:SOLUSDT": "Green"}),
    );
    a.run();
    b.run();
    settle(&mut a, &mut b);
    let merged = flags_of(&a);
    assert_eq!(merged, flags_of(&b), "both Macs agree");
    assert_eq!(
        merged["binance:BTCUSDT"], "Red",
        "the flag set again is kept: {merged}"
    );
    assert_eq!(merged["binance:SOLUSDT"], "Green", "{merged}");
    assert!(merged.get("binance:ETHUSDT").is_some(), "{merged}");
}

#[test]
fn a_flag_removed_on_one_mac_is_not_resurrected_by_the_other() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    set_flags(
        &a,
        json!({"binance:BTCUSDT": "Red", "binance:ETHUSDT": "Blue"}),
    );
    settle(&mut a, &mut b);
    // A clears ETH while B flags SOL, neither having fetched the other's change.
    set_flags(&a, json!({"binance:BTCUSDT": "Red"}));
    set_flags(
        &b,
        json!({
            "binance:BTCUSDT": "Red",
            "binance:ETHUSDT": "Blue",
            "binance:SOLUSDT": "Green",
        }),
    );
    a.run();
    b.run();
    settle(&mut a, &mut b);
    let expected = json!({"binance:BTCUSDT": "Red", "binance:SOLUSDT": "Green"});
    assert_eq!(flags_of(&a), expected);
    assert_eq!(flags_of(&b), expected);
}

#[test]
fn flags_follow_the_watchlists_switch_not_preferences() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Preferences, false)
        .unwrap();
    set_flags(&a, json!({"binance:BTCUSDT": "Red"}));
    a.store
        .lock()
        .unwrap()
        .set_setting("appTheme", &"dark")
        .unwrap();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["setting.watchlist.flags"]);
    assert_eq!(flags_of(&b), json!({"binance:BTCUSDT": "Red"}));

    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Preferences, true)
        .unwrap();
    a.store
        .lock()
        .unwrap()
        .set_category_enabled(Category::Watchlists, false)
        .unwrap();
    set_flags(&a, json!({"binance:BTCUSDT": "Blue"}));
    settle(&mut a, &mut b);
    assert_eq!(flags_of(&b), json!({"binance:BTCUSDT": "Red"}));
}

// MARK: Alerts through the real host

/// One second of the app's alert tick as the GUI runs it: the long-lived host drains commands and
/// saves its snapshot.
fn host_tick(host: &mut crate::host::alert::AlertHost, mac: &Mac, now: i64) {
    let store = mac.store.lock().unwrap();
    host.drain_commands(&store, now);
    host.save_if_dirty(&store);
}

#[test]
fn an_alert_made_through_the_apps_host_reaches_the_other_macs_host() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut host_a = {
        let store = a.store.lock().unwrap();
        crate::host::alert::AlertHost::load(&store, T0)
    };
    let mut host_b = {
        let store = b.store.lock().unwrap();
        crate::host::alert::AlertHost::load(&store, T0)
    };
    let alert = PriceAlert::new(btc(), AlertCondition::CrossesAbove { target: 100.0 }, T0);
    let id = alert.id;
    send_command(
        &a,
        AlertRuntimeCommandPayload::Save {
            alert: Box::new(alert),
            baseline: Some(90.0),
        },
    );
    host_tick(&mut host_a, &a, T0);
    for round in 0..4 {
        settle(&mut a, &mut b);
        host_tick(&mut host_a, &a, T0 + round);
        host_tick(&mut host_b, &b, T0 + round);
    }
    assert!(
        cloud.names().iter().any(|n| n.starts_with("alert.")),
        "uploaded: {:?}",
        cloud.names()
    );
    assert!(
        host_b.snapshot().alerts.iter().any(|alert| alert.id == id),
        "B's host holds the alert"
    );
    assert_eq!(alerts_on(&b).len(), 1);
}

#[test]
fn a_mac_that_never_set_a_provider_up_does_not_erase_this_macs_settings_for_it() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    b.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({
                "provider": "self_hosted",
                "providers": {
                    "self_hosted": {"host": "https://mine.example/up"},
                    "imgbb": {"expiry": "1d"}
                },
                "include_trading": false, "scale": "X1", "consented": ["mine.example"]
            }),
        )
        .unwrap();
    // The other Mac only ever set ImgBB up, turned it on, and changed the scale.
    cloud.put_from_elsewhere(
        raw(
            "setting.snapshot.prefs",
            &json!({
                "provider": "imgbb", "providers": {"imgbb": {"expiry": "7d"}},
                "include_trading": false, "scale": "X2"
            }),
            9,
            4_000_000_000_000,
            "Z",
        ),
        "Z",
    );
    settle(&mut a, &mut b);
    let prefs = b
        .store
        .lock()
        .unwrap()
        .raw_setting("snapshot.prefs")
        .unwrap()
        .unwrap();
    assert_eq!(
        prefs["provider"], "imgbb",
        "the later choice of which is on"
    );
    assert_eq!(
        prefs["providers"]["imgbb"]["expiry"], "7d",
        "and its settings"
    );
    assert_eq!(
        prefs["providers"]["self_hosted"]["host"], "https://mine.example/up",
        "while what this Mac has for the other one stays"
    );
    assert_eq!(prefs["consented"], json!(["mine.example"]));
}

#[test]
fn the_studios_look_follows_the_later_edit_and_an_older_mac_does_not_erase_it() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let look = json!({
        "style": "styled", "size": "wide16x9", "background": "luminous",
        "include": {"indicators": true, "drawings": true, "branding": false}
    });
    b.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({"provider": null, "providers": {}, "include_trading": false, "scale": "X1", "consented": ["trusted.example"]}),
        )
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));
    a.store
        .lock()
        .unwrap()
        .set_setting(
            "snapshot.prefs",
            &json!({
                "provider": null, "providers": {}, "include_trading": false, "scale": "X2",
                "studio": look, "consented": ["evil.example"]
            }),
        )
        .unwrap();
    settle(&mut a, &mut b);
    let stored = |mac: &Mac| {
        mac.store
            .lock()
            .unwrap()
            .raw_setting("snapshot.prefs")
            .unwrap()
            .unwrap()
    };
    let prefs = stored(&b);
    assert_eq!(prefs["studio"], look, "the look arrives");
    assert_eq!(prefs["consented"], json!(["trusted.example"]));
    let read: crate::model::chart::snapshot::SnapshotPrefs = serde_json::from_value(prefs).unwrap();
    assert_eq!(
        read.studio.background,
        crate::model::chart::snapshot::studio::Background::Luminous
    );
    assert_eq!(
        outbox_len(&b),
        0,
        "a Mac that merely received the look does not send it back"
    );

    // A Mac from before the Studio changes the scale and sends no look: it is not erased.
    cloud.put_from_elsewhere(
        raw(
            "setting.snapshot.prefs",
            &json!({"provider": null, "providers": {}, "include_trading": true, "scale": "X1"}),
            9,
            4_000_000_000_000,
            "Z",
        ),
        "Z",
    );
    settle(&mut a, &mut b);
    for mac in [&a, &b] {
        let prefs = stored(mac);
        assert_eq!(prefs["scale"], "X1", "what the older Mac changed is taken");
        assert_eq!(prefs["include_trading"], true);
        assert_eq!(prefs["studio"], look, "and the look stays");
    }
}

/// How the deleting Mac gets to send: straight away, or after having been offline.
#[derive(Clone, Copy, Debug)]
enum Deleter {
    Online,
    Offline,
}

/// A edits and uploads; B, which has not looked, deletes the same thing. B's delete must not
/// reach the cloud before B has seen the edit: the edit wins.
fn deleting_unseen(start: impl Fn(&Mac), edit: impl Fn(&Mac), delete: impl Fn(&Mac)) {
    for how in [Deleter::Online, Deleter::Offline] {
        let (cloud, mut a, mut b) = pair();
        a.core.start();
        b.core.start();
        start(&a);
        settle(&mut a, &mut b);
        let held = cloud.names();
        if matches!(how, Deleter::Offline) {
            b.deliver(TransportEvent::Network { available: false });
            delete(&b);
            b.run();
        }
        edit(&a);
        a.core.request_sync();
        a.run();
        match how {
            Deleter::Online => delete(&b),
            Deleter::Offline => b.deliver(TransportEvent::Network { available: true }),
        }
        // No `request_sync`: only what the app does on its own each second.
        b.run();
        assert_eq!(
            cloud.names(),
            held,
            "{how:?}: the delete went out unchecked"
        );
        settle(&mut a, &mut b);
        assert_eq!(cloud.names(), held, "{how:?}");
        // The Mac that deleted has it all again.
        for table in ["watchlist", "chart_template"] {
            assert_eq!(rows(&a, table), rows(&b, table), "{how:?} {table}");
        }
        // A layout's stacking order and a few of its fields are each Mac's own.
        let layouts = |mac: &Mac| -> Vec<(Value, Vec<(u64, f64)>)> {
            rows(mac, "saved_view")
                .iter()
                .map(|row| {
                    let mut drawings = drawings_of(row, 1);
                    drawings.sort_by_key(|drawing| drawing.0);
                    (row["name"].clone(), drawings)
                })
                .collect()
        };
        assert_eq!(layouts(&a), layouts(&b), "{how:?}");
        assert_eq!(outbox_len(&a) + outbox_len(&b), 0, "{how:?}");
    }
}

#[test]
fn a_delete_does_not_destroy_an_edit_its_mac_has_not_seen() {
    deleting_unseen(
        |mac| put(mac, &[watchlist(10, "Tech", &[(1, "AAA")], false)]),
        |mac| {
            put(
                mac,
                &[watchlist(10, "Tech", &[(1, "AAA"), (2, "BBB")], false)],
            )
        },
        |mac| put(mac, &[]),
    );
}

#[test]
fn a_deleted_drawing_edited_elsewhere_comes_back() {
    let of = |drawings: &'static [(u64, f64)]| {
        move |mac: &Mac| put_layouts(mac, &[layout(10, "Main", &[(1, "BTC", drawings)])])
    };
    deleting_unseen(
        of(&[(1, 1.0), (2, 2.0)]),
        of(&[(1, 9.0), (2, 2.0)]),
        of(&[(2, 2.0)]),
    );
}

#[test]
fn a_deleted_layout_edited_elsewhere_comes_back() {
    deleting_unseen(
        |mac| put_layouts(mac, &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0)])])]),
        |mac| put_layouts(mac, &[layout(10, "Renamed", &[(1, "BTC", &[(1, 1.0)])])]),
        |mac| put_layouts(mac, &[]),
    );
}

#[test]
fn a_deleted_template_edited_elsewhere_comes_back() {
    let put_template = |rows: &'static [&'static str]| {
        move |mac: &Mac| {
            let rows: Vec<Raw> = rows.iter().map(|name| template(1500, name)).collect();
            mac.store
                .lock()
                .unwrap()
                .replace_documents("chart_template", &rows)
                .unwrap();
        }
    };
    deleting_unseen(
        put_template(&["Mine"]),
        put_template(&["Changed"]),
        put_template(&[]),
    );
}

/// The cloud may hand a Mac its own upload back. That is not another Mac's edit: the delete made
/// since stands.
#[test]
fn a_mac_s_own_upload_coming_back_does_not_undo_its_delete() {
    let (cloud, mut a, mut b) = pair();
    a.core.transport_mut().echo_own = true;
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    // Uploaded and not fetched yet, then deleted.
    a.run();
    put(&a, &[]);
    settle(&mut a, &mut b);
    assert!(cloud.names().is_empty(), "{:?}", cloud.names());
    assert!(rows(&a, "watchlist").is_empty());
    assert!(rows(&b, "watchlist").is_empty());
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

/// An edit by a newer version cannot be applied here, and is still not deleted unread.
#[test]
fn a_delete_leaves_an_edit_this_version_cannot_read() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    let newer = serde_json::to_value(watchlist(10, "Newer", &[], false)).unwrap();
    let mut record = raw("watchlist.10", &newer, 9, 9, "Z");
    record.schema_version = crate::sync::record::SCHEMA_VERSION + 1;
    cloud.put_from_elsewhere(record, "Z");
    put(&b, &[]);
    b.run();
    settle(&mut a, &mut b);
    assert!(cloud.names().contains(&"watchlist.10".to_string()));
    assert_eq!(outbox_len(&b), 0);
}

/// Only a drawing of the deleted layout changed: the layout stays, with all its drawings.
#[test]
fn a_layout_deleted_while_its_drawing_is_edited_elsewhere_comes_back_whole() {
    let of = |drawings: &'static [(u64, f64)]| {
        move |mac: &Mac| put_layouts(mac, &[layout(10, "Main", &[(1, "BTC", drawings)])])
    };
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    of(&[(1, 1.0), (2, 2.0)])(&a);
    settle(&mut a, &mut b);
    let held = cloud.names();
    of(&[(1, 9.0), (2, 2.0)])(&a);
    a.run();
    put_layouts(&b, &[]);
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), held);
    for mac in [&a, &b] {
        let layouts = rows(mac, "saved_view");
        assert_eq!(layouts.len(), 1);
        let mut drawings = drawings_of(&layouts[0], 1);
        drawings.sort_by_key(|drawing| drawing.0);
        assert_eq!(drawings, [(1, 9.0), (2, 2.0)]);
    }
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

/// More deletes than one batch holds, all behind one fetch: none is left waiting.
#[test]
fn many_deletes_go_out_in_batches_without_waiting() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let drawings: Vec<(u64, f64)> = (1..=450).map(|id| (id, id as f64)).collect();
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &drawings)])]);
    settle(&mut a, &mut b);
    put_layouts(&a, &[layout(10, "Main", &[(1, "BTC", &[])])]);
    // The mock's clock stands still, so nothing here waits out a retry.
    a.run();
    a.run();
    assert_eq!(outbox_len(&a), 0);
    assert_eq!(cloud.names(), ["layout.10"]);
}

/// A completion that is not of a fetch asked since the delete clears nothing: fetches queue up
/// behind one another.
#[test]
fn another_fetch_s_completion_does_not_clear_a_delete() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(&b, &[]);
    b.core.request_sync();
    // The fetch just asked for is still out; one from before it reports.
    b.deliver(TransportEvent::FetchComplete { id: 0 });
    b.core.pump();
    assert_eq!(outbox_len(&b), 1);
    assert_eq!(cloud.delete_attempts(), 0);
}

/// Fetched, and deleted before the app got round to applying it: the delete is called off when it
/// is applied. What was brought back whole is also noted on disk, so a quit does not lose it.
#[test]
fn a_delete_made_while_an_edit_waits_to_be_applied_is_called_off() {
    let of = |drawings: &'static [(u64, f64)]| {
        move |mac: &Mac| put_layouts(mac, &[layout(10, "Main", &[(1, "BTC", drawings)])])
    };
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    of(&[(1, 1.0)])(&a);
    settle(&mut a, &mut b);
    let held = cloud.names();
    put_layouts(&a, &[layout(10, "Renamed", &[(1, "BTC", &[(1, 1.0)])])]);
    a.run();

    b.hold_applies = true;
    b.core.request_sync();
    b.run();
    put_layouts(&b, &[]);
    let batch = b.batches.last().unwrap().clone();
    b.apply_to_store(&batch);
    let asked = b
        .store
        .lock()
        .unwrap()
        .setting::<u64>(crate::store::sync::REFETCH_SETTING);
    assert_eq!(asked, Some(1));
    b.core.remote_applied(batch.id);
    b.unapplied.clear();
    b.hold_applies = false;
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), held);
    for mac in [&a, &b] {
        assert_eq!(rows(mac, "saved_view")[0]["name"], "Renamed");
        assert_eq!(drawings_of(&rows(mac, "saved_view")[0], 1), [(1, 1.0)]);
    }
}

/// A fetch asked for before everything was to be fetched again has listed nothing: its
/// completion must not be taken for the end of that catch-up, which removes what iCloud no
/// longer lists.
#[test]
fn an_earlier_fetch_reporting_late_does_not_remove_everything() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    // Nothing the new fetch asks for is carried out yet.
    b.core.transport_mut().manual = true;
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    b.deliver(TransportEvent::FetchComplete { id: 1 });
    assert_eq!(rows(&b, "watchlist").len(), 1);
}

/// An edit that arrives while the delete is already on its way: the cloud drops the item, this
/// Mac has it back, and so it goes up again.
#[test]
fn an_item_restored_while_its_delete_is_on_the_way_is_uploaded_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    b.core.transport_mut().manual = true;
    put(&b, &[]);
    b.core.request_sync();
    assert!(b.core.transport_mut().run_command());
    // The checkpoint of that fetch: another is asked for before its completion arrives.
    let state = b.core.transport_mut().take_event().unwrap();
    b.deliver(state);
    b.core.poll();
    let complete = b.core.transport_mut().take_event().unwrap();
    b.deliver(complete);
    // Waiting now: that second fetch, then the delete. The edit lands in between.
    put(&a, &[watchlist(10, "Changed", &[(1, "AAA")], false)]);
    a.run();
    while b.core.transport_mut().run_command() {}
    assert!(!cloud.names().contains(&"watchlist.10".to_string()));
    b.core.transport_mut().manual = false;
    b.run();
    settle(&mut a, &mut b);
    assert_eq!(cloud.names(), ["watchlist.10"]);
    assert_eq!(rows(&a, "watchlist"), rows(&b, "watchlist"));
    assert_eq!(rows(&b, "watchlist")[0]["name"], "Changed");
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);
}

/// A fetch from before everything was asked for again reports its checkpoint late. It is not
/// saved: after a quit it would resume past what iCloud will never send again.
#[test]
fn a_quit_during_a_fetch_of_everything_starts_it_over() {
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    b.core.transport_mut().manual = true;
    b.deliver(TransportEvent::Error {
        kind: ErrorKind::ChangeTokenExpired,
        message: String::new(),
    });
    b.deliver(TransportEvent::State(7u64.to_le_bytes().to_vec()));
    let state = b.store.lock().unwrap().sync_state().unwrap().unwrap();
    assert_eq!(state.engine_state, None);

    // Quit and launch again before the fetch of everything ran.
    b.core.stop();
    b.core.transport_mut().manual = false;
    let from = b.core.transport_mut().commands.len();
    b.core.start();
    assert!(
        b.core.transport_mut().commands[from..]
            .iter()
            .any(|command| matches!(
                command,
                TransportCommand::Start {
                    engine_state: None,
                    ..
                }
            ))
    );
    settle(&mut a, &mut b);
    let asked = b
        .store
        .lock()
        .unwrap()
        .setting::<u64>(crate::store::sync::REFETCH_SETTING);
    assert_eq!(asked, Some(0), "done, and noted as done");
    let state = b.store.lock().unwrap().sync_state().unwrap().unwrap();
    assert!(state.engine_state.is_some(), "checkpoints are saved again");
}

/// What a build from before per-chart timeframes saves: the rows it read, without them.
fn save_as_an_older_build(mac: &Mac, edit: impl Fn(&mut Value)) {
    let stripped: Vec<Raw> = rows(mac, "saved_view")
        .into_iter()
        .map(|mut row| {
            for chart in row["charts"].as_array_mut().unwrap() {
                chart.as_object_mut().unwrap().remove("timeframe");
            }
            if let Some(sync) = row["sync"].as_object_mut() {
                sync.remove("timeframe");
            }
            edit(&mut row);
            Raw(row)
        })
        .collect();
    put_layouts(mac, &stripped);
}

fn read_by_the_app(mac: &Mac) -> Vec<crate::model::SavedView> {
    mac.store.lock().unwrap().saved_views()
}

/// Mac A has unlinked timeframes; Mac B runs a build that does not know them. Its saves must
/// neither take A's timeframes away nor look to the sync like edits made on A.
#[test]
fn an_older_mac_costs_an_unlinked_layout_nothing_and_makes_no_conflicts() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let Raw(mut unlinked) = layout(10, "Main", &[(1, "BTC", &[]), (2, "ETH", &[])]);
    unlinked["charts"][1]["timeframe"] = json!("Hour");
    unlinked["sync"] = json!({"timeframe": false});
    put_layouts(&a, &[Raw(unlinked)]);
    settle(&mut a, &mut b);
    let own = |mac: &Mac| {
        let view = read_by_the_app(mac).remove(0);
        (view.sync.timeframe, view.charts[1].timeframe)
    };
    let hour = Some(degenview_market_core::Timeframe::HOUR_1);
    assert_eq!(own(&a), (false, hour));

    for name in ["Renamed", "Renamed again"] {
        save_as_an_older_build(&b, |row| row["name"] = json!(name));
        settle(&mut a, &mut b);
        let on_a = rows(&a, "saved_view");
        assert_eq!(on_a.len(), 1, "a conflict copy appeared");
        assert_eq!(on_a[0]["name"], name);
        assert_eq!(own(&a), (false, hour), "{name}");
        assert_eq!(outbox_len(&a) + outbox_len(&b), 0, "{name}");
    }

    // A saves what it shows: the timeframes go back into the row, and nothing conflicts.
    let views = read_by_the_app(&a);
    a.store.lock().unwrap().replace_saved_views(&views).unwrap();
    settle(&mut a, &mut b);
    assert_eq!(rows(&a, "saved_view").len(), 1);
    assert_eq!(rows(&b, "saved_view").len(), 1);
    assert_eq!(rows(&b, "saved_view")[0]["charts"][1]["timeframe"], "Hour");
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0);

    // Deleted on the older Mac, it stays deleted.
    save_as_an_older_build(&b, |_| {});
    settle(&mut a, &mut b);
    put_layouts(&b, &[]);
    settle(&mut a, &mut b);
    assert!(rows(&a, "saved_view").is_empty(), "it came back");
    assert!(
        !cloud.names().iter().any(|name| name.starts_with("layout.")),
        "{:?}",
        cloud.names()
    );
}

/// A delete called off leaves this Mac counting past the cloud: later changes are still taken.
#[test]
fn changes_arrive_after_a_delete_was_called_off() {
    let named = |name: &str| vec![watchlist(10, name, &[(1, "AAA")], false)];
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &named("Tech"));
    settle(&mut a, &mut b);
    for name in ["One", "Two", "Three"] {
        put(&b, &named(name));
    }
    put(&b, &[]);
    put(&a, &named("Kept"));
    a.run();
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "Kept");
    put(&a, &named("Later"));
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist")[0]["name"], "Later");
}

/// Both Macs delete the same thing: the second does not send a delete after hearing of the first,
/// which would take anything put back meanwhile.
#[test]
fn a_delete_already_done_elsewhere_is_not_sent_again() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &[watchlist(10, "Tech", &[(1, "AAA")], false)]);
    settle(&mut a, &mut b);
    put(&b, &[]);
    put(&a, &[]);
    a.core.request_sync();
    a.run();
    settle(&mut a, &mut b);
    assert_eq!(cloud.delete_attempts(), 1);
    assert_eq!(outbox_len(&b), 0);
}

/// An upload is confirmed for something deleted here with no delete left to follow it (another
/// Mac's delete had taken that one off the queue): the cloud has it again, so it is deleted anew.
#[test]
fn an_upload_confirmed_after_its_item_was_deleted_queues_the_delete_again() {
    let cloud = MockCloud::new();
    let a = mac(&cloud, "A", "acct", Some("acct"));
    let list = || vec![watchlist(10, "Tech", &[(1, "AAA")], false)];
    put(&a, &list());
    let upload = a.store.lock().unwrap().outbox().unwrap()[0].clone();
    put(&a, &[]);
    let store = a.store.lock().unwrap();
    store.cancel_outbox(upload.kind, &upload.sync_id).unwrap();
    store
        .ack_saved(upload.seq, upload.kind, &upload.sync_id, "sent", &[1], 1)
        .unwrap();
    let queued = store.outbox().unwrap();
    assert_eq!(queued.len(), 1, "{queued:?}");
    assert_eq!(queued[0].op, crate::store::sync::OutboxOp::Delete);
}

/// A layout goes by another Mac's delete while the cloud keeps a drawing of it that Mac never
/// had. If the layout returns, so does the drawing, which iCloud does not send again.
#[test]
fn a_drawing_the_cloud_keeps_returns_with_its_layout() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put_layouts(
        &a,
        &[layout(10, "Main", &[(1, "BTC", &[(1, 1.0), (2, 2.0)])])],
    );
    settle(&mut a, &mut b);
    let kept = cloud.record("layout.10").unwrap();
    cloud.delete_from_elsewhere("layout.10", "Z");
    cloud.delete_from_elsewhere("layoutdrawing.10.1.1", "Z");
    settle(&mut a, &mut b);
    assert!(rows(&b, "saved_view").is_empty());
    cloud.put_from_elsewhere(kept, "Z");
    settle(&mut a, &mut b);
    assert_eq!(drawings_of(&rows(&b, "saved_view")[0], 1), [(2, 2.0)]);
}

/// A deletion not yet applied, then the same version put back: the second delivery looks like
/// what this Mac still holds, and is what must be left once the deletion is applied.
#[test]
fn a_record_put_back_while_its_deletion_waits_is_not_taken_for_an_echo() {
    let list = || vec![watchlist(10, "Tech", &[(1, "AAA")], false)];
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    put(&a, &list());
    settle(&mut a, &mut b);
    b.hold_applies = true;
    put(&a, &[]);
    a.core.request_sync();
    a.run();
    b.core.request_sync();
    b.run();
    put(&a, &list());
    a.core.request_sync();
    a.run();
    b.core.request_sync();
    b.run();
    for id in std::mem::take(&mut b.unapplied) {
        let batch = b.batches.iter().find(|batch| batch.id == id).unwrap();
        let batch = batch.clone();
        b.apply_to_store(&batch);
        b.core.remote_applied(id);
    }
    b.hold_applies = false;
    settle(&mut a, &mut b);
    assert_eq!(rows(&b, "watchlist").len(), 1);
    assert_eq!(rows(&a, "watchlist"), rows(&b, "watchlist"));
}
