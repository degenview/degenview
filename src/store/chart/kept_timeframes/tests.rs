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
