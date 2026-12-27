use super::*;
use crate::workspace::test_support::empty_workspace;
use degenview_market_core::DataSource;
use degenview_pine::compiler::program::InputValue;

const ASKS: &str = "//@version=6
indicator(\"Range\", overlay = true)
from = input.time(0, \"From\", confirm = true)
level = input.price(0, \"Level\", confirm = true)
plot(close)";

const ASKS_MORE: &str = "//@version=6
indicator(\"More\")
from = input.time(0, \"From\", confirm = true)
len = input.int(14, \"Length\", confirm = true)
plot(close)";

fn workspace() -> (ChartWorkspace, u64, egui::Context) {
    let ctx = egui::Context::default();
    let mut workspace = empty_workspace(11);
    let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
    let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
    (workspace, chart, ctx)
}

fn add(workspace: &mut ChartWorkspace, chart: u64, source: &str) -> u64 {
    match workspace.add_script(chart, NewScript::new(None, "Script", source)) {
        AddOutcome::AwaitingInputs(id) => id,
        other => panic!("{other:?}"),
    }
}

/// A click on the chart, as the card reports it.
fn pick(workspace: &mut ChartWorkspace, time_ms: i64, price: f64) {
    let session = workspace.script_setups.queue.front_mut().expect("a setup");
    session.setup.pick(time_ms, price);
    workspace.finish_setups();
}

fn scripts(workspace: &ChartWorkspace) -> &[PineInstance] {
    workspace.charts[0].chart.pine_instances()
}

#[test]
fn a_script_that_asks_goes_on_the_chart_only_when_everything_is_given() {
    let (mut workspace, chart, ctx) = workspace();
    let steps = workspace.history.steps();
    let id = add(&mut workspace, chart, ASKS);
    assert!(scripts(&workspace).is_empty());
    assert!(
        workspace.persisted().charts[0].pine_instances.is_empty(),
        "a waiting script is never saved"
    );
    assert_eq!(workspace.script_setups.asking_chart(), Some(chart));
    let view = workspace.script_setups.view(chart);
    assert_eq!(view.pending[0].name, "Script");
    let prompt = view.pick.unwrap().prompt.unwrap();
    assert_eq!(prompt, "Set the “From” time for “Range”");

    pick(&mut workspace, 5_000, 1.0);
    assert!(scripts(&workspace).is_empty(), "one point to go");
    pick(&mut workspace, 6_000, 42.5);

    let applied = &scripts(&workspace)[0];
    assert_eq!(applied.id, id);
    assert_eq!(applied.input_values()["from"], InputValue::Int(5_000));
    assert_eq!(applied.input_values()["level"], InputValue::Float(42.5));
    assert_eq!(workspace.history.steps(), steps + 1, "one step in all");
    assert_eq!(workspace.script_setups.asking_chart(), None);
    workspace.undo(&ctx);
    assert!(scripts(&workspace).is_empty());
}

#[test]
fn giving_up_leaves_no_trace() {
    let (mut workspace, chart, _) = workspace();
    let steps = workspace.history.steps();
    add(&mut workspace, chart, ASKS);
    pick(&mut workspace, 5_000, 1.0);
    assert!(workspace.cancel_setup());
    assert!(scripts(&workspace).is_empty());
    assert_eq!(workspace.history.steps(), steps);
    assert!(!workspace.cancel_setup());
}

#[test]
fn other_confirm_inputs_wait_for_the_dialog() {
    let (mut workspace, chart, _) = workspace();
    add(&mut workspace, chart, ASKS_MORE);
    pick(&mut workspace, 5_000, 1.0);
    assert!(workspace.script_setups.dialog_open());
    assert!(scripts(&workspace).is_empty());
    workspace
        .script_setups
        .queue
        .front_mut()
        .unwrap()
        .setup
        .confirm();
    workspace.finish_setups();
    assert_eq!(scripts(&workspace).len(), 1);
}

#[test]
fn a_script_with_nothing_to_confirm_is_added_at_once() {
    let (mut workspace, chart, _) = workspace();
    let plain = "//@version=6\nindicator(\"P\")\nt = input.time(0, \"T\")\nplot(close)";
    for source in [plain, "not a script"] {
        assert!(matches!(
            workspace.add_script(chart, NewScript::new(None, "P", source)),
            AddOutcome::Added(_)
        ));
    }
}

#[test]
fn an_agents_add_asks_nothing() {
    let (mut workspace, chart, _) = workspace();
    assert!(
        workspace
            .insert_script(chart, NewScript::new(None, "Script", ASKS))
            .is_some()
    );
    assert_eq!(scripts(&workspace).len(), 1);
    assert_eq!(workspace.script_setups.asking_chart(), None);
}

#[test]
fn waiting_scripts_keep_their_ids_apart_from_the_ones_added_meanwhile() {
    let (mut workspace, chart, _) = workspace();
    let waiting = add(&mut workspace, chart, ASKS);
    let direct = workspace
        .insert_script(chart, NewScript::new(None, "P", "plot(close)"))
        .unwrap();
    assert_ne!(waiting, direct);
    let second = add(&mut workspace, chart, ASKS);
    assert!(second != waiting && second != direct);
    // The first asked is the first answered.
    assert_eq!(workspace.script_setups.view(chart).pending.len(), 2);
    pick(&mut workspace, 1, 1.0);
    pick(&mut workspace, 2, 2.0);
    assert!(scripts(&workspace).iter().any(|s| s.id == waiting));
    assert!(!scripts(&workspace).iter().any(|s| s.id == second));
    assert!(workspace.cancel_pending_script(chart, second));
    assert_eq!(workspace.script_setups.asking_chart(), None);
}

#[test]
fn reset_points_changes_the_script_once_and_giving_up_keeps_it() {
    let (mut workspace, chart, _) = workspace();
    let id = workspace
        .insert_script(chart, NewScript::new(None, "Script", ASKS))
        .unwrap();
    let steps = workspace.history.steps();
    workspace.reset_points(chart, id);
    workspace.reset_points(chart, id);
    assert_eq!(workspace.script_setups.queue.len(), 1);
    pick(&mut workspace, 5_000, 1.0);
    assert!(
        scripts(&workspace)[0].inputs.is_empty(),
        "not until the end"
    );
    assert!(workspace.cancel_setup());
    assert!(scripts(&workspace)[0].inputs.is_empty());
    assert_eq!(workspace.history.steps(), steps);

    workspace.reset_points(chart, id);
    pick(&mut workspace, 5_000, 1.0);
    pick(&mut workspace, 6_000, 2.0);
    assert_eq!(
        scripts(&workspace)[0].input_values()["level"],
        InputValue::Float(2.0)
    );
    assert_eq!(workspace.history.steps(), steps + 1);
}

/// "Reset points" is asked at once, though a script on another chart still waits for its clicks.
#[test]
fn a_reset_goes_ahead_of_a_script_waiting_on_another_chart() {
    let (mut workspace, first, ctx) = workspace();
    let second = workspace
        .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
        .chart_id;
    let applied = workspace
        .insert_script(second, NewScript::new(None, "Script", ASKS))
        .unwrap();
    add(&mut workspace, first, ASKS);
    workspace.reset_points(second, applied);
    assert!(workspace.script_setups.view(second).pick.is_some());
    assert!(workspace.script_setups.view(first).pick.is_none());
    pick(&mut workspace, 5_000, 1.0);
    pick(&mut workspace, 6_000, 2.0);
    assert!(
        workspace.script_setups.view(first).pick.is_some(),
        "the waiting script is asked again"
    );
}

/// Esc that lets go of a pane's divider is spent on that: the script being added stays.
#[test]
fn escape_during_a_divider_drag_keeps_the_waiting_script() {
    use crate::host::paper::PaperHost;
    use crate::host::portfolio::PortfolioHost;
    use crate::ui::render_tests::Screen;
    use eframe::egui::{CursorIcon, Event, Key, Modifiers, PointerButton, Pos2, vec2};
    use std::sync::{Arc, Mutex};

    let (mut workspace, chart, _) = workspace();
    let mut screen = Screen::new(vec2(900.0, 700.0));
    let store: crate::store::SharedStore = Arc::new(Mutex::new(
        crate::store::Store::open_in_memory().expect("store"),
    ));
    let paper = Arc::new(Mutex::new(PaperHost::load(store.clone())));
    let portfolio = Arc::new(Mutex::new(PortfolioHost::load(store)));
    workspace.charts[0].inbox = None;
    workspace.charts[0].candles = (0..100)
        .map(|index| degenview_market_core::Kline {
            open_time: index * 3_600_000,
            close_time: (index + 1) * 3_600_000 - 1,
            open: 10.0,
            high: 11.0,
            low: 9.0,
            close: 10.5,
            volume: 1.0,
        })
        .collect();
    workspace.charts[0].loading = false;
    add(&mut workspace, chart, ASKS_MORE);
    let mut frame = |workspace: &mut ChartWorkspace, events: Vec<Event>| {
        screen
            .run(events, |ui| {
                workspace.ui(ui, &paper, &portfolio);
            })
            .platform_output
            .cursor_icon
    };
    for _ in 0..4 {
        workspace.charts[0].inbox = None;
        frame(&mut workspace, Vec::new());
    }
    // The divider is where the pointer turns into its up-and-down arrows.
    let at = (100..690)
        .map(|y| Pos2::new(300.0, y as f32))
        .find(|&at| {
            frame(&mut workspace, vec![Event::PointerMoved(at)]);
            frame(&mut workspace, Vec::new()) == CursorIcon::ResizeVertical
        })
        .expect("a divider");
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(&mut workspace, vec![Event::PointerMoved(at)]);
    frame(&mut workspace, vec![button(true)]);
    frame(
        &mut workspace,
        vec![Event::PointerMoved(at - vec2(0.0, 40.0))],
    );
    frame(
        &mut workspace,
        vec![Event::PointerMoved(at - vec2(0.0, 60.0))],
    );
    assert!(workspace.charts[0].chart.dragging_pane(), "on the divider");
    frame(
        &mut workspace,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(workspace.script_setups.queue.len(), 1);
}

#[test]
fn a_setup_goes_with_its_chart_and_starts_over_on_another_market() {
    let (mut workspace, chart, ctx) = workspace();
    let id = workspace
        .insert_script(chart, NewScript::new(None, "Script", ASKS))
        .unwrap();
    add(&mut workspace, chart, ASKS);
    pick(&mut workspace, 5_000, 1.0);
    workspace.charts[0].symbol = "ETHUSDT".into();
    workspace.reconcile_setups();
    assert!(
        workspace
            .script_setups
            .view(chart)
            .pick
            .unwrap()
            .picked
            .is_empty()
    );
    workspace.cancel_setup();

    workspace.reset_points(chart, id);
    workspace.charts[0].symbol = "SOLUSDT".into();
    workspace.reconcile_setups();
    assert_eq!(workspace.script_setups.asking_chart(), None);

    add(&mut workspace, chart, ASKS);
    workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "XRPUSDT"), &ctx);
    workspace.remove_chart(chart);
    assert!(workspace.script_setups.queue.is_empty());
}

/// One frame of `ctx` that draws `ui`.
fn frame(ctx: &egui::Context, mut ui: impl FnMut(&egui::Context)) {
    let mut output = ctx.run_ui(Default::default(), |root| ui(root.ctx()));
    output.textures_delta.clear();
}

#[test]
fn esc_gives_up_the_setup_only_after_what_lies_on_top() {
    let (mut workspace, chart, ctx) = workspace();
    add(&mut workspace, chart, ASKS);
    let asking = |workspace: &ChartWorkspace| workspace.script_setups.asking_chart();

    // Any sheet or dialog.
    frame(&ctx, |ctx| {
        crate::ui::kit::sheet::show(ctx, egui::Id::unique("some sheet"), 200.0, |_| {});
    });
    workspace.escape_over_charts(&ctx);
    assert_eq!(asking(&workspace), Some(chart));

    // Any popover.
    frame(&ctx, |_| {});
    frame(&ctx, |ctx| {
        let anchor = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(10.0));
        let id = egui::Id::unique("some popover");
        crate::ui::kit::popover::show(ctx, id, anchor, 200.0, 8, false, |_| {});
    });
    workspace.escape_over_charts(&ctx);
    assert_eq!(asking(&workspace), Some(chart));

    // Once nothing lies on the chart.
    frame(&ctx, |_| {});
    frame(&ctx, |_| {});
    workspace.escape_over_charts(&ctx);
    assert_eq!(asking(&workspace), None);
}

#[test]
fn reset_points_brings_the_scripts_pane_back_on_screen() {
    const PANE: &str = "//@version=6
indicator(\"Level\")
level = input.price(30, \"Level\")
plot(close)";
    let (mut workspace, chart, _) = workspace();
    let id = workspace
        .insert_script(chart, NewScript::new(None, "Level", PANE))
        .expect("a market chart");
    workspace.toggle_script(chart, id);
    let mut folded = scripts(&workspace).to_vec();
    folded[0].pane.collapsed = true;
    workspace.charts[0].chart.set_pine_instances(folded);
    let steps = workspace.history.steps();

    workspace.reset_points(chart, id);
    assert!(scripts(&workspace)[0].visible);
    assert!(!scripts(&workspace)[0].pane.collapsed);
    assert_eq!(
        workspace.history.steps(),
        steps + 1,
        "showing it is undoable"
    );
    assert_eq!(
        workspace.script_setups.view(chart).pick.unwrap().pane,
        Some(id)
    );
}

#[test]
fn a_scripts_settings_popover_opens_as_dense_as_it_was_left() {
    let (mut workspace, chart, _ctx) = workspace();
    let source = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\")\nplot(close)";
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    let id = scripts(&workspace)[0].id;
    let anchor = egui::Rect::from_min_size(egui::Pos2::new(100.0, 60.0), egui::vec2(40.0, 20.0));
    workspace.toggle_script_popover(chart, id, anchor);
    assert!(!workspace.script_popover.as_ref().unwrap().is_compact());
    workspace.toggle_script_popover(chart, id, anchor);

    workspace
        .store
        .lock()
        .unwrap()
        .set_script_inputs_compact(true)
        .unwrap();
    workspace.toggle_script_popover(chart, id, anchor);
    assert!(workspace.script_popover.as_ref().unwrap().is_compact());
}

#[test]
fn a_scripts_settings_open_with_auto_apply_as_it_was_left_and_a_docked_panel_follows_the_script() {
    let (mut workspace, chart, _ctx) = workspace();
    let source = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\")\nplot(close)";
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    let (first, second) = (scripts(&workspace)[0].id, scripts(&workspace)[1].id);
    let anchor = egui::Rect::from_min_size(egui::Pos2::new(100.0, 60.0), egui::vec2(40.0, 20.0));
    workspace.toggle_script_popover(chart, first, anchor);
    assert!(!workspace.script_popover.as_ref().unwrap().is_auto_apply());
    assert!(!workspace.script_popover.as_ref().unwrap().is_docked());

    workspace
        .store
        .lock()
        .unwrap()
        .set_script_inputs_auto_apply(true)
        .unwrap();
    workspace.script_popover.as_mut().unwrap().set_docked(true);
    // Another script's chip: the docked panel moves on to it, still docked.
    workspace.toggle_script_popover(chart, second, anchor);
    let popover = workspace.script_popover.as_ref().unwrap();
    assert!(popover.is_for(chart, second) && popover.is_docked());
    assert!(popover.is_auto_apply());
}

#[test]
fn with_auto_apply_an_edit_reaches_the_script_once_and_the_popover_stays_open() {
    let (mut workspace, chart, ctx) = workspace();
    let source = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\")\nplot(close)";
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    let id = scripts(&workspace)[0].id;
    let anchor = egui::Rect::from_min_size(egui::Pos2::new(100.0, 60.0), egui::vec2(40.0, 20.0));
    workspace.toggle_script_popover(chart, id, anchor);
    let len = |workspace: &ChartWorkspace| scripts(workspace)[0].input_values().get("len").cloned();

    // Off: the edit waits for Apply.
    let popover = workspace.script_popover.as_mut().unwrap();
    popover.edit_for_test("len", InputValue::Int(30));
    frame(&ctx, |ctx| workspace.show_script_popover(ctx));
    assert_ne!(len(&workspace), Some(InputValue::Int(30)));

    workspace
        .script_popover
        .as_mut()
        .unwrap()
        .set_auto_apply(true);
    let steps = workspace.history.steps();
    frame(&ctx, |ctx| workspace.show_script_popover(ctx));
    assert_eq!(len(&workspace), Some(InputValue::Int(30)));
    assert!(workspace.script_popover.is_some(), "it stays open");
    assert_eq!(workspace.history.steps(), steps + 1);
    // The next frame has nothing left to send.
    frame(&ctx, |ctx| workspace.show_script_popover(ctx));
    assert_eq!(workspace.history.steps(), steps + 1);
}

#[test]
fn a_docked_panel_outlasts_what_puts_a_popover_away() {
    let (mut workspace, chart, _ctx) = workspace();
    let source = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\")\nplot(close)";
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    let id = scripts(&workspace)[0].id;
    let anchor = egui::Rect::from_min_size(egui::Pos2::new(100.0, 60.0), egui::vec2(40.0, 20.0));
    let other = crate::model::IndicatorKey::BuiltIn(crate::model::BuiltIn::Ema);

    // On its chip, selecting something else (or the sheet closing) puts it away.
    workspace.toggle_script_popover(chart, id, anchor);
    workspace.select_indicator(chart, other);
    assert!(workspace.script_popover.is_none());

    // Docked, it stays until its own close button.
    workspace.toggle_script_popover(chart, id, anchor);
    workspace.script_popover.as_mut().unwrap().set_docked(true);
    workspace.select_indicator(chart, other);
    workspace.dismiss_script_popover();
    assert!(workspace.script_popover.as_ref().unwrap().is_docked());
}

#[test]
fn the_confirm_sheet_shuts_a_scripts_settings_popover() {
    let (mut workspace, chart, ctx) = workspace();
    let source = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\")\nplot(close)";
    workspace.add_script(chart, NewScript::new(None, "Len", source));
    let id = scripts(&workspace)[0].id;
    let anchor = egui::Rect::from_min_size(egui::Pos2::new(100.0, 60.0), egui::vec2(40.0, 20.0));
    workspace.toggle_script_popover(chart, id, anchor);
    assert!(workspace.script_popover.is_some());

    let asks = "//@version=6\nindicator(\"Len\")\nlen = input.int(14, \"Length\", confirm = true)\nplot(close)";
    add(&mut workspace, chart, asks);
    frame(&ctx, |ctx| {
        workspace.show_script_popover(ctx);
        workspace.show_setup_dialog(ctx);
    });
    assert!(workspace.script_popover.is_none());
}

#[test]
fn reset_points_from_a_chip_or_a_list_menu_asks_again() {
    let (mut workspace, chart, _ctx) = workspace();
    let id = add(&mut workspace, chart, ASKS);
    pick(&mut workspace, 5_000, 1.0);
    pick(&mut workspace, 6_000, 2.0);
    assert_eq!(workspace.script_setups.asking_chart(), None);

    workspace.reset_points(chart, id);
    assert_eq!(workspace.script_setups.asking_chart(), Some(chart));
}
