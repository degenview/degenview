//! Settings ▸ Market Data ▸ dxFeed: whether the market is on, and whether it reads the public demo
//! or the user's own account. Everything saves as it is entered.

use crate::i18n::tr;
use crate::model::custom::Secret;
use crate::model::dxfeed::Settings;
use crate::ui::icons::Icon;
use crate::ui::kit::{Autosave, field};
use crate::ui::settings::card;
use crate::ui::settings::window::status_message;
use crate::ui::{kit, theme};
use eframe::egui::{self, Id};

#[derive(Default)]
pub struct DxFeedState {
    loaded: bool,
    /// The saved settings the draft was last read from; read again when they change under it.
    seen: Settings,
    address: String,
    /// What is typed; empty leaves the saved token as it is.
    token: Secret,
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

    /// The settings and token to save for `wanted`. A token waits for an address it belongs to.
    fn save(&mut self, mut wanted: Settings) -> (Settings, Secret) {
        wanted.address = self.address.trim().to_owned();
        let token = if wanted.account && wanted.endpoint().is_ok() {
            if !self.token.0.is_empty() {
                self.error = None;
            }
            std::mem::take(&mut self.token)
        } else {
            Secret::default()
        };
        self.seen = wanted.clone();
        (wanted, token)
    }

    /// Why the account's address cannot be used, once something is typed.
    fn problem(&self, saved: &Settings) -> Option<&'static str> {
        let typed = Settings {
            address: self.address.clone(),
            ..saved.clone()
        };
        (typed.account && !typed.address.trim().is_empty() && typed.endpoint().is_err())
            .then(|| tr!("Enter the whole address, starting with wss://"))
    }
}

/// The fields; what they come to when something changed.
pub fn body(
    ui: &mut egui::Ui,
    state: &mut DxFeedState,
    saved: &Settings,
) -> Option<(Settings, Secret)> {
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
        &[(false, tr!("Public demo")), (true, tr!("My account"))],
        &mut wanted.account,
    );
    ui.add_space(12.0);
    if wanted.account {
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
    (due || wanted != *saved).then(|| state.save(wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_saved_only_for_an_address_it_can_belong_to() {
        let mut state = DxFeedState::default();
        let account = Settings {
            account: true,
            ..Settings::default()
        };
        state.load(&account);
        state.token = Secret("secret".to_owned());
        assert_eq!(state.save(account.clone()).1, Secret::default());
        state.address = "wss://feed.example.com/dxlink-ws".to_owned();
        let (saved, token) = state.save(account);
        assert_eq!(saved.address, "wss://feed.example.com/dxlink-ws");
        assert_eq!(token, Secret("secret".to_owned()));
        assert_eq!(state.token, Secret::default());
    }
}
