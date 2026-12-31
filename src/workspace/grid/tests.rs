//! The grid's edges, driven by real pointer events over a drawn workspace; its presets, and the
//! charts copied into it and removed from it.

use crate::model::Tool;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::drawings::filing::GroupTag;
use crate::model::portfolio::card::{CardKind, PortfolioCard};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::snapshot::select_tests::{Rig, SIZE};
use crate::workspace::test_support::{empty_workspace, rectangle};
use degenview_chart_core::grid::{PRESETS, reading_order};
use degenview_market_core::{DataSource, InstrumentId};
use eframe::egui::{Event, PointerButton, Pos2, pos2, vec2};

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

/// The symbols of the charts, down each column and then to the next.
fn symbols(workspace: &ChartWorkspace) -> Vec<&str> {
    reading_order(&workspace.columns)
        .iter()
        .filter_map(|id| workspace.charts.iter().find(|chart| chart.id == *id))
        .map(|chart| chart.symbol.as_str())
        .collect()
}

#[test]
fn a_preset_with_places_to_spare_copies_the_focused_chart() {
    let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT"]);
    rig.workspace.focus_chart(rig.ids[1]);
    let ctx = rig.ctx.clone();
    rig.workspace.pick_preset(PRESETS[3], &ctx);

    assert!(rig.workspace.applying_preset.is_none(), "nothing to ask");
    assert_eq!(
        symbols(&rig.workspace),
        ["ETHUSDT", "BTCUSDT", "ETHUSDT", "ETHUSDT"]
    );
    assert_eq!(rig.workspace.current_preset(), Some(PRESETS[3]));
    assert_eq!(rig.workspace.focused, Some(rig.ids[1]));
}

#[test]
fn a_preset_that_removes_charts_waits_to_be_confirmed() {
    let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT", "SOLUSDT"]);
    rig.workspace.focus_chart(rig.ids[2]);
    let ctx = rig.ctx.clone();
    rig.workspace.pick_preset(PRESETS[0], &ctx);
    assert_eq!(rig.workspace.applying_preset, Some(PRESETS[0]));
    assert_eq!(rig.workspace.chart_count(), 3);

    rig.workspace.apply_preset(PRESETS[0], &ctx);
    assert_eq!(symbols(&rig.workspace), ["SOLUSDT"]);
}

#[test]
fn the_preset_the_grid_is_in_moves_nothing() {
    let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT"]);
    rig.workspace.focus_chart(rig.ids[1]);
    let before = rig.workspace.columns.clone();
    let ctx = rig.ctx.clone();
    rig.workspace.pick_preset(PRESETS[1], &ctx);

    assert_eq!(rig.workspace.columns, before);
}

#[test]
fn a_gauge_is_never_multiplied() {
    let gauge = InstrumentId::new(DataSource::CoinMarketCap, "fear-greed");
    let ctx = eframe::egui::Context::default();

    let mut rig = Rig::new(&["BTCUSDT"]);
    let id = rig.workspace.add_chart_for(&gauge, &ctx).chart_id;
    rig.workspace.focus_chart(id);
    rig.workspace.pick_preset(PRESETS[3], &ctx);
    let gauges = |workspace: &ChartWorkspace| {
        workspace
            .charts
            .iter()
            .filter(|chart| chart.source == DataSource::CoinMarketCap)
            .count()
    };
    assert_eq!(rig.workspace.chart_count(), 4);
    assert_eq!(gauges(&rig.workspace), 1);

    let mut alone = empty_workspace(1);
    let id = alone.add_chart_for(&gauge, &ctx).chart_id;
    alone.pick_preset(PRESETS[1], &ctx);
    alone.duplicate_chart(id, &ctx);
    assert_eq!(alone.chart_count(), 1);
}

#[test]
fn a_copied_charts_groups_are_its_own() {
    let mut rig = Rig::new(&["BTCUSDT"]);
    let ctx = rig.ctx.clone();
    let source = rig.ids[0];
    let index = rig.workspace.chart_index(source).expect("chart");
    let mut grouped = vec![rectangle(1, 0), rectangle(2, 5)];
    for drawing in &mut grouped {
        drawing.filing_mut().expect("filed").groups = vec![GroupTag {
            id: 7,
            name: "Zone".into(),
            rev: 0,
        }];
    }
    *rig.workspace.charts[index].drawings.shown_mut() = grouped;
    rig.workspace.duplicate_chart(source, &ctx);

    let groups = |chart: u64| -> Vec<u64> {
        let index = rig.workspace.chart_index(chart).expect("chart");
        rig.workspace.charts[index]
            .drawings
            .iter()
            .flat_map(|drawing| drawing.filing().expect("filed").groups.iter())
            .map(|tag| tag.id)
            .collect()
    };
    let copy = rig.workspace.focused.expect("the copy");
    assert_eq!(groups(source), [7, 7]);
    let copied = groups(copy);
    assert_eq!(copied.len(), 2);
    assert_eq!(copied[0], copied[1], "still one group");
    assert_ne!(copied[0], 7);
}

#[test]
fn a_tab_of_cards_alone_cannot_grow() {
    let mut workspace = empty_workspace(1);
    workspace.add_card(PortfolioCard::new(CardKind::Value, None));
    let ctx = eframe::egui::Context::default();
    workspace.pick_preset(PRESETS[1], &ctx);

    assert_eq!(workspace.chart_count(), 1);
}

#[test]
fn a_duplicate_has_the_drawings_scripts_and_scale_of_its_chart() {
    let mut rig = Rig::new(&["BTCUSDT"]);
    let chart = &mut rig.workspace.charts[0];
    *chart.drawings.shown_mut() = vec![rectangle(1, 0)];
    chart.scale_mode = PriceScaleMode::Percent;
    chart.scale_inverted = true;
    chart
        .chart
        .add_pine_instance(None, "script", "//@version=6\nindicator(\"x\")");
    let kept = rig.workspace.charts[0].persisted();
    let ctx = rig.ctx.clone();
    rig.workspace.duplicate_chart(rig.ids[0], &ctx);

    assert_eq!(rig.workspace.chart_count(), 2);
    let mut copy = rig.workspace.charts[1].persisted();
    assert_ne!(copy.id, kept.id);
    assert_eq!(rig.workspace.focused, Some(copy.id));
    assert!(reading_order(&rig.workspace.columns).contains(&copy.id));
    copy.id = kept.id;
    assert_eq!(copy.drawings, kept.drawings);
    assert_eq!(copy.pine_instances, kept.pine_instances);
    assert_eq!(copy.scale_mode, kept.scale_mode);
    assert!(copy.scale_inverted);
}

#[test]
fn inverting_the_scale_is_one_charts_own_and_leaves_its_mode_alone() {
    let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT"]);
    rig.workspace.charts[0].scale_mode = PriceScaleMode::Logarithmic;
    let id = rig.ids[0];
    rig.workspace.set_scale_inverted(id, true);
    assert!(rig.workspace.charts[0].scale_inverted);
    assert!(!rig.workspace.charts[1].scale_inverted);
    assert_eq!(
        rig.workspace.charts[0].scale_mode,
        PriceScaleMode::Logarithmic
    );
    assert!(rig.workspace.charts[0].persisted().scale_inverted);
    rig.workspace.set_scale_inverted(id, false);
    assert!(!rig.workspace.charts[0].persisted().scale_inverted);
}

#[test]
fn removing_the_focused_chart_turns_to_the_one_beside_it() {
    // Columns: BTC over SOL, and ETH.
    let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT", "SOLUSDT"]);
    rig.workspace.focus_chart(rig.ids[2]);
    rig.workspace.remove_chart(rig.ids[2]);

    assert_eq!(rig.workspace.focused, Some(rig.ids[0]));
}

#[test]
fn only_a_chart_with_company_has_a_cross_to_remove_it() {
    let alone = rig(&["BTCUSDT"]);
    assert!(!alone.labels.contains_key("Remove Chart"));

    let mut beside = rig(&["BTCUSDT", "ETHUSDT"]);
    let cross = beside.label_at("Remove Chart");
    // It comes up under the pointer.
    beside.frame(vec![Event::PointerMoved(cross)]);
    beside.settle();
    beside.press(cross);
    beside.release(cross);
    assert!(beside.workspace.removing_chart.is_some());
}

#[test]
fn a_chart_is_carried_to_another_place_by_the_dots_in_its_corner() {
    let mut rig = rig(&["BTCUSDT", "ETHUSDT"]);
    let (carried, other) = (rig.ids[0], rig.ids[1]);
    // The star, the dots and the cross are the header's rightmost control.
    let corner = rig
        .card(0)
        .header_control_rects()
        .into_iter()
        .max_by(|a, b| a.right().total_cmp(&b.right()))
        .expect("the header was drawn");
    let dots = corner.left_center() + vec2(30.0, 0.0);
    // The lower half of the chart beside it: under that one.
    let under = rig.at(1, (0.5, 0.9));
    rig.drag(dots, under);

    let columns: Vec<_> = rig
        .workspace
        .columns
        .iter()
        .map(|column| column.chart_ids().to_vec())
        .collect();
    assert_eq!(columns, [vec![other, carried]]);
}

#[test]
fn the_toolbar_templates_menu_saves_applies_and_goes_back_to_the_built_in_look() {
    let mut rig = rig(&["BTCUSDT"]);
    let chart = rig.workspace.charts[0].id;
    let last = rig.workspace.charts[0].candles.last().expect("a candle");
    let anchor = |bars_back: i64, offset: f64| crate::model::Anchor {
        time_ms: last.open_time - bars_back * 3_600_000,
        price: last.close + offset,
    };
    let anchors = [anchor(30, -4.0), anchor(10, 4.0)];
    let built_in = Tool::Rectangle.default_style();
    let mut wide = built_in;
    wide.stroke.width = 8.0;
    let mut drawing =
        crate::model::Drawing::build(Tool::Rectangle, 1, &anchors, wide).expect("a rectangle");
    drawing.set_text("Demand");
    rig.workspace.charts[0].drawings.shown_mut().push(drawing);
    rig.workspace.select_drawings(chart, vec![1]);
    rig.settle();

    let click = |rig: &mut Rig, label: &str| {
        let at = rig.label_at(label);
        rig.press(at);
        rig.release(at);
        rig.settle();
    };
    let style = |rig: &Rig| {
        *rig.workspace.charts[0].drawings[0]
            .style()
            .expect("a style")
    };

    click(&mut rig, "Templates");
    click(&mut rig, "Save as template…");
    click(&mut rig, "Save");
    let saved = rig.workspace.drawing_templates().book().saved().to_vec();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "My rectangle");
    assert_eq!(saved[0].style, wide);
    assert_eq!(saved[0].text.as_deref(), Some("Demand"));

    // The look last given to a rectangle is what the next one starts with, so going back to the
    // default must not mean going back to that.
    let shown: Vec<_> = rig.workspace.charts[0].drawings.iter().cloned().collect();
    rig.workspace.remember_restyle(&shown);
    click(&mut rig, "Templates");
    click(&mut rig, "Reset to the default style");
    assert_eq!(style(&rig), built_in);
    assert_eq!(rig.workspace.charts[0].drawings[0].text(), "Demand");

    click(&mut rig, "Templates");
    click(&mut rig, "My rectangle");
    assert_eq!(style(&rig), wide);
}
