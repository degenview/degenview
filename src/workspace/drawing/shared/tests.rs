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
    share_new_ones(&mut workspace, Some(mode));
    workspace.follow_shared_drawings();
    (workspace, chart)
}

fn share_new_ones(workspace: &mut ChartWorkspace, reach: Option<Reach>) {
    workspace.drawing_templates();
    workspace.tools.prefs.sync = reach;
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
fn the_choices_made_in_one_tab_are_every_tabs_at_once() {
    use crate::model::{CursorMode, MagnetMode};
    let mut first = empty_workspace(1);
    let mut second = ChartWorkspace::empty(
        2,
        first.timeframe(),
        first.watchlist.clone(),
        first.quote_book.clone(),
        first.quote_coordinator.clone(),
        first.store.clone(),
    );
    let chart = chart_with_drawings(&mut second, "BTCUSDT", &[]);
    first.follow_shared_drawings();
    second.follow_shared_drawings();
    second.tools.choose_cursor(CursorMode::Dot);
    second.sync_drawing_prefs();

    // Chosen in the first tab: new drawings are the chart's own, and the magnet is strong.
    share_new_ones(&mut first, None);
    first.tools.prefs.magnet = MagnetMode::Strong;
    first.tools.choose_cursor(CursorMode::Arrow);
    first.sync_drawing_prefs();

    second.follow_shared_drawings();
    assert_eq!(second.tools.prefs.sync, None);
    assert_eq!(second.tools.magnet(), MagnetMode::Strong);
    assert_eq!(second.tools.chosen_cursor(), CursorMode::Dot, "its own");
    let drawn = draw(&mut second, chart, 100);
    assert!(
        drawn < FIRST_ID,
        "the chart's own, as chosen in the first tab"
    );

    // Saving an option of its own undoes nothing chosen in the first tab.
    second.tools.toggle_values_tooltip();
    second.sync_drawing_prefs();
    let stored = second.drawing_templates().prefs();
    assert_eq!(stored.sync, None);
    assert_eq!(stored.magnet, MagnetMode::Strong);
    assert_eq!(stored.cursor, CursorMode::Arrow);
    assert!(!stored.values_tooltip);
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
    share_new_ones(&mut workspace, None);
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

fn reaches(workspace: &ChartWorkspace, chart: u64) -> Vec<Option<Reach>> {
    workspace
        .charts
        .iter()
        .find(|c| c.id == chart)
        .expect("chart")
        .drawings
        .iter()
        .map(|d| d.filing().and_then(|filing| filing.reach))
        .collect()
}

#[test]
fn sharing_a_drawing_and_taking_it_back_moves_it_and_undoes() {
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    share_new_ones(&mut workspace, None);
    workspace.follow_shared_drawings();
    let second = another_chart(&mut workspace);
    let own = draw(&mut workspace, chart, 300);
    workspace.tools.select(chart, vec![own]);

    workspace.share_drawings(chart, &[own], Some(Reach::Global));

    let shared = ids(&workspace, chart)[0];
    assert!(shared >= FIRST_ID, "numbered as a shared one");
    assert_eq!(ids(&workspace, second), [shared]);
    assert_eq!(workspace.tools.selected_on(chart), [shared]);
    assert_eq!(stored(&workspace)[0].scope, Scope::Global);

    // Only how far it is shared changes between the two shared modes.
    workspace.share_drawings(chart, &[shared], Some(Reach::Layout));
    assert_eq!(ids(&workspace, chart), [shared]);
    assert_eq!(stored(&workspace).len(), 0, "an unnamed tab keeps it");
    workspace.share_drawings(chart, &[shared], Some(Reach::Global));

    workspace.share_drawings(chart, &[shared], None);
    assert!(
        ids(&workspace, second).is_empty(),
        "only where it was changed"
    );
    assert!(stored(&workspace).is_empty());
    assert!(ids(&workspace, chart)[0] < FIRST_ID);

    workspace.undo(&egui::Context::default());
    assert_eq!(ids(&workspace, chart), [shared]);
    assert_eq!(ids(&workspace, second), [shared]);
    assert_eq!(reaches(&workspace, chart), [Some(Reach::Global)]);
}

#[test]
fn a_group_is_shared_as_one_as_far_as_its_furthest_member() {
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    share_new_ones(&mut workspace, None);
    workspace.follow_shared_drawings();
    let own = draw(&mut workspace, chart, 300);
    let other = draw(&mut workspace, chart, 400);
    workspace.share_drawings(chart, &[other], Some(Reach::Global));
    let shared = ids(&workspace, chart)[1];

    workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::Group {
            items: vec![Item::Drawing(own), Item::Drawing(shared)],
            id: 7,
            name: "A".to_owned(),
        }],
    );
    assert_eq!(
        reaches(&workspace, chart),
        [Some(Reach::Global), Some(Reach::Global)]
    );
    assert_eq!(stored(&workspace).len(), 2);

    // Taking one back takes the group.
    let first = ids(&workspace, chart)[0];
    workspace.share_drawings(chart, &[first], None);
    assert_eq!(reaches(&workspace, chart), [None, None]);
    assert!(stored(&workspace).is_empty());
}

#[test]
fn a_stored_shared_drawing_never_marks_the_layout_unsaved() {
    for reach in [Reach::Layout, Reach::Global] {
        let (mut workspace, chart) = sharing(reach, &[]);
        assert!(workspace.save_named("Nico".to_owned(), None));

        let drawn = draw(&mut workspace, chart, 300);
        assert!(!workspace.is_dirty(), "{reach:?}: stored as it was made");
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(drawn)]);
        assert!(
            !workspace.is_dirty(),
            "{reach:?}: removed from the store too"
        );
    }
}

#[test]
fn a_drawing_shared_within_an_unnamed_tab_is_unsaved_until_the_first_save() {
    let (mut workspace, chart) = sharing(Reach::Layout, &[]);
    workspace.mark_clean();

    draw(&mut workspace, chart, 300);
    assert!(workspace.is_dirty(), "only the tab holds it");

    assert!(workspace.save_named("Nico".to_owned(), None));
    assert!(!workspace.is_dirty());
}

#[test]
fn a_shared_drawing_over_the_charts_own_leaves_the_layout_clean() {
    let ctx = egui::Context::default();
    for reach in [Reach::Layout, Reach::Global] {
        let (mut workspace, chart) = sharing(reach, &[1, 2]);
        assert!(workspace.save_named("Nico".to_owned(), None));

        let drawn = draw(&mut workspace, chart, 300);
        assert!(!workspace.is_dirty(), "{reach:?}: drawn");
        assert!(!restart(&workspace).is_dirty(), "{reach:?}: restarted");
        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Replace {
                id: drawn,
                drawing: rectangle(drawn, 900),
            }],
        );
        assert!(!workspace.is_dirty(), "{reach:?}: moved");
        workspace.apply_drawing_commands(chart, vec![DrawingCommand::Remove(drawn)]);
        assert!(!workspace.is_dirty(), "{reach:?}: removed");
        workspace.undo(&ctx);
        assert!(!workspace.is_dirty(), "{reach:?}: brought back");

        workspace.apply_drawing_commands(
            chart,
            vec![DrawingCommand::Reorder {
                ids: vec![drawn],
                step: -2,
            }],
        );
        assert_eq!(ids(&workspace, chart), [drawn, 1, 2]);
        assert!(
            !workspace.is_dirty(),
            "{reach:?}: sent below the chart's own"
        );
    }
}
