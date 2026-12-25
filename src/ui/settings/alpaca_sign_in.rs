//! Settings ▸ Market Data ▸ Alpaca ▸ Sign in with Alpaca: the way to use Alpaca without pasting an API key id and
//! secret. It sits above the key fields and works beside them: the keys stay saved while the user
//! is signed in and sign requests again after Sign Out, so nobody who already uses keys has to
//! choose, and nobody loses them by trying this. The steps and what is kept are in
//! [`service::alpaca_sign_in`](crate::service::alpaca_sign_in).
//!
//! Before the browser opens, Alpaca's required disclosure is shown (Alpaca Connect asks every
//! application to show it at the moment of connecting), in a dialog with Continue and Cancel.

use crate::i18n::tr;
use crate::service::alpaca_sign_in::{self, Failure, SignIn};
use crate::service::keychain::api_keys::{AlpacaSignIn, AlpacaSignInStore};
use crate::service::provider_message;
use crate::ui::icons::Icon;
use crate::ui::kit::dialog::{self, Dialog};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, Tone, destructive_button, disclosure};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use eframe::egui;

/// The page where DegenView's documentation explains what signing in does.
const LEARN_MORE_URL: &str =
    "https://docs.degenview.app/markets/data-sources#set-up-alpaca-for-stocks";
/// Where a user takes DegenView's access away at Alpaca.
const CONNECTED_APPS_URL: &str = "https://app.alpaca.markets/connect";

/// What the page keeps between frames.
#[derive(Default)]
pub struct SignInForm {
    loaded: bool,
    signed_in: bool,
    /// The sign-in is under way: the browser is open at Alpaca.
    attempt: Option<SignIn>,
    /// Alpaca's disclosure is on screen.
    asking: bool,
    /// What the last attempt or Sign Out said.
    status: Option<StatusMessage>,
}

impl SignInForm {
    pub(super) fn load(&mut self, store: &AlpacaSignInStore) {
        if !self.loaded {
            self.loaded = true;
            self.signed_in = store.is_configured();
        }
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The badge of a saved sign-in.
    pub(super) fn saved_badge() -> (&'static str, Tone) {
        (tr!("Signed in"), Tone::Good)
    }

    /// What the page's badge says while a sign-in is waiting or saved; none otherwise, and the keys
    /// speak.
    pub(super) fn badge(&self) -> Option<(&'static str, Tone)> {
        if self.attempt.is_some() {
            Some((tr!("Waiting for Alpaca"), Tone::Neutral))
        } else if self.signed_in {
            Some(Self::saved_badge())
        } else {
            None
        }
    }

    /// Takes the end of an attempt when it has come.
    fn poll(&mut self) {
        let Some(attempt) = &mut self.attempt else {
            return;
        };
        let Some(outcome) = attempt.poll() else {
            return;
        };
        self.attempt = None;
        self.status = match outcome {
            Ok(_) => {
                self.signed_in = true;
                crate::service::fundamentals::keys_changed();
                Some(StatusMessage::ok(tr!("Signed in with Alpaca.")))
            }
            Err(Failure::Cancelled) => None,
            Err(failure) => Some(StatusMessage::error(failure_message(&failure))),
        };
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.status = None;
        match alpaca_sign_in::begin(Some(ctx.into())) {
            Ok(attempt) => {
                ctx.open_url(egui::OpenUrl::new_tab(attempt.url()));
                self.attempt = Some(attempt);
            }
            Err(failure) => self.status = Some(StatusMessage::error(failure_message(&failure))),
        }
    }

    /// Removes the token from this Mac; the saved keys, if any, sign requests again.
    fn sign_out(&mut self, store: &AlpacaSignInStore) {
        self.status = Some(match store.save(&AlpacaSignIn::default()) {
            Ok(()) => {
                self.signed_in = false;
                crate::service::fundamentals::keys_changed();
                StatusMessage::ok(tr!("Signed out."))
            }
            Err(error) => StatusMessage::error(tr!("Could not sign out: {error}", error = error.0)),
        });
    }
}

/// What a failed sign-in says. Every end of an attempt but the user's own cancelling gets a line.
fn failure_message(failure: &Failure) -> String {
    match failure {
        Failure::Denied => tr!("Alpaca did not give DegenView access.").to_owned(),
        Failure::TimedOut => tr!("The sign-in was not approved in time. Try again.").to_owned(),
        Failure::Cancelled => String::new(),
        Failure::Local => tr!("DegenView could not start the sign-in on this computer.").to_owned(),
        Failure::Network => tr!("Could not reach DegenView's sign-in service.").to_owned(),
        Failure::Service(status) => tr!(
            "DegenView's sign-in service answered with an error ({status}).",
            status = status
        ),
        Failure::Expired => tr!("The sign-in expired. Try again.").to_owned(),
        Failure::Refused => tr!("Alpaca refused the sign-in. Try again.").to_owned(),
        Failure::NotAccepted(error) => tr!(
            "Alpaca did not accept the sign-in for market data: {reason}",
            reason = provider_message::message(error)
        ),
        Failure::NotSaved(error) => tr!("Could not save the sign-in: {error}", error = error),
    }
}

/// Option A of the page: signing in with the Alpaca account. A card with a header that does not
/// fold, level with the keys' card below it, so the two read as two ways to the same thing.
/// `keys_saved`: API keys are saved too, which the card says stay as they are.
pub(in crate::ui) fn sign_in_section(
    ui: &mut egui::Ui,
    form: &mut SignInForm,
    store: &AlpacaSignInStore,
    keys_saved: bool,
) {
    form.load(store);
    form.poll();
    option_card(ui, |ui| {
        disclosure::header(ui, Icon::AlpacaMark, tr!("Sign in with Alpaca"), &[]);
        option_body(ui, |ui| {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                for line in hint(form, keys_saved) {
                    ui.add(
                        egui::Label::new(kit::text(
                            line,
                            kit::size::CAPTION + 0.5,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ))
                        .wrap(),
                    );
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                buttons(ui, form, store);
            });
            if let Some(status) = &form.status {
                status_message(ui, &status.text(), status.is_error);
            }
            if form.signed_in && form.attempt.is_none() {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add(
                        egui::Label::new(kit::text(
                            tr!(
                                "Signing out does not remove DegenView from your Connected Apps at Alpaca."
                            ),
                            kit::size::CAPTION + 0.5,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ))
                        .wrap(),
                    );
                    if ui
                        .link(
                            kit::text(
                                tr!("Open Alpaca Connect"),
                                kit::size::CAPTION + 0.5,
                                kit::REGULAR,
                                theme::text_secondary(),
                            )
                            .underline(),
                        )
                        .clicked()
                    {
                        ui.ctx()
                            .open_url(egui::OpenUrl::new_tab(CONNECTED_APPS_URL));
                    }
                });
            }
        });
    });
    if form.asking {
        disclosure(ui.ctx(), form);
    }
}

/// The card of one of the page's two options: flat, no padding of its own, a header row and then a
/// body from [`option_body`]. Both options use it, so their edges and title columns line up.
pub(in crate::ui) fn option_card(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    kit::card_frame(false)
        .inner_margin(egui::Margin::ZERO)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            content(ui);
        });
}

/// What an option's header opens onto: in the column the header's title starts at, with the card's
/// own gap between blocks.
pub(in crate::ui) fn option_body(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: disclosure::BODY_INDENT as i8,
            right: 14,
            top: 0,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            content(ui);
        });
}

/// What the card says under its title, a sentence to a line so none wraps to a lone word.
fn hint(form: &SignInForm, keys_saved: bool) -> Vec<&'static str> {
    let keys_stay = tr!("Your saved API keys stay, and are used again if you sign out.");
    let mut lines = match (form.attempt.is_some(), form.signed_in) {
        (true, _) => vec![tr!("Approve DegenView in the browser window that opened.")],
        (false, true) => vec![tr!("Stock data, dividends and splits use this sign-in.")],
        (false, false) => vec![
            tr!("Sign in on Alpaca's website instead of copying API keys."),
            tr!("DegenView never sees your Alpaca password."),
        ],
    };
    if keys_saved && form.attempt.is_none() {
        lines.push(keys_stay);
    }
    lines
}

fn buttons(ui: &mut egui::Ui, form: &mut SignInForm, store: &AlpacaSignInStore) {
    if let Some(attempt) = &form.attempt {
        ui.add(LoadingIndicator::new().size(14.0));
        if kit::sheet_button(ui, tr!("Open Again"), false, true).clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(attempt.url()));
        }
        if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
            attempt.cancel();
        }
    } else if form.signed_in {
        if destructive_button(ui, tr!("Sign Out")).clicked() {
            form.sign_out(store);
        }
    } else if kit::sheet_button(ui, tr!("Connect with Alpaca"), true, true).clicked() {
        form.asking = true;
    }
}

/// Alpaca's disclosure, word for word as Alpaca Connect requires it, with DegenView's name.
fn disclosure(ctx: &egui::Context, form: &mut SignInForm) {
    let mut spec = Dialog::new(
        Icon::CheckmarkSeal,
        kit::ORANGE,
        tr!("Authorize DegenView"),
        tr!(
            "By allowing DegenView to access your Alpaca account, you are granting DegenView access to your account information and authorization to place transactions in your account at your direction. Alpaca does not warrant or guarantee that DegenView will work as advertised or expected."
        ),
        tr!("Continue to Alpaca"),
    );
    spec.cautious = true;
    let outcome = dialog::show(
        ctx,
        egui::Id::unique("alpaca-sign-in-disclosure"),
        &spec,
        |ui| {
            ui.add_space(8.0);
            let learn_more = kit::text(
                tr!("Before authorizing, learn more about DegenView."),
                kit::size::BODY,
                kit::REGULAR,
                theme::text_secondary(),
            )
            .underline();
            if ui.link(learn_more).clicked() {
                ctx.open_url(egui::OpenUrl::new_tab(LEARN_MORE_URL));
            }
        },
    );
    match outcome {
        Some(dialog::Outcome::Accepted) => {
            form.asking = false;
            form.start(ctx);
        }
        Some(_) => form.asking = false,
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::MemoryBackend;
    use degenview_market::error::{ErrorKind, ProviderError};
    use degenview_market_core::DataSource;

    fn store() -> AlpacaSignInStore {
        AlpacaSignInStore::with_backend(Box::new(MemoryBackend::default()))
    }

    fn signed_in_store() -> AlpacaSignInStore {
        let store = store();
        store
            .save(&AlpacaSignIn {
                access_token: "token".to_owned(),
                scope: "data".to_owned(),
            })
            .unwrap();
        store
    }

    #[test]
    fn the_page_starts_signed_in_only_when_a_token_is_saved() {
        let mut form = SignInForm::default();
        form.load(&store());
        assert!(!form.signed_in);
        assert_eq!(form.badge(), None);
        let mut form = SignInForm::default();
        form.load(&signed_in_store());
        assert!(form.signed_in);
        assert_eq!(form.badge(), Some(("Signed in", Tone::Good)));
    }

    #[test]
    fn signing_out_removes_only_the_token_and_says_so() {
        let tokens = signed_in_store();
        let mut form = SignInForm::default();
        form.load(&tokens);
        form.sign_out(&tokens);
        assert!(!form.signed_in);
        assert!(!tokens.is_configured());
        let status = form.status.as_ref().expect("a line");
        assert!(!status.is_error);
        assert_eq!(status.text(), "Signed out.");
    }

    #[test]
    fn every_failure_but_cancelling_has_a_line_of_its_own() {
        let refused = ProviderError::new(DataSource::Alpaca, ErrorKind::Unauthorized);
        let lines: Vec<String> = [
            Failure::Denied,
            Failure::TimedOut,
            Failure::Local,
            Failure::Network,
            Failure::Service(502),
            Failure::Expired,
            Failure::Refused,
            Failure::NotAccepted(refused),
            Failure::NotSaved("locked".to_owned()),
        ]
        .iter()
        .map(failure_message)
        .collect();
        assert!(lines.iter().all(|line| !line.is_empty()));
        let mut distinct = lines.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), lines.len(), "{lines:?}");
        assert!(
            lines.contains(&"DegenView's sign-in service answered with an error (502).".to_owned())
        );
        assert!(failure_message(&Failure::Cancelled).is_empty());
    }

    #[test]
    fn the_hint_tells_whether_the_keys_are_kept_and_what_the_sign_in_covers() {
        let says = |form: &SignInForm, keys_saved: bool, part: &str| {
            hint(form, keys_saved)
                .iter()
                .any(|line| line.contains(part))
        };
        let mut form = SignInForm::default();
        assert!(says(&form, false, "password"));
        assert!(!says(&form, false, "saved API keys"));
        assert!(says(&form, true, "saved API keys stay"));
        form.signed_in = true;
        assert!(says(&form, true, "saved API keys stay"));
        assert!(!says(&form, false, "saved API keys"));
        assert!(says(&form, false, "dividends and splits use this sign-in"));
        assert!(
            !says(&form, false, "Live trading"),
            "Alpaca has no live trading here"
        );
        // One sentence to a line: nothing is joined into a paragraph that can end on a lone word.
        for keys_saved in [false, true] {
            for line in hint(&form, keys_saved) {
                assert_eq!(line.matches(". ").count(), 0, "{line}");
            }
        }
    }

    #[test]
    fn the_disclosure_is_alpacas_text_with_the_apps_name() {
        // Alpaca Connect's wording (the application review asks for it as it is), minus its
        // title, which the dialog shows as its own.
        let required = "By allowing DegenView to access your Alpaca account, you are granting DegenView access to your account information and authorization to place transactions in your account at your direction. Alpaca does not warrant or guarantee that DegenView will work as advertised or expected.";
        let source = include_str!("alpaca_sign_in.rs");
        assert!(source.contains(required));
        assert!(source.contains("tr!(\"Authorize DegenView\")"));
        assert!(source.contains("Before authorizing, learn more about DegenView."));
    }

    /// The card in each state, in both themes; with `DEGENVIEW_GALLERY_DIR` set they are written out
    /// to look at.
    #[test]
    fn the_card_draws_in_every_state_in_both_themes() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::window::{
            SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell,
        };
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme, apply};
        let _theme = RestoreDefaultTheme;
        for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for state in [
                "idle",
                "idle-with-keys",
                "signed-in",
                "waiting",
                "failed",
                "disclosure",
            ] {
                let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
                apply(&screen.ctx, app_theme);
                let tokens = if state == "signed-in" {
                    signed_in_store()
                } else {
                    store()
                };
                let mut form = SignInForm::default();
                match state {
                    "waiting" => {
                        form.attempt = Some(alpaca_sign_in::begin(None).expect("a listener"))
                    }
                    "failed" => {
                        form.status = Some(StatusMessage::error(failure_message(&Failure::Denied)));
                    }
                    "disclosure" => form.asking = true,
                    _ => {}
                }
                let keys_saved = state == "idle-with-keys";
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        let mut shell =
                            ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                        page_shell(
                            &mut shell,
                            SettingsSection::MarketData,
                            "How to get the key.",
                            |ui| {
                                sign_in_section(ui, &mut form, &tokens, keys_saved);
                            },
                        );
                    }));
                }
                let last = last.expect("a frame");
                assert!(
                    Screen::truncated_text(&last).is_empty(),
                    "{state} {theme_name}"
                );
                if gallery_dir().is_some() {
                    screen.save(
                        &format!("settings-alpaca-sign-in-{state}-{theme_name}"),
                        last,
                    );
                }
            }
        }
    }
}
