use super::super::canvas_tests::{Drawn, Harness, value_tags};
use super::super::*;
use super::{PendingScript, PickView, SetupEvent, SetupView};
use crate::model::chart::canvas::ChartCanvas;
use crate::model::chart::kind::LineDash;
use crate::service::work_queue::wait_until;
use degenview_pine::inputs::points::PointAxes;

fn asking(pane: Option<u64>) -> SetupView {
    SetupView {
        press_spent: false,
        pending: Vec::new(),
        pick: Some(PickView {
            script: 7,
            axes: PointAxes::Both {
                time: "t".into(),
                price: "p".into(),
            },
            pane,
            picked: Vec::new(),
            prompt: Some("Pick".into()),
        }),
    }
}

fn picking() -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_setup_view(asking(None));
    harness.draw();
    harness
}

/// Draws until there are `count` panes and `script` has run. A pane is there before its script has
/// run, and `pine_busy` answers only for a slow run, so neither says the run is over.
fn wait_for_panes(harness: &mut Harness, count: usize, script: u64) {
    wait_until("the script's pane never ran", || {
        harness.draw();
        harness.card.panes.ids.len() == count && harness.card.pine_status(script).is_some()
    });
}

/// A chart asking `axes` of a separate-pane script still waiting for its inputs.
fn waiting_on_a_pane(axes: PointAxes) -> (Harness, Rect) {
    let mut harness = Harness::new(ChartCanvas::default());
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some(CROSSHAIR);
    canvas.crosshair.dash = LineDash::Solid;
    let mut view = asking(None);
    view.pick.as_mut().expect("a pick").axes = axes;
    view.pending.push(PendingScript {
        id: 7,
        name: "Waiting".into(),
        overlay: false,
    });
    harness.card.set_setup_view(view);
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    (harness, plot)
}

const CROSSHAIR: [u8; 4] = [255, 128, 0, 200];

/// A point in the pane under `plot`, past its time axis.
fn in_the_pane(plot: Rect) -> Pos2 {
    Pos2::new(plot.center().x, plot.bottom() + 60.0)
}

/// Hovers `at` and hands the chart the crosshair it reported, as the workspace does.
fn hover(harness: &mut Harness, at: Pos2) -> (Drawn, ChartPointer) {
    harness.pointer = Some(at);
    let (_, pointer) = harness.draw();
    harness.crosshair = pointer.hover_x_fraction.map(|x_fraction| CrosshairInfo {
        frozen: false,
        owner_id: 1,
        x_fraction,
        time: pointer.hover_time,
        level: pointer.hover_level,
    });
    harness.draw()
}

/// The crosshair's vertical and horizontal segments, each as (start, end).
fn crosshair_lines(drawn: &Drawn) -> (Vec<[Pos2; 2]>, Vec<[Pos2; 2]>) {
    let [r, g, b, a] = CROSSHAIR;
    let colour = Color32::from_rgba_unmultiplied(r, g, b, a);
    drawn
        .segments
        .iter()
        .filter(|(_, stroke)| stroke.color == colour)
        .map(|(points, _)| *points)
        .partition(|points| points[0].x == points[1].x)
}

#[test]
fn a_pane_with_nothing_to_scale_gives_the_crosshair_its_column_but_no_level() {
    let (mut harness, plot) = waiting_on_a_pane(PointAxes::Time("t".into()));
    harness.pointer = Some(in_the_pane(plot));
    let (_, pointer) = harness.draw();
    assert!(pointer.hover_x_fraction.is_some());
    assert!(pointer.hover_time.is_some());
    assert_eq!(pointer.hover_level, None);
    assert_eq!(pointer.hover_anchor, None);
}

#[test]
fn over_the_empty_pane_the_column_runs_through_both() {
    for axes in [PointAxes::Time("t".into()), PointAxes::Price("p".into())] {
        let (mut harness, plot) = waiting_on_a_pane(axes.clone());
        let (drawn, _) = hover(&mut harness, in_the_pane(plot));
        let (vertical, horizontal) = crosshair_lines(&drawn);
        assert_eq!(vertical.len(), 2, "{axes:?}: plot and pane");
        assert!(horizontal.is_empty(), "{axes:?}: no level in an empty pane");
    }
}

#[test]
fn on_the_plot_a_price_pick_drops_only_the_plots_own_vertical_line() {
    let (mut harness, plot) = waiting_on_a_pane(PointAxes::Price("p".into()));
    let (drawn, _) = hover(&mut harness, plot.center());
    let (vertical, horizontal) = crosshair_lines(&drawn);
    assert_eq!(horizontal.len(), 1);
    assert_eq!(vertical.len(), 1, "{vertical:?}");
    assert!(vertical[0][0].y.min(vertical[0][1].y) > plot.bottom());
}

#[test]
fn the_pointer_is_a_hand_wherever_the_chart_is_asking() {
    let (mut harness, plot) = waiting_on_a_pane(PointAxes::Time("t".into()));
    for at in [plot.center(), in_the_pane(plot)] {
        harness.pointer = Some(at);
        harness.draw();
        assert_eq!(harness.cursor, egui::CursorIcon::PointingHand, "{at:?}");
    }
}

/// Where the line saying to click the price chart is drawn.
fn hints(drawn: &Drawn) -> Vec<Pos2> {
    drawn
        .texts
        .iter()
        .filter(|(_, text, _)| text == "Click the price chart above")
        .map(|(at, ..)| *at)
        .collect()
}

#[test]
fn the_empty_pane_says_to_click_the_price_chart() {
    let (mut harness, plot) = waiting_on_a_pane(PointAxes::Price("p".into()));
    let (drawn, _) = harness.draw();
    let [at] = hints(&drawn)[..] else {
        panic!("{:?}", hints(&drawn));
    };
    assert!(
        at.y > plot.bottom() && at.y < harness.size.y - 40.0,
        "{at:?}"
    );
}

#[test]
fn only_the_pane_of_the_script_being_asked_says_it() {
    let (mut harness, plot) = waiting_on_a_pane(PointAxes::Price("p".into()));
    let mut view = harness.card.setup.clone();
    view.pending.push(PendingScript {
        id: 8,
        name: "Next in line".into(),
        overlay: false,
    });
    harness.card.set_setup_view(view);
    let (drawn, _) = harness.draw();
    assert_eq!(harness.card.pane_count(), 2);
    assert_eq!(hints(&drawn).len(), 1, "{plot:?}");
}

#[test]
fn a_script_drawn_over_the_price_chart_says_nothing_more() {
    let mut harness = picking();
    let (drawn, _) = harness.draw();
    assert!(hints(&drawn).is_empty());
}

/// A press and release at `at`.
fn click(harness: &mut Harness, at: Pos2) {
    harness.pointer = Some(at);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.button = Some(false);
    harness.frame();
}

fn picked(harness: &mut Harness) -> Vec<(i64, f64)> {
    harness
        .card
        .take_setup_events()
        .into_iter()
        .filter_map(|event| match event {
            SetupEvent::Picked { time_ms, price } => Some((time_ms, price)),
            SetupEvent::PromptClosed => None,
        })
        .collect()
}

#[test]
fn a_click_gives_the_bars_open_time_and_the_price_under_it() {
    let mut harness = picking();
    let probe = harness.card.probe.expect("a plot");
    let at = probe.plot.center();
    click(&mut harness, at);
    let events = picked(&mut harness);
    let [(time_ms, price)] = events[..] else {
        panic!("{events:?}");
    };
    assert!(
        harness
            .candles
            .iter()
            .any(|candle| candle.open_time == time_ms),
        "a bar's open: {time_ms}"
    );
    let fraction = f64::from((probe.plot.bottom() - at.y) / probe.plot.height());
    let guess = probe.minimum + fraction * (probe.maximum - probe.minimum);
    assert!(
        (price - guess).abs() < (probe.maximum - probe.minimum) * 0.1,
        "{price} against {guess}"
    );
}

#[test]
fn a_click_past_the_newest_bar_gives_a_time_still_to_come() {
    let mut harness = Harness::new(ChartCanvas::default());
    let mut canvas = ChartCanvas::default();
    canvas.margins.right = 20;
    harness.card.appearance_mut().canvas = canvas;
    harness.card.set_setup_view(asking(None));
    harness.draw();
    let probe = harness.card.probe.expect("a plot");
    click(
        &mut harness,
        Pos2::new(probe.plot.right() - probe.slot_width, probe.plot.center().y),
    );
    let newest = harness.candles.last().expect("candles").open_time;
    let events = picked(&mut harness);
    let [(time_ms, _)] = events[..] else {
        panic!("{events:?}");
    };
    assert!(time_ms > newest);
    assert_eq!((time_ms - newest) % 3_600_000, 0, "on the hourly grid");
}

#[test]
fn a_drag_pans_and_picks_nothing() {
    let mut harness = picking();
    let before = harness.card.probe.expect("a plot");
    let from = before.plot.center();
    harness.pointer = Some(from);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    for step in 1..=5 {
        harness.pointer = Some(from + Vec2::new(30.0 * step as f32, 0.0));
        harness.frame();
    }
    harness.button = Some(false);
    harness.frame();
    harness.frame();
    assert!(picked(&mut harness).is_empty());
    let after = harness.card.probe.expect("a plot");
    assert!(after.start < before.start, "the chart moved");
}

#[test]
fn nothing_is_picked_while_no_point_is_asked() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.draw();
    let at = harness.card.probe.expect("a plot").plot.center();
    click(&mut harness, at);
    assert!(picked(&mut harness).is_empty());
}

#[test]
fn a_waiting_pane_script_has_an_empty_pane_that_takes_no_clicks() {
    let mut harness = Harness::new(ChartCanvas::default());
    let mut view = asking(None);
    view.pending.push(PendingScript {
        id: 7,
        name: "Waiting".into(),
        overlay: false,
    });
    harness.card.set_setup_view(view);
    harness.draw();
    assert_eq!(harness.card.pane_count(), 1);
    let plot = harness.card.probe.expect("a plot").plot;
    click(
        &mut harness,
        Pos2::new(plot.center().x, plot.bottom() + 40.0),
    );
    assert!(picked(&mut harness).is_empty());
    click(&mut harness, plot.center());
    assert_eq!(picked(&mut harness).len(), 1);
}

/// A chart with a script whose one time input stands twenty bars before the newest.
fn marked() -> (Harness, Pos2, f32) {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"M\", overlay = true)\n\
        from = input.time(0, \"From\")\nplot(close)";
    let id = harness.card.add_pine_instance(None, "M", source);
    let at = harness.candles[harness.candles.len() - 20].open_time;
    harness.card.set_pine_instance_inputs(
        id,
        &std::collections::HashMap::from([(
            "from".to_owned(),
            degenview_pine::compiler::program::InputValue::Int(at),
        )]),
    );
    harness.card.set_marked_script(Some(id));
    harness.draw();
    let probe = harness.card.probe.expect("a plot");
    let slot = (harness.candles.len() - 20 - probe.start) as f32;
    let x = probe.plot.left() + probe.slot_width * (slot + 0.5 + probe.lead);
    (
        harness,
        Pos2::new(x, probe.plot.center().y),
        probe.slot_width,
    )
}

fn drag(harness: &mut Harness, from: Pos2, by: Vec2) {
    harness.pointer = Some(from);
    harness.frame();
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    for step in 1..=4 {
        harness.pointer = Some(from + by * (step as f32 / 4.0));
        harness.frame();
    }
    harness.button = Some(false);
    harness.frame();
}

#[test]
fn dragging_a_marked_line_moves_its_time_and_never_pans() {
    let (mut harness, line, slot) = marked();
    let before = harness.card.probe.expect("a plot").start;
    drag(&mut harness, line, Vec2::new(-5.0 * slot, 0.0));
    let moves = harness.card.take_point_moves();
    let [moved] = moves[..] else {
        panic!("{moves:?}");
    };
    assert_eq!(moved.index, 0);
    assert_eq!(
        moved.time_ms,
        harness.candles[harness.candles.len() - 25].open_time
    );
    harness.draw();
    assert_eq!(harness.card.probe.expect("a plot").start, before);
}

#[test]
fn an_unmarked_scripts_line_is_not_there_to_drag() {
    let (mut harness, line, slot) = marked();
    harness.card.set_marked_script(None);
    harness.draw();
    let before = harness.card.probe.expect("a plot").start;
    drag(&mut harness, line, Vec2::new(8.0 * slot.max(4.0), 0.0));
    harness.draw();
    assert!(harness.card.take_point_moves().is_empty());
    assert_ne!(
        harness.card.probe.expect("a plot").start,
        before,
        "it panned"
    );
}

#[test]
fn a_pane_that_is_not_on_screen_takes_no_click_on_another_scale() {
    // Asked on the pane of a script that is hidden: nothing draws it.
    let mut harness = Harness::new(ChartCanvas::default());
    harness.card.set_setup_view(asking(Some(7)));
    harness.draw();
    let at = harness.card.probe.expect("a plot").plot.center();
    click(&mut harness, at);
    assert_eq!(picked(&mut harness), []);
    let (drawn, _) = harness.draw();
    assert!(
        drawn.texts.iter().any(|(_, text, _)| text == "Pick"),
        "the prompt stays"
    );
}

#[test]
fn a_pane_squeezed_beside_a_maximized_one_takes_no_click() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Osc\")\nplot(volume)";
    let asked = harness.card.add_pine_instance(None, "Asked", source);
    let other = harness.card.add_pine_instance(None, "Other", source);
    harness.card.set_setup_view(asking(Some(asked)));
    // Both panes are there once their scripts have run.
    wait_for_panes(&mut harness, 2, other);
    harness.pane_button(other, crate::ui::chart::buttons::PaneAction::ToggleMaximize);
    harness.draw();
    assert_eq!(harness.card.panes.maximized, Some(other));
    let width = harness.card.probe.expect("a plot").plot.center().x;
    for y in (0..harness.size.y as i32).step_by(4) {
        click(&mut harness, Pos2::new(width, y as f32));
        assert_eq!(picked(&mut harness), [], "at {y}");
    }
}

#[test]
fn a_drag_ends_though_the_point_has_left_the_plot_under_it() {
    let (mut harness, line, slot) = marked();
    harness.pointer = Some(line);
    harness.frame();
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(line + Vec2::new(-3.0 * slot, 0.0));
    harness.frame();
    // New bars carry the place the drag began at far off the left of the plot.
    let last = harness.candles.last().expect("candles").clone();
    let span = last.close_time - last.open_time + 1;
    harness.candles.extend((1..=600).map(|bar| Kline {
        open_time: last.open_time + bar * span,
        close_time: last.close_time + bar * span,
        ..last.clone()
    }));
    harness.frame();
    harness.button = Some(false);
    harness.frame();
    assert_eq!(harness.card.take_point_moves().len(), 1);
    harness.frame();
    assert!(!harness.card.marker_claims_drag());
}

#[test]
fn only_the_primary_button_drags_a_marked_line() {
    let (mut harness, line, slot) = marked();
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        harness.held_button = button;
        drag(&mut harness, line, Vec2::new(-5.0 * slot, 0.0));
        assert_eq!(harness.card.take_point_moves(), [], "{button:?}");
    }
}

#[test]
fn a_click_on_a_marked_line_moves_nothing_and_is_not_the_charts() {
    let (mut harness, line, _) = marked();
    for at in [line, line + Vec2::new(3.0, 0.0)] {
        harness.pointer = Some(at);
        harness.frame();
        harness.frame();
        harness.button = Some(true);
        harness.frame();
        harness.button = Some(false);
        let (_, pointer) = harness.frame();
        assert_eq!(harness.card.take_point_moves(), [], "{at:?}");
        assert!(!pointer.clicked, "a click that would deselect the script");
        harness.draw();
    }
}

#[test]
fn a_right_click_on_a_marked_line_opens_the_charts_menu() {
    let (mut harness, line, _) = marked();
    harness.held_button = egui::PointerButton::Secondary;
    harness.pointer = Some(line);
    harness.frame();
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.button = Some(false);
    let (_, pointer) = harness.frame();
    assert!(pointer.context.is_some());
}

#[test]
fn the_pointer_over_a_marked_line_says_which_way_it_slides() {
    let (mut harness, line, _) = marked();
    harness.pointer = Some(line);
    harness.draw();
    assert_eq!(harness.cursor, egui::CursorIcon::ResizeHorizontal);
}

#[test]
fn a_folded_pane_shows_no_points_to_drag() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Osc\")\n\
        level = input.price(50, \"Level\")\nplot(close)";
    let id = harness.card.add_pine_instance(None, "Osc", source);
    harness.card.set_marked_script(Some(id));
    harness.draw();
    harness.pane_button(id, crate::ui::chart::buttons::PaneAction::ToggleCollapse);
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    for y in (plot.bottom() as i32..harness.size.y as i32).step_by(3) {
        drag(
            &mut harness,
            Pos2::new(plot.center().x, y as f32),
            Vec2::new(0.0, 12.0),
        );
        assert_eq!(harness.card.take_point_moves(), [], "at {y}");
    }
}

#[test]
fn a_tap_within_one_frame_on_a_marked_line_is_the_points_too() {
    let (mut harness, line, _) = marked();
    harness.pointer = Some(line);
    harness.frame();
    harness.frame();
    harness.tap = true;
    let (_, pointer) = harness.frame();
    assert!(!pointer.clicked, "a click that would deselect the script");
    assert_eq!(harness.card.take_point_moves(), []);
}

#[test]
fn a_fingers_tap_picks_a_point() {
    let mut harness = picking();
    let at = harness.card.probe.expect("a plot").plot.center();
    harness.pointer = Some(at);
    harness.finger = true;
    harness.tap = true;
    harness.frame();
    assert_eq!(picked(&mut harness).len(), 1);
}

#[test]
fn a_pane_with_nothing_drawn_gives_no_price() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Nothing\")\nplot(na)";
    let asked = harness.card.add_pine_instance(None, "Nothing", source);
    harness.card.set_setup_view(asking(Some(asked)));
    wait_for_panes(&mut harness, 1, asked);
    assert_eq!(harness.card.panes.ids, [asked]);
    // The pane is there from the start; one more frame lays the run's values in it.
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    click(
        &mut harness,
        Pos2::new(plot.center().x, plot.bottom() + 60.0),
    );
    assert_eq!(picked(&mut harness), []);
}

/// A chart asking `axes` of a script whose pane has values, run and drawn, with a point inside
/// that pane.
fn asking_a_drawn_pane(axes: PointAxes) -> (Harness, Pos2) {
    let mut harness = Harness::new(ChartCanvas::default());
    let canvas = &mut harness.card.appearance_mut().canvas;
    canvas.crosshair.color = Some(CROSSHAIR);
    canvas.crosshair.dash = LineDash::Solid;
    let source = "//@version=6\nindicator(\"Osc\")\nplot(close)";
    let asked = harness.card.add_pine_instance(None, "Osc", source);
    let mut view = asking(Some(asked));
    view.pick.as_mut().expect("a pick").axes = axes;
    harness.card.set_setup_view(view);
    wait_for_panes(&mut harness, 1, asked);
    assert_eq!(harness.card.panes.ids, [asked]);
    // The pane is there from the start; one more frame lays the run's values in it.
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    (harness, in_the_pane(plot))
}

/// Picking in a pane has no line or tag of its own: the crosshair's are the ones, once, and they
/// name the value the click gives.
#[test]
fn a_price_pick_in_a_pane_shows_one_line_and_the_value_the_click_gives() {
    let (mut harness, at) = asking_a_drawn_pane(PointAxes::Price("p".into()));
    let (drawn, pointer) = hover(&mut harness, at);
    let (vertical, horizontal) = crosshair_lines(&drawn);
    assert_eq!(horizontal.len(), 1, "{horizontal:?}");
    assert!((horizontal[0][0].y - at.y).abs() <= 1.0);
    // A price pick sets no time, so the asked pane has no vertical line.
    assert_eq!(vertical.len(), 1, "the plot's only: {vertical:?}");
    let Some(HoverLevel::Pane { value, .. }) = pointer.hover_level else {
        panic!("{:?}", pointer.hover_level);
    };
    let plot = harness.card.probe.expect("a plot").plot;
    let tags = value_tags(&drawn, plot.right(), at.y, value);
    assert_eq!(tags.len(), 1, "{value}: {tags:?}");

    click(&mut harness, at);
    let [(_, price)] = picked(&mut harness)[..] else {
        panic!("one point");
    };
    assert!((price - value).abs() < 0.01, "{price} for {value}");
}

#[test]
fn a_time_pick_in_a_pane_draws_no_horizontal_line_there() {
    let (mut harness, at) = asking_a_drawn_pane(PointAxes::Time("t".into()));
    let (drawn, _) = hover(&mut harness, at);
    let (vertical, horizontal) = crosshair_lines(&drawn);
    assert!(horizontal.is_empty(), "{horizontal:?}");
    assert_eq!(vertical.len(), 2, "plot and pane");
}

#[test]
fn a_time_is_picked_on_a_pane_that_has_no_price_scale() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Shade\")\nbgcolor(close > open ? color.green : na)";
    let asked = harness.card.add_pine_instance(None, "Shade", source);
    let mut view = asking(Some(asked));
    view.pick.as_mut().expect("a pick").axes = PointAxes::Time("t".into());
    harness.card.set_setup_view(view);
    wait_for_panes(&mut harness, 1, asked);
    assert_eq!(harness.card.panes.ids, [asked]);
    // The pane is there from the start; one more frame lays the run's values in it.
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    click(
        &mut harness,
        Pos2::new(plot.center().x, plot.bottom() + 60.0),
    );
    assert_eq!(picked(&mut harness).len(), 1);
}

#[test]
fn a_time_on_a_pane_with_no_price_scale_is_still_there_to_drag() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Shade\")\n\
        from = input.time(0, \"From\")\nbgcolor(close > open ? color.green : na)";
    let id = harness.card.add_pine_instance(None, "Shade", source);
    let at = harness.candles[harness.candles.len() - 20].open_time;
    harness.card.set_pine_instance_inputs(
        id,
        &std::collections::HashMap::from([(
            "from".to_owned(),
            degenview_pine::compiler::program::InputValue::Int(at),
        )]),
    );
    harness.card.set_marked_script(Some(id));
    wait_for_panes(&mut harness, 1, id);
    let probe = harness.card.probe.expect("a plot");
    let slot = (harness.candles.len() - 20 - probe.start) as f32;
    let x = probe.plot.left() + probe.slot_width * (slot + 0.5 + probe.lead);
    let from = Pos2::new(x, probe.plot.bottom() + 60.0);
    drag(&mut harness, from, Vec2::new(-5.0 * probe.slot_width, 0.0));
    assert_eq!(harness.card.take_point_moves().len(), 1);
}

#[test]
fn the_eraser_and_demonstration_never_drag_a_point() {
    use crate::model::CursorMode;
    for mode in CursorMode::ALL {
        let (mut harness, line, slot) = marked();
        harness.card.set_cursor_mode(mode);
        drag(&mut harness, line, Vec2::new(-5.0 * slot, 0.0));
        let moved = !harness.card.take_point_moves().is_empty();
        assert_eq!(moved, mode.caps().edits_drawings, "{mode:?}");
    }
}

/// An undo, or a change from outside, with the button still down: the release must not put the
/// old value back.
#[test]
fn a_held_point_whose_input_changes_under_it_is_let_go() {
    for dragged in [false, true] {
        let (mut harness, line, slot) = marked();
        harness.pointer = Some(line);
        harness.frame();
        harness.frame();
        harness.button = Some(true);
        harness.frame();
        if dragged {
            harness.pointer = Some(line - Vec2::new(5.0 * slot, 0.0));
            harness.frame();
        }
        let id = harness.card.pine_instances()[0].id;
        let elsewhere = harness.candles[harness.candles.len() - 40].open_time;
        harness.card.set_pine_instance_inputs(
            id,
            &std::collections::HashMap::from([(
                "from".to_owned(),
                degenview_pine::compiler::program::InputValue::Int(elsewhere),
            )]),
        );
        harness.frame();
        harness.pointer = Some(line - Vec2::new(9.0 * slot, 0.0));
        harness.frame();
        harness.button = Some(false);
        harness.frame();
        assert_eq!(
            harness.card.take_point_moves(),
            [],
            "dragged first: {dragged}"
        );
    }
}

/// What the pane under `plot` says the price at height `y` is, read off its own axis labels.
fn pane_price_by_ticks(drawn: &Drawn, plot: Rect, y: f32) -> f64 {
    let ticks: Vec<(f32, f64)> = drawn
        .texts
        .iter()
        .filter(|(pos, ..)| pos.x > plot.right() && pos.y > plot.bottom() + 20.0)
        .filter_map(|(pos, text, _)| Some((pos.y, text.replace(',', "").parse().ok()?)))
        .collect();
    let (first, last) = (ticks[0], ticks[ticks.len() - 1]);
    assert!(ticks.len() >= 2 && first != last, "{ticks:?}");
    first.1 + (last.1 - first.1) * f64::from((y - first.0) / (last.0 - first.0))
}

/// A pane's scale reaches the candle prices its script hangs markers off. Whatever reads a value
/// off the pane has to read that scale: the axis, the crosshair, a picked point, a dragged one.
#[test]
fn a_pane_stretched_by_its_markers_has_one_scale_for_everything() {
    let mut harness = Harness::new(ChartCanvas::default());
    let source = "//@version=6\nindicator(\"Anchored\")\n\
        level = input.price(50.0, \"Level\")\nplot(level)\n\
        plotshape(true, location = location.belowbar)";
    let id = harness.card.add_pine_instance(None, "Anchored", source);
    wait_until("the script never ran", || {
        harness.frame();
        harness.card.pine_status(id).is_some()
    });
    let (drawn, _) = harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    let at = Pos2::new(plot.center().x, plot.bottom() + 60.0);
    let expected = pane_price_by_ticks(&drawn, plot, at.y);
    let span = (expected - pane_price_by_ticks(&drawn, plot, at.y + 20.0)).abs();
    // The values alone (a flat 50) would give a scale a hundredth of this.
    assert!(span > 10.0, "the candles' prices are in the pane: {span}");
    let near = |got: f64, wanted: f64, what: &str| {
        assert!(
            (got - wanted).abs() < span * 0.15,
            "{what}: {got}, the axis says {wanted}"
        );
    };

    harness.pointer = Some(at);
    let (_, pointer) = harness.draw();
    let Some(HoverLevel::Pane { value, .. }) = pointer.hover_level else {
        panic!("{:?}", pointer.hover_level);
    };
    near(value, expected, "crosshair");

    harness.card.set_setup_view(asking(Some(id)));
    let (drawn, _) = harness.draw();
    let expected = pane_price_by_ticks(&drawn, plot, at.y);
    click(&mut harness, at);
    let events = picked(&mut harness);
    let [(_, price)] = events[..] else {
        panic!("{events:?}");
    };
    near(price, expected, "picked point");

    harness.card.set_setup_view(SetupView::default());
    harness.card.set_marked_script(Some(id));
    let (drawn, _) = harness.draw();
    // The level's line, at 50 on the pane's own axis, dragged up by 30 points.
    let per_point = (pane_price_by_ticks(&drawn, plot, at.y)
        - pane_price_by_ticks(&drawn, plot, at.y + 1.0))
    .abs();
    let line = at.y + ((pane_price_by_ticks(&drawn, plot, at.y) - 50.0) / per_point) as f32;
    let up = Pos2::new(at.x, line - 30.0);
    let expected = pane_price_by_ticks(&drawn, plot, up.y);
    drag(
        &mut harness,
        Pos2::new(at.x, line),
        up - Pos2::new(at.x, line),
    );
    let moves = harness.card.take_point_moves();
    let [moved] = moves[..] else {
        panic!("line at {line}: {moves:?}");
    };
    near(moved.price, expected, "dragged line");
}

#[test]
fn the_crosshair_takes_the_magnet_with_a_dragged_price_point() {
    let mut harness = Harness::new(ChartCanvas::default());
    let level = harness.candles[harness.candles.len() - 20].close;
    let source = format!(
        "//@version=6\nindicator(\"M\", overlay = true)\n\
         level = input.price({level}, \"Level\")\nplot(level)"
    );
    let id = harness.card.add_pine_instance(None, "M", &source);
    harness.card.set_marked_script(Some(id));
    harness.draw();
    harness.magnet = crate::model::MagnetMode::Strong;
    let view = harness.card.last.view.clone().expect("drawn view");
    let slot = view.end - 10;
    let from = Pos2::new(view.slots().centre(slot as f64), view.scale().y(level));
    harness.pointer = Some(from);
    harness.frame();
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(from + Vec2::new(0.0, -40.0));
    harness.frame();
    let (_, dragging) = harness.frame();
    harness.button = Some(false);
    harness.frame();
    let moves = harness.card.take_point_moves();
    let [moved] = moves[..] else {
        panic!("{moves:?}");
    };
    assert_eq!(dragging.hover_level, Some(HoverLevel::Price(moved.price)));
}
