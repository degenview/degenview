use super::*;
use crate::model::drawings::groups::Item;
use crate::model::drawings::synced::{FIRST_ID, Reach};
use crate::model::drawings::template::style_for;
use crate::model::{Drawing, DrawingCommand, Tool};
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

/// Changes the mode of new drawings, and lets a frame pass.
fn draw_from_now(workspace: &mut ChartWorkspace, reach: Option<Reach>) {
    share_new_ones(workspace, reach);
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

/// A shared drawing's restyle is a step like any other: taking it back takes the tool's default
/// along, on whichever chart it was made.
#[test]
fn undoing_a_shared_drawings_restyle_takes_the_tools_default_along() {
    let ctx = egui::Context::default();
    let (mut workspace, chart) = sharing(Reach::Global, &[]);
    let second = another_chart(&mut workspace);
    let drawn = draw(&mut workspace, chart, 300);
    let next_width = |workspace: &mut ChartWorkspace| {
        let defaults = workspace.drawing_templates().defaults().clone();
        style_for(Tool::Rectangle, &defaults).stroke.width
    };
    let before = next_width(&mut workspace);
    let mut wide = workspace.chart_data(second).unwrap().drawings[0].clone();
    let mut style = *wide.style().expect("style");
    style.stroke.width = before + 4.0;
    wide.set_style(style);
    workspace.apply_drawing_commands(
        second,
        vec![DrawingCommand::Style {
            id: drawn,
            drawing: wide,
            remember: true,
        }],
    );
    assert_eq!(next_width(&mut workspace), before + 4.0);

    workspace.undo(&ctx);
    assert_eq!(next_width(&mut workspace), before);
    workspace.redo(&ctx);
    assert_eq!(next_width(&mut workspace), before + 4.0);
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
