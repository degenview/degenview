//! Settings ▸ Alpaca, Settings ▸ Oanda and Settings ▸ CoinMarketCap: the API keys that unlock US
//! stock data, Oanda's forex and CFD markets, and raise the market-index rate limits. Pages over
//! the shared key stores; saving, removing and the connection tests happen here, since the stores
//! are process-wide, but every rule (what may be saved, what the status says) is a plain function
//! tested against in-memory stores.

use crate::i18n::tr;
use crate::model::labels;
use crate::service::keychain::api_keys::{
    AlpacaCredentials, AlpacaCredentialsStore, ApiKeyStore, CTraderCredentialsStore,
    CredentialPair, CredentialsStore, OandaCredentialsStore,
};
use crate::service::provider_message;
use crate::service::work_queue;
use crate::ui::icons::Icon;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{Autosave, Opens, Step, Tone, destructive_button, field};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::connection_test::ConnectionTest;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use degenview_market::error::ProviderError;
use degenview_market_core::DataSource;
use degenview_market_core::market::ctrader::{CTraderCredentials, CTraderEnvironment};
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use eframe::egui;

pub type AlpacaForm = CredentialForm<AlpacaCredentials>;
pub type OandaForm = CredentialForm<OandaCredentials>;
pub type CTraderForm = CredentialForm<CTraderCredentials>;

#[derive(Default)]
pub struct CredentialForm<C> {
    credentials: C,
    loaded: bool,
    /// The store's count of changes when the fields were last in step with it.
    revision: u64,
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
    pub ctrader: CTraderForm,
    pub cmc: KeyForm,
    pub tiingo: KeyForm,
}

impl Default for ApiKeysState {
    fn default() -> Self {
        Self {
            alpaca: AlpacaForm::default(),
            oanda: OandaForm::default(),
            ctrader: CTraderForm::default(),
            cmc: KeyForm::new(KeyOwner::CoinMarketCap),
            tiingo: KeyForm::new(KeyOwner::Tiingo),
        }
    }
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

impl CredentialFormCopy for CTraderCredentials {
    const SOURCE: DataSource = DataSource::CTrader;

    fn saved_label() -> &'static str {
        tr!("Credentials saved")
    }

    fn removed_message() -> &'static str {
        tr!("Credentials removed. cTrader charts need them to load.")
    }

    fn remove_error(error: String) -> String {
        tr!("Could not remove the credentials: {error}", error = error)
    }
}

impl<C: CredentialFormCopy> CredentialForm<C> {
    /// Fills the fields from the store, and again when something else saved it (cTrader renews
    /// its tokens): fields left holding the old ones would write them back.
    fn load(&mut self, store: &CredentialsStore<C>) {
        let changed = store.stamp().revision != self.revision;
        if self.loaded && (!changed || self.autosave.is_pending()) {
            return;
        }
        self.loaded = true;
        self.revision = store.stamp().revision;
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
                self.revision = store.stamp().revision;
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
                self.revision = store.stamp().revision;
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

/// The key pages that more than one view draws: Settings' own, and the Setup Assistant's steps.
/// Each is the badge, the credentials card and the getting-your-keys steps, drawn by the three
/// functions below with the same form, so what is typed in one view is there in the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::ui) enum KeyPage {
    Alpaca,
    Oanda,
    CTrader,
    CoinMarketCap,
    Tiingo,
}

/// What the page's badge says. It loads the form first, as `credentials` would later in the frame:
/// the badge is drawn above the card, and would otherwise say "Not configured" for one frame.
pub(in crate::ui) fn badge(keys: &mut ApiKeysState, page: KeyPage) -> (&'static str, Tone) {
    match page {
        KeyPage::Alpaca => {
            keys.alpaca.load(AlpacaCredentialsStore::shared());
            keys.alpaca.badge()
        }
        KeyPage::Oanda => {
            keys.oanda.load(OandaCredentialsStore::shared());
            keys.oanda.badge()
        }
        KeyPage::CTrader => {
            keys.ctrader.load(CTraderCredentialsStore::shared());
            keys.ctrader.badge()
        }
        KeyPage::CoinMarketCap => {
            keys.cmc.load(ApiKeyStore::cmc());
            keys.cmc.badge()
        }
        KeyPage::Tiingo => {
            keys.tiingo.load(ApiKeyStore::tiingo());
            keys.tiingo.badge()
        }
    }
}

/// The page's fields, Test, Remove and what they said, saved as typed. The form's stores are the
/// shared ones.
pub(in crate::ui) fn credentials(ui: &mut egui::Ui, keys: &mut ApiKeysState, page: KeyPage) {
    match page {
        KeyPage::Alpaca => {
            alpaca_credentials(ui, &mut keys.alpaca, AlpacaCredentialsStore::shared())
        }
        KeyPage::Oanda => oanda_credentials(ui, &mut keys.oanda, OandaCredentialsStore::shared()),
        KeyPage::CTrader => {
            ctrader_credentials(ui, &mut keys.ctrader, CTraderCredentialsStore::shared())
        }
        KeyPage::CoinMarketCap => key_credentials(
            ui,
            &mut keys.cmc,
            ApiKeyStore::cmc(),
            crate::service::cmc_test_connection,
        ),
        KeyPage::Tiingo => key_credentials(
            ui,
            &mut keys.tiingo,
            ApiKeyStore::tiingo(),
            crate::service::tiingo_test_connection,
        ),
    }
}

/// The steps to get the key or keys, with the button that opens the page they start on. Settings
/// draws it under the credentials; the Setup Assistant draws it above them, so the person reads how
/// to get the key before being asked for it.
pub(in crate::ui) fn how_to(ui: &mut egui::Ui, page: KeyPage) {
    match page {
        KeyPage::Alpaca => section(ui, tr!("Getting your keys"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Create a free Alpaca account.")),
                    Step::new(tr!(
                        "Open the API Keys section of the dashboard and generate a key."
                    )),
                    Step::new(tr!("Copy both values here."))
                        .detail(tr!("Alpaca only shows the secret once.")),
                ],
                Some(Opens {
                    label: tr!("Open the Alpaca dashboard"),
                    url: "https://app.alpaca.markets/",
                }),
            );
        }),
        KeyPage::Oanda => section(ui, tr!("Getting your credentials"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Create an Oanda account.")).detail(tr!(
                        "Oanda's API is only available with accounts from the US, Canada, the UK, Australia, Singapore and Japan, practice accounts included. Oanda's EU and Global Markets accounts don't have it: use Tiingo instead."
                    )),
                    Step::new(tr!(
                        "In Account Management, open Personal Access Tokens and generate a token."
                    )),
                    Step::new(tr!("Copy the account ID and the token here."))
                        .detail(tr!("Oanda only shows the token once.")),
                ],
                Some(Opens {
                    label: tr!("Open the Oanda API documentation"),
                    url: "https://developer.oanda.com/",
                }),
            );
        }),
        KeyPage::CTrader => section(ui, tr!("Getting your credentials"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Create an application in the cTrader Open API Portal.")).detail(
                        tr!("Works with any cTrader broker (such as IC Markets or Pepperstone). Spotware must approve the app before Playground can issue a token."),
                    ),
                    Step::new(tr!("Open Playground for your approved app and authorize your cTID.")).detail(
                        tr!("Copy the Access Token and optional Refresh Token so expired tokens renew automatically."),
                    ),
                    Step::new(tr!("Paste your Client ID, Client Secret, and tokens here.")),
                ],
                Some(Opens {
                    label: tr!("Open the cTrader Open API Portal"),
                    url: "https://openapi.ctrader.com/",
                }),
            );
        }),
        KeyPage::Tiingo => section(ui, tr!("Getting your key"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Create a free account at tiingo.com.")),
                    Step::new(tr!(
                        "Open the API section of your account and copy your API token."
                    )),
                    Step::new(tr!("Paste it here.")),
                ],
                Some(Opens {
                    label: tr!("Open Tiingo\u{2019}s API page"),
                    url: TIINGO_KEY_URL,
                }),
            );
        }),
        KeyPage::CoinMarketCap => section(ui, tr!("Getting your key"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Sign up for the free Basic plan.")),
                    Step::new(tr!("Copy the API key from the developer dashboard.")),
                    Step::new(tr!("Paste it here.")),
                ],
                Some(Opens {
                    label: tr!("Open the CoinMarketCap sign-up"),
                    url: CMC_KEY_URL,
                }),
            );
        }),
    }
}

/// Says that CoinMarketCap works without a key.
pub(in crate::ui) fn optional_notice(ui: &mut egui::Ui) {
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

pub fn alpaca_body(ui: &mut egui::Ui, keys: &mut ApiKeysState) {
    page_body(ui, keys, KeyPage::Alpaca);
}

pub fn oanda_body(ui: &mut egui::Ui, keys: &mut ApiKeysState) {
    page_body(ui, keys, KeyPage::Oanda);
}

pub fn ctrader_body(ui: &mut egui::Ui, keys: &mut ApiKeysState) {
    page_body(ui, keys, KeyPage::CTrader);
}

pub fn coinmarketcap_body(ui: &mut egui::Ui, keys: &mut ApiKeysState) {
    page_body(ui, keys, KeyPage::CoinMarketCap);
    optional_notice(ui);
}

fn page_body(ui: &mut egui::Ui, keys: &mut ApiKeysState, page: KeyPage) {
    let (text, tone) = badge(keys, page);
    kit::status_badge(ui, text, tone);
    ui.add_space(18.0);
    credentials(ui, keys, page);
    how_to(ui, page);
}

/// The credentials card of the Alpaca page. A store of the caller's, so a test can hand it one in
/// memory.
fn alpaca_credentials(ui: &mut egui::Ui, form: &mut AlpacaForm, store: &AlpacaCredentialsStore) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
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
}

/// The credentials card of the Oanda page.
fn oanda_credentials(ui: &mut egui::Ui, form: &mut OandaForm, store: &OandaCredentialsStore) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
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
}

/// The credentials card of the cTrader page.
fn ctrader_credentials(ui: &mut egui::Ui, form: &mut CTraderForm, store: &CTraderCredentialsStore) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    section(ui, tr!("API credentials"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                kit::field_title(ui, tr!("Environment"));
                let chosen = form.credentials.environment;
                kit::segmented(
                    ui,
                    egui::Id::unique("ctrader-environment"),
                    &CTraderEnvironment::ALL
                        .map(|environment| (environment, labels::ctrader_environment(environment))),
                    &mut form.credentials.environment,
                );
                if form.credentials.environment != chosen {
                    form.autosave.touch();
                }
                kit::field_hint(
                    ui,
                    tr!("Live or Demo selects the cTrader host and default trading account."),
                );
                ui.add_space(12.0);
                let client_id = field(
                    ui,
                    "ctrader-client-id",
                    tr!("Client ID"),
                    None,
                    "",
                    &mut form.credentials.client_id,
                    false,
                );
                form.autosave.watch(&client_id, false);
                ui.add_space(12.0);
                let client_secret = field(
                    ui,
                    "ctrader-client-secret",
                    tr!("Client Secret"),
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut form.credentials.client_secret,
                    true,
                );
                form.autosave.watch(&client_secret, true);
                ui.add_space(12.0);
                let access_token = field(
                    ui,
                    "ctrader-access-token",
                    tr!("Access Token"),
                    None,
                    "",
                    &mut form.credentials.access_token,
                    true,
                );
                form.autosave.watch(&access_token, true);
                ui.add_space(12.0);
                let refresh_token = field(
                    ui,
                    "ctrader-refresh-token",
                    tr!("Refresh Token"),
                    Some(tr!("Optional — renews expired access tokens automatically")),
                    "",
                    &mut form.credentials.refresh_token,
                    true,
                );
                form.autosave.watch(&refresh_token, true);
                ui.add_space(12.0);
                let account_id = field(
                    ui,
                    "ctrader-account-id",
                    tr!("Account ID"),
                    Some(tr!(
                        "Optional — leave blank to use the first Live or Demo account"
                    )),
                    "",
                    &mut form.credentials.account_id,
                    false,
                );
                form.autosave.watch(&account_id, false);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, form.can_save())
                    .clicked()
                {
                    form.start_test(Some(ui.ctx()), |login| {
                        crate::service::ctrader_test_connection(&login).map(|_| ())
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
    form.save_if_due(ui.ctx(), store);
}

const CMC_KEY_URL: &str = "https://pro.coinmarketcap.com/signup/";
const TIINGO_KEY_URL: &str = "https://www.tiingo.com/account/api/token";

pub fn tiingo_body(ui: &mut egui::Ui, keys: &mut ApiKeysState) {
    page_body(ui, keys, KeyPage::Tiingo);
}

/// The key field, Test Connection and Remove Key of a provider's one API key, saved as it is typed.
/// The link to get a key is the button under the steps (`how_to`).
fn key_credentials(
    ui: &mut egui::Ui,
    form: &mut KeyForm,
    store: &ApiKeyStore,
    test: fn() -> Result<(), ProviderError>,
) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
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
    fn fields_follow_what_something_else_saved() {
        let store = CTraderCredentialsStore::with_backend(Box::new(MemoryBackend::default()));
        let login = CTraderCredentials {
            client_id: "cid".into(),
            client_secret: "secret".into(),
            refresh_token: "first".into(),
            ..CTraderCredentials::default()
        };
        store.save(&login).unwrap();
        let mut form = CTraderForm::default();
        form.load(&store);

        let renewed = CTraderCredentials {
            refresh_token: "second".into(),
            ..login
        };
        store.save(&renewed).unwrap();
        form.load(&store);

        assert_eq!(form.credentials.refresh_token, "second");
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

    /// A setup step is longer in another language and wraps beside its number; it does not run past
    /// the card, on any key page.
    #[test]
    fn the_setup_steps_wrap_inside_the_page_in_the_pseudo_locale() {
        use crate::i18n::{Locale, with_locale};
        use crate::ui::render_tests::Screen;
        use crate::ui::trade::pseudo_text::painted_boxes;
        with_locale(Locale::PSEUDO, || {
            let width = 540.0;
            for page in [
                KeyPage::Alpaca,
                KeyPage::Oanda,
                KeyPage::CTrader,
                KeyPage::Tiingo,
                KeyPage::CoinMarketCap,
            ] {
                let mut screen = Screen::new(egui::vec2(width, 1_100.0));
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| how_to(ui, page)));
                }
                let last = last.expect("a frame");
                assert!(!painted_boxes(&last).is_empty(), "{page:?} has steps");
                for (text, rect) in painted_boxes(&last) {
                    assert!(
                        rect.right() <= width,
                        "{page:?}: {text:?} runs past the page: {rect:?}"
                    );
                }
            }
        });
    }

    /// The key pages as Settings draws them (form first, then the steps), in both themes; with
    /// `DEGENVIEW_GALLERY_DIR` set they are written out to look at.
    #[test]
    fn the_key_pages_draw_in_both_themes() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::window::{
            SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell,
        };
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme, apply};
        let _theme = RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (key, section, page) in [
                ("alpaca", SettingsSection::Alpaca, KeyPage::Alpaca),
                ("oanda", SettingsSection::Oanda, KeyPage::Oanda),
                ("ctrader", SettingsSection::CTrader, KeyPage::CTrader),
                ("tiingo", SettingsSection::Tiingo, KeyPage::Tiingo),
                (
                    "coinmarketcap",
                    SettingsSection::CoinMarketCap,
                    KeyPage::CoinMarketCap,
                ),
            ] {
                let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
                apply(&screen.ctx, app_theme);
                let alpaca = alpaca_store();
                let oanda = oanda_store();
                let ctrader =
                    CTraderCredentialsStore::with_backend(Box::new(MemoryBackend::default()));
                let cmc = cmc_store();
                let tiingo =
                    ApiKeyStore::with_backend(TIINGO_KEY, Box::new(MemoryBackend::default()));
                let mut keys = ApiKeysState::default();
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        let mut shell =
                            ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                        page_shell(&mut shell, section, "How to get the key.", |ui| {
                            match page {
                                KeyPage::Alpaca => {
                                    alpaca_credentials(ui, &mut keys.alpaca, &alpaca)
                                }
                                KeyPage::Oanda => oanda_credentials(ui, &mut keys.oanda, &oanda),
                                KeyPage::CTrader => {
                                    ctrader_credentials(ui, &mut keys.ctrader, &ctrader)
                                }
                                KeyPage::CoinMarketCap => key_credentials(
                                    ui,
                                    &mut keys.cmc,
                                    &cmc,
                                    crate::service::cmc_test_connection,
                                ),
                                KeyPage::Tiingo => key_credentials(
                                    ui,
                                    &mut keys.tiingo,
                                    &tiingo,
                                    crate::service::tiingo_test_connection,
                                ),
                            }
                            how_to(ui, page);
                        });
                    }));
                }
                let last = last.expect("a frame");
                assert!(Screen::truncated_text(&last).is_empty(), "{key} {name}");
                if gallery_dir().is_some() {
                    screen.save(&format!("settings-{key}-{name}"), last);
                }
            }
        }
    }
}
