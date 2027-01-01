//! What a card asks for and the workspace then does, driven by real pointer events over a drawn
//! grid: the wiring between the cards, and the order requests are applied in.

use crate::model::tab::link::{LinkColor, LinkSignal, LinkToggles};
use crate::model::{Drawing, Tool};
use crate::workspace::chart::snapshot::select_tests::Rig;
use degenview_chart_core::grid::reading_order;
use degenview_market_core::lock::lock;
use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};

fn rig(symbols: &[&str]) -> Rig {
    let mut rig = Rig::new(symbols);
    rig.ctx.enable_accesskit();
    rig.settle();
    rig
}

fn click(rig: &mut Rig, at: Pos2) {
    rig.press(at);
    rig.release(at);
}

/// The grip chart `chart` is dragged by.
fn grip(rig: &Rig, chart: usize) -> Pos2 {
    let controls = rig.card(chart).header_control_rects();
    let leftmost = controls
        .into_iter()
        .min_by(|a, b| a.left().total_cmp(&b.left()));
    leftmost.as_ref().map(Rect::center).expect("a grip")
}

/// The charts column by column, as indices into the rig's.
fn columns(rig: &Rig) -> Vec<Vec<usize>> {
    let of = |id: &u64| rig.ids.iter().position(|known| known == id).expect("known");
    let columns = &rig.workspace.columns;
    columns
        .iter()
        .map(|column| column.chart_ids().iter().map(of).collect())
        .collect()
}

#[test]
fn a_card_dropped_on_another_column_or_on_the_strip_moves_there() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT", "SOLUSDT"]);
    assert_eq!(columns(&rig), [vec![0, 2], vec![1]]);

    // The upper half of the card alone in the right column: above it.
    let to = rig.at(1, (0.5, 0.2));
    let from = grip(&rig, 0);
    rig.drag(from, to);
    assert_eq!(columns(&rig), [vec![2], vec![0, 1]]);

    rig.settle();
    let from = grip(&rig, 1);
    let edge = rig.frame_of(1).right_center() - vec2(8.0, 0.0);
    rig.drag(from, edge);
    assert_eq!(columns(&rig), [vec![2], vec![0], vec![1]]);

    rig.settle();
    let (from, to) = (grip(&rig, 1), rig.at(2, (0.5, 0.2)));
    rig.press(from);
    rig.drag_to(from, to);
    rig.escape();
    rig.release(to);
    assert_eq!(columns(&rig), [vec![2], vec![0], vec![1]], "Esc gave it up");
    assert_eq!(reading_order(&rig.workspace.columns).len(), 3);
}

#[test]
fn the_star_turns_what_it_showed_around() {
    let mut rig = rig(&["BTCUSDT"]);
    let held = |rig: &Rig| {
        let store = lock(&rig.workspace.watchlist);
        let favorites = store.favorites();
        let list = store.lists().iter().find(|list| list.id == favorites);
        list.expect("favorites").instruments().count()
    };
    assert_eq!(held(&rig), 0);
    let star = rig.label_at("Add to watchlist");
    click(&mut rig, star);
    assert_eq!(held(&rig), 1);
    rig.settle();
    click(&mut rig, star);
    assert_eq!(held(&rig), 0);
}

#[test]
fn a_right_click_opens_the_menu_of_the_chart_under_it() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let at = rig.at(1, (0.4, 0.5));
    rig.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        let event = rig.button(at, PointerButton::Secondary, pressed);
        rig.frame(vec![event]);
    }
    assert!(rig.workspace.context_menu_open());
    assert_eq!(
        rig.workspace.crosshair.map(|shown| shown.owner_id),
        Some(rig.ids[1])
    );
}

#[test]
fn a_press_on_another_chart_takes_the_measurement_off() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    for (at, modifiers) in [(0.3, Modifiers::SHIFT), (0.6, Modifiers::NONE)] {
        let at = rig.at(0, (at, at));
        rig.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::PointerMoved(at),
        ]);
        for pressed in [true, false] {
            rig.frame(vec![Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            }]);
        }
    }
    assert!(rig.card(0).measure_drawing().is_some());
    let other = rig.at(1, (0.5, 0.5));
    click(&mut rig, other);
    assert!(rig.card(0).measure_drawing().is_none());
    assert_eq!(rig.workspace.focused, Some(rig.ids[1]), "and is focused");
}

#[test]
fn a_drawing_is_stored_then_selected_and_its_tool_put_down() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    assert!(!rig.workspace.tools.keeps_drawing());
    rig.workspace.arm_tool(Tool::Rectangle);
    let (from, to) = (rig.at(1, (0.3, 0.3)), rig.at(1, (0.6, 0.6)));
    rig.drag(from, to);

    let index = rig.workspace.chart_index(rig.ids[1]).expect("the chart");
    let drawn: Vec<u64> = rig.workspace.charts[index]
        .drawings
        .iter()
        .map(Drawing::id)
        .collect();
    assert_eq!(drawn.len(), 1);
    assert_eq!(rig.workspace.tools.selection(), Some(&(rig.ids[1], drawn)));
    assert_eq!(rig.workspace.tools.active_tool(), Tool::Cursor);
}

#[test]
fn a_zoom_puts_the_tool_down_focuses_its_chart_and_can_be_undone() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    rig.workspace.focus_chart(rig.ids[0]);
    let steps = rig.workspace.history.steps();
    rig.workspace.arm_zoom_in();
    let (from, to) = (rig.at(1, (0.3, 0.3)), rig.at(1, (0.6, 0.6)));
    rig.drag(from, to);
    assert!(!rig.workspace.tools.is_zoom_armed());
    assert_eq!(rig.workspace.focused, Some(rig.ids[1]));
    assert_eq!(rig.workspace.history.steps(), steps + 1);
}

#[test]
fn a_pan_moves_the_charts_linked_to_it_and_tells_the_group() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let host = crate::host::tab::link::TabLinkHost::default();
    rig.workspace.set_link_host(&host);
    rig.workspace.set_link(Some(LinkColor::Red));
    let pan = |rig: &mut Rig, chart: usize| {
        rig.workspace.focus_chart(rig.ids[0]);
        let from = rig.at(chart, (0.3, 0.5));
        rig.drag(from, from + vec2(180.0, 0.0));
        rig.settle();
        let told = rig.workspace.take_link_signals();
        told.iter()
            .any(|signal| matches!(signal, LinkSignal::View(_)))
    };
    let right = |rig: &Rig, chart: usize| rig.card(chart).horizontal().right_offset;

    assert!(rig.workspace.sync.is_linked());
    let before = right(&rig, 1);
    assert!(!pan(&mut rig, 0), "the group shares no view");
    assert!(right(&rig, 1) > before, "the other chart follows");
    assert!((right(&rig, 0) - right(&rig, 1)).abs() < 1e-6);

    let toggles = LinkToggles {
        time: true,
        ..Default::default()
    };
    let _ = host.set_toggles(None, LinkColor::Red, toggles);
    assert!(pan(&mut rig, 0), "the focused chart speaks for the tab");

    rig.workspace.sync.horizontal_position = false;
    rig.workspace.sync.horizontal_zoom = false;
    let before = right(&rig, 0);
    assert!(!pan(&mut rig, 1), "another chart does not");
    assert_eq!(
        right(&rig, 0),
        before,
        "and with nothing shared moves alone"
    );
}

#[test]
fn a_sell_pill_starts_a_market_order_on_that_side() {
    let mut rig = rig(&["BTCUSDT"]);
    rig.workspace.charts[0].chart.paper.trading_enabled = true;
    rig.settle();
    let pill = rig
        .labels
        .keys()
        .find(|label| label.starts_with("SELL"))
        .cloned();
    let at = rig.label_at(&pill.expect("a pill"));
    click(&mut rig, at);
    assert!(rig.workspace.trade.is_sheet_open());
    let draft = &rig.workspace.trade.sheet().draft;
    assert_eq!(draft.side, degenview_brokers::Side::Sell);
    assert_eq!(draft.class, crate::trading::model::OrderClass::Market);
    assert!(rig.paper.snapshot().orders.is_empty(), "nothing is placed");
}
