use super::*;
use crate::model::drawings::synced::{FIRST_ID, Reach};
use crate::model::{Drawing, DrawingCommand};
use crate::workspace::PersistedWorkspace;
use crate::workspace::test_support::{
    chart_with_drawings, drawing_ids, empty_workspace, rectangle,
};
use degenview_market_core::DataSource;
use eframe::egui;

/// A workspace whose new drawings are shared as `mode`, with one chart holding `own`.
fn sharing(mode: Reach, own: &[u64]) -> (ChartWorkspace, u64) {
    let mut workspace = empty_workspace(8);
    let chart = chart_with_drawings(&mut workspace, "BTCUSDT", own);
    workspace.shared.new_reach = Some(mode);
    workspace.follow_shared_drawings();
    (workspace, chart)
}

/// Draws as the pointer does: under the id the chart hands out.
fn draw(workspace: &mut ChartWorkspace, chart: u64, left: i64) -> u64 {
    let id = workspace.chart_data(chart).unwrap().next_drawing_id;
    workspace.apply_drawing_commands(chart, vec![DrawingCommand::Add(rectangle(id, left))]);
    id
}

/// A second chart of the same market in the same tab.
fn another_chart(workspace: &mut ChartWorkspace) -> u64 {
    workspace.add_chart_with_symbol("BTCUSDT", DataSource::Binance, &egui::Context::default());
    workspace.follow_shared_drawings();
    workspace.charts.last().expect("just added").id
}

fn restart(workspace: &ChartWorkspace) -> ChartWorkspace {
    let session = serde_json::to_value(workspace.persisted()).unwrap();
    let saved: PersistedWorkspace = serde_json::from_value(session).unwrap();
    ChartWorkspace::restored(
        saved,
        workspace.watchlist.clone(),
        workspace.quote_book.clone(),
        workspace.quote_coordinator.clone(),
        workspace.store.clone(),
        &egui::Context::default(),
    )
}

fn stored(workspace: &ChartWorkspace) -> Vec<SyncedDrawing> {
    workspace.store.lock().unwrap().synced_drawings().unwrap()
}

fn ids(workspace: &ChartWorkspace, chart: u64) -> Vec<u64> {
    drawing_ids(workspace, chart)
}

#[test]
fn a_global_drawing_shows_on_every_chart_of_its_market_and_no_other() {
    let (mut workspace, chart) = sharing(Reach::Global, &[1]);
    let second = another_chart(&mut workspace);

    let drawn = draw(&mut workspace, chart, 300);

    assert_eq!(ids(&workspace, chart), [1, drawn], "on top");
    assert_eq!(ids(&workspace, second), [drawn]);
    assert_eq!(stored(&workspace).len(), 1);
    let own = workspace.persisted().charts[0].drawings.count();
    assert_eq!(own, 1, "the chart's own list does not hold it");

    let ctx = egui::Context::default();
    let other = crate::model::watchlist::WatchlistInstrument::from_market(
        DataSource::Binance,
        "ETHUSDT",
        "ETHUSDT",
    );
    workspace.switch_chart(second, &other, &ctx);
    assert!(ids(&workspace, second).is_empty(), "another market");
    let back = crate::model::watchlist::WatchlistInstrument::from_market(
        DataSource::Binance,
        "BTCUSDT",
        "BTCUSDT",
    );
    workspace.switch_chart(second, &back, &ctx);
    assert_eq!(ids(&workspace, second), [drawn]);
}

#[test]
fn an_edit_or_removal_on_one_chart_reaches_the_others() {
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    let second = another_chart(&mut workspace);
    let drawn = draw(&mut workspace, chart, 300);

    workspace.apply_drawing_commands(
        second,
        vec![DrawingCommand::Replace {
            id: drawn,
            drawing: rectangle(drawn, 900),
        }],
    );
    assert_eq!(
        workspace.chart_data(chart).unwrap().drawings[0].anchors()[0].time_ms,
        900
    );

    workspace.apply_drawing_commands(second, vec![DrawingCommand::Remove(drawn)]);
    assert!(ids(&workspace, chart).is_empty());
    assert!(stored(&workspace).is_empty());
}

#[test]
fn undo_takes_a_shared_edit_back_everywhere() {
    let ctx = egui::Context::default();
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    let second = another_chart(&mut workspace);
    let drawn = draw(&mut workspace, chart, 300);
    workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(drawn)]);

    workspace.undo(&ctx);
    assert_eq!(ids(&workspace, second), [drawn]);
    assert_eq!(stored(&workspace)[0].scope, Scope::Global);

    workspace.undo(&ctx);
    assert!(ids(&workspace, second).is_empty());
    workspace.redo(&ctx);
    assert_eq!(ids(&workspace, second), [drawn]);
}

#[test]
fn the_stacking_order_is_one_across_own_and_shared_drawings() {
    let (mut workspace, chart) = sharing(Reach::Global, &[1, 2]);
    let shared = draw(&mut workspace, chart, 300);
    let order = |workspace: &ChartWorkspace| ids(workspace, chart);
    assert_eq!(order(&workspace), [1, 2, shared]);

    workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::Reorder {
            ids: vec![shared],
            step: -2,
        }],
    );
    assert_eq!(order(&workspace), [shared, 1, 2]);
    assert_eq!(order(&restart(&workspace)), [shared, 1, 2]);

    workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::Reorder {
            ids: vec![1],
            step: 1,
        }],
    );
    assert_eq!(order(&restart(&workspace)), [shared, 2, 1]);
}

#[test]
fn a_drawing_shared_in_a_layout_stays_in_it() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    assert!(workspace.save_named("One".to_owned(), None));
    let one = workspace.layout.active_view_id().unwrap();
    let drawn = draw(&mut workspace, chart, 300);
    assert_eq!(stored(&workspace)[0].scope, Scope::Layout(one));

    // Another tab, on no layout, does not see it.
    let mut other = ChartWorkspace::restored(
        PersistedWorkspace {
            active_view: None,
            ..workspace.persisted()
        },
        workspace.watchlist.clone(),
        workspace.quote_book.clone(),
        workspace.quote_coordinator.clone(),
        workspace.store.clone(),
        &egui::Context::default(),
    );
    other.follow_shared_drawings();
    assert!(ids(&other, chart).is_empty());
    assert_eq!(ids(&workspace, chart), [drawn]);
}

#[test]
fn an_unnamed_tab_keeps_its_layout_drawings_until_the_first_save() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    let second = another_chart(&mut workspace);
    let drawn = draw(&mut workspace, chart, 300);
    assert_eq!(ids(&workspace, second), [drawn], "on the tab's other chart");
    assert!(stored(&workspace).is_empty(), "no layout holds it yet");

    let restored = restart(&workspace);
    assert_eq!(ids(&restored, chart), [drawn]);

    assert!(workspace.save_named("One".to_owned(), None));
    let one = workspace.layout.active_view_id().unwrap();
    assert_eq!(stored(&workspace)[0].scope, Scope::Layout(one));
    assert_eq!(ids(&workspace, chart), [drawn]);
    assert!(workspace.persisted().shared.is_empty());
}

#[test]
fn a_copy_of_a_layout_has_its_own_copies() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    assert!(workspace.save_named("One".to_owned(), None));
    let drawn = draw(&mut workspace, chart, 300);

    assert!(workspace.save_named("Two".to_owned(), None));

    let rows = stored(&workspace);
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].id, rows[1].id);
    let shown = ids(&workspace, chart);
    assert_eq!(shown.len(), 1);
    assert_ne!(shown[0], drawn, "the copy's own");
}

#[test]
fn deleting_the_open_layout_leaves_the_tab_its_drawings() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    assert!(workspace.save_named("One".to_owned(), None));
    let one = workspace.layout.active_view_id().unwrap();
    let drawn = draw(&mut workspace, chart, 300);

    workspace.delete_saved_view(one);

    assert!(stored(&workspace).is_empty());
    assert_eq!(ids(&workspace, chart), [drawn]);
    assert_eq!(workspace.persisted().shared.len(), 1);
}

#[test]
fn without_a_sharing_mode_a_drawing_is_the_charts_own() {
    let mut workspace = empty_workspace(8);
    let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[]);
    workspace.follow_shared_drawings();

    let drawn = draw(&mut workspace, chart, 300);

    assert!(drawn < FIRST_ID, "numbered by the chart");
    assert!(stored(&workspace).is_empty());
    let saved = workspace.persisted().charts.remove(0).drawings;
    assert!(
        saved
            .all()
            .all(|d: &Drawing| d.filing().unwrap().z.is_none())
    );
}

#[test]
fn an_undo_after_the_first_save_restores_into_that_layout() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    let drawn = draw(&mut workspace, chart, 300);
    workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(drawn)]);
    assert!(workspace.save_named("One".to_owned(), None));
    let one = workspace.layout.active_view_id().unwrap();

    workspace.undo(&egui::Context::default());

    assert_eq!(stored(&workspace)[0].scope, Scope::Layout(one));
    assert_eq!(ids(&workspace, chart), [drawn]);
}
