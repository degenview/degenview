//! The key forms on Settings ▸ Market Data: the API keys that unlock US
//! stock data, Oanda's forex and CFD markets, and raise the market-index rate limits. Pages over
//! the shared key stores; saving, removing and the connection tests happen here, since the stores
//! are process-wide, but every rule (what may be saved, what the status says) is a plain function
//! tested against in-memory stores.

use crate::i18n::tr;
use crate::model::labels;
use crate::service::keychain::api_keys::{
    AlpacaCredentials, AlpacaCredentialsStore, AlpacaSignInStore, ApiKeyStore, CredentialPair,
    CredentialsStore, ForexComCredentialsStore, OandaCredentialsStore,
};
use crate::service::provider_message;
use crate::service::work_queue;
use crate::ui::icons::Icon;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{Autosave, Opens, Step, Tone, destructive_button, disclosure, field};
use crate::ui::settings::alpaca_sign_in::{SignInForm, option_body, option_card, sign_in_section};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::connection_test::ConnectionTest;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use degenview_market::error::ProviderError;
use degenview_market_core::DataSource;
use degenview_market_core::market::forexcom::ForexComCredentials;
use degenview_market_core::market::oanda::{OandaCredentials, OandaEnvironment};
use eframe::egui;
use eframe::egui::collapsing_header::CollapsingState;

pub type AlpacaForm = CredentialForm<AlpacaCredentials>;
pub type OandaForm = CredentialForm<OandaCredentials>;
pub type ForexComForm = CredentialForm<ForexComCredentials>;

#[derive(Default)]
pub struct CredentialForm<C> {
    credentials: C,
    loaded: bool,
    is_saved: bool,
    /// The store's change count the fields were last read at: a login saved or removed by
    /// another page is read again.
    revision: u64,
    /// The user is being asked whether to remove a login that another page uses too.
    confirming_removal: bool,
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
    /// Required: every Bitpanda Fusion endpoint needs one.
    Bitpanda,
    /// Required: Twelve Data answers nothing without one, and has no public key in this app.
    TwelveData,
}

/// The form of a provider's one API key (CoinMarketCap, Tiingo, Bitpanda).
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
    pub alpaca_sign_in: SignInForm,
    pub oanda: OandaForm,
    pub forexcom: ForexComForm,
    pub cmc: KeyForm,
    pub tiingo: KeyForm,
    pub bitpanda: KeyForm,
    pub twelvedata: KeyForm,
}

impl Default for ApiKeysState {
    fn default() -> Self {
        Self {
            alpaca: AlpacaForm::default(),
            alpaca_sign_in: SignInForm::default(),
            oanda: OandaForm::default(),
            forexcom: ForexComForm::default(),
            cmc: KeyForm::new(KeyOwner::CoinMarketCap),
            tiingo: KeyForm::new(KeyOwner::Tiingo),
            bitpanda: KeyForm::new(KeyOwner::Bitpanda),
            twelvedata: KeyForm::new(KeyOwner::TwelveData),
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

impl CredentialFormCopy for ForexComCredentials {
    const SOURCE: DataSource = DataSource::ForexCom;

    fn saved_label() -> &'static str {
        tr!("Credentials saved")
    }

    fn removed_message() -> &'static str {
        tr!(
            "Credentials removed. FOREX.com charts need them to load, and the account is disconnected."
        )
    }

    fn remove_error(error: String) -> String {
        tr!("Could not remove the credentials: {error}", error = error)
    }
}

impl<C: CredentialFormCopy> CredentialForm<C> {
    fn is_current(&self, store: &CredentialsStore<C>) -> bool {
        self.loaded && self.revision == store.stamp().revision
    }

    fn load(&mut self, store: &CredentialsStore<C>) {
        if self.is_current(store) {
            return;
        }
        let was_saved = self.is_saved;
        self.loaded = true;
        self.revision = store.stamp().revision;
        self.status = None;
        self.is_saved = store.is_configured();
        if self.is_saved {
            self.credentials = store.credentials();
        } else if was_saved {
            self.credentials = C::default();
        }
    }

    fn can_save(&self) -> bool {
        self.credentials.is_configured()
    }

    fn badge(&self) -> (&'static str, Tone) {
        Self::badge_for(self.is_saved)
    }

    fn badge_for(saved: bool) -> (&'static str, Tone) {
        if saved {
            (C::saved_label(), Tone::Good)
        } else {
            (tr!("Not configured"), Tone::Neutral)
        }
    }

    /// `badge`, before the form has read the store.
    fn saved_badge(&self, store: &CredentialsStore<C>) -> (&'static str, Tone) {
        if self.is_current(store) {
            self.badge()
        } else {
            Self::badge_for(store.is_configured())
        }
    }

    fn save(&mut self, store: &CredentialsStore<C>) {
        self.status = Some(match store.save(&self.credentials) {
            Ok(()) => {
                self.is_saved = self.can_save();
                self.revision = store.stamp().revision;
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
                self.revision = store.stamp().revision;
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

    /// `badge`, before the form has read the store.
    fn saved_badge(&self, store: &ApiKeyStore) -> (&'static str, Tone) {
        if self.loaded {
            self.badge()
        } else {
            self.badge_for(store.is_configured())
        }
    }

    pub fn badge(&self) -> (&'static str, Tone) {
        self.badge_for(self.configured)
    }

    fn badge_for(&self, configured: bool) -> (&'static str, Tone) {
        match (configured, self.owner) {
            (true, _) => (tr!("API key configured"), Tone::Good),
            (false, KeyOwner::CoinMarketCap) => (tr!("Public API mode"), Tone::Neutral),
            (false, KeyOwner::Tiingo | KeyOwner::Bitpanda | KeyOwner::TwelveData) => {
                (tr!("Not configured"), Tone::Neutral)
            }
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
                    KeyOwner::Tiingo | KeyOwner::Bitpanda | KeyOwner::TwelveData => {
                        tr!("Key removed.")
                    }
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
    ForexCom,
    CoinMarketCap,
    Tiingo,
    Bitpanda,
    TwelveData,
}

/// The page's fields, Test, Remove and what they said, saved as typed. The form's stores are the
/// shared ones.
pub(in crate::ui) fn credentials(ui: &mut egui::Ui, keys: &mut ApiKeysState, page: KeyPage) {
    match page {
        KeyPage::Alpaca => alpaca_options(
            ui,
            keys,
            AlpacaCredentialsStore::shared(),
            AlpacaSignInStore::shared(),
        ),
        KeyPage::Oanda => oanda_credentials(ui, &mut keys.oanda, OandaCredentialsStore::shared()),
        KeyPage::ForexCom => {
            forexcom_credentials(ui, &mut keys.forexcom, ForexComCredentialsStore::shared())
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
        KeyPage::Bitpanda => key_credentials(
            ui,
            &mut keys.bitpanda,
            ApiKeyStore::bitpanda(),
            crate::service::bitpanda_test_connection,
        ),
        KeyPage::TwelveData => key_credentials(
            ui,
            &mut keys.twelvedata,
            ApiKeyStore::twelvedata(),
            crate::service::twelvedata_test_connection,
        ),
    }
}

/// The steps to get the key or keys, with the button that opens the page they start on. Settings
/// draws it under the credentials; the Setup Assistant draws it above them, so the person reads how
/// to get the key before being asked for it. Alpaca's are not drawn here, nor in the Setup
/// Assistant: they fold away with its keys, in the second of its two options (see
/// `alpaca_credentials`).
pub(in crate::ui) fn how_to(ui: &mut egui::Ui, page: KeyPage) {
    if page != KeyPage::Alpaca {
        how_to_steps(ui, page);
    }
}

fn how_to_steps(ui: &mut egui::Ui, page: KeyPage) {
    match page {
        KeyPage::Alpaca => {
            ui.label(kit::text(
                tr!("Getting your keys"),
                kit::size::SUBHEADLINE,
                kit::MEDIUM,
                theme::text_secondary(),
            ));
            kit::steps_bare(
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
        }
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
        KeyPage::ForexCom => section(ui, tr!("Getting your credentials"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Open a FOREX.com account. A demo account needs a live one beside it.")),
                    Step::new(tr!("Ask FOREX.com customer service for API access.")).detail(tr!(
                        "You sign StoneX's API terms and get an AppKey by email. It can take a few working days."
                    )),
                    Step::new(tr!("Enter your username, password and AppKey here.")).detail(tr!(
                        "Sign-ins that ask for a second code are not supported."
                    )),
                ],
                Some(Opens {
                    label: tr!("Open FOREX.com\u{2019}s API page"),
                    url: FOREXCOM_API_URL,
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
        KeyPage::TwelveData => section(ui, tr!("Getting your key"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!("Create a free Twelve Data account.")),
                    Step::new(tr!(
                        "Open the API keys page of your dashboard and copy your key."
                    )),
                    Step::new(tr!("Paste it here.")),
                ],
                Some(Opens {
                    label: tr!("Open Twelve Data\u{2019}s API keys page"),
                    url: TWELVEDATA_KEY_URL,
                }),
            );
        }),
        KeyPage::Bitpanda => section(ui, tr!("Getting your key"), None, |ui| {
            kit::steps(
                ui,
                &[
                    Step::new(tr!(
                        "Sign in to Bitpanda and open API keys in your account settings."
                    )),
                    Step::new(tr!(
                        "On the Fusion tab, create a key with the Read scope. A Bitpanda Public API key does not work."
                    )),
                    Step::new(tr!("Paste it here.")),
                ],
                Some(Opens {
                    label: tr!("Open Bitpanda\u{2019}s API keys page"),
                    url: BITPANDA_KEY_URL,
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

/// A service's card on the Market Data page: the credentials, then how to get them.
pub(in crate::ui) fn page_body(ui: &mut egui::Ui, keys: &mut ApiKeysState, page: KeyPage) {
    credentials(ui, keys, page);
    how_to(ui, page);
    if page == KeyPage::CoinMarketCap {
        optional_notice(ui);
    }
}

/// What the page's badge says, without reading a saved secret: a folded card on the Market Data
/// page only asks the store whether there is one.
pub(in crate::ui) fn saved_badge(keys: &ApiKeysState, page: KeyPage) -> (&'static str, Tone) {
    match page {
        KeyPage::Alpaca => keys.alpaca_sign_in.badge().unwrap_or_else(|| {
            if !keys.alpaca_sign_in.is_loaded() && AlpacaSignInStore::shared().is_configured() {
                return SignInForm::saved_badge();
            }
            keys.alpaca.saved_badge(AlpacaCredentialsStore::shared())
        }),
        KeyPage::Oanda => keys.oanda.saved_badge(OandaCredentialsStore::shared()),
        KeyPage::ForexCom => keys
            .forexcom
            .saved_badge(ForexComCredentialsStore::shared()),
        KeyPage::CoinMarketCap => keys.cmc.saved_badge(ApiKeyStore::cmc()),
        KeyPage::Tiingo => keys.tiingo.saved_badge(ApiKeyStore::tiingo()),
        KeyPage::Bitpanda => keys.bitpanda.saved_badge(ApiKeyStore::bitpanda()),
        KeyPage::TwelveData => keys.twelvedata.saved_badge(ApiKeyStore::twelvedata()),
    }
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
    // Option B of the page: the keys, and everything that goes with them, folded away until asked
    // for. Closed even for a saved key: the row says so at its right edge.
    let id = ui.make_persistent_id("alpaca-api-keys");
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
    let notes = if form.is_saved {
        vec![tr!("Keys saved").to_owned()]
    } else {
        Vec::new()
    };
    let ring = keyboard_used(ui.ctx(), id);
    // A failed save or test must not go unseen behind a closed row: it opens once for each failure.
    let failing = form.statuses().any(|status| status.is_error);
    let seen_key = id.with("error-shown");
    let seen = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(seen_key))
        .unwrap_or(false);
    if failing && !seen {
        state.set_open(true);
    }
    ui.ctx()
        .data_mut(|data| data.insert_temp(seen_key, failing));
    option_card(ui, |ui| {
        let row = disclosure::row(
            ui,
            id.with("row"),
            state.is_open(),
            tr!("Use API keys"),
            "",
            &notes,
            ring,
        );
        if row.clicked() {
            state.toggle(ui);
        }
        state.show_body_unindented(ui, |ui| {
            option_body(ui, |ui| alpaca_keys(ui, form, store));
        });
    });
    // Both keys are needed, so nothing is saved until both are there. Whether or not the row is
    // open: a key typed just before it was closed is still saved.
    form.save_if_due(ui.ctx(), store);
}

/// The Alpaca page's two options: signing in with the account, and the API keys, folded.
fn alpaca_options(
    ui: &mut egui::Ui,
    keys: &mut ApiKeysState,
    store: &AlpacaCredentialsStore,
    sign_in: &AlpacaSignInStore,
) {
    keys.alpaca.load(store);
    let keys_saved = keys.alpaca.is_saved;
    sign_in_section(ui, &mut keys.alpaca_sign_in, sign_in, keys_saved);
    ui.add_space(12.0);
    or_divider(ui);
    ui.add_space(12.0);
    alpaca_credentials(ui, &mut keys.alpaca, store);
}

/// Whether the keyboard has moved the focus on this page, so the row shows its focus ring only to
/// someone who is using it.
fn keyboard_used(ctx: &egui::Context, id: egui::Id) -> bool {
    let key = id.with("keyboard");
    let used = ctx.data(|data| data.get_temp::<bool>(key)).unwrap_or(false)
        || ctx.input(|input| input.key_pressed(egui::Key::Tab));
    ctx.data_mut(|data| data.insert_temp(key, used));
    used
}

/// What option B holds: how to get the keys, then the fields, Test, Remove and what they said.
fn alpaca_keys(ui: &mut egui::Ui, form: &mut AlpacaForm, store: &AlpacaCredentialsStore) {
    how_to_steps(ui, KeyPage::Alpaca);
    kit::divider(ui);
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
        } else if kit::sheet_button(ui, tr!("Test Connection"), false, form.can_save()).clicked() {
            form.start_test(Some(ui.ctx()), |keys| {
                crate::service::alpaca_test_connection(&keys.key_id, &keys.secret_key)
            });
        }
        if form.is_saved && destructive_button(ui, tr!("Remove Keys")).clicked() {
            form.remove(store);
        }
    });
    for status in form.statuses() {
        status_message(ui, &status.text(), status.is_error);
    }
}

/// The word between the page's two options, on a hairline that runs to each card's edge.
fn or_divider(ui: &mut egui::Ui) {
    const HEIGHT: f32 = 20.0;
    const GAP: f32 = 10.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), HEIGHT),
        egui::Sense::hover(),
    );
    let color = theme::text_secondary();
    let galley = kit::galley(
        ui,
        tr!("or"),
        kit::size::SUBHEADLINE,
        kit::REGULAR,
        color,
        f32::INFINITY,
    );
    let word = egui::Rect::from_center_size(rect.center(), galley.size());
    let line = egui::Stroke::new(1.0, theme::card_border(false));
    let painter = ui.painter();
    painter.hline(rect.left()..=word.left() - GAP, rect.center().y, line);
    painter.hline(word.right() + GAP..=rect.right(), rect.center().y, line);
    painter.galley(word.min, galley, color);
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

const FOREXCOM_API_URL: &str =
    "https://www.forex.com/en-us/trading-platforms/more-services/api-trading/";

/// The credentials card of the FOREX.com page.
fn forexcom_credentials(
    ui: &mut egui::Ui,
    form: &mut ForexComForm,
    store: &ForexComCredentialsStore,
) {
    form.load(store);
    form.poll_test();
    if form.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    section(ui, tr!("API credentials"), None, |ui| {
        card(ui, |ui| {
            ui.vertical(|ui| {
                let username = field(
                    ui,
                    "forexcom-username",
                    tr!("Username"),
                    None,
                    "",
                    &mut form.credentials.username,
                    false,
                );
                // Every field waits to be left: a half-typed login would be signed in with.
                form.autosave.watch(&username, true);
                ui.add_space(12.0);
                let password = field(
                    ui,
                    "forexcom-password",
                    tr!("Password"),
                    Some(crate::platform::credential_stored_hint()),
                    "",
                    &mut form.credentials.password,
                    true,
                );
                form.autosave.watch(&password, true);
                ui.add_space(12.0);
                let app_key = field(
                    ui,
                    "forexcom-app-key",
                    "AppKey",
                    None,
                    "",
                    &mut form.credentials.app_key,
                    true,
                );
                form.autosave.watch(&app_key, true);
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if form.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, form.can_save())
                    .clicked()
                {
                    form.start_test(Some(ui.ctx()), |login| {
                        crate::service::forexcom_test_connection(&login)
                    });
                }
                if form.is_saved && destructive_button(ui, tr!("Remove Credentials")).clicked() {
                    form.confirming_removal = true;
                }
            });
        });
        ui.add_space(8.0);
        crate::ui::settings::brokers::muted(
            ui,
            tr!("This login also connects your account under Brokers."),
        );
        for status in form.statuses() {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    if form.confirming_removal {
        match kit::confirm(
            ui.ctx(),
            egui::Id::unique("forexcom-remove"),
            &kit::Confirm {
                icon: Icon::Trash,
                title: tr!("Remove the FOREX.com login?"),
                message: crate::platform::shared_login_removal_message(),
                destructive: tr!("Remove Credentials"),
            },
        ) {
            Some(kit::ConfirmOutcome::Confirmed) => {
                form.confirming_removal = false;
                form.remove(store);
            }
            Some(kit::ConfirmOutcome::Cancelled) => form.confirming_removal = false,
            None => {}
        }
    }
    // All three fields are needed, so nothing is saved until they are there.
    form.save_if_due(ui.ctx(), store);
}

const CMC_KEY_URL: &str = "https://pro.coinmarketcap.com/signup/";
const TIINGO_KEY_URL: &str = "https://www.tiingo.com/account/api/token";
const BITPANDA_KEY_URL: &str = "https://app.bitpanda.com/my-account/apikey?tab=Fusion";
const TWELVEDATA_KEY_URL: &str = "https://twelvedata.com/account/api-keys";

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
                        KeyOwner::Bitpanda => "bitpanda-key",
                        KeyOwner::TwelveData => "twelvedata-key",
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
    use crate::service::keychain::api_keys::{
        BITPANDA_KEY, CMC_KEY, MemoryBackend, TIINGO_KEY, TWELVEDATA_KEY,
    };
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
    fn a_login_saved_or_removed_by_another_page_is_read_again() {
        let store = oanda_store();
        let mut form = OandaForm::default();
        form.load(&store);
        let login = OandaCredentials {
            account_id: "101-001".to_owned(),
            access_token: "token".to_owned(),
            ..Default::default()
        };
        store.save(&login).unwrap();
        form.load(&store);
        assert_eq!(form.credentials.account_id, "101-001");
        assert!(form.is_saved);

        store.save(&OandaCredentials::default()).unwrap();
        form.load(&store);
        assert!(form.credentials == OandaCredentials::default());
        assert!(!form.is_saved);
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
                ("alpaca", SettingsSection::MarketData, KeyPage::Alpaca),
                ("oanda", SettingsSection::MarketData, KeyPage::Oanda),
                ("forexcom", SettingsSection::MarketData, KeyPage::ForexCom),
                ("tiingo", SettingsSection::MarketData, KeyPage::Tiingo),
                ("bitpanda", SettingsSection::MarketData, KeyPage::Bitpanda),
                (
                    "twelvedata",
                    SettingsSection::MarketData,
                    KeyPage::TwelveData,
                ),
                (
                    "coinmarketcap",
                    SettingsSection::MarketData,
                    KeyPage::CoinMarketCap,
                ),
            ] {
                let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
                apply(&screen.ctx, app_theme);
                let alpaca = alpaca_store();
                let alpaca_sign_in =
                    AlpacaSignInStore::with_backend(Box::new(MemoryBackend::default()));
                let oanda = oanda_store();
                let cmc = cmc_store();
                let tiingo =
                    ApiKeyStore::with_backend(TIINGO_KEY, Box::new(MemoryBackend::default()));
                let bitpanda =
                    ApiKeyStore::with_backend(BITPANDA_KEY, Box::new(MemoryBackend::default()));
                let twelvedata =
                    ApiKeyStore::with_backend(TWELVEDATA_KEY, Box::new(MemoryBackend::default()));
                let mut keys = ApiKeysState::default();
                let mut last = None;
                for _ in 0..3 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        let mut shell =
                            ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                        page_shell(&mut shell, section, "How to get the key.", |ui| {
                            match page {
                                KeyPage::Alpaca => {
                                    alpaca_options(ui, &mut keys, &alpaca, &alpaca_sign_in)
                                }
                                KeyPage::Oanda => oanda_credentials(ui, &mut keys.oanda, &oanda),
                                KeyPage::ForexCom => forexcom_credentials(
                                    ui,
                                    &mut keys.forexcom,
                                    &ForexComCredentialsStore::with_backend(Box::new(
                                        MemoryBackend::default(),
                                    )),
                                ),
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
                                KeyPage::Bitpanda => key_credentials(
                                    ui,
                                    &mut keys.bitpanda,
                                    &bitpanda,
                                    crate::service::bitpanda_test_connection,
                                ),
                                KeyPage::TwelveData => key_credentials(
                                    ui,
                                    &mut keys.twelvedata,
                                    &twelvedata,
                                    crate::service::twelvedata_test_connection,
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

    #[test]
    fn the_alpaca_keys_start_folded_and_open_on_a_click() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::settings::window::{SIDEBAR_WIDTH, WINDOW_SIZE};
        use crate::ui::theme::{AppTheme, RestoreDefaultTheme, apply};
        let _theme = RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
            apply(&screen.ctx, app_theme);
            let alpaca = alpaca_store();
            alpaca
                .save(&AlpacaCredentials {
                    key_id: "PK9".into(),
                    secret_key: "S9".into(),
                })
                .unwrap();
            let alpaca_sign_in =
                AlpacaSignInStore::with_backend(Box::new(MemoryBackend::default()));
            let mut keys = ApiKeysState::default();
            let mut draw = |screen: &mut Screen, events: Vec<egui::Event>| {
                screen.run(events, |ui| {
                    alpaca_options(ui, &mut keys, &alpaca, &alpaca_sign_in);
                })
            };
            draw(&mut screen, Vec::new());
            let folded = draw(&mut screen, Vec::new());
            let words = Screen::words(&folded);
            for both in ["Sign in with Alpaca", "or", "Use API keys"] {
                assert!(words.iter().any(|w| w == both), "{name}: {both}");
            }
            assert!(
                words.iter().any(|w| w == "Keys saved"),
                "{name}: the row says keys are saved"
            );
            assert!(
                !words.iter().any(|w| w == "API Key ID"),
                "{name}: closed at first"
            );
            let at = Screen::position_of(&folded, "Use API keys").expect("the row");
            if gallery_dir().is_some() {
                screen.save(&format!("settings-alpaca-keys-folded-{name}"), folded);
            }
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(&mut screen, vec![egui::Event::PointerMoved(at)]);
            draw(&mut screen, vec![button(true)]);
            draw(&mut screen, vec![button(false)]);
            draw(&mut screen, Vec::new());
            let open = draw(&mut screen, Vec::new());
            let words = Screen::words(&open);
            assert!(
                words.iter().any(|w| w == "API Key ID"),
                "{name}: a click opens it"
            );
            assert!(Screen::truncated_text(&open).is_empty(), "{name}");
            if gallery_dir().is_some() {
                screen.save(&format!("settings-alpaca-keys-open-{name}"), open);
            }
        }
    }

    #[test]
    fn a_failure_behind_the_closed_keys_opens_them() {
        use crate::ui::render_tests::Screen;
        use crate::ui::settings::window::{SIDEBAR_WIDTH, WINDOW_SIZE};
        let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
        let alpaca = alpaca_store();
        let alpaca_sign_in = AlpacaSignInStore::with_backend(Box::new(MemoryBackend::default()));
        let mut keys = ApiKeysState::default();
        let shows_fields = |screen: &mut Screen, keys: &mut ApiKeysState| {
            let mut last = None;
            for _ in 0..3 {
                last = Some(screen.run(Vec::new(), |ui| {
                    alpaca_options(ui, keys, &alpaca, &alpaca_sign_in);
                }));
            }
            Screen::words(&last.expect("a frame"))
                .iter()
                .any(|word| word == "API Key ID")
        };
        assert!(!shows_fields(&mut screen, &mut keys), "closed at first");
        keys.alpaca.status = Some(StatusMessage::error("Keychain said no"));
        assert!(shows_fields(&mut screen, &mut keys), "the failure is shown");
    }
}
