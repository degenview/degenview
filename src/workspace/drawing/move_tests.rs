//! A move of drawings under way on a chart, and what the workspace does around it.

use crate::model::{Anchor, Drawing, DrawingCommand, Tool};
use crate::workspace::chart::snapshot::select_tests::{HOUR, Rig};
use eframe::egui::{Event, Key, Modifiers};

fn arrow(pressed: bool) -> Event {
    Event::Key {
        key: Key::ArrowRight,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn line(id: u64, price: f64) -> Drawing {
    let at = |bar: i64| Anchor {
        time_ms: bar * HOUR,
        price,
    };
    Drawing::build(
        Tool::TrendLine,
        id,
        &[at(270), at(285)],
        Tool::TrendLine.default_style(),
    )
    .expect("a trend line")
}

fn starts(rig: &Rig) -> Vec<i64> {
    rig.workspace.charts[0]
        .drawings
        .iter()
        .map(|drawing| drawing.anchors()[0].time_ms / HOUR)
        .collect()
}

#[test]
fn undo_during_a_held_arrow_takes_back_that_move_and_no_other_edit() {
    let mut rig = Rig::new(&["BTCUSDT"]);
    let chart = rig.ids[0];
    rig.workspace.apply_drawing_commands(
        chart,
        vec![
            DrawingCommand::Add(line(1, 150.0)),
            DrawingCommand::Add(line(2, 160.0)),
        ],
    );
    // An edit of the second line, then a move of the first that is still under way.
    let edited = line(2, 165.0);
    rig.workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::Replace {
            id: 2,
            drawing: edited.clone(),
        }],
    );
    rig.workspace.tools.select(chart, vec![1]);
    rig.frame(vec![arrow(true)]);

    let ctx = rig.ctx.clone();
    rig.workspace.undo(&ctx);
    rig.frame(vec![arrow(false)]);
    rig.settle();

    assert_eq!(starts(&rig), [270, 270], "the move is what was taken back");
    let drawings = &rig.workspace.charts[0].drawings;
    assert_eq!(drawings[1].anchors(), edited.anchors(), "the edit stays");

    // And it is there to redo.
    rig.workspace.redo(&ctx);
    assert_eq!(starts(&rig), [271, 270]);
}

#[test]
fn a_move_made_from_a_drawing_changed_since_is_not_stored() {
    let mut rig = Rig::new(&["BTCUSDT"]);
    let chart = rig.ids[0];
    rig.workspace
        .apply_drawing_commands(chart, vec![DrawingCommand::Add(line(1, 170.0))]);

    // The move started from the line as it was before another writer changed it.
    rig.workspace.apply_drawing_commands(
        chart,
        vec![DrawingCommand::ReplaceUnchanged(vec![(
            line(1, 150.0),
            line(1, 155.0),
        )])],
    );

    let drawings = &rig.workspace.charts[0].drawings;
    assert_eq!(drawings[0].anchors(), line(1, 170.0).anchors());
}
