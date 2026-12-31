use super::*;
use crate::host::mcp::chart::{add_drawings, chart_drawings};
use crate::host::mcp::confirmation as describe;
use crate::mcp::chart::drawings::{AnchorSpec, McpDrawingTool, NewDrawing, PriceSpec, StylePatch};
use crate::mcp::types::DrawingSync;
use crate::model::drawings::synced::Reach;
use crate::store::drawing_template::{DrawingPrefs, DrawingTemplateStore};

fn line() -> NewDrawing {
    NewDrawing {
        tool: McpDrawingTool::HorizontalLine,
        a: AnchorSpec {
            time_ms: 1_700_000_000_000,
            price: PriceSpec::Value(100.0),
        },
        b: None,
        stop: None,
        patch: StylePatch::default(),
    }
}

/// A workspace on `store` with one Bitcoin chart.
fn bitcoin(id: u64, store: &SharedStore) -> (ChartWorkspace, u64) {
    let book = WatchlistQuoteBook::default();
    let mut workspace = ChartWorkspace::empty(
        id,
        degenview_market_core::Timeframe::DAY_1,
        Arc::new(Mutex::new(crate::store::watchlist::WatchlistStore::new(
            store.clone(),
        ))),
        book.clone(),
        crate::service::watchlist_quotes::WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
        store.clone(),
    );
    let chart = workspace
        .add_chart_for(
            &InstrumentId::new(DataSource::Binance, "BTCUSDT"),
            &eframe::egui::Context::default(),
        )
        .chart_id;
    (workspace, chart)
}

fn store_syncing(sync: Option<Reach>) -> SharedStore {
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    DrawingTemplateStore::new(store.clone()).sync_prefs(
        &DrawingPrefs::default(),
        &DrawingPrefs {
            sync,
            ..DrawingPrefs::default()
        },
    );
    store
}

#[test]
fn a_new_drawing_takes_the_sync_setting_and_says_so() {
    for (setting, reported) in [
        (None, DrawingSync::NoSync),
        (Some(Reach::Layout), DrawingSync::Layout),
        (Some(Reach::Global), DrawingSync::Global),
    ] {
        let (mut workspace, chart) = bitcoin(1, &store_syncing(setting));
        let added = add_drawings(&mut workspace, chart, &[line()]).unwrap();
        assert_eq!(added.drawings[0].sync, reported);
    }
}

#[test]
fn a_tab_not_shown_since_lists_what_another_tab_synced() {
    let store = store_syncing(Some(Reach::Global));
    let (mut first, first_chart) = bitcoin(1, &store);
    let (mut second, second_chart) = bitcoin(2, &store);
    assert_eq!(chart_drawings(&mut second, second_chart).unwrap().total, 0);
    let added = add_drawings(&mut first, first_chart, &[line()]).unwrap();
    let listed = chart_drawings(&mut second, second_chart).unwrap();
    assert_eq!(listed.drawings[0].drawing_id, added.drawing_ids[0]);
    assert_eq!(listed.drawings[0].sync, DrawingSync::Global);
}

#[test]
fn removal_questions_say_what_happens_to_synced_drawings() {
    let (mut workspace, chart) = bitcoin(1, &store_syncing(Some(Reach::Global)));
    let added = add_drawings(&mut workspace, chart, &[line()]).unwrap();
    let id: u64 = added.drawing_ids[0].parse().unwrap();

    let drawings = describe::remove_drawings(&workspace, chart, &[id]).unwrap();
    assert!(drawings.note.as_deref().unwrap().contains("other charts"));
    assert_eq!(drawings.scope, id.to_string());

    let removed = describe::remove_chart(&workspace, chart).unwrap();
    assert!(removed.note.unwrap().contains("except synced ones"));
}
