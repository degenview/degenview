//! Settings ▸ Alpaca, Settings ▸ Oanda and Settings ▸ CoinMarketCap: the API keys that unlock US
//! stock data, Oanda's forex and CFD markets, and raise the market-index rate limits. Pages over
//! the shared key stores; saving, removing and the connection tests happen here, since the stores
//! are process-wide, but every rule (what may be saved, what the status says) is a plain function
//! tested against in-memory stores.

use crate::i18n::tr;
use crate::model::labels;
use crate::host::trading::TradingHub;
use crate::service::keychain::api_keys::{
    AlpacaCredentials, AlpacaCredentialsStore, ApiKeyStore, CredentialPair, CredentialsStore,
    OandaCredentialsStore, TqSdkCredentials, TqSdkCredentialsStore, TqSdkTradeCredentials,
    TqSdkTradeCredentialsStore,
};
use crate::model::broker::venue::TradingVenue;
use std::sync::Arc;
use crate::service::provider_message;
use crate::service::work_queue;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{Autosave, Tone, destructive_button, field, open_button};
use crate::ui::settings::brokers::step_row;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::connection_test::ConnectionTest;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use degenview_market::error::ProviderError;
use degenview_market_core::DataSource;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use eframe::egui;

pub type AlpacaForm = CredentialForm<AlpacaCredentials>;
pub type OandaForm = CredentialForm<OandaCredentials>;

#[derive(Default)]
pub struct CredentialForm<C> {
    credentials: C,
    loaded: bool,
    is_saved: bool,
    /// What saving or removing last said.
    status: Option<StatusMessage>,
    /// A test of the credentials in the fields.
    test: ConnectionTest<C, Result<(), ProviderError>>,
    autosave: Autosave,
}

/// Whose one API key a [`KeyForm`] edits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyOwner {
    /// Optional: CoinMarketCap answers without one, at lower limits.
    CoinMarketCap,
    /// Required: Tiingo answers nothing without one.
    Tiingo,
}

/// The form of a provider's one API key (CoinMarketCap, Tiingo).
pub struct KeyForm {
    owner: KeyOwner,
    pub api_key: String,
    loaded: bool,
    pub configured: bool,
    /// What saving or removing last said.
    pub status: Option<StatusMessage>,
    /// A test of the saved key.
    test: ConnectionTest<(), Result<(), ProviderError>>,
    autosave: Autosave,
}

pub struct ApiKeysState {
    pub alpaca: AlpacaForm,
    pub oanda: OandaForm,
    pub tqsdk: TqSdkForm,
    pub tqsdk_trade: TqSdkTradeForm,
    pub cmc: KeyForm,
    pub tiingo: KeyForm,
}

impl Default for ApiKeysState {
    fn default() -> Self {
        Self {
            alpaca: AlpacaForm::default(),
            oanda: OandaForm::default(),
            tqsdk: TqSdkForm::default(),
            tqsdk_trade: TqSdkTradeForm::default(),
            cmc: KeyForm::new(KeyOwner::CoinMarketCap),
            tiingo: KeyForm::new(KeyOwner::Tiingo),
        }
    }
}

#[derive(Default)]
pub struct TqSdkForm {
    pub username: String,
    pub password: String,
    loaded: bool,
    pub is_saved: bool,
    pub status: Option<StatusMessage>,
    test: ConnectionTest<(String, String), Result<(), ProviderError>>,
    autosave: Autosave,
}

#[derive(Default)]
pub struct TqSdkTradeForm {
    pub broker_id: String,
    pub account_id: String,
    pub password: String,
    loaded: bool,
    pub is_saved: bool,
    pub status: Option<StatusMessage>,
    autosave: Autosave,
}

pub trait CredentialFormCopy: CredentialPair + PartialEq + Send + 'static {
    const SOURCE: DataSource;
    fn saved_label() -> &'static str;
    fn removed_message() -> &'static str;
    fn remove_error(error: String) -> String;
    /// The stored credentials were saved or removed.
    fn stored_changed() {}
}

impl CredentialFormCopy for AlpacaCredentials {
    const SOURCE: DataSource = DataSource::Alpaca;

    fn saved_label() -> &'static str {
        tr!("Keys saved")
    }

    fn removed_message() -> &'static str {
        tr!("Keys removed. Stock charts need keys to load.")
    }

    fn remove_error(error: String) -> String {
        tr!("Could not remove the keys: {error}", error = error)
    }

    fn stored_changed() {
        crate::service::fundamentals::keys_changed();
    }
}

impl CredentialFormCopy for OandaCredentials {
    const SOURCE: DataSource = DataSource::Oanda;

    fn saved_label() -> &'static str {
        tr!("Credentials saved")
    }

    fn removed_message() -> &'static str {
        tr!("Credentials removed. Oanda charts need them to load.")
    }

    fn remove_error(error: String) -> String {
        tr!("Could not remove the credentials: {error}", error = error)
    }
}

impl<C: CredentialFormCopy> CredentialForm<C> {
    fn load(&mut self, store: &CredentialsStore<C>) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.is_saved = store.is_configured();
        if self.is_saved {
            self.credentials = store.credentials();
        }
    }

    fn can_save(&self) -> bool {
        self.credentials.is_configured()
    }

    fn badge(&self) -> (&'static str, Tone) {
        if self.is_saved {
            (C::saved_label(), Tone::Good)
        } else {
            (tr!("Not configured"), Tone::Neutral)
        }
    }

    fn save(&mut self, store: &CredentialsStore<C>) {
        self.status = Some(match store.save(&self.credentials) {
            Ok(()) => {
                self.is_saved = self.can_save();
                C::stored_changed();
                StatusMessage::saved_securely()
            }
            Err(error) => StatusMessage::error(tr!("Could not save: {error}", error = error.0)),
        });
    }

    fn save_if_due(&mut self, ctx: &egui::Context, store: &CredentialsStore<C>) {
        if self.autosave.due(ctx) && self.can_save() {
            self.save(store);
        }
    }

    fn is_testing(&self) -> bool {
        self.test.is_running()
    }

    fn start_test(
        &mut self,
        repaint: Option<&egui::Context>,
        test: impl FnOnce(C) -> Result<(), ProviderError> + Send + 'static,
    ) {
        self.status = None;
        let credentials = self.credentials.clone();
        let tested = credentials.clone();
        self.test.start(tested, || {
            work_queue::start_for(C::SOURCE, repaint.map(Into::into), move || {
                test(credentials)
            })
        });
    }

    fn poll_test(&mut self) {
        self.test.follow(&self.credentials, connection_status);
    }

    /// The lines under the buttons: what the test of these credentials said, and what saving
    /// did.
    fn statuses(&self) -> impl Iterator<Item = &StatusMessage> {
        [self.test.answer(&self.credentials), self.status.as_ref()]
            .into_iter()
            .flatten()
    }

    fn remove(&mut self, store: &CredentialsStore<C>) {
        self.autosave.cancel();
        self.status = Some(match store.save(&C::default()) {
            Ok(()) => {
                self.credentials = C::default();
                self.is_saved = false;
                C::stored_changed();
                StatusMessage::ok(C::removed_message())
            }
            Err(error) => StatusMessage::error(C::remove_error(error.0)),
        });
    }
}

// MARK: Single-key rules

impl KeyForm {
    pub fn new(owner: KeyOwner) -> Self {
        Self {
            owner,
            api_key: String::new(),
            loaded: false,
            configured: false,
            status: None,
            test: ConnectionTest::default(),
            autosave: Autosave::default(),
        }
    }

    pub fn load(&mut self, store: &ApiKeyStore) {
        if !self.loaded {
            self.loaded = true;
            self.configured = store.is_configured();
        }
    }

    pub fn can_save(&self) -> bool {
        !self.api_key.trim().is_empty()
    }

    pub fn is_testing(&self) -> bool {
        self.test.is_running()
    }

    pub fn badge(&self) -> (&'static str, Tone) {
        match (self.configured, self.owner) {
            (true, _) => (tr!("API key configured"), Tone::Good),
            (false, KeyOwner::CoinMarketCap) => (tr!("Public API mode"), Tone::Neutral),
            (false, KeyOwner::Tiingo) => (tr!("Not configured"), Tone::Neutral),
        }
    }

    pub fn field_title(&self) -> &'static str {
        if self.configured {
            tr!("Replace API Key")
        } else {
            tr!("API Key")
        }
    }

    pub fn field_hint(&self) -> &'static str {
        if self.configured {
            crate::platform::credential_saved_hint()
        } else {
            crate::platform::credential_stored_hint()
        }
    }

    pub fn save(&mut self, store: &ApiKeyStore) {
        self.test.forget();
        self.status = Some(match store.save(&self.api_key) {
            Ok(()) => {
                self.configured = true;
                self.api_key.clear();
                StatusMessage::saved_securely()
            }
            Err(error) => StatusMessage::error(tr!("Could not save: {error}", error = error.0)),
        });
    }

    pub fn remove(&mut self, store: &ApiKeyStore) {
        self.test.forget();
        self.status = Some(match store.remove() {
            Ok(()) => {
                self.api_key.clear();
                self.configured = false;
                StatusMessage::ok(match self.owner {
                    KeyOwner::CoinMarketCap => tr!("Key removed. Public API mode is active."),
                    KeyOwner::Tiingo => tr!("Key removed."),
                })
            }
            Err(error) => {
                StatusMessage::error(tr!("Could not remove the key: {error}", error = error.0))
            }
        });
    }

    /// Runs `test` on a worker that may wait on the user (it reads the saved key, which may
    /// prompt); `poll_test` picks up the answer.
    pub fn start_test(
        &mut self,
        repaint: Option<&egui::Context>,
        test: impl FnOnce() -> Result<(), ProviderError> + Send + 'static,
    ) {
        self.status = None;
        self.test.start((), || {
            work_queue::SNAPSHOTS.start(repaint.map(Into::into), test)
        });
    }

    /// Takes the connection test's answer when it has arrived.
    pub fn poll_test(&mut self) {
        self.test.follow(&(), connection_status);
    }

    /// The lines under the buttons: what the test said, and what saving did.
    pub fn statuses(&self) -> impl Iterator<Item = &StatusMessage> {
        [self.test.answer(&()), self.status.as_ref()]
            .into_iter()
            .flatten()
    }
}

/// What a finished connection test says under its button (`None`: its job ended without answering).
fn connection_status(outcome: Option<Result<(), ProviderError>>) -> StatusMessage {
    match outcome {
        Some(Ok(())) => StatusMessage::ok(tr!("Connection successful.")),
        Some(Err(error)) => StatusMessage::error(provider_message::message(&error)),
        None => StatusMessage::error(tr!("The connection test stopped unexpectedly.")),
    }
}

// MARK: Views

/// A link with a leading "open" glyph: gray and underlined, as every link is.
pub(crate) fn link(ui: &mut egui::Ui, label: &str, url: &str) {
    let response = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            icons::inline(ui, Icon::ArrowUpRightSquare, 12.0, theme::text_secondary());
            ui.add(
                egui::Label::new(
                    kit::text(
                        label,
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    )
                    .underline(),
                )
                .sense(egui::Sense::click()),
            )
        })
        .inner
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url);
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

impl TqSdkForm {
    pub fn load(&mut self, store: &TqSdkCredentialsStore) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.is_saved = store.is_configured();
        if self.is_saved {
            let saved = store.credentials();
            self.username = saved.username;
            self.password = saved.password;
        }
    }

    pub fn can_save(&self) -> bool {
        !self.username.trim().is_empty() && !self.password.trim().is_empty()
    }

    pub fn badge(&self) -> (&'static str, Tone) {
        if self.is_saved {
            ("Account saved", Tone::Good)
        } else {
            ("Not configured", Tone::Neutral)
        }
    }

    pub fn save(&mut self, store: &TqSdkCredentialsStore) {
        let credentials = TqSdkCredentials {
            username: self.username.clone(),
            password: self.password.clone(),
        };
        self.status = Some(match store.save(&credentials) {
            Ok(()) => {
                self.is_saved = true;
                StatusMessage::saved_securely()
            }
            Err(error) => StatusMessage::error(format!("Could not save: {}", error.0)),
        });
    }

    pub fn save_if_due(&mut self, ctx: &egui::Context, store: &TqSdkCredentialsStore) {
        if self.autosave.due(ctx) && self.can_save() {
            self.save(store);
        }
    }

    pub fn is_testing(&self) -> bool {
        self.test.is_running()
    }

    pub fn start_test(&mut self, repaint: Option<&egui::Context>) {
        self.status = None;
        let user = self.username.clone();
        let pass = self.password.clone();
        let subject = (user.clone(), pass.clone());
        self.test.start(subject, || {
            work_queue::start_for(DataSource::TqSdk, repaint.map(Into::into), move || {
                crate::service::tqsdk_test_connection(&user, &pass)
            })
        });
    }

    pub fn poll_test(&mut self) {
        let subject = (self.username.clone(), self.password.clone());
        self.test.follow(&subject, connection_status);
    }

    pub fn statuses(&self) -> impl Iterator<Item = &StatusMessage> {
        let subject = (self.username.clone(), self.password.clone());
        [self.test.answer(&subject), self.status.as_ref()]
            .into_iter()
            .flatten()
    }

    pub fn remove(&mut self, store: &TqSdkCredentialsStore) {
        self.autosave.cancel();
        self.status = Some(match store.save(&TqSdkCredentials::default()) {
            Ok(()) => {
                self.username.clear();
                self.password.clear();
                self.is_saved = false;
                StatusMessage::ok("Account removed. Futures charts need a TqSdk account to load.")
            }
            Err(error) => {
                StatusMessage::error(format!("Could not remove the account: {}", error.0))
            }
        });
    }
}

impl TqSdkTradeForm {
    pub fn load(&mut self, store: &TqSdkTradeCredentialsStore) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        self.is_saved = store.is_configured();
        if self.is_saved {
            let saved = store.credentials();
            self.broker_id = saved.broker_id;
            self.account_id = saved.account_id;
            self.password = saved.password;
        } else if self.broker_id.is_empty() {
            self.broker_id = "快期模拟".to_owned();
        }
    }

    pub fn can_save(&self) -> bool {
        !self.broker_id.trim().is_empty()
            && !self.account_id.trim().is_empty()
            && !self.password.trim().is_empty()
    }

    pub fn credentials(&self) -> TqSdkTradeCredentials {
        TqSdkTradeCredentials {
            broker_id: self.broker_id.clone(),
            account_id: self.account_id.clone(),
            password: self.password.clone(),
        }
    }

    pub fn save_only(&mut self, store: &TqSdkTradeCredentialsStore) {
        self.status = Some(match store.save(&self.credentials()) {
            Ok(()) => {
                self.is_saved = true;
                StatusMessage::saved_securely()
            }
            Err(error) => StatusMessage::error(format!("Could not save: {}", error.0)),
        });
    }

    pub fn save_if_due(&mut self, ctx: &egui::Context, store: &TqSdkTradeCredentialsStore) {
        if self.autosave.due(ctx) && self.can_save() {
            self.save_only(store);
        }
    }

    pub fn remove(&mut self, store: &TqSdkTradeCredentialsStore) {
        self.autosave.cancel();
        self.status = Some(match store.save(&TqSdkTradeCredentials::default()) {
            Ok(()) => {
                self.broker_id = "快期模拟".to_owned();
                self.account_id.clear();
                self.password.clear();
                self.is_saved = false;
                StatusMessage::ok("Trade account removed.")
            }
            Err(error) => StatusMessage::error(format!("Could not remove: {}", error.0)),
        });
    }
}

pub fn tqsdk_body(
    ui: &mut egui::Ui,
    state: &mut ApiKeysState,
    store: &TqSdkCredentialsStore,
    trading_hub: Option<&Arc<TradingHub>>,
) {
    let form = &mut state.tqsdk;
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    let (text, tone) = form.badge();
    kit::status_badge(ui, text, tone);
    ui.add_space(18.0);
    section(ui, "Shinny (快期) account", None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let user = field(
                    ui,
                    "tqsdk-username",
                    "Shinny Username",
                    None,
                    "your-id",
                    &mut form.username,
                    false,
                );
                form.autosave.watch(&user, false);
                ui.add_space(12.0);
                let pass = field(
                    ui,
                    "tqsdk-password",
                    "Password",
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut form.password,
                    true,
                );
                form.autosave.watch(&pass, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, "Test Connection", false, form.can_save()).clicked()
                {
                    form.start_test(Some(ui.ctx()));
                }
                if form.is_saved && destructive_button(ui, "Remove Account").clicked() {
                    form.remove(store);
                }
            });
        });
        for status in form.statuses() {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    form.save_if_due(ui.ctx(), store);
    tqsdk_trade_section(ui, &mut state.tqsdk_trade, trading_hub);
    section(ui, "Getting an account", None, |ui| {
        card(ui, |ui| {
            step_row(ui, 1, "Create a Shinny Tech / 快期 account.");
            step_row(ui, 2, "Enter the username and password here.");
            link(ui, "Open Shinny Tech", "https://www.shinnytech.com/tqsdk/");
        });
    });
}

fn tqsdk_trade_section(
    ui: &mut egui::Ui,
    trade_form: &mut TqSdkTradeForm,
    trading_hub: Option<&Arc<TradingHub>>,
) {
    let trade_store = TqSdkTradeCredentialsStore::shared();
    trade_form.load(&trade_store);
    section(ui, "Futures trade account", None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let broker = field(
                    ui,
                    "tqsdk-broker-id",
                    "Broker",
                    None,
                    "快期模拟",
                    &mut trade_form.broker_id,
                    false,
                );
                trade_form.autosave.watch(&broker, false);
                ui.add_space(12.0);
                let account = field(
                    ui,
                    "tqsdk-account-id",
                    "Account ID",
                    None,
                    "",
                    &mut trade_form.account_id,
                    false,
                );
                trade_form.autosave.watch(&account, false);
                ui.add_space(12.0);
                let password = field(
                    ui,
                    "tqsdk-trade-password",
                    "Trade password",
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut trade_form.password,
                    true,
                );
                trade_form.autosave.watch(&password, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if let Some(hub) = trading_hub {
                    if kit::sheet_button(ui, "Save & Enable Trading", false, trade_form.can_save())
                        .clicked()
                    {
                        trade_form.save_only(&trade_store);
                        let _ = hub.enable(TradingVenue::TqSdk);
                    }
                    if trade_form.is_saved && destructive_button(ui, "Disable Trading").clicked() {
                        let _ = hub.disable(TradingVenue::TqSdk);
                    }
                } else if kit::sheet_button(ui, "Save", false, trade_form.can_save()).clicked() {
                    trade_form.save_only(&trade_store);
                }
                if trade_form.is_saved && destructive_button(ui, "Remove").clicked() {
                    trade_form.remove(&trade_store);
                }
            });
        });
        if let Some(status) = &trade_form.status {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    trade_form.save_if_due(ui.ctx(), &trade_store);
}

pub fn alpaca_body(ui: &mut egui::Ui, state: &mut ApiKeysState, store: &AlpacaCredentialsStore) {
    let form = &mut state.alpaca;
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    let (text, tone) = form.badge();
    kit::status_badge(ui, text, tone);
    ui.add_space(18.0);
    section(ui, tr!("API credentials"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let key_id = field(
                    ui,
                    "alpaca-key-id",
                    tr!("API Key ID"),
                    None,
                    "PK…",
                    &mut form.credentials.key_id,
                    false,
                );
                form.autosave.watch(&key_id, false);
                ui.add_space(12.0);
                let secret = field(
                    ui,
                    "alpaca-secret",
                    tr!("Secret Key"),
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut form.credentials.secret_key,
                    true,
                );
                form.autosave.watch(&secret, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, form.can_save())
                    .clicked()
                {
                    form.start_test(Some(ui.ctx()), |keys| {
                        crate::service::alpaca_test_connection(&keys.key_id, &keys.secret_key)
                    });
                }
                if form.is_saved && destructive_button(ui, tr!("Remove Keys")).clicked() {
                    form.remove(store);
                }
            });
        });
        for status in form.statuses() {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    // Both keys are needed, so nothing is saved until both are there.
    form.save_if_due(ui.ctx(), store);
    section(ui, tr!("Getting your keys"), None, |ui| {
        card(ui, |ui| {
            step_row(ui, 1, tr!("Create a free Alpaca account."));
            step_row(
                ui,
                2,
                tr!("Open the API Keys section of the dashboard and generate a key."),
            );
            step_row(
                ui,
                3,
                tr!("Copy both values here. Alpaca only shows the secret once."),
            );
            link(
                ui,
                tr!("Open the Alpaca dashboard"),
                "https://app.alpaca.markets/",
            );
        });
    });
}

pub fn oanda_body(ui: &mut egui::Ui, state: &mut ApiKeysState, store: &OandaCredentialsStore) {
    let form = &mut state.oanda;
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    let (text, tone) = form.badge();
    kit::status_badge(ui, text, tone);
    ui.add_space(18.0);
    section(ui, tr!("API credentials"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                kit::field_title(ui, tr!("Environment"));
                let chosen = form.credentials.environment;
                kit::segmented(
                    ui,
                    egui::Id::unique("oanda-environment"),
                    &OandaEnvironment::ALL
                        .map(|environment| (environment, labels::oanda_environment(environment))),
                    &mut form.credentials.environment,
                );
                if form.credentials.environment != chosen {
                    form.autosave.touch();
                }
                kit::field_hint(
                    ui,
                    tr!("An access token works only in the environment it was generated in."),
                );
                ui.add_space(12.0);
                let account_id = field(
                    ui,
                    "oanda-account-id",
                    tr!("Account ID"),
                    None,
                    match form.credentials.environment {
                        OandaEnvironment::Live => "001-…",
                        OandaEnvironment::Practice => "101-…",
                    },
                    &mut form.credentials.account_id,
                    false,
                );
                form.autosave.watch(&account_id, false);
                ui.add_space(12.0);
                let token = field(
                    ui,
                    "oanda-access-token",
                    tr!("Access Token"),
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut form.credentials.access_token,
                    true,
                );
                form.autosave.watch(&token, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, form.can_save())
                    .clicked()
                {
                    form.start_test(Some(ui.ctx()), |login| {
                        crate::service::oanda_test_connection(&login)
                    });
                }
                if form.is_saved && destructive_button(ui, tr!("Remove Credentials")).clicked() {
                    form.remove(store);
                }
            });
        });
        for status in form.statuses() {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    // Both fields are needed, so nothing is saved until both are there.
    form.save_if_due(ui.ctx(), store);
    section(ui, tr!("Getting your credentials"), None, |ui| {
        card(ui, |ui| {
            step_row(ui, 1, tr!("Create an Oanda account."));
            step_row(
                ui,
                2,
                tr!("In Account Management, open Personal Access Tokens and generate a token."),
            );
            step_row(
                ui,
                3,
                tr!("Copy the account ID and the token here. Oanda only shows the token once."),
            );
            link(
                ui,
                tr!("Open the Oanda API documentation"),
                "https://developer.oanda.com/",
            );
        });
    });
}

pub fn coinmarketcap_body(ui: &mut egui::Ui, state: &mut ApiKeysState, store: &ApiKeyStore) {
    key_form(
        ui,
        &mut state.cmc,
        store,
        crate::service::cmc_test_connection,
        "https://pro.coinmarketcap.com/signup/",
    );
    kit::notice_card(
        ui,
        Icon::InfoCircle,
        theme::text_secondary(),
        tr!("A key is optional"),
        Some(tr!(
            "CoinMarketCap works without an API key. Adding one gives DegenView higher API rate limits."
        )),
        None,
    );
}

pub fn tiingo_body(ui: &mut egui::Ui, state: &mut ApiKeysState, store: &ApiKeyStore) {
    key_form(
        ui,
        &mut state.tiingo,
        store,
        crate::service::tiingo_test_connection,
        "https://www.tiingo.com/account/api/token",
    );
}

/// The badge, the key field, Test Connection, the link to get a key and Remove Key of a
/// provider's one API key, saved as it is typed.
fn key_form(
    ui: &mut egui::Ui,
    form: &mut KeyForm,
    store: &ApiKeyStore,
    test: fn() -> Result<(), ProviderError>,
    get_key_url: &str,
) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    let (text, tone) = form.badge();
    kit::status_badge(ui, text, tone);
    ui.add_space(18.0);
    let (title, hint) = (form.field_title(), form.field_hint());
    section(ui, tr!("API access"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let key = field(
                    ui,
                    match form.owner {
                        KeyOwner::CoinMarketCap => "cmc-key",
                        KeyOwner::Tiingo => "tiingo-key",
                    },
                    title,
                    Some(hint),
                    "",
                    &mut form.api_key,
                    true,
                );
                form.autosave.watch(&key, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, true).clicked() {
                    form.start_test(Some(ui.ctx()), test);
                }
                open_button(ui, tr!("Get API Key"), get_key_url);
                if form.configured && destructive_button(ui, tr!("Remove Key")).clicked() {
                    form.remove(store);
                    form.autosave.cancel();
                }
            });
        });
        for status in form.statuses() {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    if form.autosave.due(ui.ctx()) && form.can_save() {
        form.save(store);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::{CMC_KEY, MemoryBackend, TIINGO_KEY};
    use crate::service::work_queue::wait_until;

    fn alpaca_store() -> AlpacaCredentialsStore {
        AlpacaCredentialsStore::with_backend(Box::new(MemoryBackend::default()))
    }

    fn cmc_store() -> ApiKeyStore {
        ApiKeyStore::with_backend(CMC_KEY, Box::new(MemoryBackend::default()))
    }

    fn oanda_store() -> OandaCredentialsStore {
        OandaCredentialsStore::with_backend(Box::new(MemoryBackend::default()))
    }

    #[test]
    fn a_tiingo_key_is_required_so_without_one_it_is_not_configured() {
        let store = ApiKeyStore::with_backend(TIINGO_KEY, Box::new(MemoryBackend::default()));
        let mut form = KeyForm::new(KeyOwner::Tiingo);
        form.load(&store);
        assert_eq!(form.badge(), ("Not configured", Tone::Neutral));
        form.api_key = " t0k ".into();
        form.save(&store);
        assert_eq!(form.badge(), ("API key configured", Tone::Good));
        assert_eq!(store.api_key().as_deref(), Some("t0k"));
        form.remove(&store);
        assert_eq!(
            form.status.as_ref().map(StatusMessage::text).as_deref(),
            Some("Key removed.")
        );
    }

    #[test]
    fn alpaca_saves_only_with_both_fields_and_reports_it() {
        let store = alpaca_store();
        let mut form = AlpacaForm::default();
        form.load(&store);
        assert_eq!(form.badge(), ("Not configured", Tone::Neutral));
        assert!(!form.can_save());
        form.credentials.key_id = " PK1 ".into();
        assert!(!form.can_save(), "the secret is missing too");
        form.credentials.secret_key = "S1".into();
        assert!(form.can_save());
        form.save(&store);
        assert_eq!(form.status, Some(StatusMessage::saved_securely()));
        assert_eq!(form.badge(), ("Keys saved", Tone::Good));
        assert_eq!(store.credentials().key_id, "PK1", "saved trimmed");
    }

    #[test]
    fn alpaca_loads_saved_keys_into_the_fields_once_and_can_remove_them() {
        let store = alpaca_store();
        store
            .save(&AlpacaCredentials {
                key_id: "PK9".into(),
                secret_key: "S9".into(),
            })
            .unwrap();
        let mut form = AlpacaForm::default();
        form.load(&store);
        assert!(form.is_saved);
        assert_eq!(
            (
                form.credentials.key_id.as_str(),
                form.credentials.secret_key.as_str()
            ),
            ("PK9", "S9")
        );
        form.credentials.key_id = "typed".into();
        form.load(&store);
        assert_eq!(
            form.credentials.key_id, "typed",
            "a second load does not overwrite edits"
        );
        form.remove(&store);
        assert!(
            !form.is_saved
                && form.credentials.key_id.is_empty()
                && form.credentials.secret_key.is_empty()
        );
        assert_eq!(
            form.status,
            Some(StatusMessage::ok(
                "Keys removed. Stock charts need keys to load."
            ))
        );
        assert!(!store.is_configured());
    }

    #[test]
    fn oanda_saves_only_with_both_fields_and_loads_them_back_once() {
        let store = oanda_store();
        let mut form = OandaForm::default();
        form.load(&store);
        assert_eq!(form.badge(), ("Not configured", Tone::Neutral));
        assert!(!form.can_save());
        form.credentials.account_id = " 001-001 ".into();
        assert!(!form.can_save(), "the token is missing too");
        form.credentials.access_token = "tok".into();
        form.credentials.environment = OandaEnvironment::Practice;
        assert!(form.can_save());
        form.save(&store);
        assert_eq!(form.status, Some(StatusMessage::saved_securely()));
        assert_eq!(form.badge(), ("Credentials saved", Tone::Good));
        assert_eq!(store.credentials().account_id, "001-001", "saved trimmed");

        let mut reloaded = OandaForm::default();
        reloaded.load(&store);
        assert!(reloaded.is_saved);
        assert_eq!(reloaded.credentials.environment, OandaEnvironment::Practice);
        assert_eq!(
            (
                reloaded.credentials.account_id.as_str(),
                reloaded.credentials.access_token.as_str()
            ),
            ("001-001", "tok")
        );
        reloaded.credentials.account_id = "typed".into();
        reloaded.load(&store);
        assert_eq!(
            reloaded.credentials.account_id, "typed",
            "a second load keeps edits"
        );
        reloaded.remove(&store);
        assert!(!reloaded.is_saved && reloaded.credentials.account_id.is_empty());
        assert_eq!(
            reloaded.status,
            Some(StatusMessage::ok(
                "Credentials removed. Oanda charts need them to load."
            ))
        );
        assert!(!store.is_configured());
    }

    #[test]
    fn coinmarketcap_saves_clears_the_field_and_flips_the_badge() {
        let store = cmc_store();
        let mut form = KeyForm::new(KeyOwner::CoinMarketCap);
        form.load(&store);
        assert_eq!(form.badge(), ("Public API mode", Tone::Neutral));
        assert_eq!(form.field_title(), "API Key");
        assert!(!form.can_save());
        form.api_key = "  abc ".into();
        assert!(form.can_save());
        form.save(&store);
        assert!(
            form.api_key.is_empty(),
            "the secret does not linger in the field"
        );
        assert_eq!(form.badge(), ("API key configured", Tone::Good));
        assert_eq!(form.field_title(), "Replace API Key");
        assert_eq!(form.field_hint(), crate::platform::credential_saved_hint());
        assert_eq!(store.api_key().as_deref(), Some("abc"));
        form.remove(&store);
        assert_eq!(
            form.status,
            Some(StatusMessage::ok("Key removed. Public API mode is active."))
        );
        assert!(!form.configured && store.api_key().is_none());
    }

    fn wait_for_test(form: &mut KeyForm) {
        wait_until("the test never finished", || {
            form.poll_test();
            !form.is_testing()
        });
    }

    fn wait_for_oanda_test(form: &mut OandaForm) {
        wait_until("the test never finished", || {
            form.poll_test();
            !form.is_testing()
        });
    }

    #[test]
    fn the_connection_test_runs_in_the_background_and_reports_either_way() {
        let mut form = KeyForm {
            status: Some(StatusMessage::error("old")),
            ..KeyForm::new(KeyOwner::CoinMarketCap)
        };
        form.start_test(None, || Ok(()));
        assert!(form.is_testing());
        assert_eq!(
            form.statuses().next(),
            None,
            "a new test clears the old message"
        );
        form.start_test(None, || {
            Err(ProviderError::refused(
                degenview_market_core::DataSource::CoinMarketCap,
                "ignored: one test at a time",
            ))
        });
        wait_for_test(&mut form);
        assert!(!form.is_testing());
        assert!(
            form.statuses()
                .eq([&StatusMessage::ok("Connection successful.")])
        );

        form.start_test(None, || {
            Err(ProviderError::new(
                degenview_market_core::DataSource::CoinMarketCap,
                degenview_market::error::ErrorKind::Unauthorized,
            ))
        });
        wait_for_test(&mut form);
        assert!(form.statuses().eq([&StatusMessage::error(
            "CoinMarketCap refused your API key. Check it in Settings"
        )]));

        form.save(&cmc_store());
        assert!(
            form.statuses().all(|status| !status.is_error),
            "an answer about the old key goes with it"
        );
    }

    #[test]
    fn a_test_of_other_credentials_than_the_fields_hold_says_nothing() {
        let store = oanda_store();
        let mut form = OandaForm::default();
        form.credentials.account_id = "001-001".into();
        form.credentials.access_token = "tok".into();
        form.start_test(None, |_| Ok(()));
        form.credentials.environment = OandaEnvironment::Practice;
        form.save(&store);
        wait_for_oanda_test(&mut form);
        assert!(form.statuses().eq([&StatusMessage::saved_securely()]));

        // An answer that already arrived goes as soon as the fields change.
        form.start_test(None, |_| Ok(()));
        wait_for_oanda_test(&mut form);
        assert_eq!(form.statuses().count(), 1);
        form.credentials.access_token.push('x');
        assert_eq!(form.statuses().count(), 0);
    }

    /// A setup step is longer in another language and wraps under its number; it does not run past
    /// the card.
    #[test]
    fn the_setup_steps_wrap_inside_the_page_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::Screen;
        use crate::ui::trade::pseudo_text::painted_boxes;
        with_locale(Locale::PSEUDO, || {
            let store = alpaca_store();
            let mut state = ApiKeysState::default();
            let width = 540.0;
            let mut screen = Screen::new(egui::vec2(width, 1_100.0));
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| alpaca_body(ui, &mut state, &store)));
            }
            for (text, rect) in painted_boxes(&last.expect("a frame")) {
                assert!(
                    rect.right() <= width,
                    "{text:?} runs past the page: {rect:?}"
                );
            }
        });
    }
}
