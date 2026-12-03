//! The Object tree used as a person uses it, in the whole workspace: its panel, the grid under
//! it, menus, the dialog and the keys, driven by input events and found by what a screen reader
//! would be told.

use super::ChartWorkspace;
use super::test_support::{candle, chart_with_drawings, empty_workspace};
use crate::host::paper::PaperHost;
use crate::model::Drawing;
use crate::model::drawings::groups;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, pos2};
use std::sync::{Arc, Mutex};

/// ⌘ as a Mac reports it, Ctrl elsewhere: what a shortcut is read from.
fn primary() -> Modifiers {
    let mac = cfg!(target_os = "macos");
    Modifiers {
        command: true,
        mac_cmd: mac,
        ctrl: !mac,
        ..Modifiers::NONE
    }
}

struct App {
    ctx: egui::Context,
    workspace: ChartWorkspace,
    paper: Arc<Mutex<PaperHost>>,
    chart: u64,
    time: f64,
    /// Every labelled widget of the last frame: what it says, and its middle.
    labels: Vec<(String, Pos2)>,
}

impl App {
    /// A chart with three named rectangles, Alpha at the back and Gamma in front, and the tree
    /// open.
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut workspace = empty_workspace(1);
        let chart = chart_with_drawings(&mut workspace, "BTCUSDT", &[1, 2, 3]);
        for (drawing, name) in workspace.charts[0]
            .drawings
            .iter_mut()
            .zip(["Alpha", "Beta", "Gamma"])
        {
            drawing.filing_mut().unwrap().name = name.to_owned();
        }
        workspace.charts[0].candles = (0..40).map(|i| candle(i * 60_000, 1.5)).collect();
        workspace.charts[0].next_drawing_id = 4;
        let store = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut app = Self {
            ctx,
            workspace,
            paper,
            chart,
            time: 0.0,
            labels: Vec::new(),
        };
        app.workspace.focused = Some(chart);
        app.rest();
        app.press(Key::O, Modifiers::ALT);
        app.rest();
        app
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.05;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1400.0, 900.0),
            )),
            time: Some(self.time),
            events,
            focused: true,
            ..Default::default()
        };
        let (workspace, paper) = (&mut self.workspace, &self.paper);
        let mut output = self.ctx.run_ui(raw, |ui| {
            workspace.ui(ui, paper);
        });
        output.textures_delta.clear();
        if let Some(update) = &output.platform_output.accesskit_update {
            self.labels = update
                .nodes
                .iter()
                .filter_map(|(_, node)| {
                    let (label, bounds) = (node.label()?, node.bounds()?);
                    let middle = pos2(
                        ((bounds.x0 + bounds.x1) / 2.0) as f32,
                        ((bounds.y0 + bounds.y1) / 2.0) as f32,
                    );
                    Some((label.to_owned(), middle))
                })
                .collect();
        }
    }

    fn rest(&mut self) {
        for _ in 0..4 {
            self.frame(Vec::new());
        }
    }

    /// The tree's row for the drawing or group that `name` names.
    fn row(&self, name: &str) -> Pos2 {
        self.labels
            .iter()
            .find(|(label, middle)| {
                middle.x > 1000.0
                    && (label.starts_with("Rectangle ") || label.starts_with("Group "))
                    && label
                        .split(", ")
                        .next()
                        .is_some_and(|first| first.ends_with(name))
            })
            .unwrap_or_else(|| panic!("no row {name}: {:?}", self.words()))
            .1
    }

    fn listed(&self, name: &str) -> bool {
        self.labels
            .iter()
            .any(|(label, _)| label.starts_with("Rectangle ") && label.contains(name))
    }

    /// The widget saying exactly `label`; among several (every row has a "Hide"), the one level
    /// with `y`.
    fn find(&self, label: &str, y: Option<f32>) -> Pos2 {
        self.labels
            .iter()
            .filter(|(text, _)| text == label || text.split(", ").next() == Some(label))
            .map(|(_, middle)| *middle)
            .find(|middle| y.is_none_or(|y| (middle.y - y).abs() < 8.0))
            .unwrap_or_else(|| panic!("no {label}: {:?}", self.words()))
    }

    fn words(&self) -> Vec<&str> {
        self.labels
            .iter()
            .map(|(label, _)| label.as_str())
            .collect()
    }

    fn button(&mut self, at: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.frame(vec![
            Event::ModifiersChanged(modifiers),
            Event::PointerMoved(at),
        ]);
        self.frame(Vec::new());
        for pressed in [true, false] {
            self.frame(vec![Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers,
            }]);
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.rest();
    }

    fn click(&mut self, at: Pos2) {
        self.button(at, PointerButton::Primary, Modifiers::NONE);
    }

    fn right_click(&mut self, at: Pos2) {
        self.button(at, PointerButton::Secondary, Modifiers::NONE);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(Vec::new());
        self.frame(vec![button(from, true)]);
        for step in 1..=4 {
            self.frame(vec![Event::PointerMoved(from.lerp(to, step as f32 / 4.0))]);
        }
        self.frame(Vec::new());
        self.frame(vec![button(to, false)]);
        self.rest();
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![Event::ModifiersChanged(modifiers)]);
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.rest();
    }

    fn selected(&self) -> Vec<u64> {
        let mut ids = self.workspace.tools.selected_on(self.chart);
        ids.sort_unstable();
        ids
    }

    fn drawings(&self) -> &[Drawing] {
        &self.workspace.charts[0].drawings
    }

    /// The stack as text, topmost first: `name[…]` for a group.
    fn tree(&self) -> String {
        fn walk(nodes: &[groups::Node]) -> String {
            nodes
                .iter()
                .map(|node| match node {
                    groups::Node::Drawing(drawing) => drawing.filing().unwrap().name.clone(),
                    groups::Node::Group(group) => {
                        format!("{}[{}]", group.name, walk(&group.children))
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
        walk(&groups::build(self.drawings()))
    }

    /// A menu's entry: the header's buttons say the same words, higher up.
    fn entry(&self, label: &str) -> Pos2 {
        self.labels
            .iter()
            .filter(|(text, _)| text == label || text.split(", ").next() == Some(label))
            .map(|(_, middle)| *middle)
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap_or_else(|| panic!("no {label}: {:?}", self.words()))
    }
}

#[test]
fn alt_o_opens_the_tree_and_closes_it() {
    let mut app = App::new();
    assert!(app.workspace.object_tree_open());
    app.press(Key::O, Modifiers::ALT);
    assert!(!app.workspace.object_tree_open());
}

#[test]
fn command_and_shift_click_select_several() {
    let mut app = App::new();
    app.click(app.row("Gamma"));
    assert_eq!(app.selected(), [3]);
    app.button(app.row("Alpha"), PointerButton::Primary, primary());
    assert_eq!(app.selected(), [1, 3]);
    app.button(app.row("Alpha"), PointerButton::Primary, primary());
    assert_eq!(app.selected(), [3]);
    app.click(app.row("Gamma"));
    app.button(app.row("Alpha"), PointerButton::Primary, Modifiers::SHIFT);
    assert_eq!(app.selected(), [1, 2, 3]);
}

#[test]
fn a_selection_is_grouped_from_its_menu_and_the_group_is_shown_open() {
    let mut app = App::new();
    app.click(app.row("Alpha"));
    app.button(app.row("Gamma"), PointerButton::Primary, primary());
    app.right_click(app.row("Gamma"));
    app.click(app.entry("Create a group of drawings"));
    assert_eq!(app.tree(), "Group 1[Gamma Alpha] Beta");
    assert!(app.listed("Alpha"), "open: {:?}", app.words());
    assert_eq!(app.selected(), [1, 3]);
}

#[test]
fn the_header_button_groups_and_undo_takes_it_back() {
    let mut app = App::new();
    app.click(app.row("Beta"));
    app.click(app.find("Create a group of drawings", None));
    assert_eq!(app.tree(), "Gamma Group 1[Beta] Alpha");
    app.press(Key::Z, primary());
    assert_eq!(app.tree(), "Gamma Beta Alpha");
}

#[test]
fn a_drawing_is_dragged_into_a_group_and_out_again() {
    let mut app = App::new();
    app.click(app.row("Alpha"));
    app.click(app.find("Create a group of drawings", None));
    assert_eq!(app.tree(), "Gamma Beta Group 1[Alpha]");
    app.drag(app.row("Gamma"), app.row("Group 1"));
    assert_eq!(app.tree(), "Beta Group 1[Gamma Alpha]");
    // Above Beta is outside the group.
    let above = app.row("Beta") - egui::vec2(0.0, 10.0);
    app.drag(app.row("Gamma"), above);
    assert_eq!(app.tree(), "Gamma Beta Group 1[Alpha]");
}

#[test]
fn a_rows_own_buttons_hide_lock_and_delete_it() {
    let mut app = App::new();
    let beta = app.row("Beta");
    let of = |app: &mut App, label: &str| {
        app.frame(vec![Event::PointerMoved(beta)]);
        app.rest();
        app.find(label, Some(beta.y))
    };
    let hide = of(&mut app, "Hide");
    app.click(hide);
    assert!(app.drawings()[1].hidden());
    let lock = of(&mut app, "Lock");
    app.click(lock);
    assert!(app.drawings()[1].locked());
    let unlock = of(&mut app, "Unlock");
    app.click(unlock);
    let delete = of(&mut app, "Delete");
    app.click(delete);
    assert_eq!(app.tree(), "Gamma Alpha");
}

#[test]
fn removing_a_group_with_a_locked_drawing_asks_and_does_what_is_answered() {
    for (answer, left) in [
        ("No, keep them", "G[Alpha] Beta"),
        ("Yes, remove them", "Beta"),
    ] {
        let mut app = App::new();
        app.click(app.row("Alpha"));
        app.button(app.row("Gamma"), PointerButton::Primary, primary());
        app.click(app.find("Create a group of drawings", None));
        let id = app.drawings().iter().find_map(|d| {
            d.filing()
                .and_then(|filing| filing.groups.first())
                .map(|group| group.id)
        });
        let renamed = groups::rename(app.drawings(), id.unwrap(), "G");
        app.workspace.charts[0].drawings = renamed;
        for drawing in &mut app.workspace.charts[0].drawings {
            if drawing.filing().unwrap().name == "Alpha" {
                drawing.set_locked(true);
            }
        }
        app.rest();
        app.click(app.row("G"));
        app.press(Key::Delete, Modifiers::NONE);
        assert_eq!(app.drawings().len(), 3, "nothing before the answer");
        app.click(app.find(answer, None));
        assert_eq!(app.tree(), left, "{answer}");
    }
}

#[test]
fn a_drawing_is_renamed_from_its_menu_and_return_opens_nothing() {
    let mut app = App::new();
    app.right_click(app.row("Beta"));
    app.click(app.entry("Rename"));
    app.frame(vec![Event::Text("Weekly high".to_owned())]);
    app.press(Key::Enter, Modifiers::NONE);
    assert_eq!(app.tree(), "Gamma Weekly high Alpha");
    assert!(!app.workspace.tools.properties_open());
}

#[test]
fn right_clicking_below_a_name_being_typed_opens_that_rows_menu() {
    let mut app = App::new();
    app.right_click(app.row("Gamma"));
    app.click(app.entry("Rename"));
    // Beta is the row right under the field.
    app.right_click(app.row("Beta"));
    app.click(app.entry("Delete"));
    assert_eq!(app.tree(), "Gamma Alpha", "Beta went, not the row under it");
}

#[test]
fn duplicate_from_the_menu() {
    let mut app = App::new();
    app.right_click(app.row("Beta"));
    app.click(app.entry("Duplicate"));
    assert_eq!(app.drawings().len(), 4);
}

/// A layout's chart and drawing ids start over, so the old selection would name other drawings.
#[test]
fn a_selection_does_not_follow_into_another_layout() {
    let mut app = App::new();
    assert!(app.workspace.save_named("Mine".to_owned(), None));
    let layout = app.workspace.load_saved_views()[0].id;
    app.click(app.row("Beta"));
    assert_eq!(app.selected(), [2]);

    app.workspace.request_open_saved_view(layout, &app.ctx);
    // The reopened chart shows the same drawings under the same ids.
    app.chart = app.workspace.charts[0].id;
    app.workspace.charts[0].candles = (0..40).map(|i| candle(i * 60_000, 1.5)).collect();
    app.rest();
    assert_eq!(app.selected(), [0u64; 0]);
    app.press(Key::Delete, Modifiers::NONE);
    assert_eq!(app.tree(), "Gamma Beta Alpha");
}

#[test]
fn a_duplicate_asked_for_while_the_chart_loads_is_not_made_later() {
    let mut app = App::new();
    let candles = std::mem::take(&mut app.workspace.charts[0].candles);
    app.rest();
    assert!(app.workspace.context.duplicate_greyed());
    app.right_click(app.row("Beta"));
    app.click(app.entry("Duplicate"));
    app.workspace.charts[0].candles = candles;
    app.rest();
    assert_eq!(app.tree(), "Gamma Beta Alpha");
}

/// Alpha is the only drawing of its group; picking it is not picking the group.
#[test]
fn the_only_drawing_of_a_group_moves_as_a_drawing_with_others() {
    let mut app = App::new();
    app.click(app.row("Alpha"));
    app.click(app.find("Create a group of drawings", None));
    app.click(app.row("Alpha"));
    app.button(app.row("Gamma"), PointerButton::Primary, primary());
    let above = app.row("Beta") - egui::vec2(0.0, 10.0);
    app.drag(app.row("Gamma"), above);
    assert_eq!(app.tree(), "Gamma Alpha Beta");
}

#[test]
fn a_group_picked_by_its_row_moves_as_a_group_with_others() {
    let mut app = App::new();
    app.click(app.row("Alpha"));
    app.click(app.find("Create a group of drawings", None));
    app.click(app.row("Group 1"));
    app.button(app.row("Gamma"), PointerButton::Primary, primary());
    let above = app.row("Beta") - egui::vec2(0.0, 10.0);
    app.drag(app.row("Gamma"), above);
    assert_eq!(app.tree(), "Gamma Group 1[Alpha] Beta");
}

#[test]
fn a_shift_range_over_a_group_takes_the_group() {
    let mut app = App::new();
    app.click(app.row("Beta"));
    app.click(app.find("Create a group of drawings", None));
    app.click(app.row("Gamma"));
    app.button(app.row("Alpha"), PointerButton::Primary, Modifiers::SHIFT);
    app.click(app.find("Create a group of drawings", None));
    assert!(
        app.tree().starts_with("Group 2[Gamma Group 1[Beta] Alpha]"),
        "{}",
        app.tree()
    );
}

#[test]
fn a_selection_made_elsewhere_is_of_drawings() {
    let mut app = App::new();
    app.click(app.row("Alpha"));
    app.click(app.find("Create a group of drawings", None));
    // As clicks on the chart: another drawing, then the grouped one.
    for ids in [vec![2], vec![1]] {
        app.workspace.select_drawings(app.chart, ids);
        app.rest();
    }
    app.click(app.find("Create a group of drawings", None));
    assert_eq!(app.tree(), "Gamma Beta Group 1[Group 2[Alpha]]");
}

/// The Delete key on a group picked as one asks about its locked drawing, as the trash does; on
/// the drawing itself it leaves it.
#[test]
fn the_delete_key_asks_about_the_one_locked_drawing_of_a_picked_group() {
    for (row, asked) in [("Group 1", true), ("Alpha", false)] {
        let mut app = App::new();
        app.click(app.row("Alpha"));
        app.click(app.find("Create a group of drawings", None));
        app.workspace.charts[0].drawings[0].set_locked(true);
        app.rest();
        app.click(app.row(row));
        app.press(Key::Delete, Modifiers::NONE);
        assert_eq!(app.drawings().len(), 3, "{row}");
        assert_eq!(app.workspace.tools.locked_removal.is_some(), asked, "{row}");
    }
}

#[test]
fn remove_all_drawings_asks_about_the_locked_ones() {
    let mut app = App::new();
    app.workspace.charts[0].drawings[0].set_locked(true);
    app.workspace.tools.ask_to_remove_all(app.chart);
    app.rest();
    app.click(app.find("Remove All", None));
    assert_eq!(app.drawings().len(), 3, "nothing before the answer");
    app.click(app.find("No, keep them", None));
    assert_eq!(app.tree(), "Alpha");
}
