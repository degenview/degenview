//! The sheet of a push source: its name and what programs may do, and, once, the token they
//! send with and how.

use super::{Action, State};
use crate::i18n::tr;
use crate::model::custom::Secret;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::settings::window::{card, status_message};
use crate::ui::theme;
use eframe::egui::{self, Id, Vec2};

const WIDTH: f32 = 560.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PushSheet {
    /// The source being changed; `None` while adding one.
    pub editing: Option<String>,
    pub name: String,
    /// As typed. One port serves all push sources.
    pub port: String,
    pub register: bool,
    pub delete: bool,
    /// A token just made. While there is one the sheet shows it, this one time.
    pub token: Option<Secret>,
    pub problem: Option<String>,
}

impl Default for PushSheet {
    fn default() -> Self {
        Self {
            editing: None,
            name: String::new(),
            port: String::new(),
            register: true,
            delete: false,
            token: None,
            problem: None,
        }
    }
}

impl PushSheet {
    /// The port as a number a program can listen on.
    pub fn port_number(&self) -> Option<u16> {
        self.port.trim().parse().ok().filter(|port| *port >= 1024)
    }
}

pub(super) fn show(ctx: &egui::Context, state: &mut State, actions: &mut Vec<Action>) {
    let Some(open) = state.push.as_mut() else {
        return;
    };
    let width = WIDTH.min(ctx.content_rect().width() - 40.0);
    let (close, escaped) =
        sheet::show_escapable(ctx, Id::unique("push-source-sheet"), width, |ui| {
            ui.add_space(18.0);
            sheet::inset(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                let title = match (&open.token, &open.editing) {
                    (Some(_), _) => tr!("Send data to DegenView"),
                    (None, Some(_)) => tr!("Edit the data source"),
                    (None, None) => tr!("Add a push source"),
                };
                ui.label(kit::text(
                    title,
                    size::TITLE2 + 1.0,
                    SEMIBOLD,
                    theme::text_primary(),
                ));
                match open.token.clone() {
                    Some(token) => how_to_send(ui, open, &token.0),
                    None => form(ui, open),
                }
                if let Some(problem) = &open.problem {
                    status_message(ui, problem, true);
                }
                ui.add_space(8.0);
            });
            footer(ui, open, actions)
        });
    // A token is shown once: a stray Escape does not throw it away.
    if close || (escaped && open.token.is_none()) {
        state.push = None;
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn permission(ui: &mut egui::Ui, on: &mut bool, label: &str) {
    ui.horizontal(|ui| {
        kit::switch(ui, on, label);
        ui.label(kit::text(
            label,
            size::SUBHEADLINE + 1.0,
            REGULAR,
            theme::text_primary(),
        ));
    });
}

fn form(ui: &mut egui::Ui, open: &mut PushSheet) {
    note(
        ui,
        tr!(
            "Your own programs send data to DegenView while it is open. Only programs on this computer can reach it, and only with the source's token."
        ),
    );
    ui.scope(|ui| {
        kit::field(
            ui,
            "push-name",
            tr!("Name"),
            None,
            tr!("My program"),
            &mut open.name,
            false,
        );
    });
    ui.scope(|ui| {
        kit::field(
            ui,
            "push-port",
            tr!("Port"),
            Some(tr!("Shared by all push sources.")),
            "8766",
            &mut open.port,
            false,
        );
    });
    ui.add_space(4.0);
    permission(ui, &mut open.register, tr!("May add and describe symbols"));
    permission(ui, &mut open.delete, tr!("May remove symbols and history"));
}

/// The requests that register a series and send it a value, as a shell takes them. They name the
/// token `$TOKEN`.
fn example(port: &str) -> String {
    let send = "  -H \"Authorization: Bearer $TOKEN\" \\\n  \
                -H \"Content-Type: application/json\" \\\n";
    format!(
        "curl -X PUT http://127.0.0.1:{port}/v1/symbols/MY_SERIES \\\n{send}  \
         -d '{{\"kind\":\"values\",\"fields\":[\"value\"]}}'\n\n\
         curl -X POST http://127.0.0.1:{port}/v1/observations \\\n{send}  \
         -d '{{\"symbol\":\"MY_SERIES\",\"time\":\"2026-01-01T00:00:00Z\",\"value\":1.5}}'"
    )
}

fn code(ui: &mut egui::Ui, text: &str) {
    card(ui, |ui| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .monospace()
                    .size(size::SUBHEADLINE - 1.0)
                    .color(theme::text_primary()),
            )
            .wrap(),
        );
    });
}

fn how_to_send(ui: &mut egui::Ui, open: &PushSheet, token: &str) {
    note(
        ui,
        tr!("Copy the token now. DegenView does not keep it and cannot show it again."),
    );
    code(ui, token);
    if kit::push_button(ui, Some(Icon::CopyDoc), tr!("Copy token"), true).clicked() {
        crate::clipboard::copy(ui.ctx(), token.to_owned());
    }
    ui.add_space(4.0);
    note(ui, tr!("To add a symbol and send it a value:"));
    let commands = example(&open.port);
    code(ui, &commands);
    // Copied with the token, which is already shown above, so that they run as pasted.
    if kit::push_button(ui, Some(Icon::CopyDoc), tr!("Copy commands"), true).clicked() {
        crate::clipboard::copy(ui.ctx(), format!("TOKEN={token}\n{commands}"));
    }
}

fn footer(ui: &mut egui::Ui, open: &mut PushSheet, actions: &mut Vec<Action>) -> bool {
    let mut cancelled = false;
    let mut finished = false;
    let done = open.token.is_some();
    let ready = !open.name.trim().is_empty() && open.port_number().is_some();
    sheet::footer_split(
        ui,
        |ui| {
            if !done && kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                cancelled = true;
            }
        },
        |ui| {
            if done {
                finished = kit::sheet_button(ui, tr!("Done"), true, true).clicked();
                return;
            }
            let label = if open.editing.is_some() {
                tr!("Save")
            } else {
                tr!("Add")
            };
            if kit::sheet_button(ui, label, true, ready).clicked() {
                actions.push(Action::SavePush(Box::new(open.clone())));
            }
        },
    );
    cancelled || finished
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_example_is_what_a_shell_takes() {
        let commands = super::example("8766");
        assert!(commands.starts_with(
            "curl -X PUT http://127.0.0.1:8766/v1/symbols/MY_SERIES \\\n  \
             -H \"Authorization: Bearer $TOKEN\" \\\n  -H"
        ));
        // Every line of a command but its last goes on.
        for command in commands.split("\n\n") {
            let mut lines: Vec<&str> = command.lines().collect();
            assert!(lines.pop().is_some_and(|last| !last.ends_with('\\')));
            assert!(lines.iter().all(|line| line.ends_with(" \\")), "{command}");
        }
    }
}
