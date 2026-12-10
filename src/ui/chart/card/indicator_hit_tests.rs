//! A middle click takes off the indicator under it, as on TradingView: its lines and marks are
//! targets, its fills and backgrounds are not, and a drawing on top of it comes first.

use super::canvas_tests::{Drawn, Harness, wait_for_run};
use super::*;
use crate::model::chart::canvas::ChartCanvas;
use crate::model::drawings::DrawingCommand;
use crate::model::{Anchor, BuiltIn, CursorMode, Drawing, Tool};
use crate::ui::chart::indicator_action::Action;
use crate::ui::theme;
use eframe::egui::{PointerButton, Pos2, pos2};

fn harness() -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.held_button = PointerButton::Middle;
    harness.draw();
    harness
}

fn middle_click(harness: &mut Harness, at: Pos2) -> Option<Action> {
    harness.pointer = Some(at);
    harness.frame();
    harness.frame();
    harness.tap = true;
    harness.frame().1.overlay_action
}

fn drawn(harness: &mut Harness) -> Drawn {
    harness.draw().0
}

/// The middle of the line segment of `colour` nearest three quarters across the plot, clear of the
/// legend on its left.
fn on_segment(harness: &mut Harness, colour: egui::Color32) -> Pos2 {
    let across = harness.size.x * 0.75;
    drawn(harness)
        .segments
        .iter()
        .filter(|(_, stroke)| stroke.color == colour)
        .map(|([a, b], _)| a.lerp(*b, 0.5))
        .min_by(|a, b| (a.x - across).abs().total_cmp(&(b.x - across).abs()))
        .expect("the line is drawn")
}

#[test]
fn an_average_is_taken_off_where_its_line_is_and_nowhere_else() {
    let mut harness = harness();
    harness.indicators.show_ema = true;
    let on = on_segment(&mut harness, theme::EMA);
    assert_eq!(middle_click(&mut harness, on + egui::vec2(0.0, 40.0)), None);
    assert_eq!(
        middle_click(&mut harness, on),
        Some(Action::Remove(BuiltIn::Ema))
    );
}

#[test]
fn volume_is_taken_off_at_its_bars() {
    let mut harness = harness();
    harness.indicators.show_volume = true;
    let plot = {
        harness.draw();
        harness.card.probe.expect("a plot").plot
    };
    // Every bar stands on the plot's foot.
    let bar = drawn(&mut harness)
        .rects
        .iter()
        .map(|(rect, _)| *rect)
        .find(|rect| {
            (rect.bottom() - plot.bottom()).abs() < 0.5
                && rect.center().x > plot.center().x
                && rect.height() > 8.0
        })
        .expect("a volume bar");
    assert_eq!(
        middle_click(&mut harness, pos2(bar.center().x, bar.bottom() - 3.0)),
        Some(Action::Remove(BuiltIn::Volume))
    );
}

#[test]
fn a_scripts_plot_is_a_target_on_the_chart_and_in_its_pane() {
    for source in [
        "//@version=6\nindicator(\"Over\", overlay = true)\nplot(close * 1.002, linewidth = 2)\n",
        "//@version=6\nindicator(\"Under\")\nplot(close)\n",
    ] {
        let mut harness = harness();
        let id = harness.card.add_pine_instance(None, "Script", source);
        wait_for_run(&mut harness, id);
        let across = harness.size.x * 0.75;
        // The plot is the longest path drawn.
        let paths = drawn(&mut harness).paths;
        let path = paths
            .iter()
            .max_by_key(|path| path.len())
            .expect("the plot");
        let on = path
            .windows(2)
            .map(|pair| pair[0].lerp(pair[1], 0.5))
            .min_by(|a, b| (a.x - across).abs().total_cmp(&(b.x - across).abs()))
            .expect("a segment");
        assert_eq!(
            middle_click(&mut harness, on),
            Some(Action::RemoveScript(id)),
            "{source}"
        );
    }
}

#[test]
fn a_background_is_no_target() {
    let mut harness = harness();
    let id = harness.card.add_pine_instance(
        None,
        "Shade",
        "//@version=6\nindicator(\"Shade\", overlay = true)\nbgcolor(color.red)\n",
    );
    wait_for_run(&mut harness, id);
    harness.draw();
    let plot = harness.card.probe.expect("a plot").plot;
    assert_eq!(middle_click(&mut harness, plot.center()), None);
}

#[test]
fn a_drawing_on_top_goes_first() {
    let mut harness = harness();
    harness.indicators.show_ema = true;
    let on = on_segment(&mut harness, theme::EMA);
    let probe = harness.card.probe.expect("a plot");
    let share = f64::from((probe.plot.bottom() - on.y) / probe.plot.height());
    let price = probe.minimum + share * (probe.maximum - probe.minimum);
    let line = Drawing::build(
        Tool::HorizontalLine,
        7,
        &[Anchor {
            time_ms: harness.candles[0].open_time,
            price,
        }],
        Tool::HorizontalLine.default_style(),
    )
    .expect("a line");
    harness.drawings = vec![line];
    assert_eq!(middle_click(&mut harness, on), None);
    assert_eq!(harness.commands, [DrawingCommand::Remove(7)]);
}

#[test]
fn demonstration_takes_nothing_off() {
    let mut harness = harness();
    harness.indicators.show_ema = true;
    let on = on_segment(&mut harness, theme::EMA);
    harness.card.set_cursor_mode(CursorMode::Demonstration);
    assert_eq!(middle_click(&mut harness, on), None);
}

#[test]
fn bollinger_is_taken_off_at_its_bands_but_not_inside_them() {
    let mut harness = harness();
    harness.indicators.show_bollinger = true;
    let rail = theme::with_alpha_byte(theme::BOLLINGER, 180);
    let on = on_segment(&mut harness, rail);
    // At the same bar: the other band, and half way from one to the middle line.
    let other = drawn(&mut harness)
        .segments
        .iter()
        .filter(|(_, stroke)| stroke.color == rail)
        .map(|([a, b], _)| a.lerp(*b, 0.5))
        .filter(|at| (at.x - on.x).abs() < 0.5)
        .max_by(|a, b| (a.y - on.y).abs().total_cmp(&(b.y - on.y).abs()))
        .expect("the other band");
    let inside = on.lerp(other, 0.25);
    assert!((inside.y - on.y).abs() > 8.0, "bands {on:?} and {other:?}");
    assert_eq!(middle_click(&mut harness, inside), None);
    assert_eq!(
        middle_click(&mut harness, on),
        Some(Action::Remove(BuiltIn::Bollinger))
    );
}

/// Where two indicators meet, the one painted on top goes: the built-ins are over a script unless
/// it, or the user, puts it in front of the chart.
#[test]
fn the_indicator_painted_on_top_goes() {
    for (declaration, script_on_top) in [("", false), (", behind_chart = false", true)] {
        let mut harness = harness();
        harness.indicators.show_ema = true;
        let source = format!(
            "//@version=6\nindicator(\"Same\", overlay = true{declaration})\nplot(ta.ema(close, 20))\n"
        );
        let id = harness.card.add_pine_instance(None, "Same", &source);
        wait_for_run(&mut harness, id);
        let on = on_segment(&mut harness, theme::EMA);
        let expected = if script_on_top {
            Action::RemoveScript(id)
        } else {
            Action::Remove(BuiltIn::Ema)
        };
        assert_eq!(
            middle_click(&mut harness, on),
            Some(expected),
            "{declaration}"
        );
    }
}

#[test]
fn the_fill_between_two_plots_is_no_target() {
    let mut harness = harness();
    let id = harness.card.add_pine_instance(
        None,
        "Band",
        "//@version=6\nindicator(\"Band\", overlay = true)\nupper = plot(high + 60)\n\
         lower = plot(high + 30)\nfill(upper, lower)\n",
    );
    wait_for_run(&mut harness, id);
    harness.draw();
    let across = harness.size.x * 0.75;
    let paths = drawn(&mut harness).paths;
    let mut lines: Vec<_> = paths.iter().filter(|path| path.len() > 20).collect();
    lines.sort_by_key(|path| std::cmp::Reverse(path.len()));
    let near = |path: &[Pos2]| {
        *path
            .iter()
            .min_by(|a, b| (a.x - across).abs().total_cmp(&(b.x - across).abs()))
            .expect("points")
    };
    let (first, second) = (near(lines[0]), near(lines[1]));
    assert_eq!(middle_click(&mut harness, first.lerp(second, 0.5)), None);
    assert_eq!(
        middle_click(&mut harness, first),
        Some(Action::RemoveScript(id))
    );
}
