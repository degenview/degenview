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
    let (state, actions) = (&mut *context.state, &mut *context.actions);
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
        if !console.is_empty() {
            clear_console_button(ui, actions);
        }
    });
    ui.add_space(6.0);
}
