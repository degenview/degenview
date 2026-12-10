//! The DNS-over-HTTPS card of Settings ▸ Network: on or off, which server, which names stay with
//! the system, and whether the server answers. It saves on its own, so an unfinished proxy never
//! holds it up.

use super::{NetworkAction, NetworkInput, caption};
use crate::i18n::tr;
use crate::service::net::dns::{DnsError, DohConfig, DohError, PRESETS};
use crate::ui::kit::{Autosave, field};
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use eframe::egui;
use std::time::Duration;

/// A try of the DNS server, which the host runs.
#[derive(Clone, Debug, PartialEq)]
pub struct DnsCheck {
    /// The setting it tries.
    pub config: DohConfig,
    /// How long the server took, or why it cannot be used; `None` while it is being asked.
    pub outcome: Option<Result<Duration, DnsError>>,
}

#[derive(Default)]
pub(super) struct DnsDraft {
    /// The saved setting the draft was last read from; read again when it changes under it.
    seen: Option<DohConfig>,
    /// The setting being edited, saved as it is typed.
    pub(super) draft: DohConfig,
    /// "Custom" is picked, even while the URL typed there is still a preset's.
    pub(super) custom: bool,
    autosave: Autosave,
}

impl DnsDraft {
    pub(super) fn load(&mut self, saved: &DohConfig) {
        if self.seen.as_ref() == Some(saved) {
            return;
        }
        if self.seen.is_none() || saved.preset().is_none() {
            self.custom = saved.preset().is_none();
        }
        self.seen = Some(saved.clone());
        self.draft = saved.clone();
    }

    /// Why the draft is not saved, if it is not.
    pub(super) fn problem(&self) -> Option<String> {
        self.draft.validate().err().map(|error| match error {
            DohError::MissingServer => tr!("Enter a DNS server URL.").to_owned(),
            DohError::BadServer => {
                tr!("The DNS server URL must use HTTPS and have no credentials or query string.")
                    .to_owned()
            }
            DohError::SystemNames(error) => super::bypass_problem(&error),
        })
    }

    /// The setting to save, or `None` while the draft cannot be saved.
    pub(super) fn save(&self) -> Option<DohConfig> {
        if self.problem().is_some() {
            return None;
        }
        let mut config = self.draft.clone();
        config.endpoint = config.endpoint.trim().to_owned();
        Some(config)
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        input: &NetworkInput,
        actions: &mut Vec<NetworkAction>,
    ) {
        section(ui, tr!("DNS over HTTPS"), None, |ui| {
            card(ui, |ui| {
                let mut enabled = self.draft.enabled;
                if kit::switch_row(ui, tr!("Use DNS over HTTPS"), &mut enabled).clicked() {
                    self.draft.enabled = enabled;
                    self.autosave.touch();
                }
                caption(
                    ui,
                    if input.status.active.is_some() {
                        tr!(
                            "Looks up host names through an encrypted DNS server. While a proxy is in use, the proxy looks them up instead."
                        )
                    } else {
                        tr!(
                            "Looks up host names through an encrypted DNS server instead of your system's."
                        )
                    },
                );
                if !self.draft.enabled {
                    return;
                }
                self.server(ui);
                let names = ui
                    .vertical(|ui| {
                        field(
                            ui,
                            "network-doh-system-names",
                            tr!("Names your system looks up"),
                            Some(tr!(
                                "Separated by commas. Local names such as nas.lan, names in your hosts file and hosts that skip the proxy are already looked up by your system."
                            )),
                            "corp.example.com",
                            &mut self.draft.system_names,
                            false,
                        )
                    })
                    .inner;
                self.autosave.watch(&names, false);
                check(ui, input, actions);
                caption(
                    ui,
                    tr!("Live trading requests still use your system's DNS."),
                );
            });
        });
        if let Some(problem) = self.problem() {
            ui.add_space(8.0);
            status_message(ui, &problem, true);
        }
        if self.autosave.due(ui.ctx()) {
            match self.save() {
                Some(config) => actions.push(NetworkAction::SaveDns(config)),
                None => self.autosave.cancel(),
            }
        }
    }

    /// The servers offered by name, and the field for one's own.
    fn server(&mut self, ui: &mut egui::Ui) {
        let picked = (!self.custom)
            .then(|| {
                PRESETS
                    .iter()
                    .position(|preset| preset.url == self.draft.endpoint.trim())
            })
            .flatten();
        let mut choice = picked;
        let options: Vec<(Option<usize>, &str)> = PRESETS
            .iter()
            .enumerate()
            .map(|(index, preset)| (Some(index), preset.name))
            .chain([(None, tr!("Custom"))])
            .collect();
        kit::segmented(
            ui,
            egui::Id::unique("network-doh-server"),
            &options,
            &mut choice,
        );
        if choice != picked {
            self.custom = choice.is_none();
            if let Some(index) = choice {
                self.draft.endpoint = PRESETS[index].url.to_owned();
                self.autosave.touch();
            }
        }
        if !self.custom {
            return;
        }
        let url = ui
            .vertical(|ui| {
                field(
                    ui,
                    "network-doh-endpoint",
                    tr!("DNS server URL"),
                    Some(tr!(
                        "With an address in place of a name, such as https://192.0.2.1/dns-query, your system is not asked for the server either."
                    )),
                    PRESETS[0].url,
                    &mut self.draft.endpoint,
                    false,
                )
            })
            .inner;
        self.autosave.watch(&url, false);
    }
}

/// Whether the saved server answers: a mistyped one would leave every connection without names.
fn check(ui: &mut egui::Ui, input: &NetworkInput, actions: &mut Vec<NetworkAction>) {
    let saved = input.doh;
    if !saved.enabled || saved.validate().is_err() {
        return;
    }
    let Some(check) = input
        .dns_check
        .filter(|check| check.config.endpoint == saved.endpoint)
    else {
        actions.push(NetworkAction::CheckDns(saved.clone()));
        return;
    };
    match &check.outcome {
        None => {
            caption(ui, tr!("Checking the server…"));
            return;
        }
        Some(Ok(took)) => {
            let text = tr!(
                "The server answered in {milliseconds} ms.",
                milliseconds = took.as_millis()
            );
            status_message(ui, &text, false);
        }
        Some(Err(error)) => status_message(ui, &failure(error), true),
    }
    if test_again(ui).clicked() {
        actions.push(NetworkAction::CheckDns(saved.clone()));
    }
}

/// What a failed check says.
pub(super) fn failure(error: &DnsError) -> String {
    match error {
        DnsError::Unreachable(_) => {
            tr!("This server cannot be reached. Until it can, DegenView cannot look up names.")
                .to_owned()
        }
        DnsError::TimedOut => tr!(
            "This server did not answer in time. Until it does, DegenView cannot look up names."
        )
        .to_owned(),
        // "HTTP Version Not Supported": the app's client speaks HTTP/1.1 only.
        DnsError::Status(505) => {
            tr!("This server needs HTTP/2, which DegenView does not speak. Choose another one.")
                .to_owned()
        }
        DnsError::Status(status) => tr!(
            "This server answered with HTTP status {status}. Check its URL.",
            status = status
        ),
        _ => tr!("This server's answer cannot be used. Check its URL.").to_owned(),
    }
}

/// A link, gray and underlined as every link is.
fn test_again(ui: &mut egui::Ui) -> egui::Response {
    ui.add(
        egui::Label::new(
            kit::text(
                tr!("Test again"),
                kit::size::CAPTION,
                kit::REGULAR,
                theme::text_secondary(),
            )
            .underline(),
        )
        .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}
