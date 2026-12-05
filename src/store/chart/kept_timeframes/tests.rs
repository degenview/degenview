use super::*;
use crate::model::SavedView;
use crate::store::Store;
use degenview_market_core::{DataSource, Timeframe};

fn view(id: u64, unlinked: bool) -> SavedView {
    let chart = |id: u64, timeframe: Option<Timeframe>| {
        serde_json::from_value(json!({
            "id": id,
            "symbol": "BTCUSDT",
            "source": DataSource::Binance,
            "y_zoom": 1.0,
            "indicators": crate::model::IndicatorConfig::default(),
            "timeframe": timeframe,
        }))
        .expect("chart")
    };
    let sync = crate::model::ChartSyncSettings {
        timeframe: !unlinked,
        relinked: false,
        ..Default::default()
    };
    SavedView {
        id,
        name: format!("layout {id}"),
        timeframe: Timeframe::HOUR_1,
        created_at_ms: 1,
        charts: vec![
            chart(1, unlinked.then_some(Timeframe::DAY_1)),
            chart(2, None),
        ],
        columns: None,
        candle_count: 0,
        last_opened_at_ms: None,
        autosave: None,
        sync,
        sync_symbol: false,
        column_weights: None,
        row_weights: None,
    }
}

/// Writes the rows back as a build from before per-chart timeframes does: without them, past the
/// store's own write path.
fn rewrite_as_an_older_build(store: &Store, edit: impl Fn(&mut Value)) {
    let rows: Vec<Value> = store
        .connection
        .prepare("SELECT payload FROM saved_view ORDER BY position")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|row| serde_json::from_str(&row.unwrap()).unwrap())
        .collect();
    for mut row in rows {
        for chart in row["charts"].as_array_mut().unwrap() {
            chart.as_object_mut().unwrap().remove("timeframe");
        }
        row["sync"].as_object_mut().unwrap().remove("timeframe");
        edit(&mut row);
        store
            .connection
            .execute(
                "UPDATE saved_view SET payload = ?1 WHERE id = ?2",
                rusqlite::params![row.to_string(), row["id"].to_string()],
            )
            .unwrap();
    }
}

fn own(view: &SavedView) -> Vec<Option<Timeframe>> {
    view.charts.iter().map(|chart| chart.timeframe).collect()
}

#[test]
fn timeframes_an_older_build_dropped_come_back() {
    let store = Store::open_in_memory().unwrap();
    store
        .replace_saved_views(&[view(1, true), view(2, false)])
        .unwrap();
    rewrite_as_an_older_build(&store, |_| {});

    let views = store.saved_views();
    assert_eq!(own(&views[0]), [Some(Timeframe::DAY_1), None]);
    assert!(!views[0].sync.timeframe);
    // A linked layout had nothing to lose and stays linked.
    assert!(views[1].sync.timeframe);
    assert_eq!(own(&views[1]), [None, None]);

    // Saving writes them into the row again, where they stay.
    store.replace_saved_views(&views).unwrap();
    assert_eq!(store.saved_views(), views);
}

#[test]
fn a_timeframe_changed_in_the_older_build_is_kept_as_it_chose() {
    let store = Store::open_in_memory().unwrap();
    store.replace_saved_views(&[view(1, true)]).unwrap();
    rewrite_as_an_older_build(&store, |row| row["timeframe"] = json!(Timeframe::WEEK_1));

    let view = store.saved_views().remove(0);
    assert!(view.sync.timeframe);
    assert_eq!(own(&view), [None, None]);
}

#[test]
fn a_chart_showing_another_market_takes_no_kept_timeframe() {
    let store = Store::open_in_memory().unwrap();
    store.replace_saved_views(&[view(1, true)]).unwrap();
    rewrite_as_an_older_build(&store, |row| row["charts"][0]["symbol"] = json!("ETHUSDT"));

    let view = store.saved_views().remove(0);
    assert!(view.sync.timeframe);
    assert_eq!(own(&view), [None, None]);
}

#[test]
fn linking_in_this_build_forgets_the_record() {
    let store = Store::open_in_memory().unwrap();
    store.replace_saved_views(&[view(1, true)]).unwrap();
    store.replace_saved_views(&[view(1, false)]).unwrap();
    rewrite_as_an_older_build(&store, |_| {});

    assert!(store.saved_views()[0].sync.timeframe);
}

/// Reading these tables through the record keeps the lossy read lossy: a damaged row must not
/// take the other layouts out of the menu.
#[test]
fn a_damaged_row_costs_only_itself() {
    let store = Store::open_in_memory().unwrap();
    store
        .replace_saved_views(&[view(1, true), view(2, false)])
        .unwrap();
    store
        .connection
        .execute(
            "UPDATE saved_view SET payload = '{not json' WHERE id = '2'",
            [],
        )
        .unwrap();

    let ids: Vec<u64> = store.saved_views().iter().map(|view| view.id).collect();
    assert_eq!(ids, [1]);
    // The strict read still refuses, so nothing rewrites the table over the damaged row.
    assert!(store.documents_strict::<SavedView>("saved_view").is_err());
}

/// What iCloud Sync writes is rows from elsewhere: one stripped by an older build must not take
/// the record with it, whether it is the one that arrived or one that was merely passed along.
#[test]
fn a_sync_write_of_stripped_rows_keeps_the_record() {
    let store = Store::open_in_memory().unwrap();
    store
        .replace_saved_views(&[view(1, true), view(2, true)])
        .unwrap();
    rewrite_as_an_older_build(&store, |_| {});
    // Layout 2 arrives from an older build elsewhere, stripped; layout 1 is passed along.
    let mut rows = store.raw_rows("saved_view").unwrap();
    for chart in rows[1]["charts"].as_array_mut().unwrap() {
        chart.as_object_mut().unwrap().remove("timeframe");
    }
    rows[1]["sync"].as_object_mut().unwrap().remove("timeframe");
    store.write_raw_rows("saved_view", &rows).unwrap();

    for view in store.saved_views() {
        assert_eq!(own(&view), [Some(Timeframe::DAY_1), None], "{}", view.name);
        assert!(!view.sync.timeframe);
    }
}

/// iCloud Sync keeps a hash of each row it last saw: read as stored, an untouched row hashes
/// as it did, and is not taken for one edited here.
#[test]
fn sync_reads_the_rows_as_they_are_stored() {
    let store = Store::open_in_memory().unwrap();
    store.replace_saved_views(&[view(1, true)]).unwrap();
    rewrite_as_an_older_build(&store, |_| {});

    let row = store.raw_rows("saved_view").unwrap().remove(0);
    assert_eq!(row.pointer("/sync/timeframe"), None);
    assert!(row["charts"][0].get("timeframe").is_none());
    // The app still gets them back.
    assert!(!store.saved_views()[0].sync.timeframe);
}

/// Linking again on another machine arrives marked, so it is not mistaken for a stripped row.
#[test]
fn a_layout_linked_again_elsewhere_stays_linked() {
    let store = Store::open_in_memory().unwrap();
    store.replace_saved_views(&[view(1, true)]).unwrap();
    let mut linked = view(1, false);
    linked.sync.relinked = true;
    store
        .write_raw_rows("saved_view", &[serde_json::to_value(&linked).unwrap()])
        .unwrap();

    let view = store.saved_views().remove(0);
    assert!(view.sync.timeframe);
    assert_eq!(own(&view), [None, None]);
}

#[test]
fn a_layout_that_never_was_unlinked_is_written_as_older_builds_write_it() {
    let row = serde_json::to_value(view(1, false)).unwrap();
    assert_eq!(row.pointer("/sync/timeframe"), None);
    assert_eq!(row.pointer("/sync/timeframe_relinked"), None);
}

/// A tab's id outlives what it shows: another layout opened in it takes nothing over.
#[test]
fn a_tab_showing_another_layout_takes_no_kept_timeframes() {
    let Says::Unlinked(kept) = says(&serde_json::to_value(view(1, true)).unwrap()) else {
        panic!("unlinked");
    };
    let mut row = serde_json::to_value(view(1, false)).unwrap();
    row["active_view"] = json!(7);
    restore(&mut row, &kept);
    assert_eq!(row.pointer("/sync/timeframe"), None);
    row.as_object_mut().unwrap().remove("active_view");
    restore(&mut row, &kept);
    assert_eq!(row.pointer("/sync/timeframe"), Some(&json!(false)));
}
