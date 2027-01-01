//! Controller for the app-level Settings window: owns the window state and a part per page that
//! saves something, builds what the pure `ui::settings::window` view shows, and applies the actions
//! it returns. It draws nothing itself: the caller hands it the view to run. Actions that reach
//! outside the settings it owns (notifications, login items, alert reference bookkeeping) are
//! handed back to the caller.
//!
//! A frame has three steps ([`SettingsHost::show`]): the pages read what they show from the store,
//! the view draws with no store lock held, and what the person did is applied under the store's
//! lock again. So drawing never keeps the background work from the store, and a change is made to
//! what is stored at that moment, not to what the frame drew. The key forms stay locked while the
//! view draws: a page that saves something returns an action instead of taking the store.

mod appearance;
mod dns_check;
pub mod forms;
pub mod graphics;
mod mcp;
mod metatrader;
mod network;
mod snapshots;
mod storage;
mod tiingo;
mod webhooks;

pub use self::mcp::McpView;
pub use self::webhooks::WebhookUses;

use self::appearance::AppearancePage;
use self::forms::SharedForms;
use self::graphics::GraphicsPage;
use self::metatrader::MetaTraderPage;
use self::network::NetworkPage;
use self::snapshots::SnapshotsPage;
use self::storage::StoragePage;
use self::tiingo::TiingoPage;
use self::webhooks::WebhooksPage;
use crate::graphics::prefs::{BackendChoice, GraphicsPrefs};
use crate::host::app_theme::AppThemeHost;
use crate::host::custom::DataSourcesHost;
use crate::host::editor_theme::EditorThemeHost;
use crate::host::snapshot::SnapshotHost;
use crate::host::sync::SyncHost;
use crate::host::tab::title::TabTitleHost;
use crate::host::trading::TradingHub;
use crate::host::update::UpdateHost;
use crate::model::alert::{AlertNotificationSettings, AlertRuntimeHealth};
use crate::model::webhook::EndpointId;
use crate::service::notify::Notify;
use crate::service::webhook::delivery::WebhookSecretStore;
use crate::store::{SharedStore, Store};
use crate::ui::settings::ai::DojiEngine;
use crate::ui::settings::forms::{FormInputs, KeyForms};
use crate::ui::settings::market_data::Service;
use crate::ui::settings::window::{SettingsAction, SettingsInput, SettingsSection, SettingsState};
use crate::ui::webhook::settings::WebhookSettingsInput;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::Arc;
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
#[derive(Debug, PartialEq)]
pub enum SettingsHostAction {
    UpdateNotifications(AlertNotificationSettings),
    RetryRegistration,
    OpenLoginItems,
    OpenNotificationSettings,
    /// An endpoint was deleted: remove its id from every alert that references it.
    EndpointDeleted(EndpointId),
    /// The MCP Server page asked for a change; the app queues it on the MCP host.
    Mcp(crate::model::mcp::McpAction),
    /// The About page installed an update; quit so the helper can reopen the app.
    QuitForUpdate,
    /// The About page's Setup Assistant row: the app opens the assistant over a tab window.
    OpenSetupAssistant,
    /// Quit and open the app again, for a choice that only applies at startup (the language).
    Restart,
    /// Graphics prefs were saved; the app applies the surface on its next frame.
    ApplyGraphics(GraphicsPrefs),
}

/// A place in Settings that another part of the app leads to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsPage {
    Section(SettingsSection),
    /// A service's card on the Market Data page.
    Service(Service),
}

impl From<SettingsSection> for SettingsPage {
    fn from(section: SettingsSection) -> Self {
        Self::Section(section)
    }
}

impl From<Service> for SettingsPage {
    fn from(service: Service) -> Self {
        Self::Service(service)
    }
}

/// The app's hosts that the pages read and call while they draw. Each is a handle with a lock of
/// its own.
#[derive(Clone)]
pub struct SettingsServices {
    pub updates: UpdateHost,
    pub sync: SyncHost,
    pub trading_hub: Arc<TradingHub>,
}

/// What a frame shows that the alert host, the MCP host and the assistant own: copied before the
/// window draws, so that it holds none of their locks.
pub struct SettingsSnapshot {
    pub notifications: AlertNotificationSettings,
    pub health: AlertRuntimeHealth,
    pub webhook_uses: WebhookUses,
    pub mcp: McpView,
    /// Where Doji's answers come from; `None` where Claude Code cannot be run.
    pub doji: Option<DojiEngine>,
    pub now_ms: i64,
}

#[derive(Default)]
pub struct SettingsHost {
    open: bool,
    state: SettingsState,
    /// The key and address forms, which the Setup Assistant draws too, and the saved values they
    /// show.
    forms: SharedForms,
    form_inputs: FormInputs,
    appearance: AppearancePage,
    /// The editor's themes and typography, which the Pine Studio page edits.
    editor_themes: EditorThemeHost,
    tiingo: TiingoPage,
    metatrader: MetaTraderPage,
    data_sources: DataSourcesHost,
    webhooks: WebhooksPage,
    snapshots: SnapshotsPage,
    network: NetworkPage,
    graphics: GraphicsPage,
    storage: StoragePage,
}

impl SettingsHost {
    pub fn new(
        forms: SharedForms,
        snapshots: SnapshotHost,
        editor_themes: EditorThemeHost,
        app_themes: AppThemeHost,
        tab_titles: TabTitleHost,
    ) -> Self {
        Self {
            forms,
            snapshots: SnapshotsPage::new(snapshots),
            editor_themes,
            appearance: AppearancePage::new(app_themes, tab_titles),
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
        self.graphics
            .set_info(adapter.into(), active_backend.into(), started_with);
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Opens the window on `page`.
    pub fn open_page(&mut self, page: SettingsPage) {
        self.state.section = match page {
            SettingsPage::Section(section) => section,
            SettingsPage::Service(service) => {
                self.state.market_data.open(service);
                SettingsSection::MarketData
            }
        };
        self.open = true;
    }

    /// Runs one frame of the window: refreshes what the pages show, hands it with the window state
    /// to `view` (which draws the page and returns what the user did), and applies those actions.
    /// Returns the ones only the caller can apply.
    ///
    /// Takes the store twice, before and after `view`, and never while it draws.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        store: &SharedStore,
        services: &SettingsServices,
        snapshot: &SettingsSnapshot,
        view: impl FnOnce(&mut SettingsState, &mut KeyForms, &SettingsInput<'_>) -> Vec<SettingsAction>,
    ) -> Vec<SettingsHostAction> {
        if !self.open {
            return Vec::new();
        }
        self.refresh(ctx, &lock(store), snapshot.now_ms);
        let actions = self.draw(services, snapshot, view);
        if actions.is_empty() {
            return Vec::new();
        }
        let store = lock(store);
        actions
            .into_iter()
            .filter_map(|action| self.apply(action, ctx, &store, services, snapshot.now_ms))
            .collect()
    }

    /// Takes in what the pages' background work finished, and reads what they show.
    fn refresh(&mut self, ctx: &egui::Context, store: &Store, now_ms: i64) {
        let section = self.state.section;
        self.webhooks.refresh(ctx, store, &mut self.state.webhooks);
        self.storage.refresh(&mut self.state.storage);
        self.tiingo.refresh(store, &mut self.state.tiingo);
        self.data_sources
            .collect(ctx, store, &mut self.state.data_sources);
        self.snapshots.refresh(store);
        self.form_inputs = self.forms.inputs(store);
        self.network.refresh(store, &mut self.state.network);
        self.graphics.refresh(store);
        self.metatrader
            .refresh(ctx, section == SettingsSection::MetaTrader);
        // Reading what the sources hold is work only the pages that list them need.
        let lists_sources = matches!(
            section,
            SettingsSection::DataSources | SettingsSection::MarketData
        );
        if lists_sources {
            let detail = self.state.data_sources.detail.as_ref();
            self.data_sources.refresh(ctx, store, detail, now_ms);
        }
        // What these pages show moves without the user: the assistant's requests run, and the
        // alert service reports, on the main window's frames, which wake no other window.
        if lists_sources
            || matches!(
                section,
                SettingsSection::Notifications | SettingsSection::Mcp
            )
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The page fills the native window itself: no egui window inside it, which would draw a second
    /// title bar and let the page be dragged around within its own window.
    fn draw(
        &mut self,
        services: &SettingsServices,
        snapshot: &SettingsSnapshot,
        view: impl FnOnce(&mut SettingsState, &mut KeyForms, &SettingsInput<'_>) -> Vec<SettingsAction>,
    ) -> Vec<SettingsAction> {
        let secrets = &self.webhooks.secrets;
        let proxy_status = crate::service::net::proxy_status();
        let input = SettingsInput {
            notifications: &snapshot.notifications,
            health: &snapshot.health,
            webhooks: WebhookSettingsInput {
                endpoints: &self.webhooks.endpoints,
                has_secret: &|id| secrets.has_secret(id),
                secret_for_edit: &|id| secrets.secret(id),
                reference_count: &|id| snapshot.webhook_uses.of(id),
                load_failed: false,
            },
            mcp: snapshot.mcp.input(snapshot.now_ms),
            doji: snapshot.doji.clone(),
            forms: &self.form_inputs,
            snapshots: self.snapshots.input(),
            network: self.network.input(&proxy_status),
            metatrader: self.metatrader.input(),
            graphics: self.graphics.input(),
            updates: &services.updates,
            sync: &services.sync,
            trading_hub: &services.trading_hub,
            data_sources: self.data_sources.input(),
            editor_themes: &self.editor_themes,
            app_themes: &self.appearance.themes,
            tab_title_style: self.appearance.tab_title_style(),
            language: self.appearance.language(),
            now_ms: snapshot.now_ms,
        };
        let state = &mut self.state;
        self.forms.with(|forms| view(state, forms, &input))
    }

    /// Carries out one action, or returns what the caller has to do for it.
    fn apply(
        &mut self,
        action: SettingsAction,
        ctx: &egui::Context,
        store: &Store,
        services: &SettingsServices,
        now_ms: i64,
    ) -> Option<SettingsHostAction> {
        let state = &mut self.state;
        match action {
            // A page's own part of this host.
            SettingsAction::Webhook(action) => {
                return self
                    .webhooks
                    .apply(action, store, &mut state.webhooks, now_ms)
                    .map(SettingsHostAction::EndpointDeleted);
            }
            SettingsAction::Graphics(action) => {
                return self
                    .graphics
                    .apply(action, store, &mut state.graphics)
                    .map(SettingsHostAction::ApplyGraphics);
            }
            SettingsAction::Storage(action) => self.storage.apply(action, ctx),
            SettingsAction::Tiingo(action) => {
                self.tiingo.apply(action, store, ctx, &mut state.tiingo);
            }
            SettingsAction::MetaTrader(action) => self.metatrader.apply(action, store),
            SettingsAction::DataSources(action) => {
                self.data_sources
                    .apply(action, ctx, store, &mut state.data_sources);
            }
            SettingsAction::Snapshots(action) => {
                self.snapshots.apply(action, store, &mut state.snapshots);
            }
            SettingsAction::Network(action) => {
                self.network.apply(action, store, ctx, &mut state.network);
            }
            SettingsAction::Form(action) => self.forms.apply(store, action),
            SettingsAction::SetTabTitleStyle(style) => {
                self.appearance.set_tab_title_style(style, store);
            }
            SettingsAction::SetLanguage(language) => {
                self.appearance.set_language(language, store);
            }
            SettingsAction::SetChartTimezone(tz) => self.appearance.set_chart_timezone(tz, store),
            SettingsAction::SetDailyChange(choice) => {
                self.appearance.set_daily_change(choice, store);
            }

            // A service's.
            SettingsAction::SetPaperPrefs(prefs) => {
                // Applied in memory even when the save fails, like the theme.
                let _ = services.trading_hub.set_paper_prefs(store, prefs);
            }
            SettingsAction::SetUpdateChannel(channel) => {
                services.updates.set_channel(store, ctx, channel);
            }

            // The caller's.
            SettingsAction::UpdateNotifications(settings) => {
                return Some(SettingsHostAction::UpdateNotifications(settings));
            }
            SettingsAction::RetryRegistration => {
                return Some(SettingsHostAction::RetryRegistration);
            }
            SettingsAction::OpenLoginItems => return Some(SettingsHostAction::OpenLoginItems),
            SettingsAction::OpenNotificationSettings => {
                return Some(SettingsHostAction::OpenNotificationSettings);
            }
            SettingsAction::Mcp(action) => return Some(SettingsHostAction::Mcp(action)),
            SettingsAction::Restart => return Some(SettingsHostAction::Restart),
            SettingsAction::QuitForUpdate => return Some(SettingsHostAction::QuitForUpdate),
            SettingsAction::OpenSetupAssistant => {
                return Some(SettingsHostAction::OpenSetupAssistant);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
