//! The console section: expressions typed while the script is stopped, and their answers.

use eframe::egui::{self, Ui};

use crate::i18n::tr;
use crate::pine_studio::debug::PanelAction;
use crate::ui::kit;
use crate::ui::theme;
use degenview_pine::debug::Watched;

use super::widgets::{mono, placeholder, text_field};
use super::{Context, clear_console_button};

pub(super) fn show(ui: &mut Ui, context: &mut Context<'_>) {
    let console = context.view.console;
    if console.is_empty() {
        placeholder(
            ui,
            tr!("Evaluate Pine expressions"),
            tr!("Stop the script, then type one: close[1], bar_index % 5 == 0, myArray.size()."),
        );
    }
    for line in console.lines() {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(12.0);
            ui.label(mono(
                format!("› {}", line.input),
                11.5,
                theme::text_secondary(),
            ));
        });
        answer(ui, line.result.as_ref());
    }
    input_line(ui, context);
}

/// What an expression came to; an ellipsis while the script is asked.
fn answer(ui: &mut Ui, result: Option<&Watched>) {
    let note =
        |text: &str, color| kit::text(text.to_owned(), kit::size::SUBHEADLINE, kit::REGULAR, color);
    match result {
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
                ui.label(note(
                    &format!("  {}", variable.type_name),
                    theme::text_tertiary(),
                ));
            });
        }
        Some(Watched::Error(message)) => {
            ui.horizontal_wrapped(|ui| {
                ui.add_space(26.0);
                ui.label(note(message, theme::syntax::string()));
            });
        }
        None => {
            ui.horizontal(|ui| {
                ui.add_space(26.0);
                ui.label(note("…", theme::text_tertiary()));
            });
        }
    }
}

/// The field to type an expression in, and the button that clears the console.
fn input_line(ui: &mut Ui, context: &mut Context<'_>) {
    let input = &mut context.state.console_input;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = ui.available_width() - 8.0 - 24.0;
        let id = ui.scope_id().with("console-input");
        let response = text_field(ui, id, input, tr!("Evaluate…"), width, true);
        let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if enter && !input.trim().is_empty() {
            context
                .actions
                .push(PanelAction::Evaluate(std::mem::take(input)));
            response.request_focus();
        }
        if !context.view.console.is_empty() {
            clear_console_button(ui, context.actions);
        }
    });
    ui.add_space(6.0);
}
