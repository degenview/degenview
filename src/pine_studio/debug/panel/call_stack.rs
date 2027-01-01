//! The call stack section: who called whom where the script is stopped.

use eframe::egui::{Rect, Sense, Ui, pos2, vec2};

use crate::i18n::tr;
use crate::pine_studio::debug::PanelAction;
use crate::pine_studio::debug::run::Shown;
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{FrameInfo, FrameKind};

use super::widgets::{ROW, placeholder};

pub fn show(ui: &mut Ui, shown: Option<&Shown>, actions: &mut Vec<PanelAction>) {
    let Some(shown) = shown else {
        placeholder(
            ui,
            tr!("No call stack"),
            tr!("It shows who called whom when the script is stopped."),
        );
        return;
    };
    for frame in &shown.snapshot.stack {
        let selected = frame.index == shown.frame;
        let innermost = frame.index == shown.snapshot.frame;
        frame_row(ui, frame, selected, innermost, actions);
    }
}

fn frame_row(
    ui: &mut Ui,
    frame: &FrameInfo,
    selected: bool,
    innermost: bool,
    actions: &mut Vec<PanelAction>,
) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW + 2.0), Sense::click());
    if selected {
        ui.painter()
            .rect_filled(rect, 0.0, theme::selected_tint(false));
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, theme::ink(8));
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(rect.left() + 15.0, rect.center().y), vec2(11.0, 11.0)),
        match frame.kind {
            FrameKind::Security { .. } => Icon::Switch,
            _ if innermost => Icon::PlayFill,
            _ => Icon::ChevronRight,
        },
        if innermost {
            theme::editor_debug_line()
        } else {
            theme::text_tertiary()
        },
    );
    let library = matches!(frame.kind, FrameKind::Library { .. });
    let line = frame
        .location
        .map(|location| tr!("line {line}", line = location.line))
        .unwrap_or_default();
    let line_galley = kit::galley(
        ui,
        &line,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_tertiary(),
        90.0,
    );
    let line_width = line_galley.size().x;
    ui.painter().galley(
        pos2(
            rect.right() - 10.0 - line_width,
            rect.center().y - line_galley.size().y / 2.0,
        ),
        line_galley,
        theme::text_tertiary(),
    );
    let label = kit::galley(
        ui,
        &frame.label,
        kit::size::BODY - 0.5,
        if innermost {
            kit::SEMIBOLD
        } else {
            kit::REGULAR
        },
        if library {
            theme::text_tertiary()
        } else {
            theme::text_primary()
        },
        rect.width() - 40.0 - line_width,
    );
    ui.painter().galley(
        pos2(rect.left() + 28.0, rect.center().y - label.size().y / 2.0),
        label,
        theme::text_primary(),
    );
    let response = response.on_hover_text(match frame.kind {
        FrameKind::Library { .. } => {
            tr!("A library function: it is stepped over, not into.")
        }
        FrameKind::Security { .. } => {
            tr!("The expression of a request.security() runs on its own bars, in its own state.")
        }
        _ => tr!("Show this frame's variables and watches"),
    });
    if response.clicked() {
        actions.push(PanelAction::SelectFrame(frame.index));
    }
}
