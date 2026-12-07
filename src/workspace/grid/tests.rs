//! The grid's edges, driven by real pointer events over a drawn workspace.

use crate::model::Tool;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::snapshot::select_tests::{Rig, SIZE};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{PointerButton, Pos2, pos2, vec2};

/// A drawn grid that a screen reader can be asked about.
fn rig(symbols: &[&str]) -> Rig {
    let mut rig = Rig::new(symbols);
    rig.ctx.enable_accesskit();
    rig.settle();
    rig
}

fn column_edge(rig: &Rig) -> Pos2 {
    rig.label_at("Resize columns")
}

fn widths(rig: &Rig) -> (f32, f32) {
    (rig.frame_of(0).width(), rig.frame_of(1).width())
}

#[test]
fn drawing_a_grid_never_marks_the_tab_unsaved() {
    // One chart beside two stacked ones, not drawn yet.
    let mut rig = Rig::new(&[]);
    for symbol in ["BTCUSDT", "ETHUSDT", "SOLUSDT"] {
        let ctx = rig.ctx.clone();
        let id = rig
            .workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx)
            .chart_id;
        rig.ids.push(id);
    }
    rig.workspace.mark_clean();
    let before = rig.workspace.columns.clone();
    rig.settle();

    assert!(!rig.workspace.is_dirty());
    assert_eq!(rig.workspace.columns, before);
    // Even widths, and the chart alone in its column has the height of the two beside it.
    let (left, right) = widths(&rig);
    assert!((left - right).abs() < 2.0, "{left} {right}");
    let stacked = rig.frame_of(0).union(rig.frame_of(2));
    let alone = rig.frame_of(1);
    assert!((stacked.bottom() - alone.bottom()).abs() < 2.0);
    assert!(alone.height() > rig.frame_of(0).height() * 1.8);
}

#[test]
fn an_edge_drag_resizes_the_grid_and_writes_it_on_release() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let (even, _) = widths(&rig);
    let from = column_edge(&rig);
    let to = from + vec2(200.0, 0.0);

    rig.press(from);
    rig.drag_to(from, to);
    // The edges are read after the cards are drawn: the cards follow on the next frame.
    rig.frame(Vec::new());
    let (held, _) = widths(&rig);
    assert!(
        (held - even - 200.0).abs() < 2.0,
        "previewed: {even} {held}"
    );
    assert!(!rig.workspace.is_dirty(), "nothing to save while held");

    rig.release(to);
    let (left, right) = widths(&rig);
    assert!((left - right - 400.0).abs() < 4.0, "{left} {right}");
    assert!(rig.workspace.is_dirty());
}

#[test]
fn dragged_sizes_come_back_after_a_restart() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT", "SOLUSDT"]);
    let from = column_edge(&rig);
    rig.drag(from, from + vec2(150.0, 0.0));
    let from = rig.label_at("Resize charts");
    rig.drag(from, from + vec2(0.0, -100.0));
    let kept = rig.workspace.columns.clone();
    assert!(rig.frame_of(2).height() > rig.frame_of(0).height() + 150.0);

    let saved = rig.workspace.persisted();
    let json = serde_json::to_string(&saved).expect("serialize");
    let restored = ChartWorkspace::restored(
        serde_json::from_str(&json).expect("deserialize"),
        rig.workspace.watchlist.clone(),
        rig.workspace.quote_book.clone(),
        rig.workspace.quote_coordinator.clone(),
        rig.workspace.store.clone(),
        &rig.ctx,
    );
    assert_eq!(restored.columns, kept);
}

#[test]
fn a_double_click_on_an_edge_evens_the_grid_out_again() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let from = column_edge(&rig);
    rig.drag(from, from + vec2(200.0, 0.0));
    assert!(rig.workspace.is_dirty());

    rig.time += 1.0;
    let edge = column_edge(&rig);
    rig.press(edge);
    rig.release(edge);
    rig.press(edge);
    rig.release(edge);

    let (left, right) = widths(&rig);
    assert!((left - right).abs() < 2.0, "{left} {right}");
    assert!(!rig.workspace.is_dirty(), "even again is what was saved");
}

#[test]
fn escape_gives_up_an_edge_drag() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let even = widths(&rig);
    let from = column_edge(&rig);
    let to = from + vec2(200.0, 0.0);
    rig.press(from);
    rig.drag_to(from, to);
    rig.escape();
    rig.release(to);

    assert_eq!(widths(&rig), even);
    assert!(!rig.workspace.is_dirty());
}

#[test]
fn a_press_on_an_edge_draws_nothing_with_a_tool_in_hand() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    rig.workspace.tools.arm(Tool::Rectangle);
    rig.settle();
    let from = column_edge(&rig);
    rig.drag(from, from + vec2(120.0, 0.0));

    assert_eq!((rig.drawings_of(0), rig.drawings_of(1)), (0, 0));
    assert!(rig.workspace.is_dirty(), "the edge took the drag");
}

#[test]
fn a_release_the_grid_never_saw_leaves_no_preview() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let from = column_edge(&rig);
    let before = rig.frame_of(0);
    rig.press(from);
    rig.drag_to(from, pos2(from.x + 150.0, from.y));
    assert!(rig.frame_of(0).width() > before.width());

    // Another tab is on screen while the button comes up.
    let up = rig.button(from, PointerButton::Primary, false);
    rig.away(vec![up]);
    rig.settle();

    assert_eq!(rig.frame_of(0), before);
    assert!(!rig.workspace.is_dirty());
}

#[test]
fn there_are_no_edges_while_a_portion_is_selected() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let from = column_edge(&rig);
    rig.begin();
    rig.drag(from, pos2(SIZE.x - 100.0, from.y + 100.0));

    assert!(!rig.workspace.is_dirty());
}
