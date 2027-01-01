/// How long the window must hold still before its frame is written: a drag changes it every tick.
const WINDOW_FRAME_SETTLE_MS: u64 = 1_000;

mod alert;
mod background;
mod chart_hosts;
mod commands;
mod financials;
mod mcp;
mod pine;
mod session;
mod settings_window;
mod startup;
mod tab_factory;
mod tabs;
mod window;

use crate::app::alert::AlertCoordinator;
use crate::app::chart_hosts::ChartHosts;
use crate::app::commands::ActionQueue;
use crate::app::mcp::McpState;
use crate::app::session::SessionState;
use crate::app::tab_factory::TabFactory;
use crate::app::tabs::TabState;
use crate::clock::now_ms;
use crate::host::app_theme::AppThemeHost;
use crate::host::editor_theme::EditorThemeHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::portfolio::PortfolioHost;
use crate::host::settings::{SettingsHost, SettingsPage};
use crate::host::setup::SetupAssistant;
use crate::host::update::UpdateHost;
use crate::model::alert::AlertState;
use crate::model::tab::saved_window;
use crate::model::watchlist::WatchlistInstrument;
use crate::native_bridge;
use crate::service::alert::macos_notifications::Notifier;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::watchlist::WatchlistStore;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
enum AppAction {
    /// An import added Pine scripts to the library.
    ScriptsImported,
    /// Quit, after asking about unsaved scripts.
    Quit,
    /// Quit, after asking about unsaved scripts, and open the app again.
    Restart,
    /// A Pine Studio answered the "save changes?" question a quit raised.
    QuitDecided {
        proceed: bool,
    },
    OpenPortfolio,
    OpenPine,
    /// Open the Pine Studio on the source of a Pine logs message.
    OpenPineSource(crate::model::pine::logs_view::SourceTarget),
    /// The Setup Assistant's "Choose What to Import": the import, started past its welcome.
    ChooseTradingViewImport,
    /// Open the Setup Assistant (Settings ▸ About), in the window the person last worked in.
    OpenSetupAssistant,
    /// Open Settings on the page that leads on from here.
    OpenSettings(SettingsPage),
    /// Settings ▸ Graphics saved new present prefs; apply on the next root frame.
    ApplyGraphics(crate::graphics::prefs::GraphicsPrefs),
    OpenAlerts,
    /// Show a stock's financials.
    OpenFinancials(
        degenview_market_core::InstrumentId,
        Option<crate::ui::fundamentals::financials::Place>,
    ),
    /// The price-alert sheet in a chart window saved an alert.
    SavePriceAlert {
        alert: Box<crate::model::alert::PriceAlert>,
        baseline: Option<f64>,
    },
    /// The price-alert sheet's "Add in Settings".
    OpenWebhookSettings,
    /// A chart's alert line was paused or resumed.
    SetAlertState {
        id: crate::model::alert::AlertId,
        state: AlertState,
    },
    /// A chart's alert line was deleted.
    DeleteAlert(crate::model::alert::AlertId),
    /// A chart's alert line was dragged to a new level.
    MoveAlert {
        alert: Box<crate::model::alert::PriceAlert>,
        baseline: Option<f64>,
    },
    OpenWatchlistInNewTab(WatchlistInstrument),
    /// Add a Pine script to the focused chart (the Pine Studio's "Add to Chart").
    AddPineScript {
        script_id: Option<String>,
        name: String,
        source: String,
    },
    SavePineAlert(Box<crate::model::alert::pine::PineAlertSubscription>),
    OpenPineAlertChart {
        symbol_key: String,
        timeframe: String,
    },
}

pub struct DegenViewApp {
    tabs: TabState,
    tab_factory: TabFactory,
    store: SharedStore,
    watchlist: Arc<Mutex<WatchlistStore>>,
    quote_book: WatchlistQuoteBook,
    quote_coordinator: WatchlistQuoteCoordinator,
    portfolio: Arc<Mutex<PortfolioHost>>,
    /// What every window's charts share: the trading venues, the event and market-flow feeds.
    charts: ChartHosts,
    /// Live broker connections, shared by every window (never reachable from MCP or scripts).
    broker_host: Arc<crate::host::broker::BrokerHost>,
    settings_host: Arc<Mutex<SettingsHost>>,
    /// The Financials window.
    financials: financials::FinancialsWindow,
    /// The editor's themes and typography, shared by every window and Settings.
    app_themes: AppThemeHost,
    editor_themes: EditorThemeHost,
    /// The MCP server, the questions its clients raise, and what the app remembers between
    /// their requests.
    mcp: McpState,
    /// Price and script alerts: the host, the runtime, FX rates, the Alerts window, the banner.
    alerts: AlertCoordinator,
    pine_host: Arc<Mutex<PineSubscriptionHost>>,
    _pine_worker: crate::host::alert::pine_worker::PineWorker,
    check_legacy_alerts: bool,
    /// Looks for a newer release on a schedule; the tab bar and Settings ▸ About draw it.
    updates: UpdateHost,
    /// The Setup Assistant: asks about keys and accounts the first time, and when a step is new.
    setup: SetupAssistant,
    /// Set by Settings' Restart: open the app again when it exits, so a choice that applies at
    /// startup takes effect. Cleared when the quit is called off.
    reopen_on_exit: bool,
    /// iCloud Sync: applies other Macs' changes and carries out the Settings page's requests.
    sync: crate::host::sync::SyncHost,
    /// The Pine Studio's library as last seen by sync, to notice a save.
    script_signature: u64,
    notifier: Arc<dyn Notifier>,
    actions: ActionQueue,
    session: SessionState,
    /// Present / backend prefs from Settings ▸ Graphics; applied to the surface each logic frame.
    graphics_prefs: crate::graphics::prefs::GraphicsPrefs,
}

impl eframe::App for DegenViewApp {
    /// Clear where windows round their corners (`ui::window::corners`); otherwise eframe's default.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if crate::ui::window::chrome::rounded_corners() {
            [0.0; 4]
        } else {
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::ui::theme::sync(ctx);
        self.process_commands(ctx);
        crate::graphics::apply_surface(frame, self.graphics_prefs);
        self.sync_viewports(ctx);
        self.sync_settings_viewport(ctx);
        self.sync_doji_viewport(ctx);
        self.sync_alerts_viewport(ctx);
        self.financials.sync_viewport(
            ctx,
            self.charts
                .fundamentals
                .clone()
                .map(|fundamentals| financials::Sources {
                    fundamentals,
                    quotes: self.quote_book.clone(),
                    coordinator: self.quote_coordinator.clone(),
                }),
        );
        self.tick_alerts(ctx);
        // Runs once per frame (not in `ui`, which also fires for the root viewport).
        self.migrate_pine_alerts();
        self.tick_mcp(ctx);
        crate::ingest::follow(&self.store);
        self.updates.tick(ctx);
        if self.setup.poll() {
            self.tabs.repaint_windows(ctx);
        }
        // A tab on screen reads them as it draws; one that is not would never get them.
        self.tabs
            .each_chart(|workspace| workspace.take_answers(ctx));
        self.tick_sync(ctx);
        // After MCP and sync, whose saves it carries in this same frame.
        self.tick_saved_scripts(ctx);
        self.tick_themes();
        // Drawings shared between charts change from any tab, window or Mac.
        self.tabs
            .each_chart(|workspace| workspace.follow_shared_drawings());
        self.tabs.tick_quotes(
            ctx,
            &self.quote_book,
            &self.quote_coordinator,
            self.broker_host.revision(),
        );
        self.tick_broker_notices();
        self.tick_paper_sound();
        self.broker_host.tick_quotes();
        self.tabs.tick_links(ctx);
        self.tabs.windows().restore_frames(
            ctx,
            native_bridge::screen_layout(),
            now_ms().max(0) as u64,
        );
        self.save_window_frame(WINDOW_FRAME_SETTLE_MS);
        if self.session.is_due() {
            self.save_session();
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.process_commands(&ctx);
        self.sync_viewports(&ctx);
        self.sync_settings_viewport(&ctx);
        self.sync_doji_viewport(&ctx);
        self.sync_alerts_viewport(&ctx);
        self.tick_alerts(&ctx);
    }

    /// The app is going: start the new version if "Restart Now" was chosen for an update and the quit
    /// was not called off. Only here is exit certain; starting it earlier left a second instance
    /// beside this one whenever the quit was cancelled or slow.
    fn on_exit(&mut self) {
        // Stops the MCP server and writes the activity log's last rows (they are otherwise
        // written about once a second, so a quit would lose the final moments).
        self.mcp.shutdown();
        if let Err(error) = self.updates.relaunch_if_armed() {
            eprintln!("{error}");
        }
        if self.reopen_on_exit
            && let Err(error) = crate::service::update::install::relaunch_running_app()
        {
            eprintln!("{error}");
        }
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        if let Ok(store) = self.store.lock() {
            self.editor_themes.flush(&store);
            self.app_themes.flush(&store);
        }
        // A layout with Autosave on is written before the session goes, even mid-debounce.
        self.tabs.each_chart(|workspace| {
            workspace.flush_autosave();
        });
        self.save_window_frame(0);
        self.save_session();
    }
}

impl DegenViewApp {
    /// Writes the window's frame for the next launch once it has held still for `settle_ms`; a
    /// failed write is offered again on the next tick.
    fn save_window_frame(&self, settle_ms: u64) {
        let now = now_ms().max(0) as u64;
        // The windows draw between ticks: read them again, so a change just before Quit is kept.
        self.tabs
            .windows()
            .note_views(&native_bridge::screen_layout(), now);
        let Some(saved) = self.tabs.windows().unsaved_frame(now, settle_ms) else {
            return;
        };
        if lock(&self.store)
            .set_setting(saved_window::KEY, &saved)
            .is_ok()
        {
            self.tabs.windows().mark_saved(saved);
        }
    }
}

#[cfg(test)]
mod tests;
