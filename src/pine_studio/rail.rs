//! The rail down the right edge of the code editor: the assistant, profiler and debugger, then
//! Create Alert. It spans the whole editor column (code, console, assistant and debugger panels).
//! Icons only, on the shared bar engine's column ([`bar::show_column`]), so its buttons look like the top bar's.

use super::commands::Cmd;
use super::library::prefs::LayoutPrefs;
use super::{ai, debug, profiler};
use crate::i18n::tr;
use crate::model::pine::script::ScriptId;
use crate::ui::icons::Icon;
use crate::ui::kit::bar::{self, Button, Item};
use crate::ui::theme;
use eframe::egui::{self, Ui};
use std::cell::RefCell;

/// The panel's width with the separator egui draws on its inner edge, which leaves 4 pt either
/// side of a 32 pt icon button.
pub(super) const WIDTH: f32 = 41.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RailAction {
    ToggleAssistant,
    ToggleProfiler,
    ToggleDebugger,
    CreateAlert,
}

impl RailAction {
    /// The command for a click. `None` for Create Alert with no script open, which the button
    /// does not offer.
    fn command(self, state: &RailState) -> Option<Cmd> {
        Some(match self {
            Self::ToggleAssistant => Cmd::ToggleAiPanel,
            Self::ToggleProfiler => Cmd::ProfilerToggle,
            Self::ToggleDebugger => Cmd::ToggleDebugPanel,
            Self::CreateAlert => Cmd::CreateAlert(state.alert_script.clone()?),
        })
    }
}

type RailItem = Item<RailAction, ()>;
type RailButton = Button<RailAction, ()>;

/// What the rail shows, from the studio's state.
pub(super) struct RailState {
    pub(super) debugger_open: bool,
    pub(super) assistant_open: bool,
    pub(super) profiler: profiler::Status,
    /// The open script, when it is one an alert can watch (not a library).
    pub(super) alert_script: Option<ScriptId>,
}

impl RailState {
    pub(super) fn new(
        prefs: &LayoutPrefs,
        profiler: profiler::Status,
        alert_script: Option<ScriptId>,
    ) -> Self {
        Self {
            debugger_open: prefs.debug_open,
            assistant_open: prefs.ai_open,
            profiler,
            alert_script,
        }
    }
}

#[cfg(test)]
impl RailState {
    /// Every panel closed, the profiler off.
    pub(in crate::pine_studio) fn idle() -> Self {
        Self {
            debugger_open: false,
            assistant_open: false,
            profiler: profiler::Status::Off,
            alert_script: None,
        }
    }
}

fn items(state: &RailState) -> Vec<RailItem> {
    vec![
        Item::Button(ai::panel::panel_button(
            state.assistant_open,
            RailAction::ToggleAssistant,
        )),
        Item::Button(profiler::ui::toolbar_button(
            &state.profiler,
            RailAction::ToggleProfiler,
        )),
        Item::Button(debug::panel::panel_button(
            state.debugger_open,
            RailAction::ToggleDebugger,
        )),
        Item::Separator,
        Item::Button(
            RailButton::new("create-alert", tr!("Create Alert"))
                .icon(Icon::BellPlus)
                .enabled(state.alert_script.is_some())
                .on_click(RailAction::CreateAlert),
        ),
    ]
}

/// Draws the rail at the right edge of `ui` and then `editor` in what is left of it. What the
/// buttons ask for is pushed to `cmds`.
pub(super) fn show(
    ui: &mut Ui,
    state: &RailState,
    cmds: &RefCell<Vec<Cmd>>,
    editor: impl FnOnce(&mut Ui),
) {
    let actions = egui::Panel::right("pine-studio-rail")
        .exact_size(WIDTH)
        .resizable(false)
        .frame(egui::Frame::new().fill(theme::chrome()))
        .show(ui, |ui| {
            bar::show_column(ui, &items(state), |_, (), _, _| {})
        })
        .inner;
    cmds.borrow_mut().extend(
        actions
            .into_iter()
            .filter_map(|action| action.command(state)),
    );
    editor(ui);
}

/// The middle of the `n`th button of a rail whose panel spans `from_top` to the bottom of a
/// window `width` wide, for the tests that click it.
#[cfg(test)]
pub(super) fn button_centre(width: f32, from_top: f32, n: usize) -> egui::Pos2 {
    let ctx = egui::Context::default();
    let mut placed = Vec::new();
    let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
        placed = bar::column_geometry(ui, &items(&RailState::idle()));
    });
    frame.textures_delta.clear();
    egui::pos2(
        width - (WIDTH - 1.0) / 2.0,
        from_top + (placed[n].from + placed[n].to) / 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, PointerButton, Pos2, Rect, vec2};

    const WINDOW: egui::Vec2 = vec2(600.0, 500.0);

    /// The rail alone in a window, over a body that records it was given the rest of the room.
    struct Harness {
        ctx: egui::Context,
        time: f64,
        body: Option<Rect>,
        script: Option<ScriptId>,
    }

    impl Harness {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                time: 0.0,
                body: None,
                script: None,
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> Vec<Cmd> {
            self.time += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let cmds = RefCell::new(Vec::new());
            let body = &mut self.body;
            let state = RailState {
                alert_script: self.script.clone(),
                ..RailState::idle()
            };
            let mut frame = self.ctx.run_ui(raw, |ui| {
                show(ui, &state, &cmds, |ui| {
                    *body = Some(ui.available_rect_before_wrap())
                });
            });
            frame.textures_delta.clear();
            cmds.into_inner()
        }

        fn click(&mut self, at: Pos2) -> Vec<Cmd> {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![]);
            self.frame(vec![Event::PointerMoved(at)]);
            self.frame(vec![press(true)]);
            let mut cmds = self.frame(vec![press(false)]);
            cmds.extend(self.frame(vec![]));
            cmds
        }
    }

    fn centre_of(n: usize) -> Pos2 {
        button_centre(WINDOW.x, 0.0, n)
    }

    #[test]
    fn clicking_a_button_pushes_its_command() {
        for (n, expected) in [
            (0, Cmd::ToggleAiPanel),
            (1, Cmd::ProfilerToggle),
            (2, Cmd::ToggleDebugPanel),
        ] {
            let cmds = Harness::new().click(centre_of(n));
            assert_eq!(cmds.len(), 1, "button {n}");
            assert_eq!(
                std::mem::discriminant(&cmds[0]),
                std::mem::discriminant(&expected),
                "button {n}"
            );
        }
    }

    #[test]
    fn create_alert_sits_below_a_separator_and_asks_for_the_open_script() {
        let mut harness = Harness::new();
        harness.script = Some("a".to_owned());
        let cmds = harness.click(centre_of(3));
        assert!(
            matches!(cmds.as_slice(), [Cmd::CreateAlert(id)] if id == "a"),
            "{} commands",
            cmds.len()
        );
    }

    #[test]
    fn create_alert_does_nothing_with_no_script_to_watch() {
        assert!(Harness::new().click(centre_of(3)).is_empty());
    }
}
