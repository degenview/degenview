//! What opens under a breakpoint to edit it: its condition, hit rule and logpoint message.

use eframe::egui::{self, Ui};

use crate::i18n::{tr, tr_c};
use crate::pine_studio::debug::{BreakpointEdit, PanelAction};
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::{Template, parse_expression};

use super::ui_state::{HitKind, PanelUi};
use super::widgets::text_field;

pub fn breakpoint_editor(ui: &mut Ui, state: &mut PanelUi, actions: &mut Vec<PanelAction>) {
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
            hint(ui, tr!("Stops only when this Pine expression is true."));
            text_field(
                ui,
                ui.scope_id().with(("bp-condition", id)),
                &mut editor.condition,
                tr!("e.g. bar_index > 100 and close > open"),
                width,
                true,
            );
            if !editor.condition.trim().is_empty()
                && let Err(error) = parse_expression(&editor.condition)
            {
                problem(ui, &error.message);
            }

            // Hit count.
            ui.add_space(8.0);
            label(ui, tr!("Hit count"));
            hint(
                ui,
                tr!("Hits are the times the condition held, counted across bars."),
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
                    "Bar {bar_index}: close={close}",
                    width,
                    true,
                );
                if !editor.message.is_empty()
                    && let Err(error) = Template::parse(&editor.message)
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
