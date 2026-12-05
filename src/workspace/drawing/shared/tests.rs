use super::*;
use crate::model::drawings::groups::Item;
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

/// Changes the mode of new drawings, and lets a frame pass.
fn draw_from_now(workspace: &mut ChartWorkspace, reach: Option<Reach>) {
    workspace.shared.new_reach = reach;
    workspace.follow_shared_drawings();
}

/// Draws as the pointer does: under the id the chart hands out.
fn draw(workspace: &mut ChartWorkspace, chart: u64, left: i64) -> u64 {
    let id = workspace.chart_data(chart).unwrap().next_drawing_id;
    workspace.apply_planned_drawings(
        chart,
        vec![DrawingCommand::Add(rectangle(id, left))],
        id + 1,
    );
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
fn a_drawing_made_on_one_chart_leaves_the_shared_ones_their_place() {
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    let second = another_chart(&mut workspace);
    draw_from_now(&mut workspace, None);
    let own = draw(&mut workspace, second, 100);
    draw_from_now(&mut workspace, Some(Reach::Global));
    let shared = draw(&mut workspace, chart, 300);
    assert_eq!(ids(&workspace, second), [own, shared]);
    let number = stored(&workspace)[0].z;

    draw_from_now(&mut workspace, None);
    draw(&mut workspace, chart, 500);
    draw(&mut workspace, chart, 700);

    assert_eq!(stored(&workspace)[0].z, number);
    assert_eq!(ids(&workspace, second), [own, shared]);
}

#[test]
fn undoing_a_send_to_back_restores_the_order_on_every_chart() {
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    let second = another_chart(&mut workspace);
    let first = draw(&mut workspace, chart, 100);
    draw_from_now(&mut workspace, None);
    let own = draw(&mut workspace, second, 200);
    draw_from_now(&mut workspace, Some(Reach::Global));
    let last = draw(&mut workspace, chart, 300);
    assert_eq!(ids(&workspace, second), [first, own, last]);

    workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::Reorder {
            ids: vec![last],
            step: -2,
        }],
    );
    assert_eq!(ids(&workspace, second), [last, first, own]);
    workspace.undo(&egui::Context::default());

    assert_eq!(ids(&workspace, second), [first, own, last]);
}

/// Another tab on the same store, with no charts yet.
fn empty_tab(first: &ChartWorkspace) -> ChartWorkspace {
    ChartWorkspace::empty(
        first.id + 1,
        first.timeframe(),
        first.watchlist.clone(),
        first.quote_book.clone(),
        first.quote_coordinator.clone(),
        first.store.clone(),
    )
}

#[test]
fn a_group_made_where_a_drawing_between_its_members_does_not_show_leaves_numbers_alone() {
    let (mut first, chart) = sharing(Reach::Global, &[]);
    let low = draw(&mut first, chart, 100);
    draw_from_now(&mut first, Some(Reach::Layout));
    let middle = draw(&mut first, chart, 200);
    draw_from_now(&mut first, Some(Reach::Global));
    let high = draw(&mut first, chart, 300);
    // The other tab shows no drawing of this tab's unsaved layout: the two are neighbours there,
    // and grouping them changes no number.
    let mut second = empty_tab(&first);
    let there = another_chart(&mut second);
    second.apply_drawing_commands(
        there,
        vec![DrawingCommand::Group {
            items: vec![Item::Drawing(low), Item::Drawing(high)],
            id: 5000,
            name: "g".into(),
        }],
    );
    first.follow_shared_drawings();
    assert_eq!(ids(&first, chart), [low, high, middle]);
    let numbers = |workspace: &ChartWorkspace| {
        let mut rows: Vec<(u64, i64)> = stored(workspace).iter().map(|r| (r.id, r.z)).collect();
        rows.sort_unstable();
        rows
    };
    let before = numbers(&first);

    draw_from_now(&mut first, None);
    draw(&mut first, chart, 400);

    assert_eq!(numbers(&first), before);
}

#[test]
fn a_layout_deleted_in_another_tab_leaves_each_tab_drawings_of_its_own() {
    let (mut first, chart) = sharing(Reach::Layout, &[]);
    assert!(first.save_named("One".to_owned(), None));
    let layout = first.layout.active_view_id().unwrap();
    let drawn = draw(&mut first, chart, 300);
    let mut second = empty_tab(&first);
    second.request_open_saved_view(layout, &egui::Context::default());
    second.follow_shared_drawings();

    second.delete_saved_view(layout);
    first.follow_shared_drawings();

    assert_eq!(first.layout.active_view_id(), None);
    assert!(stored(&first).is_empty(), "no row of a layout that is gone");
    assert_eq!(ids(&second, chart), [drawn]);
    let kept = ids(&first, chart);
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0], drawn, "the other tab has that one");

    // What it draws now is its own tab's, until it saves a layout.
    draw(&mut first, chart, 500);
    assert!(stored(&first).is_empty());
    assert_eq!(first.persisted().shared.len(), 2);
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
