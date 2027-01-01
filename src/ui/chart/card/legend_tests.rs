use super::canvas_tests::{Harness, wait_for_run};
use super::snapshot_tests::{input, settled};
use super::*;
use crate::model::BuiltIn;
use crate::model::chart::canvas::ChartCanvas;
use crate::model::chart::context::Target;
use crate::ui::chart::indicator_action::Action;
use eframe::egui::{self, Pos2, Shape, Vec2};

const PANE: &str = "//@version=6\nindicator(\"Oscillator\", shorttitle = \"Osc\")\n\
                    length = input.int(14, \"Length\")\nplot(close)\n";

fn with_ema() -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.indicators.show_ema = true;
    harness.draw();
    harness
}

/// Where `words` are written in a fresh frame, when they are.
fn find(harness: &mut Harness, words: &str) -> Option<Pos2> {
    let (drawn, _) = harness.draw();
    drawn
        .texts
        .iter()
        .find(|(_, text, _)| text == words)
        .map(|(at, ..)| *at)
}

fn at(harness: &mut Harness, words: &str) -> Pos2 {
    find(harness, words).unwrap_or_else(|| panic!("{words} is not written"))
}

/// A press and release at `point`, and what the chart reported for that frame.
fn tap(harness: &mut Harness, point: Pos2) -> ChartPointer {
    harness.pointer = Some(point);
    harness.frame();
    harness.frame();
    harness.tap = true;
    harness.frame().1
}

#[test]
fn a_row_names_the_indicator_its_inputs_and_the_last_value() {
    let mut harness = with_ema();
    let last = crate::model::ema(&harness.candles, harness.indicators.ema_period)
        .last()
        .copied()
        .flatten()
        .expect("a warm average");
    let value = harness.card.price_format().format(last);
    for words in ["EMA", "20 close", value.as_str()] {
        at(&mut harness, words);
    }
}

#[test]
fn a_hidden_pane_script_keeps_its_pane_and_row_and_does_not_run() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    at(&mut harness, "Osc");
    at(&mut harness, "14");

    harness.card.set_pine_visible(id, false);
    harness.draw();
    assert_eq!(harness.card.pane_count(), 1, "the pane stays");
    assert!(harness.card.pine_status(id).is_none(), "nothing runs");
    at(&mut harness, "Osc");
}

#[test]
fn folding_leaves_only_the_toggle_with_the_count() {
    let mut harness = with_ema();
    harness.indicators.show_volume = true;
    at(&mut harness, "EMA");
    let toggle = harness.card.legend.toggle.expect("a toggle").center();
    tap(&mut harness, toggle);
    assert!(harness.card.legend_collapsed());
    assert_eq!(find(&mut harness, "EMA"), None);
    at(&mut harness, "2");
}

#[test]
fn a_click_selects_and_a_second_one_asks_for_the_settings() {
    let mut harness = with_ema();
    let name = at(&mut harness, "EMA") + Vec2::new(4.0, 6.0);
    let first = tap(&mut harness, name);
    assert_eq!(
        first.overlay_action,
        Some(Action::Select(IndicatorKey::BuiltIn(BuiltIn::Ema)))
    );
    assert!(!first.clicked, "the chart under the row is not clicked");
    harness.tap = true;
    let (_, second) = harness.frame();
    assert_eq!(second.overlay_action, Some(Action::OpenIndicatorSettings));
}

#[test]
fn a_drag_begun_on_a_row_does_not_pan_the_chart() {
    let mut harness = with_ema();
    let name = at(&mut harness, "EMA") + Vec2::new(4.0, 6.0);
    let before = format!("{:?}", harness.card.viewport);
    harness.pointer = Some(name);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    harness.pointer = Some(name + Vec2::new(160.0, 40.0));
    harness.frame();
    harness.button = Some(false);
    harness.draw();
    assert_eq!(format!("{:?}", harness.card.viewport), before);
}

#[test]
fn a_right_click_on_a_row_asks_for_the_status_line_menu() {
    let mut harness = with_ema();
    let name = at(&mut harness, "EMA") + Vec2::new(4.0, 6.0);
    harness.held_button = egui::PointerButton::Secondary;
    tap(&mut harness, name);
    let (_, pointer) = harness.frame();
    assert_eq!(
        pointer.context.map(|request| request.target),
        Some(Target::StatusLine)
    );
}

#[test]
fn the_status_line_switches_take_names_inputs_and_values_out_of_the_rows() {
    use crate::model::chart::canvas::StatusItem;
    let mut harness = with_ema();
    let toggle = |harness: &mut Harness, item| {
        let mut appearance = harness.card.appearance();
        appearance.canvas.toggle(item);
        harness.card.set_appearance(appearance);
    };
    toggle(&mut harness, StatusItem::Inputs);
    assert_eq!(find(&mut harness, "20 close"), None);
    at(&mut harness, "EMA");
    toggle(&mut harness, StatusItem::Inputs);
    // Without the names there is nothing for the inputs to follow.
    toggle(&mut harness, StatusItem::Titles);
    assert_eq!(find(&mut harness, "EMA"), None);
    assert_eq!(find(&mut harness, "20 close"), None);
}

#[test]
fn a_picture_starts_its_rows_at_the_top_of_the_plot() {
    let mut harness = with_ema();
    // The live chart has a header over the plot's top; a picture has none.
    harness.card.set_top_inset(45.0);
    let (_, rect) = settled(&mut harness);
    let screen = crate::ui::render_tests::Screen::new(rect.size());
    let mut output = screen.ctx.run_ui(Default::default(), |ui| {
        harness
            .card
            .paint_snapshot(ui.painter(), rect, &input(&harness, false))
            .expect("a picture");
    });
    output.textures_delta.clear();
    let row = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            Shape::Text(text) if text.galley.job.text == "EMA" => Some(text.pos),
            _ => None,
        })
        .expect("the row is in the picture");
    // The values line, then the first row: no gap the height of a header.
    assert!(row.y - rect.top() < 45.0, "{row:?} in {rect:?}");
}

#[test]
fn the_volume_is_written_once() {
    let mut harness = with_ema();
    let written = |harness: &mut Harness| {
        let (drawn, _) = harness.draw();
        drawn
            .texts
            .iter()
            .filter(|(_, text, _)| text.starts_with("Vol"))
            .count()
    };
    assert_eq!(written(&mut harness), 1, "on the values line");
    harness.indicators.show_volume = true;
    assert_eq!(written(&mut harness), 1, "in its own row");
}

#[test]
fn a_market_that_states_no_volume_reads_none_in_the_volume_row() {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.indicators.show_volume = true;
    let last = harness.candles.last().expect("candles").volume;
    let value = crate::model::watchlist::quote::compact_number(last);
    at(&mut harness, &value);

    harness.card.set_market_volume(false);
    at(&mut harness, "Vol");
    assert_eq!(find(&mut harness, &value), None, "the row stays, unread");
}

#[test]
fn the_settings_are_asked_for_at_the_gear_that_was_pressed() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    let name = at(&mut harness, "Osc") + Vec2::new(4.0, 6.0);
    harness.pointer = Some(name);
    harness.draw();
    let pill = harness
        .card
        .legend_rects()
        .iter()
        .copied()
        .find(|rect| rect.contains(name))
        .expect("the row under the pointer");
    // Eye, gear, bin and menu, 28 points each: the gear is the third from the right.
    let gear = pill.right_center() - Vec2::new(28.0 * 2.5, 0.0);
    let asked = tap(&mut harness, gear).overlay_action;
    let Some(Action::ConfigureScript(asked, anchor)) = asked else {
        panic!("{asked:?}");
    };
    assert_eq!(asked, id);
    assert!(
        anchor.contains(gear) && anchor.width() <= 28.0,
        "{anchor:?}"
    );
}

#[test]
fn the_toggle_counts_the_price_charts_rows_only_and_a_single_one_goes_unnumbered() {
    let mut harness = Harness::new(ChartCanvas::default());
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    // Nothing on the price chart: no toggle, so a stored fold hides nothing.
    harness.card.set_legend_collapsed(true);
    at(&mut harness, "Osc");

    harness.indicators.show_ema = true;
    at(&mut harness, "Osc");
    for count in ["1", "2"] {
        assert_eq!(
            find(&mut harness, count),
            None,
            "{count} with one row above"
        );
    }
    harness.indicators.show_volume = true;
    at(&mut harness, "2");
    assert_eq!(
        find(&mut harness, "3"),
        None,
        "the pane's row is not counted"
    );
}

#[test]
fn folding_hides_the_price_rows_and_keeps_every_panes_row() {
    let mut harness = with_ema();
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    at(&mut harness, "EMA");
    at(&mut harness, "Osc");
    let toggle = harness.card.legend.toggle.expect("a toggle").center();
    tap(&mut harness, toggle);
    assert!(harness.card.legend_collapsed());
    assert_eq!(find(&mut harness, "EMA"), None, "the price row is folded");
    at(&mut harness, "Osc");
    at(&mut harness, "14");

    // The toggle unfolds it again.
    let toggle = harness.card.legend.toggle.expect("a toggle").center();
    tap(&mut harness, toggle);
    assert!(!harness.card.legend_collapsed());
    at(&mut harness, "EMA");
    at(&mut harness, "Osc");
}

#[test]
fn every_pane_writes_its_row_however_low_it_is() {
    let mut harness = Harness::new(ChartCanvas::default());
    let ids = [0; 4].map(|_| harness.card.add_pine_instance(None, "Saved name", PANE));
    for id in ids {
        wait_for_run(&mut harness, id);
    }
    // Charts as low as a grid's cells, where the panes are squeezed towards their title strips.
    for height in 160..=320 {
        harness.size.y = height as f32;
        let (drawn, _) = harness.draw();
        let rows = drawn.texts.iter().filter(|(_, text, _)| text == "Osc");
        assert_eq!(rows.count(), 4, "on a chart {height} high");
    }
}

#[test]
fn removing_the_last_price_row_takes_the_toggle_away() {
    let mut harness = with_ema();
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    let toggle = harness.card.legend.toggle.expect("a toggle").center();
    tap(&mut harness, toggle);
    at(&mut harness, "Osc");

    // No price row is left to hang a toggle on, so nothing may stay folded.
    harness.indicators.show_ema = false;
    at(&mut harness, "Osc");
    assert!(harness.card.legend.toggle.is_none());
}

#[test]
fn the_chart_under_the_legend_sees_no_pointer() {
    let mut harness = with_ema();
    let name = at(&mut harness, "EMA") + Vec2::new(4.0, 6.0);
    harness.pointer = Some(name);
    harness.draw();
    let pill = harness.card.legend_rects()[0];
    // Across the row's name and buttons, and along the pill's edges.
    for y in [pill.top() + 0.5, name.y, pill.bottom() - 0.5] {
        let mut x = pill.left() + 1.0;
        while x < pill.right() {
            harness.pointer = Some(Pos2::new(x, y));
            harness.frame();
            let (_, pointer) = harness.frame();
            assert!(pointer.on_control, "on the pill at {x},{y}");
            assert!(pointer.crosshair(1).is_none(), "at {x},{y}");
            x += 3.0;
        }
    }
}

/// Presses at `from`, drags to `to` and lets go there; what the chart reported with the pointer at
/// `to` and the button still down.
fn drag(harness: &mut Harness, from: Pos2, to: Pos2) -> ChartPointer {
    harness.pointer = Some(from);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    for step in 1..=6 {
        harness.pointer = Some(from + (to - from) * (step as f32 / 6.0));
        harness.frame();
    }
    let held = harness.frame().1;
    harness.button = Some(false);
    harness.frame();
    harness.frame();
    held
}

#[test]
fn a_drawing_dragged_over_the_legend_is_finished() {
    let mut harness = with_ema();
    let row = at(&mut harness, "EMA");
    let plot = row + Vec2::new(200.0, 160.0);
    harness.tool = crate::model::Tool::TrendLine;
    // Let go on a row.
    let held = drag(&mut harness, plot, row);
    assert_eq!(harness.commands.len(), 1, "the line ends on the row");
    assert!(!held.on_control, "the chart still has the pointer");
    assert!(held.crosshair(1).is_some());

    // Across a row and out again, which draws another.
    harness.pointer = Some(plot);
    harness.frame();
    harness.button = Some(true);
    harness.frame();
    for at in [row, row + Vec2::new(120.0, 90.0)] {
        harness.pointer = Some(at);
        harness.frame();
        harness.frame();
    }
    harness.button = Some(false);
    harness.frame();
    assert_eq!(harness.commands.len(), 2);

    // Placed by clicks: the second one lands on the row, and the row does not answer it.
    tap(&mut harness, plot);
    harness.pointer = Some(row);
    for _ in 0..3 {
        assert!(!harness.frame().1.on_control);
    }
    harness.tap = true;
    let clicked = harness.frame().1;
    assert_eq!(
        harness.commands.len(),
        3,
        "the line ends where it was clicked"
    );
    assert!(clicked.overlay_action.is_none());
    harness.draw();

    // A press on a row is the row's, wherever it is let go.
    let held = drag(&mut harness, row, plot);
    assert!(held.on_control);
    assert_eq!(harness.commands.len(), 3, "nothing is drawn from a row");
}

#[test]
fn the_chart_under_the_plot_buttons_sees_no_pointer() {
    let mut harness = with_ema();
    let id = harness.card.add_pine_instance(None, "Saved name", PANE);
    wait_for_run(&mut harness, id);
    harness.draw();
    let chart = egui::Rect::from_min_size(Pos2::ZERO, harness.size);
    let mut pressed = 0;
    // The navigation group shows with the pointer anywhere on the chart, a pane's buttons with
    // it in the pane.
    for over in [chart.center(), chart.center_bottom() - Vec2::new(0.0, 60.0)] {
        harness.pointer = Some(over);
        for _ in 0..20 {
            // The buttons fade in, which takes time.
            harness.clock += 0.1;
            harness.frame();
        }
        for button in harness.card.last.plot_controls.clone() {
            harness.pointer = Some(button.center());
            harness.frame();
            let (_, pointer) = harness.frame();
            assert!(pointer.on_control, "on {button:?}");
            assert!(pointer.crosshair(1).is_none(), "on {button:?}");
            pressed += 1;
        }
    }
    assert!(pressed >= 3, "the group and the pane's buttons: {pressed}");
}
