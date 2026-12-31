//! The sheet of a push source: its name and what programs may do, and, once, the token they
//! send with and how.

use super::{Action, Input, Refused, SourceRow, State};
use crate::i18n::tr;
use crate::model::custom::Secret;
use crate::ui::icons::Icon;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, Step, sheet, size, steps};
use crate::ui::settings::window::{card, status_message};
use crate::ui::theme;
use eframe::egui::{self, Id, Vec2};

const WIDTH: f32 = 560.0;

/// Where the MetaTrader 5 Expert Advisor is downloaded. The bridge's releases hold only its
/// Windows program, and this sheet is offered on macOS and Linux.
const METATRADER_EXPERT_URL: &str =
    "https://github.com/degenview/mt5-bridge/blob/main/mql5/DegenViewBridge.mq5";

/// The port the Expert Advisor sends to unless told otherwise, which is the port push sources
/// start on.
const DEFAULT_PORT: u16 = 8766;

/// A push source made for a program DegenView knows, so that its sheet can say how to connect it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Preset {
    /// The DegenView MT5 bridge's Expert Advisor, which sends a MetaTrader 5 terminal's candles.
    MetaTrader5,
}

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
    /// The program the source was made for, which the sheet that shows the token explains.
    pub preset: Option<Preset>,
    /// The source just added, whose card says what arrives while the sheet is open.
    pub created: Option<String>,
    /// What the last Add or Save was refused for.
    pub refused: Option<Box<Refused<PushAsked>>>,
}

/// What a push sheet asks for: the name, the port and the two permissions.
pub type PushAsked = (String, String, bool, bool);

impl Default for PushSheet {
    fn default() -> Self {
        Self {
            editing: None,
            name: String::new(),
            port: String::new(),
            register: true,
            delete: false,
            token: None,
            preset: None,
            created: None,
            refused: None,
        }
    }
}

impl PushSheet {
    fn asked(&self) -> PushAsked {
        (
            self.name.clone(),
            self.port.clone(),
            self.register,
            self.delete,
        )
    }

    /// Says why what the sheet holds now could not be kept.
    pub fn fail(&mut self, said: String) {
        self.refused = Some(Box::new(Refused::new(self.asked(), said)));
    }

    /// Why it could not be kept, for as long as the sheet still asks the same.
    pub fn problem(&self) -> Option<&str> {
        self.refused.as_ref()?.of(&self.asked())
    }

    /// The port as a number a program can listen on.
    pub fn port_number(&self) -> Option<u16> {
        self.port.trim().parse().ok().filter(|port| *port >= 1024)
    }
}

pub(super) fn show(
    ctx: &egui::Context,
    state: &mut State,
    input: &Input,
    actions: &mut Vec<Action>,
) {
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
                    (Some(_), _) if open.preset == Some(Preset::MetaTrader5) => {
                        tr!("Connect MetaTrader 5")
                    }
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
                match (open.token.clone(), open.preset) {
                    (Some(token), Some(Preset::MetaTrader5)) => {
                        connect_metatrader(ui, open, &token.0, input);
                    }
                    (Some(token), None) => how_to_send(ui, open, &token.0),
                    (None, _) => form(ui, open),
                }
                if let Some(problem) = open.problem() {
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
        ui.ctx().copy_text(token.to_owned());
    }
    ui.add_space(4.0);
    note(ui, tr!("To add a symbol and send it a value:"));
    let commands = example(&open.port);
    code(ui, &commands);
    // Copied with the token, which is already shown above, so that they run as pasted.
    if kit::push_button(ui, Some(Icon::CopyDoc), tr!("Copy commands"), true).clicked() {
        ui.ctx().copy_text(format!("TOKEN={token}\n{commands}"));
    }
}

/// What to do with the token of a source made for the MetaTrader 5 Expert Advisor, and, once it
/// sends, what has arrived.
fn connect_metatrader(ui: &mut egui::Ui, open: &PushSheet, token: &str, input: &Input) {
    let port = open.port_number().unwrap_or(DEFAULT_PORT);
    let allow = tr!(
        "In Tools ▸ Options ▸ Expert Advisors, allow WebRequest for http://127.0.0.1:{port}.",
        port = port
    );
    let attach = if port == DEFAULT_PORT {
        tr!("Log in first (a demo account works) and leave that chart open.").to_string()
    } else {
        tr!(
            "Set InpUrl to http://127.0.0.1:{port}. Log in first (a demo account works) and leave that chart open.",
            port = port
        )
        .to_string()
    };
    steps(
        ui,
        &[
            Step::new(tr!("Add the DegenView Expert Advisor to MetaTrader 5")).detail(tr!(
                "Download DegenViewBridge.mq5. In MetaTrader, choose File ▸ Open Data Folder and put it in MQL5/Experts."
            )),
            Step::new(tr!("Compile it")).detail(tr!("Open the file in MetaEditor and press F7.")),
            Step::new(tr!("Let MetaTrader reach DegenView")).detail(&allow),
            Step::new(tr!("Drag DegenViewBridge onto a chart and paste the token into InpToken"))
                .detail(&attach),
        ],
        None,
    );
    note(
        ui,
        tr!("Copy the token now. DegenView does not keep it and cannot show it again."),
    );
    code(ui, token);
    // The two buttons are steps 1 and 4.
    ui.horizontal(|ui| {
        if kit::push_button(ui, Some(Icon::CopyDoc), tr!("Copy token"), true).clicked() {
            ui.ctx().copy_text(token.to_owned());
        }
        if kit::push_button(
            ui,
            Some(Icon::Download),
            tr!("Download the Expert Advisor"),
            true,
        )
        .on_hover_text(METATRADER_EXPERT_URL)
        .clicked()
        {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(METATRADER_EXPERT_URL));
        }
    });
    ui.add_space(4.0);
    note(
        ui,
        tr!(
            "The server clock inputs assume GMT+2, and GMT+3 in US summer. If your broker keeps another clock, set InpStandardHours and InpDaylight."
        ),
    );
    let row = open
        .created
        .as_ref()
        .and_then(|id| input.rows.iter().find(|row| &row.source.id == id));
    arrival(ui, row, input.now_ms);
}

/// Whether the Expert Advisor has sent anything yet. The page is redrawn each second while it waits.
fn arrival(ui: &mut egui::Ui, row: Option<&SourceRow>, now_ms: i64) {
    ui.add_space(4.0);
    match row.filter(|row| !row.series.is_empty()) {
        Some(row) => {
            ui.horizontal(|ui| {
                kit::status_badge(ui, tr!("Receiving"), kit::Tone::Good);
                super::quiet(ui, &super::symbols(&row.series));
            });
            super::quiet(ui, &super::coverage(row, now_ms));
        }
        None => {
            ui.horizontal(|ui| {
                ui.add(LoadingIndicator::new().size(14.0));
                super::quiet(ui, tr!("Waiting for the Expert Advisor to connect…"));
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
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
