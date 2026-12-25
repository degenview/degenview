//! The transport buttons that sit in the Pine Studio's toolbar.

use eframe::egui::{Color32, Sense, Ui, vec2};

use crate::i18n::tr;
use crate::pine_studio::debug::DebugCommand;
use crate::pine_studio::debug::DebugPanel;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::kit::bar;
use crate::ui::shortcut;
use crate::ui::theme;

/// One transport button. A command that does not apply is drawn faint and still names itself.
fn button(ui: &mut Ui, icon: Icon, color: Color32, enabled: bool, tooltip: &str) -> bool {
    if enabled {
        return icons::button(ui, icon, 28.0, color, tooltip).clicked();
    }
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    response.on_hover_text(tooltip);
    icons::paint(
        ui.painter(),
        eframe::egui::Rect::from_center_size(rect.center(), vec2(28.0 * 0.62, 28.0 * 0.62)),
        icon,
        theme::text_tertiary().gamma_multiply(0.55),
    );
    false
}

/// The toolbar's debugger button: shows or hides the panel under the editor, lit while it shows.
pub fn panel_button<A, M>(panel_open: bool, on_click: A) -> bar::Button<A, M> {
    let tip = if panel_open {
        tr!("Hide the debugger")
    } else {
        tr!("Show the debugger: controls, breakpoints, variables, watches")
    };
    bar::Button::new("debugger", tip)
        .icon(Icon::Bug)
        .active(panel_open)
        .on_click(on_click)
}

/// The transport buttons and what the session is doing. Returns the commands pressed.
pub fn transport(ui: &mut Ui, panel: &DebugPanel) -> Vec<DebugCommand> {
    let mut commands = Vec::new();
    let (continue_tip, continue_icon) = if panel.would_start() {
        (
            shortcut::DEBUG_CONTINUE.hint(tr!("Start debugging")),
            Icon::PlayFill,
        )
    } else {
        (
            shortcut::DEBUG_CONTINUE.hint(tr!("Continue")),
            Icon::PlayFill,
        )
    };
    let steps = [
        (
            DebugCommand::Continue,
            continue_icon,
            kit::GREEN,
            continue_tip,
        ),
        (
            DebugCommand::Pause,
            Icon::PauseFill,
            theme::text_primary(),
            shortcut::DEBUG_PAUSE.hint(tr!("Pause at the next statement")),
        ),
        (
            DebugCommand::StepOver,
            Icon::StepOver,
            theme::text_primary(),
            shortcut::DEBUG_STEP_OVER.hint(tr!(
                "Step over: run this statement and stop at the next one"
            )),
        ),
        (
            DebugCommand::StepInto,
            Icon::StepInto,
            theme::text_primary(),
            shortcut::DEBUG_STEP_INTO.hint(tr!("Step into a function call")),
        ),
        (
            DebugCommand::StepOut,
            Icon::StepOut,
            theme::text_primary(),
            shortcut::DEBUG_STEP_OUT.hint(tr!("Step out: run until the function returns")),
        ),
        (
            DebugCommand::StepBar,
            Icon::StepBar,
            theme::text_primary(),
            shortcut::DEBUG_STEP_BAR
                .hint(tr!("Step bar: run to the first statement of the next bar")),
        ),
        (
            DebugCommand::Restart,
            Icon::Restart,
            theme::text_primary(),
            shortcut::DEBUG_RESTART.hint(tr!("Restart on the current code")),
        ),
        (
            DebugCommand::Stop,
            Icon::StopFill,
            kit::RED,
            shortcut::DEBUG_STOP.hint(tr!("Stop debugging")),
        ),
    ];
    for (command, icon, color, tip) in steps {
        if command == DebugCommand::StepBar && !panel.has_bar_controls() {
            continue;
        }
        let enabled = panel.allows(command);
        if button(ui, icon, color, enabled, &tip) {
            commands.push(command);
        }
        if command == DebugCommand::Pause {
            ui.add_space(4.0);
        }
    }
    commands
}
