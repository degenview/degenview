//! The breakpoints section: a row for each, with its switch, its rules and its hits.

use eframe::egui::{self, Align, Align2, FontId, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::i18n::{tr, tr_c};
use crate::pine_studio::debug::state::StoredBreakpoint;
use crate::pine_studio::debug::{DebugPanel, PanelAction, PanelUi};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::BreakpointState;

use super::breakpoint_editor::breakpoint_editor;
use super::widgets::{ROW, pill, placeholder};

pub fn breakpoints(
    ui: &mut Ui,
    panel: &DebugPanel,
    statuses: &[(u64, BreakpointState)],
    source: &str,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    if panel.state.breakpoints.is_empty() {
        placeholder(
            ui,
            tr!("No breakpoints"),
            tr!(
                "Click a line number to stop there, or press the breakpoint key on the caret's line."
            ),
        );
        return;
    }
    for stored in &panel.state.breakpoints {
        let status = statuses
            .iter()
            .find(|(id, _)| *id == stored.spec.id)
            .map(|(_, status)| status);
        breakpoint_row(ui, panel, stored, status, source, state, actions);
        if state
            .editor
            .as_ref()
            .is_some_and(|editor| editor.id == stored.spec.id)
        {
            breakpoint_editor(ui, state, actions);
        }
    }
}

fn hits_text(rule: degenview_pine::debug::HitRule) -> Option<String> {
    use degenview_pine::debug::HitRule;
    match rule {
        HitRule::Always => None,
        HitRule::Equals(n) => Some(tr!("hit #{n}", n = n)),
        HitRule::EveryNth(n) => Some(tr!("every {n}", n = n)),
        HitRule::GreaterThan(n) => Some(tr!("after {n}", n = n)),
    }
}

fn breakpoint_row(
    ui: &mut Ui,
    panel: &DebugPanel,
    stored: &StoredBreakpoint,
    status: Option<&BreakpointState>,
    source: &str,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let spec = &stored.spec;
    let problem = match status {
        _ if stored.unresolved => {
            Some(tr!("Its line was deleted. Remove it, or set it again.").to_owned())
        }
        Some(BreakpointState::Unresolved(reason)) => Some(reason.clone()),
        Some(BreakpointState::Invalid(reason)) => Some(reason.clone()),
        _ => None,
    };
    let height = if problem.is_some() {
        ROW + 14.0
    } else {
        ROW + 2.0
    };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 0.0, theme::ink(8));
    }
    // The switch: a dot that is on, off, or cannot be.
    let dot = pos2(rect.left() + 16.0, rect.top() + (ROW + 2.0) / 2.0);
    let dot_hit = Rect::from_center_size(dot, vec2(20.0, 20.0));
    let toggle = ui.interact(
        dot_hit,
        ui.scope_id().with(("bp-toggle", spec.id)),
        Sense::click(),
    );
    let live = spec.enabled && problem.is_none();
    let color = if live {
        theme::editor_breakpoint()
    } else {
        theme::editor_breakpoint_muted()
    };
    if spec.log_message.is_some() {
        let r = 5.0;
        let points = vec![
            dot + vec2(0.0, -r),
            dot + vec2(r, 0.0),
            dot + vec2(0.0, r),
            dot + vec2(-r, 0.0),
        ];
        if live {
            ui.painter()
                .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        } else {
            ui.painter()
                .add(egui::Shape::closed_line(points, Stroke::new(1.4, color)));
        }
    } else if live {
        ui.painter().circle_filled(dot, 4.6, color);
    } else {
        ui.painter()
            .circle_stroke(dot, 4.2, Stroke::new(1.4, color));
    }
    let toggle = toggle.on_hover_text(if spec.enabled {
        tr!("Disable breakpoint")
    } else {
        tr!("Enable breakpoint")
    });
    if toggle.clicked() {
        actions.push(PanelAction::SetBreakpointEnabled {
            id: spec.id,
            enabled: !spec.enabled,
        });
    }

    let center_y = rect.top() + (ROW + 2.0) / 2.0;
    let mut x = rect.left() + 32.0;
    let title = kit::galley(
        ui,
        &tr!("Line {line}", line = spec.line),
        kit::size::BODY - 0.5,
        kit::SEMIBOLD,
        if spec.enabled {
            theme::text_primary()
        } else {
            theme::text_tertiary()
        },
        120.0,
    );
    let title_width = title.size().x;
    ui.painter().galley(
        pos2(x, center_y - title.size().y / 2.0),
        title,
        theme::text_primary(),
    );
    x += title_width + 8.0;
    if spec.log_message.is_some() {
        x = pill(
            ui,
            x,
            center_y,
            tr_c!("logpoint tag", "log"),
            theme::syntax::function(),
        ) + 4.0;
    }
    if spec.condition.is_some() {
        x = pill(ui, x, center_y, "if", theme::syntax::number()) + 4.0;
    }
    if let Some(text) = hits_text(spec.hit) {
        x = pill(ui, x, center_y, &text, theme::syntax::keyword()) + 4.0;
    }
    let hits = panel
        .hits
        .iter()
        .find(|(id, _)| *id == spec.id)
        .map_or(0, |(_, hits)| *hits);
    let right_clip = rect.right() - 58.0;
    if let Some(line) = source.lines().nth(spec.line.saturating_sub(1)) {
        let clip = Rect::from_min_max(pos2(x, rect.top()), pos2(right_clip - 40.0, rect.bottom()));
        if clip.width() > 20.0 {
            ui.painter().with_clip_rect(clip).text(
                pos2(x, center_y),
                Align2::LEFT_CENTER,
                line.trim(),
                FontId::monospace(11.0),
                theme::text_tertiary(),
            );
        }
    }
    if hits > 0 {
        ui.painter().text(
            pos2(right_clip, center_y),
            Align2::RIGHT_CENTER,
            format!("{hits}×"),
            FontId::proportional(kit::size::SUBHEADLINE),
            theme::text_secondary(),
        );
    }
    if let Some(problem) = &problem {
        ui.painter()
            .with_clip_rect(Rect::from_min_max(
                pos2(rect.left() + 32.0, rect.top()),
                pos2(rect.right() - 8.0, rect.bottom()),
            ))
            .text(
                pos2(rect.left() + 32.0, rect.bottom() - 9.0),
                Align2::LEFT_CENTER,
                problem,
                FontId::proportional(kit::size::SUBHEADLINE),
                theme::syntax::string(),
            );
    }
    if response.hovered() || ui.rect_contains_pointer(rect) {
        let mut buttons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    rect.min,
                    pos2(rect.right() - 4.0, rect.top() + ROW + 2.0),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        buttons.spacing_mut().item_spacing.x = 0.0;
        if icons::button(
            &mut buttons,
            Icon::Xmark,
            20.0,
            theme::text_secondary(),
            tr!("Remove breakpoint"),
        )
        .clicked()
        {
            actions.push(PanelAction::RemoveBreakpoint(spec.id));
        }
        if icons::button(
            &mut buttons,
            Icon::Pencil,
            20.0,
            theme::text_secondary(),
            tr!("Edit breakpoint"),
        )
        .clicked()
        {
            state.toggle_editor(stored);
        }
    }
    let response = response.on_hover_text(tr!("Show this line"));
    if response.clicked() && !stored.unresolved {
        actions.push(PanelAction::GotoLine(spec.line));
    }
    egui::Popup::context_menu(&response)
        .frame(kit::menu_frame())
        .show(|ui| {
            let (edit, disable, enable, remove, remove_all) = (
                tr!("Edit Breakpoint…"),
                tr!("Disable Breakpoint"),
                tr!("Enable Breakpoint"),
                tr!("Remove Breakpoint"),
                tr!("Remove All Breakpoints"),
            );
            kit::menu_fit(ui, &[edit, disable, remove, remove_all]);
            ui.spacing_mut().item_spacing.y = 0.0;
            if kit::menu_item(ui, Icon::Pencil, edit, true, false) {
                state.toggle_editor(stored);
                ui.close();
            }
            let (icon, label) = if spec.enabled {
                (Icon::EyeSlash, disable)
            } else {
                (Icon::Eye, enable)
            };
            if kit::menu_item(ui, icon, label, true, false) {
                actions.push(PanelAction::SetBreakpointEnabled {
                    id: spec.id,
                    enabled: !spec.enabled,
                });
                ui.close();
            }
            if kit::menu_item(ui, Icon::Trash, remove, true, true) {
                actions.push(PanelAction::RemoveBreakpoint(spec.id));
                ui.close();
            }
            kit::menu_separator(ui);
            if kit::menu_item(ui, Icon::Trash, remove_all, true, true) {
                actions.push(PanelAction::RemoveAllBreakpoints);
                ui.close();
            }
        });
}
