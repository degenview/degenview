//! The bar at the top of the panel: the transport buttons, then what the session is doing, and at
//! the right a note, what renews the session and the close button.

use eframe::egui::{self, Align, Color32, Layout, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

use super::{View, toolbar};
use crate::i18n::tr;
use crate::pine_studio::debug::run::Phase;
use crate::pine_studio::debug::{Notice, PanelAction};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{DebugCommand, PausedSnapshot, StopReason};

/// The most of the controls bar a note may take.
const NOTICE_SHARE: f32 = 0.4;
/// Room left of the buttons below which the status is left out, and below which it is a dot.
const DOT_ROOM: f32 = 30.0;
const TEXT_ROOM: f32 = 110.0;

pub(super) fn show(ui: &mut Ui, rect: Rect, view: View<'_>, actions: &mut Vec<PanelAction>) {
    ui.painter().rect_filled(rect, 0.0, theme::chrome());
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    let inner = rect.shrink2(vec2(8.0, 0.0));
    // The right side is drawn first so the status text on the left knows where to stop.
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::right_to_left(Align::Center)),
    );
    session_buttons(&mut right, view, actions);
    if let Some(notice) = view.notice {
        note(&mut right, notice, inner.width() * NOTICE_SHARE);
    }
    let limit = right.min_rect().left() - 8.0;

    let mut left = ui.new_child(
        UiBuilder::new()
            .max_rect(Rect::from_min_max(
                inner.min,
                pos2(limit.max(inner.min.x), inner.max.y),
            ))
            .layout(Layout::left_to_right(Align::Center)),
    );
    left.spacing_mut().item_spacing.x = 4.0;
    for command in toolbar::transport(&mut left, view.run) {
        actions.push(PanelAction::Command(command));
    }
    status(&mut left, view, limit);
}

/// Close, and Restart when the script was edited since the session began.
fn session_buttons(ui: &mut Ui, view: View<'_>, actions: &mut Vec<PanelAction>) {
    ui.spacing_mut().item_spacing.x = 8.0;
    if icons::button(
        ui,
        Icon::Xmark,
        22.0,
        theme::text_secondary(),
        tr!("Close the debugger panel"),
    )
    .clicked()
    {
        actions.push(PanelAction::Close);
    }
    if view.out_of_date && view.run.is_some() {
        let response = kit::push_button(
            ui,
            Some(Icon::Restart),
            tr!("Restart on the new code"),
            true,
        )
        .on_hover_text(tr!(
            "The script was edited after this session began; it is still running the old text."
        ));
        if response.clicked() {
            actions.push(PanelAction::Command(DebugCommand::Restart));
        }
    }
}

fn note(ui: &mut Ui, notice: &Notice, max_width: f32) {
    let color = if notice.error {
        theme::syntax::string()
    } else {
        theme::text_secondary()
    };
    ui.scope(|ui| {
        ui.set_max_width(max_width);
        ui.add(
            egui::Label::new(kit::text(
                notice.text.clone(),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                color,
            ))
            .truncate(),
        )
        .on_hover_text(notice.text.clone());
    });
}

/// What the session is doing, as far as there is room for it left of `limit`.
fn status(ui: &mut Ui, view: View<'_>, limit: f32) {
    let room = limit - ui.next_widget_position().x;
    if room < DOT_ROOM {
        return;
    }
    ui.add_space(6.0);
    let (separator, _) = ui.allocate_exact_size(vec2(1.0, 16.0), Sense::hover());
    ui.painter().line_segment(
        [separator.center_top(), separator.center_bottom()],
        Stroke::new(1.0, kit::hairline()),
    );
    ui.add_space(6.0);
    let (color, text) = headline(Phase::of(view.run));
    let (dot, response) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
    ui.painter().circle_filled(dot.center(), 4.0, color);
    // Too narrow for words: the dot alone, and the words on hover.
    if room < TEXT_ROOM {
        response.on_hover_text(text);
        return;
    }
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(kit::text(
            text.clone(),
            kit::size::BODY - 0.5,
            kit::MEDIUM,
            theme::text_primary(),
        ))
        .truncate(),
    )
    .on_hover_text(text);
}

/// What the session is doing: its colour, and the words.
fn headline(phase: Phase<'_>) -> (Color32, String) {
    let resting = theme::text_tertiary();
    match phase {
        Phase::Idle => (
            resting,
            tr!(
                "Not debugging — press ▶ to run to a breakpoint, or step to start at the first line"
            )
            .to_owned(),
        ),
        Phase::Starting => (resting, tr!("Starting…").to_owned()),
        Phase::Running => (kit::GREEN, tr!("Running").to_owned()),
        Phase::Pausing => (theme::editor_debug_line(), tr!("Pausing…").to_owned()),
        Phase::Paused(shown) => {
            let snapshot = &shown.snapshot;
            let color = match snapshot.stop.reason {
                StopReason::Exception(_) => theme::editor_breakpoint(),
                _ => theme::editor_debug_line(),
            };
            (color, stop_text(snapshot))
        }
        Phase::Stopping => (resting, tr!("Stopping…").to_owned()),
        Phase::Stopped => (resting, tr!("Stopped").to_owned()),
        Phase::Finished => (
            kit::GREEN,
            tr!("Finished — the script ran to the end of the bars").to_owned(),
        ),
        Phase::Failed(Some(error)) => (
            theme::editor_breakpoint(),
            tr!(
                "{code}: {message}",
                code = error.code,
                message = error.message
            ),
        ),
        Phase::Failed(None) => (
            theme::editor_breakpoint(),
            tr!("The script failed").to_owned(),
        ),
    }
}

/// Why the script is stopped, and where.
fn stop_text(snapshot: &PausedSnapshot) -> String {
    let stop = &snapshot.stop;
    let line = stop.location.map(|location| location.line);
    match (&stop.reason, line) {
        (StopReason::Breakpoint(_), Some(line)) => {
            tr!("Paused on a breakpoint at line {line}", line = line)
        }
        (StopReason::Breakpoint(_), None) => tr!("Paused on a breakpoint").to_owned(),
        (StopReason::Step, Some(line)) => tr!("Paused at line {line}", line = line),
        (StopReason::Step, None) => tr!("Paused").to_owned(),
        (StopReason::Pause, Some(line)) => tr!("Paused by request at line {line}", line = line),
        (StopReason::Pause, None) => tr!("Paused by request").to_owned(),
        (StopReason::Bar, _) => tr!("Paused at the start of bar {bar}", bar = stop.bar_index),
        (StopReason::Exception(error), Some(line)) => tr!(
            "{code} at line {line}: {message}",
            code = error.code,
            line = line,
            message = error.message
        ),
        (StopReason::Exception(error), None) => tr!(
            "{code}: {message}",
            code = error.code,
            message = error.message
        ),
    }
}
