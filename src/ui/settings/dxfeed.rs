//! Settings ▸ Market Data ▸ dxFeed: whether the market is on, and whether it reads the public demo,
//! the user's own account or their tastytrade account. Everything saves as it is entered.

use crate::i18n::tr;
use crate::model::custom::Secret;
use crate::model::dxfeed::{Access, Credentials, Settings, SignIn, SignInFailure};
use crate::ui::icons::Icon;
use crate::ui::kit::{Autosave, field};
use crate::ui::settings::card;
use crate::ui::settings::window::status_message;
use crate::ui::{kit, theme};
use eframe::egui::{self, Id};
use std::time::Duration;

const TASTYTRADE_PAGE: &str = "https://my.tastytrade.com";

/// What the form asks to be saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub settings: Settings,
    /// An account's new token; empty leaves the saved one.
    pub token: Secret,
    /// New tastytrade credentials; incomplete leaves the saved ones.
    pub credentials: Credentials,
    pub remove_credentials: bool,
}

#[derive(Default)]
pub struct DxFeedState {
    loaded: bool,
    /// The saved settings the draft was last read from; read again when they change under it.
    seen: Settings,
    address: String,
    /// What is typed; empty leaves the saved token as it is.
    token: Secret,
    /// What is typed; saved once both are.
    credentials: Credentials,
    autosave: Autosave,
    /// Why the last token could not be kept.
    error: Option<String>,
}

impl DxFeedState {
    fn load(&mut self, saved: &Settings) {
        if !self.loaded || self.seen != *saved {
            self.loaded = true;
            self.seen = saved.clone();
            self.address = saved.address.clone();
        }
    }

    /// The token could not be kept: it stays typed, and the card says why.
    pub fn token_not_saved(&mut self, token: Secret, why: String) {
        self.token = token;
        self.error = Some(why);
    }

    /// The credentials could not be kept or removed: what was typed stays, and the card says why.
    pub fn credentials_not_saved(&mut self, credentials: Credentials, why: String) {
        self.credentials = credentials;
        self.error = Some(why);
    }

    /// The settings and token to save for `wanted`. A token waits for an address it belongs to.
    fn save(&mut self, mut wanted: Settings) -> Save {
        wanted.address = self.address.trim().to_owned();
        let token = if wanted.access == Access::Account && wanted.endpoint().is_ok() {
            if !self.token.0.is_empty() {
                self.error = None;
            }
            std::mem::take(&mut self.token)
        } else {
            Secret::default()
        };
        self.seen = wanted.clone();
        let typed = wanted.access == Access::Tastytrade && self.credentials.is_complete();
        if typed {
            self.error = None;
        }
        Save {
            settings: wanted,
            token,
            credentials: if typed {
                std::mem::take(&mut self.credentials)
            } else {
                Credentials::default()
            },
            remove_credentials: false,
        }
    }

    /// Why the account's address cannot be used, once something is typed.
    fn problem(&self, saved: &Settings) -> Option<&'static str> {
        let typed = Settings {
            address: self.address.clone(),
            ..saved.clone()
        };
        (typed.access == Access::Account
            && !typed.address.trim().is_empty()
            && typed.endpoint().is_err())
        .then(|| tr!("Enter the whole address, starting with wss://"))
    }
}

/// The fields; what they come to when something changed.
pub fn body(
    ui: &mut egui::Ui,
    state: &mut DxFeedState,
    saved: &Settings,
    sign_in: SignIn,
) -> Option<Save> {
    state.load(saved);
    let mut wanted = saved.clone();
    card::card(
        ui,
        Icon::ChartUptrend,
        tr!("Use dxFeed"),
        Some(tr!(
            "Lists its markets in the symbol search. DXFEED: before a symbol searches it alone."
        )),
        |ui| {
            card::switch(ui, &mut wanted.enabled);
        },
    );
    ui.add_space(14.0);
    kit::segmented(
        ui,
        Id::unique("dxfeed-account"),
        &[
            (Access::Demo, tr!("Public demo")),
            (Access::Account, tr!("My account")),
            (Access::Tastytrade, "tastytrade"),
        ],
        &mut wanted.access,
    );
    ui.add_space(12.0);
    let mut remove = false;
    if wanted.access == Access::Account {
        let address = field(
            ui,
            "dxfeed-address",
            tr!("WebSocket address"),
            Some(tr!("From your dxFeed welcome letter.")),
            "wss://your-endpoint.dxfeed.com/…",
            &mut state.address,
            false,
        );
        state.autosave.watch(&address, false);
        ui.add_space(12.0);
        let token = field(
            ui,
            "dxfeed-token",
            tr!("Token"),
            Some(tr!(
                "Kept in the system's password storage. Leave empty to keep the saved one."
            )),
            "",
            &mut state.token.0,
            true,
        );
        // A secret waits for the field to be left: a pause must not save half a token.
        state.autosave.watch(&token, true);
        if let Some(problem) = state.problem(&wanted) {
            ui.add_space(8.0);
            status_message(ui, problem, true);
        }
        if let Some(error) = &state.error {
            ui.add_space(8.0);
            status_message(ui, error, true);
        }
    } else if wanted.access == Access::Tastytrade {
        remove = tastytrade(ui, state, saved, sign_in);
    } else {
        ui.add(
            egui::Label::new(kit::text(
                tr!(
                    "The public demo has a few US stocks, ETFs and indices, about 15 minutes late. It needs no account."
                ),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .wrap(),
        );
    }
    let due = state.autosave.due(ui.ctx());
    if remove {
        // Removing wins over what is typed: the two are never asked together.
        state.credentials = Credentials::default();
    }
    (due || remove || wanted != *saved).then(|| Save {
        remove_credentials: remove,
        ..state.save(wanted)
    })
}

/// A wrapped line of explanation.
fn note(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

/// The tastytrade sign-in; whether removing the saved credentials was asked.
fn tastytrade(
    ui: &mut egui::Ui,
    state: &mut DxFeedState,
    saved: &Settings,
    sign_in: SignIn,
) -> bool {
    note(
        ui,
        tr!(
            "Create an OAuth application with the read scope at tastytrade (Manage ▸ My Profile ▸ API), then a grant for it. DegenView fetches the daily quote token itself."
        ),
    );
    ui.add_space(8.0);
    kit::open_button(ui, tr!("Open tastytrade"), TASTYTRADE_PAGE);
    ui.add_space(12.0);
    let secret = field(
        ui,
        "dxfeed-tastytrade-secret",
        tr!("Client secret"),
        None,
        "",
        &mut state.credentials.client_secret.0,
        true,
    );
    state.autosave.watch(&secret, true);
    ui.add_space(12.0);
    let refresh = field(
        ui,
        "dxfeed-tastytrade-refresh",
        tr!("Refresh token"),
        Some(tr!(
            "Both are kept in the system's password storage. Leave empty to keep the saved ones."
        )),
        "",
        &mut state.credentials.refresh_token.0,
        true,
    );
    state.autosave.watch(&refresh, true);
    if let Some(error) = &state.error {
        ui.add_space(8.0);
        status_message(ui, error, true);
    }
    if !saved.tastytrade_saved {
        return false;
    }
    let status = match sign_in {
        SignIn::Idle => None,
        SignIn::SigningIn => Some((tr!("Signing in…"), false)),
        SignIn::SignedIn => Some((tr!("Signed in to tastytrade."), false)),
        SignIn::Failed(why) => Some((failure(why), true)),
    };
    if let Some((text, is_error)) = status {
        ui.add_space(8.0);
        status_message(ui, text, is_error);
    }
    // The sign-in ends on a worker: look again soon.
    ui.ctx().request_repaint_after(Duration::from_millis(500));
    ui.add_space(10.0);
    kit::destructive_button(ui, tr!("Remove credentials")).clicked()
}

fn failure(why: SignInFailure) -> &'static str {
    match why {
        SignInFailure::Rejected => {
            tr!("tastytrade did not accept the client secret or refresh token.")
        }
        SignInFailure::Unreachable => {
            tr!("tastytrade could not be reached. It will be tried again.")
        }
        SignInFailure::Answered(_) => tr!("tastytrade did not give a quote token."),
        SignInFailure::Unreadable => {
            tr!("The saved credentials could not be read. Enter them again.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Clicker;

    #[test]
    fn a_token_is_saved_only_for_an_address_it_can_belong_to() {
        let mut state = DxFeedState::default();
        let account = Settings {
            access: Access::Account,
            ..Settings::default()
        };
        state.load(&account);
        state.token = Secret("secret".to_owned());
        assert_eq!(state.save(account.clone()).token, Secret::default());
        state.address = "wss://feed.example.com/dxlink-ws".to_owned();
        let save = state.save(account);
        let (saved, token) = (save.settings, save.token);
        assert_eq!(saved.address, "wss://feed.example.com/dxlink-ws");
        assert_eq!(token, Secret("secret".to_owned()));
        assert_eq!(state.token, Secret::default());
    }

    #[test]
    fn removing_the_credentials_saves_none_that_are_typed() {
        let saved = Settings {
            enabled: true,
            access: Access::Tastytrade,
            tastytrade_saved: true,
            ..Settings::default()
        };
        let mut state = DxFeedState::default();
        let mut saves = Vec::new();
        let mut form = |ui: &mut egui::Ui| {
            saves.extend(body(ui, &mut state, &saved, SignIn::Idle));
        };
        let mut screen = Clicker::new(egui::vec2(560.0, 700.0));
        egui_extras::install_image_loaders(&screen.context());
        for _ in 0..4 {
            screen.frame(Vec::new(), &mut form);
        }
        for (label, typed) in [("Client secret", "secret"), ("Refresh token", "refresh")] {
            let title = screen.rects_of(label)[0];
            screen.click_at(title.left_bottom() + egui::vec2(60.0, 24.0), &mut form);
            screen.frame(vec![egui::Event::Text(typed.to_owned())], &mut form);
        }
        // The refresh token's field still has the focus.
        screen.click_text("Remove credentials", &mut form);
        assert!(
            saves.iter().any(|save| save.remove_credentials),
            "{saves:?}"
        );
        assert!(
            saves.iter().all(|save| !save.credentials.is_complete()),
            "{saves:?}"
        );
    }

    #[test]
    fn tastytrade_credentials_are_saved_once_both_are_typed() {
        let saved = Settings {
            enabled: true,
            access: Access::Tastytrade,
            ..Settings::default()
        };
        let mut state = DxFeedState::default();
        let mut saves = Vec::new();
        let mut form = |ui: &mut egui::Ui| {
            saves.extend(body(ui, &mut state, &saved, SignIn::Idle));
        };
        let mut screen = Clicker::new(egui::vec2(560.0, 700.0));
        egui_extras::install_image_loaders(&screen.context());
        // The layout settles over the first frames.
        for _ in 0..4 {
            screen.frame(Vec::new(), &mut form);
        }
        let mut type_under = |screen: &mut Clicker, label: &str, event: egui::Event| {
            let title = screen.rects_of(label)[0];
            screen.click_at(title.left_bottom() + egui::vec2(60.0, 24.0), &mut form);
            screen.frame(vec![event], &mut form);
            // Leaving the field is what saves.
            screen.click_at(egui::pos2(540.0, 680.0), &mut form);
        };
        let secret = egui::Event::Text(" secret ".to_owned());
        type_under(&mut screen, "Client secret", secret);
        let refresh = egui::Event::Paste("refresh".to_owned());
        type_under(&mut screen, "Refresh token", refresh);
        let complete: Vec<&Save> = saves
            .iter()
            .filter(|save| save.credentials.is_complete())
            .collect();
        assert_eq!(complete.len(), 1, "{saves:?}");
        assert_eq!(complete[0].credentials.client_secret.0, " secret ");
        assert_eq!(complete[0].credentials.refresh_token.0, "refresh");
        assert_eq!(state.credentials, Credentials::default());
    }
}
