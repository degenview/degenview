//! Controller for the app-level Settings window: owns the window state, the Keychain secret store
//! and the HTTP transport, builds what the pure `ui::settings::window` view shows, and applies the
//! actions it returns. It draws nothing itself: the caller hands it the view to run. Actions that
//! reach outside the settings it owns (notifications, login items, alert reference bookkeeping) are
//! handed back to the caller.

mod dns_check;
pub mod forms;
pub mod graphics;

use self::forms::SharedForms;
use crate::graphics::prefs::{BackendChoice, GraphicsPrefs};
use crate::i18n::tr;
use crate::model::alert::{AlertNotificationSettings, AlertRuntimeHealth};
use crate::model::webhook::{EndpointId, WebhookDeliveryResult, WebhookEndpoint};
use crate::service::archive;
use crate::service::cache::control;
use crate::service::cache::disk::{CacheStats, ClearOutcome};
use crate::service::keychain::webhook_secrets::KeychainWebhookSecretStore;
use crate::service::net::dns::DohConfig;
use crate::service::net::proxy::ProxyConfig;
use crate::service::net::proxy::{self, ApplyReport};
use crate::service::notify::Notify;
use crate::service::webhook::delivery::{self, Mode, UreqTransport, WebhookSecretStore};
use crate::service::work_queue::{self, Pending};
use crate::store::Store;
use crate::store::frame_cache::ChangeCached;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::forms::{FormInputs, KeyForms};
use crate::ui::settings::graphics::GraphicsAction;
use crate::ui::settings::market_data::Service;
use crate::ui::settings::metatrader::{MetaTraderAction, MetaTraderInput};
use crate::ui::settings::network::NetworkAction;
use crate::ui::settings::snapshots::SnapshotsAction;
use crate::ui::settings::storage::StorageAction;
use crate::ui::settings::tiingo::{History, TiingoAction};
use crate::ui::settings::window::{SettingsAction, SettingsInput, SettingsSection, SettingsState};
use crate::ui::webhook::settings::{WebhookSettingsAction, WebhookSettingsInput};
use eframe::egui;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// The Settings window's viewport.
pub fn viewport_id() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("degenview-settings")
}

/// For a service set up with the app: no Settings page starts it, but one shows its answers, so it
/// wakes that window by name (see [`crate::host::wake`]).
pub fn notify(ctx: &egui::Context) -> Notify {
    let ctx = ctx.clone();
    Notify::new(move || crate::host::wake(&ctx, viewport_id()))
}

/// Something the Settings window asked for that only the caller can do.
pub enum SettingsHostAction {
    UpdateNotifications(AlertNotificationSettings),
    RetryRegistration,
    OpenLoginItems,
    OpenNotificationSettings,
    /// An endpoint was deleted: remove its id from every alert that references it.
    EndpointDeleted(EndpointId),
    /// The MCP Server page asked for a change; the app queues it on the MCP host.
    Mcp(crate::model::mcp::McpAction),
    /// Doji's source was switched; the app tells the assistant.
    /// The About page installed an update; quit so the helper can reopen the app.
    QuitForUpdate,
    /// The About page's Setup Assistant row: the app opens the assistant over a tab window.
    OpenSetupAssistant,
    /// Quit and open the app again, for a choice that only applies at startup (the language).
    Restart,
    /// Graphics prefs were saved; the app applies the surface on its next frame.
    ApplyGraphics(GraphicsPrefs),
}

/// What the Storage page's background work reports back, on the UI thread's next frame.
enum StorageEvent {
    Stats(CacheStats),
    Cleared(ClearOutcome),
}

/// How deleting Tiingo's history ended, for the UI thread's next frame.
struct TiingoDeletion {
    sender: mpsc::Sender<Result<(), archive::DeleteError>>,
    receiver: Receiver<Result<(), archive::DeleteError>>,
}

impl Default for TiingoDeletion {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, receiver }
    }
}

struct StorageEvents {
    sender: mpsc::Sender<StorageEvent>,
    receiver: Receiver<StorageEvent>,
}

impl Default for StorageEvents {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self { sender, receiver }
    }
}

#[derive(Default)]
pub struct SettingsHost {
    /// The snapshot choices the Snapshots page edits.
    snapshots: crate::host::snapshot::SnapshotHost,
    /// The app's themes and appearance, which the Appearance page edits.
    app_themes: crate::host::app_theme::AppThemeHost,
    /// The editor's themes and typography, which the Pine Studio page edits.
    editor_themes: crate::host::editor_theme::EditorThemeHost,
    /// How chart tabs name themselves, which the Appearance page edits.
    tab_titles: crate::host::tab::title::TabTitleHost,
    /// The language chosen in this run, which the next start puts in use. `None` until one is
    /// chosen: the saved choice is then the one in use.
    language: Option<crate::i18n::Preference>,
    /// The key and address forms, which the Setup Assistant draws too.
    forms: SharedForms,
    /// The `net.proxy` setting the Network page shows, read again only after a write.
    network_config: ChangeCached<ProxyConfig>,
    network_doh: ChangeCached<DohConfig>,
    /// The try of the DNS server the Network page shows.
    dns_check: dns_check::DnsChecker,
    /// The `graphics.prefs` setting the Graphics page shows, read again only after a write.
    graphics_prefs: ChangeCached<GraphicsPrefs>,
    /// The GPU and API this launch runs on, and the API choice it started with (set by the app).
    graphics_adapter: String,
    graphics_active_backend: String,
    graphics_started_with: BackendChoice,
    /// When the snapshot choices were last read again, for what iCloud Sync applied meanwhile.
    snapshots_read_at: Option<std::time::Instant>,
    state: SettingsState,
    storage_events: StorageEvents,
    tiingo_deletion: TiingoDeletion,
    data_sources: crate::host::custom::DataSourcesHost,
    /// The last question to the terminal about how it is, while its page is open.
    metatrader_check: Option<TerminalCheck>,
    /// Shared with the jobs that run Test, so a slow endpoint never blocks the UI.
    secrets: Arc<KeychainWebhookSecretStore>,
    transport: Arc<UreqTransport>,
    /// Tests still in flight, by endpoint; each sends its one result when it finishes.
    tests: Vec<(EndpointId, Pending<WebhookDeliveryResult>)>,
    open: bool,
    #[cfg(windows)]
    native_titlebar_refresh: u8,
}

impl SettingsHost {
    pub fn new(
        forms: SharedForms,
        snapshots: crate::host::snapshot::SnapshotHost,
        editor_themes: crate::host::editor_theme::EditorThemeHost,
        app_themes: crate::host::app_theme::AppThemeHost,
        tab_titles: crate::host::tab::title::TabTitleHost,
    ) -> Self {
        Self {
            forms,
            snapshots,
            editor_themes,
            app_themes,
            tab_titles,
            ..Self::default()
        }
    }

    /// Fills the Graphics page's "This computer" lines from the adapter chosen at start, and
    /// records which API choice this launch started with (the page says when a change needs a restart).
    pub fn set_graphics_info(
        &mut self,
        adapter: impl Into<String>,
        active_backend: impl Into<String>,
        started_with: BackendChoice,
    ) {
        self.graphics_adapter = adapter.into();
        self.graphics_active_backend = active_backend.into();
        self.graphics_started_with = started_with;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
        #[cfg(windows)]
        if !open {
            self.native_titlebar_refresh = 0;
        }
    }

    /// The deferred Settings window may receive its initial native theme before
    /// Windows activates its title bar. Refresh once after a focused frame.
    #[cfg(windows)]
    pub(crate) fn sync_native_titlebar(&mut self, ctx: &egui::Context) {
        if self.native_titlebar_refresh == 2
            || !ctx.input(|input| input.viewport().focused == Some(true))
        {
            return;
        }
        if self.native_titlebar_refresh == 0 {
            self.native_titlebar_refresh = 1;
            ctx.request_repaint();
            return;
        }
        self.native_titlebar_refresh = 2;
        let theme = match ctx.options(|options| options.theme_preference) {
            egui::ThemePreference::System => egui::SystemTheme::SystemDefault,
            egui::ThemePreference::Dark => egui::SystemTheme::Dark,
            egui::ThemePreference::Light => egui::SystemTheme::Light,
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(theme));
    }

    /// Opens Settings on the About page, where an update check's answer shows (the macOS
    /// menu's "Check for Updates…").
    pub fn open_about(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::About;
        self.open = true;
    }

    /// Opens Settings on the Alpaca card (the Pine Studio's "Open Settings").
    pub fn open_alpaca(&mut self) {
        self.open_service(Service::Alpaca);
    }

    /// Opens Settings on the SEC EDGAR card (the watchlist's "Set up SEC EDGAR").
    pub fn open_sec_edgar(&mut self) {
        self.open_service(Service::SecEdgar);
    }

    /// Opens Settings on the Oanda card (the symbol picker's "Set up Oanda" notice).
    pub fn open_oanda(&mut self) {
        self.open_service(Service::Oanda);
    }

    /// Opens Settings on the Bitpanda card (the symbol picker's "Set up Bitpanda" notice).
    pub fn open_bitpanda(&mut self) {
        self.open_service(Service::Bitpanda);
    }

    /// Opens Settings on the Twelve Data card (the symbol picker's "Set up Twelve Data" notice).
    pub fn open_twelvedata(&mut self) {
        self.open_service(Service::TwelveData);
    }

    /// Opens Settings on the Tiingo card (the symbol picker's "Set up Tiingo" notice).
    pub fn open_tiingo(&mut self) {
        self.open_service(Service::Tiingo);
    }

    fn open_service(&mut self, integration: Service) {
        self.state.section = SettingsSection::MarketData;
        self.state.market_data.open(integration);
        self.open = true;
    }

    /// Opens Settings on the Brokers page (the live trading panel's "Open Settings").
    pub fn open_brokers(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::Brokers;
        self.open = true;
    }

    /// Opens Settings on the AI Assistant page (the assistant panel's "Open Settings").
    pub fn open_ai(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::Ai;
        self.open = true;
    }

    /// Opens Settings on the Snapshots page (the chart camera menu's "Configure Snapshots…").
    pub fn open_snapshots(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::Snapshots;
        self.open = true;
    }

    /// Opens Settings on the Pine Studio page, where the editor's themes are (the Pine Studio's
    /// Theme menu, "Configure Themes…").
    pub fn open_editor_themes(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::PineStudio;
        self.open = true;
    }

    /// Opens Settings on the Webhooks page (an alert editor's "Add in Settings").
    pub fn open_webhooks(&mut self) {
        self.state.section = crate::ui::settings::window::SettingsSection::Webhooks;
        self.open = true;
    }

    /// Runs one frame of the Settings window: builds its input, hands it with the window state to
    /// `view` (which draws the page and returns what the user did), and applies those actions in
    /// place. `reference_count` answers "how many alerts use this endpoint" for the delete
    /// confirmation; the alert host supplies it. Returns the actions only the caller can apply.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        view: impl FnOnce(
            &mut SettingsState,
            &mut KeyForms,
            &SettingsInput<'_>,
            &FormInputs,
        ) -> Vec<SettingsAction>,
        store: &Store,
        notifications: &AlertNotificationSettings,
        health: &AlertRuntimeHealth,
        mcp: crate::ui::settings::mcp::McpSettingsInput,
        doji: Option<crate::ui::settings::ai::DojiEngine>,
        updates: &crate::host::update::UpdateHost,
        sync: &crate::host::sync::SyncHost,
        trading_hub: &std::sync::Arc<crate::host::trading::TradingHub>,
        now_ms: i64,
        reference_count: &dyn Fn(EndpointId) -> usize,
    ) -> Vec<SettingsHostAction> {
        if !self.open {
            return Vec::new();
        }
        self.collect_test_results(ctx);
        self.collect_storage_events();
        self.collect_tiingo_deletion(store);
        self.data_sources
            .collect(ctx, store, &mut self.state.data_sources);
        let mut out = Vec::new();
        // The page fills the native Settings window itself: no egui window inside it, which
        // drew a second title bar and let the page be dragged around within its own window.
        let endpoints = store.webhook_endpoints_cached();
        // Read again every second, like the assistant's: a change another Mac made reaches the page.
        if self
            .snapshots_read_at
            .is_none_or(|at| at.elapsed() > Duration::from_secs(1))
        {
            self.snapshots.refresh(Some(store));
            self.snapshots_read_at = Some(std::time::Instant::now());
        }
        let snapshot_prefs = self.snapshots.prefs();
        let form_inputs = self.forms.inputs(store);
        let network_config = self
            .network_config
            .get(store.change_stamp(), || ProxyConfig::load(store));
        let network_doh = self
            .network_doh
            .get(store.change_stamp(), || DohConfig::load(store));
        let graphics_prefs = *self
            .graphics_prefs
            .get(store.change_stamp(), || graphics::load(store));
        let metatrader = self.metatrader_input(ctx);
        let proxy_status = crate::service::net::proxy_status();
        self.collect_network();
        // What these two pages show moves without the user: the assistant's requests run, and the
        // alert service reports, on the main window's frames, which wake no other window.
        if matches!(
            self.state.section,
            SettingsSection::Notifications | SettingsSection::Mcp
        ) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        // Reading what the sources hold is work only the pages that list them need.
        let data_sources = if matches!(
            self.state.section,
            SettingsSection::DataSources | SettingsSection::MarketData
        ) {
            ctx.request_repaint_after(Duration::from_millis(500));
            self.data_sources
                .input(ctx, store, self.state.data_sources.detail.as_ref(), now_ms)
        } else {
            &Default::default()
        };
        let dns_check = self.dns_check.collect().cloned();
        let input = SettingsInput {
            notifications,
            health,
            webhooks: WebhookSettingsInput {
                endpoints: &endpoints,
                has_secret: &|id| self.secrets.has_secret(id),
                secret_for_edit: &|id| self.secrets.secret(id),
                reference_count,
                load_failed: false,
            },
            mcp,
            doji,
            snapshots: crate::ui::settings::snapshots::SnapshotsInput {
                prefs: &snapshot_prefs,
                secrets: self.snapshots.secrets(),
            },
            network: crate::ui::settings::network::NetworkInput {
                config: &network_config,
                doh: &network_doh,
                status: &proxy_status,
                dns_check: dns_check.as_ref(),
            },
            metatrader,
            graphics: crate::ui::settings::graphics::GraphicsInput {
                prefs: graphics_prefs,
                adapter: &self.graphics_adapter,
                active_backend: &self.graphics_active_backend,
                started_with: self.graphics_started_with,
            },
            updates,
            sync,
            trading_hub,
            data_sources,
            editor_themes: &self.editor_themes,
            app_themes: &self.app_themes,
            tab_title_style: self.tab_titles.style(),
            language: self.language.unwrap_or_else(crate::i18n::preference),
            now_ms,
        };
        let state = &mut self.state;
        let actions = self
            .forms
            .with(|forms| view(state, forms, &input, &form_inputs));
        for action in actions {
            match action {
                SettingsAction::Webhook(action) => {
                    self.apply_webhook(action, store, &endpoints, now_ms, &mut out);
                }
                SettingsAction::Storage(action) => self.apply_storage(action, ctx),
                SettingsAction::Tiingo(action) => self.apply_tiingo(action, store, ctx),
                SettingsAction::MetaTrader(MetaTraderAction::Save(settings)) => {
                    // Applied even when the save fails, like the time zone.
                    let _ = store.set_metatrader(&settings);
                    crate::service::metatrader::bridge().configure(settings);
                    self.metatrader_check = None;
                }
                SettingsAction::DataSources(action) => {
                    self.data_sources
                        .apply(action, ctx, store, &mut self.state.data_sources);
                }
                SettingsAction::Snapshots(action) => self.apply_snapshots(action, store),
                SettingsAction::Network(action) => self.apply_network(action, store, ctx),
                SettingsAction::Graphics(action) => self.apply_graphics(action, store, &mut out),
                SettingsAction::Form(action) => self.forms.apply(store, action),
                SettingsAction::SetTabTitleStyle(style) => {
                    // The page draws under the store's lock, so it is written through it.
                    let _ = self.tab_titles.set(Some(store), style);
                }
                SettingsAction::SetLanguage(preference) => {
                    // Taken as the choice even when the save fails, so the card offers the restart
                    // for what was picked.
                    self.language = Some(preference);
                    let _ = crate::host::language::save(store, preference);
                }
                SettingsAction::SetChartTimezone(tz) => {
                    // Applied in memory even when the save fails, like the theme and language.
                    crate::model::timezone::set_active_timezone(tz);
                    let _ = store.set_chart_timezone(tz);
                }
                SettingsAction::SetDailyChange(choice) => {
                    // Applied in memory even when the save fails, like the time zone.
                    crate::model::watchlist::daily_change::set_active(choice);
                    let _ = store.set_daily_change(choice);
                }
                SettingsAction::Restart => out.push(SettingsHostAction::Restart),
                SettingsAction::UpdateNotifications(settings) => {
                    out.push(SettingsHostAction::UpdateNotifications(settings));
                }
                SettingsAction::SetPaperPrefs(prefs) => {
                    // Applied in memory even when the save fails, like the theme.
                    let _ = trading_hub.set_paper_prefs(store, prefs);
                }
                SettingsAction::RetryRegistration => {
                    out.push(SettingsHostAction::RetryRegistration);
                }
                SettingsAction::OpenLoginItems => {
                    out.push(SettingsHostAction::OpenLoginItems);
                }
                SettingsAction::OpenNotificationSettings => {
                    out.push(SettingsHostAction::OpenNotificationSettings);
                }
                SettingsAction::Mcp(action) => out.push(SettingsHostAction::Mcp(action)),
                SettingsAction::QuitForUpdate => out.push(SettingsHostAction::QuitForUpdate),
                SettingsAction::OpenSetupAssistant => {
                    out.push(SettingsHostAction::OpenSetupAssistant);
                }
                SettingsAction::SetUpdateChannel(channel) => {
                    updates.set_channel(store, ctx, channel);
                }
            }
        }
        out
    }

    /// Saves graphics prefs and asks the app to apply the surface on its next frame.
    fn apply_graphics(
        &mut self,
        action: GraphicsAction,
        store: &Store,
        out: &mut Vec<SettingsHostAction>,
    ) {
        let GraphicsAction::Save(prefs) = action;
        if let Err(error) = graphics::save(store, prefs) {
            self.state.graphics.status = Some(StatusMessage::error(tr!(
                "Could not save the settings: {error}",
                error = error
            )));
            return;
        }
        self.state.graphics.status = None;
        self.graphics_prefs = ChangeCached::default();
        out.push(SettingsHostAction::ApplyGraphics(prefs));
    }

    /// Saves a network setting and puts it in force: the proxy on its worker, which applies it
    /// whether or not this window stays open. A failure to save is said on the page.
    fn apply_network(&mut self, action: NetworkAction, store: &Store, ctx: &egui::Context) {
        let saved = match action {
            NetworkAction::SaveProxy { config, password } => config.save(store).map(|()| {
                let done = Notify::from(ctx);
                proxy::submit(config, password, Arc::new(move || done.notify()));
            }),
            NetworkAction::SaveDns(config) => config
                .save(store)
                .map(|()| crate::service::net::apply_doh(config)),
            NetworkAction::CheckDns(config) => {
                self.dns_check.start(config, ctx);
                return;
            }
        };
        self.state.network.status = saved.err().map(|error| {
            StatusMessage::error(tr!("Could not save the settings: {error}", error = error))
        });
    }

    /// What the MetaTrader 5 page shows. While it is open the terminal is asked again every few
    /// seconds, off the interface's thread, so that one that has just started is found.
    fn metatrader_input(&mut self, ctx: &egui::Context) -> MetaTraderInput {
        let bridge = crate::service::metatrader::bridge();
        let settings = bridge.settings();
        if self.state.section == SettingsSection::MetaTrader && settings.enabled {
            ctx.request_repaint_after(Duration::from_millis(500));
            if check_is_due(self.metatrader_check.as_mut(), Duration::from_secs(3)) {
                let asked = bridge.clone();
                let check = work_queue::start_for(
                    degenview_market_core::DataSource::MetaTrader,
                    None,
                    move || {
                        asked.check();
                    },
                );
                self.metatrader_check = Some((std::time::Instant::now(), check));
            }
        }
        MetaTraderInput {
            settings,
            status: bridge.status(),
        }
    }

    /// Shows what the proxy worker has to say, which waits here while the window is closed.
    fn collect_network(&mut self) {
        let Some(report) = proxy::take_report() else {
            return;
        };
        self.state.network.status = Some(match report {
            ApplyReport::PasswordSaved => StatusMessage::saved_securely(),
            ApplyReport::PasswordNotKept(error) => StatusMessage::error(tr!(
                "The password could not be saved for later ({error}). It works until you quit DegenView.",
                error = error.0
            )),
        });
    }

    /// Records the results of finished tests, and keeps the window repainting while any are
    /// still running so their rows update without the pointer moving.
    fn collect_test_results(&mut self, ctx: &egui::Context) {
        let webhooks = &mut self.state.webhooks;
        self.tests.retain_mut(|(id, test)| match test.poll() {
            Some(result) => {
                webhooks.set_test_result(&result);
                false
            }
            None if test.is_pending() => true,
            // The job ended without an answer: the row stops saying "Testing…".
            None => {
                webhooks.forget(*id);
                false
            }
        });
        if !self.tests.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Applies what the Storage page finished: fresh sizes, or a clear that has completed.
    fn collect_storage_events(&mut self) {
        while let Ok(event) = self.storage_events.receiver.try_recv() {
            match event {
                StorageEvent::Stats(stats) => self.state.storage.stats = Some(stats),
                StorageEvent::Cleared(outcome) => self.state.storage.finish_clear(outcome),
            }
        }
    }

    /// Applies what the Snapshots page changed. A failure is said on the page, on the row it is
    /// about.
    fn apply_snapshots(&mut self, action: SnapshotsAction, store: &Store) {
        let held = Some(store);
        // The row a result is about, if it is about one, and what to say.
        let (row, result): (Option<&'static str>, Result<Option<StatusMessage>, String>) =
            match action {
                SnapshotsAction::SetProvider(provider) => (
                    None,
                    self.snapshots.set_provider(held, provider).map(|()| None),
                ),
                SnapshotsAction::Save {
                    provider,
                    fields,
                    secrets,
                } => {
                    let result =
                        self.snapshots
                            .set_fields(held, provider, &fields)
                            .and_then(|()| {
                                secrets.iter().try_for_each(|(key, value)| {
                                    self.snapshots.save_secret(provider, key, value)
                                })
                            });
                    if result.is_ok() {
                        self.state.snapshots.saved(provider);
                    }
                    (
                        Some(provider),
                        result.map(|()| {
                            Some(if secrets.is_empty() {
                                StatusMessage::saved()
                            } else {
                                StatusMessage::saved_securely()
                            })
                        }),
                    )
                }
                SnapshotsAction::RemoveSecret { provider, field } => (
                    Some(provider),
                    self.snapshots
                        .remove_secret(provider, field)
                        .map(|()| Some(StatusMessage::removed())),
                ),
                SnapshotsAction::IncludeTrading(include) => (
                    None,
                    self.snapshots
                        .set_include_trading(held, include)
                        .map(|()| None),
                ),
                SnapshotsAction::Scale(scale) => {
                    (None, self.snapshots.set_scale(held, scale).map(|()| None))
                }
                SnapshotsAction::ForgetConsent => {
                    (None, self.snapshots.forget_consent(held).map(|()| None))
                }
            };
        let status = match result {
            Ok(status) => status,
            Err(error) => Some(StatusMessage::error(error)),
        };
        match row {
            Some(provider) => {
                self.state.snapshots.say_for(provider, status);
                self.state.snapshots.status = None;
            }
            None => self.state.snapshots.status = status,
        }
    }

    /// Walking and deleting the cache folder are disk work: both run off the UI thread and
    /// report back through `storage_events`.
    fn apply_storage(&mut self, action: StorageAction, ctx: &egui::Context) {
        let sender = self.storage_events.sender.clone();
        let done = Notify::from(ctx);
        match action {
            StorageAction::Refresh => control::stats_in_background(move |stats| {
                let _ = sender.send(StorageEvent::Stats(stats));
                done.notify();
            }),
            StorageAction::Clear => control::clear_in_background(ctx, move |outcome| {
                let _ = sender.send(StorageEvent::Cleared(outcome));
                let _ = sender.send(StorageEvent::Stats(control::stats()));
                done.notify();
            }),
        }
    }

    fn collect_tiingo_deletion(&mut self, store: &Store) {
        while let Ok(result) = self.tiingo_deletion.receiver.try_recv() {
            self.state.tiingo.deleting = false;
            self.state.tiingo.error = result.err().map(|error| match error {
                archive::DeleteError::Delete(error) => {
                    tr!("The history could not be deleted: {error}", error = error)
                }
                archive::DeleteError::Compact(error) => tr!(
                    "The history was deleted, but its file could not be made smaller: {error}",
                    error = error
                ),
            });
            self.read_tiingo_history(store);
        }
    }

    fn apply_tiingo(&mut self, action: TiingoAction, store: &Store, ctx: &egui::Context) {
        match action {
            TiingoAction::Refresh => {}
            TiingoAction::SetBackground(on) => {
                // The switch shows what is read back, so a write that failed puts it back.
                if let Err(error) = store.set_setting(archive::SETTING_KEY, &on) {
                    eprintln!("DegenView: could not save the Tiingo download switch: {error}");
                } else {
                    archive::set_enabled(on);
                }
            }
            TiingoAction::Delete => {
                // Rewriting a large file takes a while: off the UI thread.
                let sender = self.tiingo_deletion.sender.clone();
                let done = Notify::from(ctx);
                archive::delete_history_in_background(move |result| {
                    let _ = sender.send(result);
                    done.notify();
                });
            }
        }
        self.read_tiingo_history(store);
    }

    fn read_tiingo_history(&mut self, store: &Store) {
        self.state.tiingo.history = Some(History {
            background: store.setting(archive::SETTING_KEY).unwrap_or(false),
            location: crate::service::candle_archive_path()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            bytes: archive::bytes_on_disk(),
        });
    }

    fn apply_webhook(
        &mut self,
        action: WebhookSettingsAction,
        store: &Store,
        endpoints: &[WebhookEndpoint],
        now_ms: i64,
        out: &mut Vec<SettingsHostAction>,
    ) {
        match action {
            WebhookSettingsAction::Test { endpoint, message } => {
                // The request can take its full 3 s timeout and reading the secret may prompt, so
                // it runs on the workers that wait on the user; the row shows "Testing…" until
                // `collect_test_results` (which repaints while any is in flight) hands it back.
                let id = endpoint.id;
                let transport = Arc::clone(&self.transport);
                let secrets = Arc::clone(&self.secrets);
                let test = work_queue::SNAPSHOTS.start(None, move || {
                    delivery::deliver(&*transport, &*secrets, &message, &endpoint, Mode::Test)
                });
                self.tests.push((id, test));
            }
            WebhookSettingsAction::Toggle(id) => {
                let mut next = endpoints.to_vec();
                for endpoint in &mut next {
                    if endpoint.id == id {
                        endpoint.is_enabled = !endpoint.is_enabled;
                    }
                }
                if let Err(error) = store.replace_webhook_endpoints(&next) {
                    self.state.webhooks.save_failed(error.to_string());
                } else {
                    self.state.webhooks.save_succeeded();
                }
            }
            WebhookSettingsAction::Delete(id) => {
                let mut next = endpoints.to_vec();
                next.retain(|endpoint| endpoint.id != id);
                if let Err(error) = store.replace_webhook_endpoints(&next) {
                    self.state.webhooks.save_failed(error.to_string());
                } else {
                    self.secrets.remove(id);
                    out.push(SettingsHostAction::EndpointDeleted(id));
                }
            }
            WebhookSettingsAction::Save(result) => self.save(result, store, endpoints, now_ms),
        }
    }

    /// Creates (`id == None`) or updates an endpoint, then writes the secret. On a row-write
    /// failure the sheet stays open; on a secret-write failure the row write is rolled back
    /// (Swift parity).
    fn save(
        &mut self,
        result: crate::ui::webhook::editor::WebhookEditorResult,
        store: &Store,
        endpoints: &[WebhookEndpoint],
        now_ms: i64,
    ) {
        let original = endpoints.to_vec();
        let mut next = endpoints.to_vec();
        let target_id = match result.id {
            Some(id) => {
                for endpoint in &mut next {
                    if endpoint.id == id {
                        endpoint.name = result.name.clone();
                        endpoint.description = result.description.clone();
                        endpoint.url = result.url.clone();
                        endpoint.method = result.method;
                        endpoint.headers = result.headers.clone();
                        endpoint.is_enabled = result.is_enabled;
                        endpoint.updated_at_ms = now_ms;
                    }
                }
                id
            }
            None => {
                let mut endpoint =
                    WebhookEndpoint::new(result.name.clone(), result.url.clone(), now_ms);
                endpoint.description = result.description.clone();
                endpoint.method = result.method;
                endpoint.headers = result.headers.clone();
                endpoint.is_enabled = result.is_enabled;
                let id = endpoint.id;
                next.push(endpoint);
                id
            }
        };

        if let Err(error) = store.replace_webhook_endpoints(&next) {
            self.state.webhooks.save_failed(error.to_string());
            return;
        }
        let secret_written = if result.secret.is_empty() {
            self.secrets.remove(target_id);
            Ok(())
        } else {
            self.secrets.set_secret(target_id, &result.secret)
        };
        match secret_written {
            Ok(()) => {
                // A test, in flight or finished, was of the endpoint as it was.
                self.tests.retain(|(id, _)| *id != target_id);
                self.state.webhooks.forget(target_id);
                self.state.webhooks.save_succeeded();
            }
            Err(error) => {
                let _ = store.replace_webhook_endpoints(&original);
                self.state.webhooks.save_failed(error.0);
            }
        }
    }
}

/// When the terminal was asked, and the answer still to come.
type TerminalCheck = (std::time::Instant, Pending<()>);

/// Whether to ask the terminal again. Never while the last question waits: a terminal downloading
/// history answers nothing for minutes, and the questions would queue up ahead of the charts.
fn check_is_due(last: Option<&mut TerminalCheck>, every: Duration) -> bool {
    last.is_none_or(|(at, check)| {
        check.poll();
        !check.is_pending() && at.elapsed() >= every
    })
}

#[cfg(test)]
mod tests;
