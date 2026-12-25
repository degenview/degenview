//! The call stack, watches, breakpoints and console sections of the debug panel.

use eframe::egui::{self, Align, Align2, FontId, Id, Layout, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::i18n::{tr, tr_c};
use crate::pine_studio::debug::state::StoredBreakpoint;
use crate::pine_studio::debug::{BreakpointEdit, DebugPanel, HitKind, PanelAction, PanelUi};
use crate::pine_studio::debug::{BreakpointState, FrameKind, HitRule, Variable, WatchRow, Watched};
use crate::ui::icons::{self, Icon};
use crate::ui::kit;
use crate::ui::theme;

use super::tree;
use super::widgets::{ROW, icon_button, mono, pill, placeholder, text_field};

// MARK: Call stack

pub fn call_stack(ui: &mut Ui, panel: &DebugPanel, actions: &mut Vec<PanelAction>) {
    let Some(shown) = panel.shown.as_ref() else {
        placeholder(
            ui,
            tr!("No call stack"),
            tr!("It shows who called whom when the script is stopped."),
        );
        return;
    };
    for frame in &shown.snapshot.stack {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), ROW + 2.0), Sense::click());
        let selected = frame.index == shown.frame;
        if selected {
            ui.painter()
                .rect_filled(rect, 0.0, theme::selected_tint(false));
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 0.0, theme::ink(8));
        }
        let innermost = frame.index == shown.snapshot.frame;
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
                tr!(
                    "The expression of a request.security() runs on its own bars, in its own state."
                )
            }
            _ => tr!("Show this frame's variables and watches"),
        });
        if response.clicked() {
            actions.push(PanelAction::SelectFrame(frame.index));
        }
    }
}

// MARK: Watches

pub fn watches(
    ui: &mut Ui,
    panel: &DebugPanel,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let results: &[WatchRow] = panel
        .shown
        .as_ref()
        .map_or(&[], |shown| shown.watches.as_slice());
    for (index, text) in panel.state.watches.iter().enumerate() {
        if state
            .editing_watch
            .as_ref()
            .is_some_and(|(editing, _)| *editing == index)
        {
            watch_editor(ui, index, state, actions);
            continue;
        }
        let result = results.get(index).filter(|row| row.text == *text);
        watch_row(ui, panel, index, text, result, state, actions);
    }
    // The line that adds one: the field, and the button that adds what it holds (Enter does too).
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(8.0);
        let button = kit::push_button_width(ui, None, tr!("Add"));
        let width = ui.available_width() - button - 6.0 - 8.0;
        let id = ui.scope_id().with("add-watch");
        let response = text_field(
            ui,
            id,
            &mut state.watch_input,
            tr!("Add expression, e.g. close - open"),
            width,
            true,
        );
        let ready = !state.watch_input.trim().is_empty();
        let entered =
            response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) && ready;
        let clicked = kit::push_button(ui, None, tr!("Add"), ready)
            .on_hover_text(tr!("Watch this expression"))
            .clicked();
        if (entered || clicked) && ready {
            actions.push(PanelAction::AddWatch(std::mem::take(
                &mut state.watch_input,
            )));
            response.request_focus();
        }
    });
    ui.add_space(6.0);
}

fn watch_editor(ui: &mut Ui, index: usize, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
    let Some((_, text)) = state.editing_watch.as_mut() else {
        return;
    };
    let mut finished = None;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = ui.available_width() - 8.0;
        let id = ui.scope_id().with(("edit-watch", index));
        let response = text_field(ui, id, text, tr!("Expression"), width, true);
        if !response.has_focus() && !response.lost_focus() {
            response.request_focus();
        }
        if response.lost_focus() {
            let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
            finished = Some(!escaped);
        }
    });
    if let Some(keep) = finished {
        if keep && let Some((_, text)) = state.editing_watch.take() {
            actions.push(PanelAction::EditWatch { index, text });
        } else {
            state.editing_watch = None;
        }
    }
}

/// The room at a watch row's right edge kept for its edit and remove buttons, so they sit beside
/// the type rather than over it, and the row does not shift when they appear.
const WATCH_ACTIONS: f32 = 50.0;

fn watch_row(
    ui: &mut Ui,
    panel: &DebugPanel,
    index: usize,
    text: &str,
    result: Option<&WatchRow>,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let key = format!("watch:{index}");
    let value = match result.map(|row| &row.result) {
        Some(Watched::Value(variable)) => Some(variable.clone()),
        Some(Watched::Error(message)) => {
            let mut error = Variable {
                name: text.to_owned(),
                value: message.clone(),
                full: message.clone(),
                type_name: String::new(),
                is_na: false,
                assigned: false,
                changed: false,
                declaration: None,
                expand: None,
                age: None,
            };
            error.assigned = false;
            Some(error)
        }
        None => None,
    };
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), ROW),
        if value.as_ref().is_some_and(|v| v.expand.is_some()) {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let failed = matches!(result.map(|row| &row.result), Some(Watched::Error(_)));
    match &value {
        Some(variable) => {
            let open = panel
                .shown
                .as_ref()
                .is_some_and(|shown| shown.open.contains(&key));
            let mut shown_variable = variable.clone();
            shown_variable.name = text.to_owned();
            tree::paint_variable(
                ui,
                rect,
                0,
                &shown_variable,
                open,
                response.hovered(),
                WATCH_ACTIONS,
            );
            if failed {
                // The reason is the value; draw it in the error colour over the faint one.
                let value_left = rect.left() + (rect.width() * 0.4).clamp(96.0, 240.0);
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(value_left - 2.0, rect.top()), rect.right_bottom()),
                    0.0,
                    ui.visuals().panel_fill,
                );
                ui.painter()
                    .with_clip_rect(Rect::from_min_max(
                        pos2(value_left, rect.top()),
                        pos2(rect.right() - WATCH_ACTIONS - 6.0, rect.bottom()),
                    ))
                    .text(
                        pos2(value_left, rect.center().y),
                        Align2::LEFT_CENTER,
                        &variable.value,
                        FontId::proportional(kit::size::SUBHEADLINE),
                        theme::syntax::string(),
                    );
            }
            if let Some(reference) = &variable.expand {
                if response.clicked() {
                    actions.push(PanelAction::ToggleRow {
                        key: key.clone(),
                        reference: reference.clone(),
                    });
                }
                if open
                    && panel
                        .shown
                        .as_ref()
                        .is_some_and(|shown| !shown.loaded.contains_key(reference))
                {
                    actions.push(PanelAction::LoadMore {
                        reference: reference.clone(),
                    });
                }
            }
        }
        None => {
            if response.hovered() {
                ui.painter().rect_filled(rect, 0.0, theme::ink(8));
            }
            ui.painter().with_clip_rect(rect).text(
                pos2(rect.left() + 26.0, rect.center().y),
                Align2::LEFT_CENTER,
                text,
                FontId::monospace(11.5),
                theme::text_primary(),
            );
            ui.painter().text(
                pos2(rect.right() - WATCH_ACTIONS - 12.0, rect.center().y),
                Align2::RIGHT_CENTER,
                "—",
                FontId::proportional(kit::size::BODY),
                theme::text_tertiary(),
            );
        }
    }
    // Actions that appear on the row under the pointer.
    if response.hovered() || ui.rect_contains_pointer(rect) {
        let mut buttons = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.right() - WATCH_ACTIONS, rect.top()),
                    pos2(rect.right() - 4.0, rect.bottom()),
                ))
                .layout(Layout::right_to_left(Align::Center)),
        );
        buttons.spacing_mut().item_spacing.x = 0.0;
        if icons::button(
            &mut buttons,
            Icon::Xmark,
            20.0,
            theme::text_secondary(),
            tr!("Remove watch"),
        )
        .clicked()
        {
            actions.push(PanelAction::RemoveWatch(index));
        }
        if icons::button(
            &mut buttons,
            Icon::Pencil,
            20.0,
            theme::text_secondary(),
            tr!("Edit expression"),
        )
        .clicked()
        {
            state.editing_watch = Some((index, text.to_owned()));
        }
    }
    egui::Popup::context_menu(&response)
        .frame(kit::menu_frame())
        .show(|ui| {
            let (edit, copy_expression, copy_value, remove) = (
                tr!("Edit Expression"),
                tr!("Copy Expression"),
                tr!("Copy Value"),
                tr!("Remove Watch"),
            );
            kit::menu_fit(ui, &[edit, copy_expression, copy_value, remove]);
            ui.spacing_mut().item_spacing.y = 0.0;
            if kit::menu_item(ui, Icon::Pencil, edit, true, false) {
                state.editing_watch = Some((index, text.to_owned()));
                ui.close();
            }
            if kit::menu_item(ui, Icon::CopyDoc, copy_expression, true, false) {
                ui.ctx().copy_text(text.to_owned());
                ui.close();
            }
            if let Some(variable) = &value
                && !failed
                && kit::menu_item(ui, Icon::CopyDoc, copy_value, true, false)
            {
                ui.ctx().copy_text(variable.full.clone());
                ui.close();
            }
            if kit::menu_item(ui, Icon::Trash, remove, true, true) {
                actions.push(PanelAction::RemoveWatch(index));
                ui.close();
            }
        });
    if let (Some(shown), Some(variable)) = (panel.shown.as_ref(), value.as_ref())
        && !failed
    {
        let lines = tree::watch_children(shown, index, variable);
        tree::show_rows(ui, &lines, shown, actions, false, None);
    }
}

// MARK: Breakpoints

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
            breakpoint_editor(ui, panel, state, actions);
        }
    }
}

fn hits_text(rule: HitRule) -> Option<String> {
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

fn breakpoint_editor(
    ui: &mut Ui,
    panel: &DebugPanel,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    let Some(editor) = state.editor.as_mut() else {
        return;
    };
    let before = editor.clone();
    let id = editor.id;
    egui::Frame::new()
        .fill(theme::ink(6))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let width = ui.available_width();

            // Condition.
            label(ui, tr!("Condition"));
            hint(ui, tr!("Stops only when this expression is true."));
            text_field(
                ui,
                ui.scope_id().with(("bp-condition", id)),
                &mut editor.condition,
                if panel.has_bar_controls() {
                    tr!("e.g. bar_index > 100 and close > open")
                } else {
                    tr!("Expression")
                },
                width,
                true,
            );
            if !editor.condition.trim().is_empty()
                && let Err(error) = panel.parse_expression(&editor.condition)
            {
                problem(ui, &error);
            }

            // Hit count.
            ui.add_space(8.0);
            label(ui, tr!("Hit count"));
            hint(
                ui,
                if panel.has_bar_controls() {
                    tr!("Hits are the times the condition held, counted across bars.")
                } else {
                    tr!("Hits are the times the condition held, counted across the run.")
                },
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let titles: Vec<String> = HitKind::ALL
                    .iter()
                    .map(|kind| kind.title().to_owned())
                    .collect();
                let selected = HitKind::ALL
                    .iter()
                    .position(|kind| *kind == editor.hit)
                    .unwrap_or(0);
                if let Some(index) = kit::menu_picker_fitted(ui, 168.0, &titles, selected, true) {
                    editor.hit = HitKind::ALL[index];
                }
                if editor.hit != HitKind::Always {
                    text_field(
                        ui,
                        ui.scope_id().with(("bp-count", id)),
                        &mut editor.count,
                        tr_c!("hit count field", "n"),
                        56.0,
                        true,
                    );
                }
            });
            if editor.hit != HitKind::Always {
                if editor.count.trim().parse::<u64>().is_ok_and(|n| n >= 1) {
                    hint(ui, &hit_sentence(editor.hit, editor.count.trim()));
                } else {
                    problem(ui, tr!("Enter a whole number, 1 or more."));
                }
            }

            // Logpoint.
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let log_instead = tr!("Log a message instead of stopping");
                kit::switch(ui, &mut editor.is_logpoint, log_instead);
                ui.label(kit::text(
                    log_instead,
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_primary(),
                ));
            });
            if editor.is_logpoint {
                hint(
                    ui,
                    &tr!(
                        "Goes to the Logs tab. {example} shows its value; {open} and {close} are braces.",
                        example = "{expression}",
                        open = "{{",
                        close = "}}"
                    ),
                );
                text_field(
                    ui,
                    ui.scope_id().with(("bp-message", id)),
                    &mut editor.message,
                    if panel.has_bar_controls() {
                        "Bar {bar_index}: close={close}"
                    } else {
                        "i={i} total={total}"
                    },
                    width,
                    true,
                );
                if !editor.message.is_empty()
                    && let Err(error) = panel.parse_template(&editor.message)
                {
                    problem(ui, &error);
                } else if editor.message.is_empty() {
                    hint(
                        ui,
                        tr!("Type a message; until then the breakpoint stops as usual."),
                    );
                }
            }
        });
    if editor.condition != before.condition {
        actions.push(PanelAction::EditBreakpoint {
            id,
            edit: BreakpointEdit::Condition(editor.condition.clone()),
        });
    }
    if editor.hit != before.hit || editor.count != before.count {
        let count = editor.count.trim().parse::<u64>().unwrap_or(1).max(1);
        actions.push(PanelAction::EditBreakpoint {
            id,
            edit: BreakpointEdit::Hit(editor.hit.rule(count)),
        });
    }
    if editor.is_logpoint != before.is_logpoint || editor.message != before.message {
        actions.push(PanelAction::EditBreakpoint {
            id,
            edit: BreakpointEdit::LogMessage(
                (editor.is_logpoint && !editor.message.is_empty()).then(|| editor.message.clone()),
            ),
        });
    }
}

/// What a hit rule means with its number, as a sentence.
fn hit_sentence(kind: HitKind, n: &str) -> String {
    match kind {
        HitKind::Always => tr!("Stops every time the condition holds.").to_owned(),
        HitKind::Equals => tr!("Stops on hit number {n} only.", n = n),
        HitKind::EveryNth => tr!(
            "Stops on every hit whose number is a multiple of {n}.",
            n = n
        ),
        HitKind::GreaterThan => tr!("Stops on every hit after hit number {n}.", n = n),
    }
}

fn label(ui: &mut Ui, title: &str) {
    ui.label(kit::text(
        title,
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_secondary(),
    ));
}

/// A line of explanation under a field.
fn hint(ui: &mut Ui, text: &str) {
    ui.label(kit::text(
        text,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_tertiary(),
    ));
}

/// What is wrong with what was typed.
fn problem(ui: &mut Ui, text: &str) {
    ui.label(kit::text(
        text,
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        theme::syntax::string(),
    ));
}

// MARK: Console

pub fn console(
    ui: &mut Ui,
    panel: &DebugPanel,
    state: &mut PanelUi,
    actions: &mut Vec<PanelAction>,
) {
    if panel.console.is_empty() {
        placeholder(
            ui,
            tr!("Evaluate expressions"),
            tr!("Stop the script at a breakpoint to evaluate expressions."),
        );
    }
    for line in &panel.console {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12.0);
            ui.label(mono(
                format!("› {}", line.input),
                11.5,
                theme::text_secondary(),
            ));
        });
        match &line.result {
            Some(Watched::Value(variable)) => {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(26.0);
                    let color = if variable.is_na {
                        theme::text_tertiary()
                    } else {
                        theme::text_primary()
                    };
                    let response = ui.label(mono(variable.full.clone(), 11.5, color));
                    if response.clicked() {
                        ui.ctx().copy_text(variable.full.clone());
                    }
                    ui.label(kit::text(
                        format!("  {}", variable.type_name),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_tertiary(),
                    ));
                });
            }
            Some(Watched::Error(message)) => {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(26.0);
                    ui.label(kit::text(
                        message.clone(),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::syntax::string(),
                    ));
                });
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add_space(26.0);
                    ui.label(kit::text(
                        "…",
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_tertiary(),
                    ));
                });
            }
        }
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = ui.available_width() - 8.0 - 24.0;
        let id = ui.scope_id().with("console-input");
        let response = text_field(
            ui,
            id,
            &mut state.console_input,
            tr!("Evaluate…"),
            width,
            true,
        );
        let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if enter && !state.console_input.trim().is_empty() {
            actions.push(PanelAction::Evaluate(std::mem::take(
                &mut state.console_input,
            )));
            response.request_focus();
        }
        if !panel.console.is_empty() && icon_button(ui, Icon::Trash, true, tr!("Clear the console"))
        {
            actions.push(PanelAction::ClearConsole);
        }
    });
    ui.add_space(6.0);
    let _ = Id::NULL;
}
