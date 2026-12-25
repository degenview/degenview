//! Settings ▸ Market Data ▸ Interactive Brokers: where Trader Workstation or IB Gateway listens, and a test that
//! it answers. The program is the one signed in to Interactive Brokers, so there is no key or
//! password here; the person only turns its API on. Without a port written the app looks on the
//! ports the two programs use, so most people change nothing.

use crate::i18n::tr;
use crate::service::ibkr::Connection;
use crate::service::provider_message;
use crate::service::work_queue;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{Autosave, Step, field};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::connection_test::ConnectionTest;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use degenview_market::error::ProviderError;
use eframe::egui;

#[derive(Default)]
pub struct IbkrState {
    loaded: bool,
    /// The saved connection the draft was last read from; read again when it changes under it.
    seen: Connection,
    host: String,
    port: String,
    autosave: Autosave,
    /// A test of the saved connection.
    test: ConnectionTest<Connection, Result<(), ProviderError>>,
    /// Why the last save failed, if it did.
    pub status: Option<StatusMessage>,
}

impl IbkrState {
    fn load(&mut self, saved: &Connection) {
        if !self.loaded || self.seen != *saved {
            self.loaded = true;
            self.seen = saved.clone();
            self.host = saved.host.clone();
            self.port = saved.port.map(|port| port.to_string()).unwrap_or_default();
        }
    }

    /// Why the draft is not saved, if it is not.
    pub fn problem(&self) -> Option<&'static str> {
        let port = self.port.trim();
        (!port.is_empty() && !port.parse::<u16>().is_ok_and(|port| port > 0))
            .then(|| tr!("Enter a port number between 1 and 65535, or leave it empty."))
    }

    fn draft(&self) -> Connection {
        Connection {
            host: self.host.trim().to_owned(),
            port: self.port.trim().parse().ok(),
        }
    }

    /// The connection to save, or `None` while the draft cannot be saved.
    pub fn save(&mut self) -> Option<Connection> {
        if self.problem().is_some() {
            return None;
        }
        let draft = self.draft();
        self.seen = draft.clone();
        Some(draft)
    }
}

pub fn body(ui: &mut egui::Ui, state: &mut IbkrState, saved: &Connection) -> Option<Connection> {
    state.load(saved);
    section(ui, tr!("Getting set up"), None, |ui| {
        kit::steps_bare(
            ui,
            &[
                Step::new(tr!(
                    "Start Trader Workstation or IB Gateway and sign in to your Interactive Brokers account."
                )),
                Step::new(tr!(
                    "In its settings, open API ▸ Settings and turn on Enable ActiveX and Socket Clients."
                ))
                .detail(tr!(
                    "Leave Read-Only API on: DegenView only reads prices and never places orders."
                )),
                Step::new(tr!(
                    "The first time DegenView connects, the program may ask you to accept it."
                )),
            ],
            None,
        );
    });
    let saved_now = save_if_due(ui, state);
    section(ui, tr!("Where the program listens"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let host = field(
                    ui,
                    "ibkr-host",
                    tr!("Computer"),
                    Some(tr!("Leave empty for this computer.")),
                    "127.0.0.1",
                    &mut state.host,
                    false,
                );
                state.autosave.watch(&host, false);
                ui.add_space(12.0);
                let port = field(
                    ui,
                    "ibkr-port",
                    tr!("Port"),
                    Some(tr!(
                        "Leave empty to look on 7496, 7497, 4001 and 4002, the ports the two programs use."
                    )),
                    "7496",
                    &mut state.port,
                    false,
                );
                state.autosave.watch(&port, false);
            });
            test_row(ui, state, saved);
        });
        for status in [state.test.answer(saved), state.status.as_ref()]
            .into_iter()
            .flatten()
        {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
        if let Some(problem) = state.problem() {
            ui.add_space(8.0);
            status_message(ui, problem, true);
        }
    });
    ui.add(
        egui::Label::new(kit::text(
            tr!(
                "Charts and prices come from the program's market data: real-time where your Interactive Brokers account has the subscription, delayed otherwise. US shares and funds in the regular session, CME Group futures in their whole session. DegenView holds no key or password for Interactive Brokers."
            ),
            kit::size::CALLOUT,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    saved_now
}

/// The connection to save once typing has paused.
fn save_if_due(ui: &egui::Ui, state: &mut IbkrState) -> Option<Connection> {
    if state.autosave.due(ui.ctx()) {
        return state.save();
    }
    None
}

fn test_row(ui: &mut egui::Ui, state: &mut IbkrState, saved: &Connection) {
    state.test.follow(saved, |outcome| match outcome {
        Some(Ok(())) => StatusMessage::ok(tr!("Connected to Trader Workstation or IB Gateway.")),
        Some(Err(error)) => StatusMessage::error(provider_message::message(&error)),
        None => StatusMessage::error(tr!("The connection test stopped unexpectedly.")),
    });
    if state.test.is_running() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    // The test asks the connection in force, so it waits for what is typed to be saved.
    let settled =
        state.problem().is_none() && state.draft() == *saved && !state.autosave.is_pending();
    ui.horizontal(|ui| {
        if state.test.is_running() {
            ui.add(LoadingIndicator::new().size(14.0));
        } else if kit::sheet_button(ui, tr!("Test Connection"), false, settled).clicked() {
            state.status = None;
            let repaint = Some(ui.ctx().clone());
            state.test.start(saved.clone(), || {
                work_queue::SNAPSHOTS.start(repaint.as_ref().map(Into::into), || {
                    crate::service::ibkr_test_connection()
                })
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_a_number_or_nothing() {
        let mut state = IbkrState::default();
        state.load(&Connection::default());
        assert_eq!(state.problem(), None);
        for bad in ["abc", "0", "70000", "-1"] {
            state.port = bad.to_owned();
            assert!(state.problem().is_some(), "{bad}");
            assert_eq!(state.save(), None, "{bad}");
        }
        state.port = " 7497 ".to_owned();
        state.host = " ".to_owned();
        assert_eq!(
            state.save(),
            Some(Connection {
                host: String::new(),
                port: Some(7497)
            })
        );
    }

    #[test]
    fn a_connection_saved_elsewhere_reaches_the_fields() {
        let mut state = IbkrState::default();
        state.load(&Connection::default());
        state.port = "typing".to_owned();
        state.load(&Connection::default());
        assert_eq!(state.port, "typing", "an unchanged setting keeps the draft");
        state.load(&Connection {
            host: "192.168.1.5".to_owned(),
            port: Some(4001),
        });
        assert_eq!(
            (state.host.as_str(), state.port.as_str()),
            ("192.168.1.5", "4001")
        );
    }

    /// The page as Settings draws it, in both themes; with `DEGENVIEW_GALLERY_DIR` set the
    /// pictures are written out to look at.
    #[test]
    fn the_page_draws_in_both_themes_without_cut_text() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::window::{
            SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell,
        };
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme, apply};
        let _theme = RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
            apply(&screen.ctx, app_theme);
            let mut state = IbkrState::default();
            let saved = Connection::default();
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    let mut shell = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut shell,
                        SettingsSection::MarketData,
                        "Chart shares.",
                        |ui| {
                            body(ui, &mut state, &saved);
                        },
                    );
                }));
            }
            let last = last.expect("a frame");
            assert!(Screen::truncated_text(&last).is_empty(), "{name}");
            if gallery_dir().is_some() {
                screen.save(&format!("settings-ibkr-{name}"), last);
            }
        }
    }
}
