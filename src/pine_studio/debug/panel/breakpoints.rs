//! The breakpoints section: a row for each, with its switch, its rules and its hits.

use std::borrow::Cow;

use eframe::egui::{self, Align2, FontId, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::i18n::{tr, tr_c};
use crate::pine_studio::debug::PanelAction;
use crate::pine_studio::debug::marks::MarkKind;
use crate::pine_studio::debug::state::StoredBreakpoint;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{BreakpointState, HitRule};

use super::widgets::{ROW, RowButton, pill, placeholder, row_buttons};
use super::{Context, PanelUi, View, breakpoint_editor};

/// The height of a row's first line; what is wrong with a breakpoint is written below it.
const LINE: f32 = ROW + 2.0;
const PROBLEM: f32 = 12.0;
/// Where a row's words start, right of its switch.
const TEXT_LEFT: f32 = 32.0;
/// The room at the right kept for the buttons that appear under the pointer.
const BUTTONS: f32 = 58.0;

pub(super) fn show(ui: &mut Ui, context: &mut Context<'_>) {
    let view = context.view;
    if view.state.breakpoints.is_empty() {
        placeholder(
            ui,
            tr!("No breakpoints"),
            tr!(
                "Click a line number to stop there, or press the breakpoint key on the caret's line."
            ),
        );
        return;
    }
    for stored in &view.state.breakpoints {
        let row = Row::new(view, stored);
        row.show(ui, context.state, context.actions);
        if let Some(editor) = context.state.editor_of(stored.spec.id) {
            breakpoint_editor::show(ui, editor, context.actions);
        }
    }
}

/// What a row says of its breakpoint.
struct Row<'a> {
    stored: &'a StoredBreakpoint,
    /// Why it cannot stop the script.
    problem: Option<Cow<'a, str>>,
    hits: u64,
    /// The line of the script it is on.
    code: Option<&'a str>,
}

impl<'a> Row<'a> {
    fn new(view: View<'a>, stored: &'a StoredBreakpoint) -> Self {
        let spec = &stored.spec;
        let problem: Option<Cow<'_, str>> = if stored.unresolved {
            Some(tr!("Its line was deleted. Remove it, or set it again.").into())
        } else {
            match view.lines.status(spec.id) {
                Some(BreakpointState::Unresolved(reason) | BreakpointState::Invalid(reason)) => {
                    Some(reason.into())
                }
                _ => None,
            }
        };
        Self {
            stored,
            problem,
            hits: view.run.map_or(0, |run| run.hits(spec.id)),
            code: view.source.lines().nth(spec.line.saturating_sub(1)),
        }
    }

    fn show(&self, ui: &mut Ui, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
        let problem_height = self.problem.as_ref().map_or(0.0, |_| PROBLEM);
        let (rect, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), LINE + problem_height),
            Sense::click(),
        );
        if response.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::ink(8));
        }
        self.switch(ui, rect, actions);
        self.summary(ui, rect);
        if let Some(problem) = &self.problem {
            paint_problem(ui, rect, problem);
        }
        if response.hovered() || ui.rect_contains_pointer(rect) {
            let buttons = rect
                .with_max_x(rect.right() - 4.0)
                .with_max_y(rect.top() + LINE);
            match row_buttons(
                ui,
                buttons,
                tr!("Edit breakpoint"),
                tr!("Remove breakpoint"),
            ) {
                Some(RowButton::Edit) => state.toggle_editor(self.stored),
                Some(RowButton::Remove) => {
                    actions.push(PanelAction::RemoveBreakpoint(self.stored.spec.id));
                }
                None => {}
            }
        }
        let response = response.on_hover_text(tr!("Show this line"));
        if response.clicked() && !self.stored.unresolved {
            actions.push(PanelAction::GotoLine(self.stored.spec.line));
        }
        self.menu(&response, state, actions);
    }

    /// The dot at the left, which is on, off, or cannot be.
    fn switch(&self, ui: &mut Ui, rect: Rect, actions: &mut Vec<PanelAction>) {
        let spec = &self.stored.spec;
        let center = pos2(rect.left() + 16.0, rect.top() + LINE / 2.0);
        let response = ui.interact(
            Rect::from_center_size(center, vec2(20.0, 20.0)),
            ui.scope_id().with(("bp-toggle", spec.id)),
            Sense::click(),
        );
        let live = spec.enabled && self.problem.is_none();
        let color = if live {
            theme::editor_breakpoint()
        } else {
            theme::editor_breakpoint_muted()
        };
        let outline = Stroke::new(1.4, color);
        let logpoint = self.stored.kind() == MarkKind::Logpoint;
        ui.painter().add(match (logpoint, live) {
            (true, true) => Shape::convex_polygon(diamond(center), color, Stroke::NONE),
            (true, false) => Shape::closed_line(diamond(center), outline),
            (false, true) => Shape::circle_filled(center, 4.6, color),
            (false, false) => Shape::circle_stroke(center, 4.2, outline),
        });
        let response = response.on_hover_text(if spec.enabled {
            tr!("Disable breakpoint")
        } else {
            tr!("Enable breakpoint")
        });
        if response.clicked() {
            actions.push(self.toggled());
        }
    }

    fn toggled(&self) -> PanelAction {
        PanelAction::SetBreakpointEnabled {
            id: self.stored.spec.id,
            enabled: !self.stored.spec.enabled,
        }
    }

    /// The line's number, the rules as pills, the code on it and how often it was hit.
    fn summary(&self, ui: &Ui, rect: Rect) {
        let spec = &self.stored.spec;
        let center_y = rect.top() + LINE / 2.0;
        let mut x = rect.left() + TEXT_LEFT;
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
        let size = title.size();
        ui.painter().galley(
            pos2(x, center_y - size.y / 2.0),
            title,
            theme::text_primary(),
        );
        x += size.x + 8.0;
        let mut rule = |text: &str, color| x = pill(ui, x, center_y, text, color) + 4.0;
        if spec.log_message.is_some() {
            rule(tr_c!("logpoint tag", "log"), theme::syntax::function());
        }
        if spec.condition.is_some() {
            rule("if", theme::syntax::number());
        }
        if let Some(text) = hits_text(spec.hit) {
            rule(&text, theme::syntax::keyword());
        }
        let right = rect.right() - BUTTONS;
        if let Some(code) = self.code {
            let clip = rect.with_min_x(x).with_max_x(right - 40.0);
            if clip.width() > 20.0 {
                ui.painter().with_clip_rect(clip).text(
                    pos2(x, center_y),
                    Align2::LEFT_CENTER,
                    code.trim(),
                    FontId::monospace(11.0),
                    theme::text_tertiary(),
                );
            }
        }
        if self.hits > 0 {
            ui.painter().text(
                pos2(right, center_y),
                Align2::RIGHT_CENTER,
                format!("{}×", self.hits),
                FontId::proportional(kit::size::SUBHEADLINE),
                theme::text_secondary(),
            );
        }
    }

    fn menu(&self, response: &Response, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
        egui::Popup::context_menu(response)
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
                    state.toggle_editor(self.stored);
                    ui.close();
                }
                let (icon, label) = if self.stored.spec.enabled {
                    (Icon::EyeSlash, disable)
                } else {
                    (Icon::Eye, enable)
                };
                if kit::menu_item(ui, icon, label, true, false) {
                    actions.push(self.toggled());
                    ui.close();
                }
                if kit::menu_item(ui, Icon::Trash, remove, true, true) {
                    actions.push(PanelAction::RemoveBreakpoint(self.stored.spec.id));
                    ui.close();
                }
                kit::menu_separator(ui);
                if kit::menu_item(ui, Icon::Trash, remove_all, true, true) {
                    actions.push(PanelAction::RemoveAllBreakpoints);
                    ui.close();
                }
            });
    }
}

/// The mark of a logpoint.
fn diamond(center: egui::Pos2) -> Vec<egui::Pos2> {
    const R: f32 = 5.0;
    vec![
        center + vec2(0.0, -R),
        center + vec2(R, 0.0),
        center + vec2(0.0, R),
        center + vec2(-R, 0.0),
    ]
}

fn paint_problem(ui: &Ui, rect: Rect, problem: &str) {
    let clip = rect
        .with_min_x(rect.left() + TEXT_LEFT)
        .with_max_x(rect.right() - 8.0);
    ui.painter().with_clip_rect(clip).text(
        pos2(clip.left(), rect.bottom() - 9.0),
        Align2::LEFT_CENTER,
        problem,
        FontId::proportional(kit::size::SUBHEADLINE),
        theme::syntax::string(),
    );
}

fn hits_text(rule: HitRule) -> Option<String> {
    match rule {
        HitRule::Always => None,
        HitRule::Equals(n) => Some(tr!("hit #{n}", n = n)),
        HitRule::EveryNth(n) => Some(tr!("every {n}", n = n)),
        HitRule::GreaterThan(n) => Some(tr!("after {n}", n = n)),
    }
}
