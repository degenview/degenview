//! Pictures of the debugger's panel alone in every state of a session, wide and narrow, in both
//! themes. The session is only read when a picture asks for it, so a state that passes in a moment
//! (starting, pausing, stopping) stands still. Run by hand:
//! `DEGENVIEW_GALLERY_DIR=… cargo test --lib debug::panel_gallery -- --ignored`.

use eframe::egui;

use super::marks::GutterEvent;
use super::session_tests::{Desk, SOURCE};
use super::{BreakpointEdit, PanelAction, StartMode, panel};
use crate::pine_studio::library::prefs::LayoutPrefs;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{self, AppTheme};
use degenview_pine::debug::{DebugCommand, HitRule};

struct Shot {
    desk: Desk,
    screen: Screen,
    prefs: LayoutPrefs,
    name: String,
}

impl Shot {
    fn new(theme: AppTheme, size: egui::Vec2, name: String) -> Self {
        let screen = Screen::new(size);
        theme::apply(&screen.ctx, theme);
        let prefs = LayoutPrefs {
            debug_sections: 0b1111,
            ..LayoutPrefs::default()
        };
        Self {
            desk: Desk::new(),
            screen,
            prefs,
            name,
        }
    }

    /// One frame of the panel; what it asks for is done, but for the session's commands.
    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        theme::sync(&self.screen.ctx);
        let Self {
            desk,
            screen,
            prefs,
            ..
        } = self;
        let mut actions = Vec::new();
        let output = screen.run(events, |ui| {
            let out_of_date = desk.panel.is_out_of_date(&desk.source);
            actions = panel::show(ui, &mut desk.panel, prefs, &desk.source, out_of_date);
        });
        for action in actions {
            desk.act(action);
        }
        output
    }

    fn save(&mut self, label: &str) {
        self.save_after(label, Vec::new());
    }

    fn save_after(&mut self, label: &str, events: Vec<egui::Event>) {
        self.frame(events);
        for _ in 0..3 {
            self.frame(Vec::new());
        }
        let output = self.frame(Vec::new());
        self.screen
            .save(&format!("debug-panel-{label}-{}", self.name), output);
    }

    /// Where the row that says `word` is.
    fn at(&mut self, word: &str) -> egui::Pos2 {
        let output = self.frame(Vec::new());
        let rect = Screen::rect_of(&output, word).unwrap_or_else(|| panic!("no {word:?}"));
        rect.center()
    }

    fn settle(&mut self) {
        for _ in 0..10 {
            self.frame(Vec::new());
            self.desk.panel.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn states(&mut self) {
        self.save("empty");

        // Breakpoints of every kind, watches, and a run that is not there yet.
        for line in [5, 9, 10, 11] {
            self.desk.toggle(line);
        }
        self.desk
            .edit(2, BreakpointEdit::Condition("bar_index > 20".into()));
        self.desk.edit(2, BreakpointEdit::Hit(HitRule::EveryNth(3)));
        self.desk.edit(
            3,
            BreakpointEdit::LogMessage(Some("Bar {bar_index}".into())),
        );
        self.desk
            .edit(4, BreakpointEdit::Condition("ta.sma(close, 5) > 1".into()));
        for watch in ["close - open", "levels", "ta.sma(close, 5)"] {
            self.desk.act(PanelAction::AddWatch(watch.into()));
        }
        self.desk.act(PanelAction::Evaluate("close".into()));
        self.save("idle");
        self.desk.toggle(7);
        self.save("refused-line");
        self.desk.start(StartMode::Run);
        self.save("starting");

        self.desk.paused();
        self.settle();
        self.desk.act(PanelAction::Evaluate("x + 1".into()));
        self.settle();
        self.desk.act(PanelAction::Evaluate("close[1]".into()));
        self.save("paused-and-asked");
        self.settle();
        self.desk.act(PanelAction::BreakOnBar("12".into()));
        self.save("paused");
        let caller = self.desk.panel.stack().last().unwrap().index;
        self.desk.act(PanelAction::SelectFrame(caller));
        self.settle();
        let reference = self.desk.reference("levels");
        self.desk.act(PanelAction::ToggleRow {
            key: "levels".into(),
            reference: reference.clone(),
        });
        self.desk.act(PanelAction::ToggleRow {
            key: "watch:1".into(),
            reference,
        });
        self.desk.act(PanelAction::Cursor("levels".into()));
        self.settle();
        self.save("caller-frame");
        self.pointed_at();

        assert!(self.desk.panel.command(DebugCommand::Continue));
        self.save("running");
        assert!(self.desk.panel.command(DebugCommand::Pause));
        self.save("pausing");
        self.desk.paused();
        self.settle();
        self.save("stopped-again");
        self.desk
            .write(&SOURCE.replacen("value = calculate(close)\n", "", 1));
        self.desk.panel.picking_bar = true;
        self.desk.act(PanelAction::BreakOnBar("99999".into()));
        self.save("edited-and-picking");
        self.desk.panel.picking_bar = false;
        assert!(self.desk.panel.command(DebugCommand::Stop));
        self.save("stopping");
        self.desk.ended();
        self.save("stopped");

        // To the end, and into an error.
        self.desk.write(SOURCE);
        self.desk.act(PanelAction::EnableAllBreakpoints(false));
        self.desk.act(PanelAction::ClearBarBreak);
        self.desk.start(StartMode::Run);
        self.desk.ended();
        self.save("finished");
        self.desk.write(
            "//@version=6\nindicator(\"T\")\narr = array.new_float(1)\nx = array.get(arr, 5)\nplot(x)\n",
        );
        self.desk.start(StartMode::Run);
        self.desk.paused();
        self.settle();
        self.save("error");
        assert!(self.desk.panel.command(DebugCommand::Stop));
        self.desk.ended();
        self.save("failed");
        self.desk.write("//@version=6\nx = (");
        self.desk.start(StartMode::Run);
        self.save("not-started");
    }

    /// What the pointer and the editors of the rows add to the picture.
    fn pointed_at(&mut self) {
        let click = |at, button, pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for (label, word) in [
            ("breakpoint", "Line 9"),
            ("watch", "close - open"),
            ("frame", "Main Script"),
        ] {
            let at = self.at(word);
            self.save_after(
                &format!("hover-{label}"),
                vec![egui::Event::PointerMoved(at)],
            );
            for pressed in [true, false] {
                self.frame(vec![click(at, egui::PointerButton::Secondary, pressed)]);
            }
            self.save(&format!("menu-{label}"));
            self.frame(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            self.frame(vec![egui::Event::PointerGone]);
        }
        self.desk.panel.ui.editing_watch = Some((0, "close - o".into()));
        self.save("editing-watch");
        self.desk.panel.ui.editing_watch = None;
        for (label, line) in [("hits", 9), ("logpoint", 10), ("invalid", 11)] {
            self.desk.panel.gutter(GutterEvent::Edit { line });
            self.save(&format!("editor-{label}"));
        }
        let editor = self.desk.panel.ui.editor.as_mut().unwrap();
        editor.condition = "close >".into();
        editor.count = "none".into();
        editor.hit = super::HitKind::EveryNth;
        editor.is_logpoint = true;
        self.save("editor-mistakes");
        let editor = self.desk.panel.ui.editor.as_mut().unwrap();
        editor.message = "{close".into();
        self.save("editor-mistaken-message");
        self.desk.panel.ui.editor = None;
    }
}

#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_panel_in_every_state() {
    if gallery_dir().is_none() {
        return;
    }
    for (theme_name, theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (layout, size) in [
            ("wide", egui::vec2(1000.0, 980.0)),
            ("narrow", egui::vec2(420.0, 1300.0)),
        ] {
            Shot::new(theme, size, format!("{layout}-{theme_name}")).states();
        }
    }
}
