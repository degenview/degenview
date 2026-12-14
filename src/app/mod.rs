/// How long the window must hold still before its frame is written: a drag changes it every tick.
const WINDOW_FRAME_SETTLE_MS: u64 = 1_000;

mod alert;
mod background;
mod commands;
mod financials;
mod input;
mod mcp;
mod mobile;
mod pine;
mod session;
mod tabs;
mod window;

use crate::app::alert::AlertCoordinator;
use crate::app::mcp::McpState;
use crate::app::session::PersistedSpecialTab;
use crate::app::session::PersistedSpecialTabKind;
use crate::app::session::PersistedTab;
use crate::app::session::SessionState;
use crate::app::session::next_tab_id;
use crate::app::tabs::TabContent;
use crate::app::tabs::TabSlot;
use crate::app::tabs::TabState;
use crate::app::window::settings_viewport_id;
use crate::clock::now_ms;
use crate::host::alert::AlertHost;
use crate::host::editor_theme::EditorThemeHost;
use crate::host::paper::PaperHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::portfolio::PortfolioHost;
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::host::settings::SettingsHost;
use crate::host::settings::forms::SharedForms;
use crate::host::setup::SetupAssistant;
use crate::host::snapshot::SnapshotHost;
use crate::host::tab::link::TabLinkHost;
use crate::host::tab::title::TabTitleHost;
use crate::host::tab::window::Placement;
use crate::host::update::UpdateHost;
use crate::model::alert::AlertState;

use crate::model::tab::saved_window::{self, SavedWindow};
use crate::model::watchlist::WatchlistInstrument;
use crate::native_bridge;
use crate::pine_studio::PineStudio;
use crate::service::alert::macos_notifications::{self, Notifier};
use crate::service::fx::FxRateService;
use crate::service::portfolio::quotes::PortfolioQuoteFeed;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::watchlist::WatchlistStore;
use crate::ui::portfolio::tab::PortfolioTab;
use crate::workspace::ChartWorkspace;
use degenview_market_core::Timeframe;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn open_system_settings(pane: &str) {
    let _ = std::process::Command::new("/usr/bin/open")
        .arg(format!("x-apple.systempreferences:{pane}"))
        .spawn();
}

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
    /// Open Settings on the Alpaca page.
    OpenAlpacaSettings,
    OpenSecSettings,
    /// Open Settings on the Oanda page.
    OpenOandaSettings,
    /// Open Settings on the Tiingo page.
    OpenTiingoSettings,
    OpenBrokerSettings,
    /// Open Settings on the AI Assistant page.
    OpenAiSettings,
    /// Settings ▸ Graphics saved new present prefs; apply on the next root frame.
    ApplyGraphics(crate::graphics::prefs::GraphicsPrefs),
    /// Open Settings on the Snapshots page.
    OpenSnapshotSettings,
    /// Open Settings on the Pine Studio page, where the editor's themes are.
    OpenEditorThemeSettings,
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
    store: SharedStore,
    watchlist: Arc<Mutex<WatchlistStore>>,
    quote_book: WatchlistQuoteBook,
    quote_coordinator: WatchlistQuoteCoordinator,
    portfolio_quotes: PortfolioQuoteFeed,
    /// How portfolio cards on chart grids reach the portfolios.
    card_env: PortfolioCardEnv,
    portfolio: Arc<Mutex<PortfolioHost>>,
    paper: Arc<Mutex<PaperHost>>,
    /// Live broker connections, shared by every window (never reachable from MCP or scripts).
    broker_host: Arc<crate::host::broker::BrokerHost>,
    /// The venues the user trades on (paper and each connected broker), shared by every window and
    /// Settings: the one owner of a venue's lifecycle.
    trading_hub: Arc<crate::host::trading::TradingHub>,
    settings_host: Arc<Mutex<SettingsHost>>,
    /// What the user chose about chart snapshots, shared by every window and Settings.
    snapshots: SnapshotHost,
    /// The forced-liquidation feed every window's panel reads.
    liquidations: crate::host::liquidation::LiquidationHost,
    /// The Financials window.
    financials: financials::FinancialsWindow,
    /// Corporate events for every window's stock charts; absent without a cache folder.
    fundamentals: Option<crate::host::fundamentals::FundamentalsHost>,
    /// The taker-flow feed every window's panel reads.
    taker_flow: crate::host::taker_flow::TakerFlowHost,
    /// The order-book feeds, one per market a panel is looking at.
    depth: crate::host::depth::DepthHost,
    /// The editor's themes and typography, shared by every window and Settings.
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
    actions: Arc<Mutex<Vec<AppAction>>>,
    session: SessionState,
    /// Present / backend prefs from Settings ▸ Graphics; applied to the surface each logic frame.
    graphics_prefs: crate::graphics::prefs::GraphicsPrefs,
    /// Which layout this launch draws, resolved at startup: the phone's one page and three tabs, or
    /// the desktop's window per tab. A change reaches it at the next start, since the two need
    /// opposite root viewports.
    ui_mode: crate::model::ui_mode::UiMode,
    /// The phone layout's page showing. Kept for the session only: the desktop layout has no use
    /// for it, and a restart is the one way the layout itself changes.
    phone_page: mobile::PhonePage,
    /// Where the phone's Settings sheet was drawn last frame, so a tap can be told to be on it or
    /// off it. Empty while the sheet is closed.
    sheet_rect: egui::Rect,
}

impl DegenViewApp {
    pub fn new(
        creation: &eframe::CreationContext<'_>,
        store: SharedStore,
        sync_factory: Option<Arc<dyn crate::sync::transport::TransportFactory>>,
    ) -> Self {
        let app_theme = store
            .lock()
            .ok()
            .and_then(|store| store.setting(crate::ui::theme::THEME_KEY))
            .unwrap_or_default();
        crate::ui::theme::install(&creation.egui_ctx, app_theme);
        crate::ui::kit::window_text::install(&creation.egui_ctx);
        egui_extras::install_image_loaders(&creation.egui_ctx);
        crate::service::annotation::asset_host::install(
            &creation.egui_ctx,
            crate::service::annotation::asset_host::AssetHost::new(store.clone()),
        );
        crate::service::cache::control::launch(&creation.egui_ctx);
        crate::service::archive::set_enabled(
            store
                .lock()
                .ok()
                .and_then(|store| store.setting(crate::service::archive::SETTING_KEY))
                .unwrap_or(false),
        );
        crate::service::archive::launch();
        background::adopt_script_favorites(&store);
        native_bridge::install(&creation.egui_ctx);
        if crate::ui::window::chrome::rounded_corners()
            && let Some(render_state) = creation.wgpu_render_state.as_ref()
        {
            crate::ui::window::corners::install(render_state);
        }

        let watchlist = Arc::new(Mutex::new(WatchlistStore::new(store.clone())));
        let quote_book = WatchlistQuoteBook::default();
        let repaint_ctx = creation.egui_ctx.clone();
        let quote_coordinator = WatchlistQuoteCoordinator::new(
            quote_book.clone(),
            Arc::new(move || repaint_ctx.request_repaint()),
        );
        let fx_rates = Arc::new(FxRateService::live(
            crate::service::cache::disk::global().directory(crate::service::cache::disk::Kind::Fx),
        ));
        let portfolio_repaint = creation.egui_ctx.clone();
        let portfolio_quotes = PortfolioQuoteFeed::new(
            quote_book.clone(),
            quote_coordinator.clone(),
            fx_rates.clone(),
            Arc::new(move || portfolio_repaint.request_repaint()),
        );

        let portfolio = Arc::new(Mutex::new(PortfolioHost::load(store.clone())));
        let paper = Arc::new(Mutex::new(PaperHost::load(store.clone())));
        // Live trading: shared by every window, outside the paper lock. A broker with saved
        // credentials connects now (on its own thread), so an account is live when it is wanted.
        let broker_host = crate::host::broker::BrokerHost::production(store.clone());
        broker_host.attach(&creation.egui_ctx);
        // The venues the user chose: connects every saved key and each chosen broker that needs none.
        let trading_hub = crate::host::trading::TradingHub::new(
            broker_host.clone(),
            paper.clone(),
            Some(store.clone()),
        );
        trading_hub.connect_enabled();
        let snapshots = SnapshotHost::load(store.clone());
        {
            // The secure storage is asked off the window's thread; a window that showed "checking"
            // is drawn again when it answers.
            let repaint = creation.egui_ctx.clone();
            snapshots
                .secrets()
                .set_on_ready(Arc::new(move || repaint.request_repaint()));
        }
        let tab_title_host = TabTitleHost::load(store.clone());
        let tab_link_host = TabLinkHost::load(store.clone());
        let editor_themes = {
            let loaded = lock(&store).load_editor_themes();
            let repaint = creation.egui_ctx.clone();
            let catalog = crate::service::editor_theme::fonts::FontCatalog::start(
                crate::service::editor_theme::fonts::system_font_dirs(),
                move || repaint.request_repaint(),
            );
            let host = EditorThemeHost::new(loaded, catalog);
            host.attach(&creation.egui_ctx);
            host
        };
        let updates = UpdateHost::load(&store);
        let graphics_prefs = store
            .lock()
            .ok()
            .map(|store| crate::host::settings::graphics::load(&store))
            .unwrap_or_default();
        // The same reading `run_gui_inner` made before it built the root viewport, taken again so
        // the app knows which layout it is drawing.
        let ui_mode = store
            .lock()
            .ok()
            .and_then(|store| {
                store.setting::<crate::model::ui_mode::UiMode>(crate::model::ui_mode::KEY)
            })
            .unwrap_or_default()
            .resolved();
        let forms = SharedForms::default();
        let settings_host = Arc::new(Mutex::new(SettingsHost::new(
            forms.clone(),
            snapshots.clone(),
            editor_themes.clone(),
            tab_title_host.clone(),
        )));
        if let Some(state) = creation.wgpu_render_state.as_ref() {
            let info = state.adapter.get_info();
            let adapter = if info.name.is_empty() {
                format!("{:?}", info.device_type)
            } else {
                info.name.clone()
            };
            let backend = format!("{:?}", info.backend);
            if let Ok(mut host) = settings_host.lock() {
                host.set_graphics_info(adapter, backend, graphics_prefs.backend);
            }
        }
        let mcp = {
            let ctx = creation.egui_ctx.clone();
            McpState::load(
                store.clone(),
                Arc::new(move || ctx.request_repaint()),
                crate::mcp::state::QuoteAccess {
                    book: quote_book.clone(),
                    coordinator: quote_coordinator.clone(),
                },
            )
        };
        let alert_host = {
            let store = lock(&store);
            AlertHost::load(&store, now_ms())
        };
        let pine_host = Arc::new(Mutex::new({
            let store = lock(&store);
            PineSubscriptionHost::load(&store)
        }));
        let sync = {
            let ctx = creation.egui_ctx.clone();
            let backups = crate::paths::data_dir()
                .map(|dir| dir.join("SyncBackups"))
                .unwrap_or_else(|| std::env::temp_dir().join("DegenViewSyncBackups"));
            crate::host::sync::SyncHost::new(
                store.clone(),
                sync_factory,
                crate::store::scripts::ScriptStore::default_location(),
                backups,
                // The sync page lives in the Settings window, a viewport of its own: waking only the
                // root one leaves that page showing stale state until the mouse moves.
                Arc::new(move || {
                    ctx.request_repaint();
                    ctx.request_repaint_of(settings_viewport_id());
                }),
            )
        };
        let setup = SetupAssistant::new(store.clone(), forms, sync.clone(), &creation.egui_ctx);
        let actions = Arc::new(Mutex::new(Vec::new()));
        let notifier = macos_notifications::default_notifier();
        let alerts = AlertCoordinator::new(
            alert_host,
            Arc::clone(&notifier),
            Arc::clone(&fx_rates),
            !lock(&pine_host).subscriptions().is_empty(),
        );
        let pine_worker = crate::host::alert::pine_worker::PineWorker::start(
            store.clone(),
            notifier.clone(),
            Some(pine_host.clone()),
        );

        let (saved_tabs, saved_next_id) = {
            let store = lock(&store);
            (
                store.documents::<PersistedTab>("tab"),
                store.setting::<u64>("session.next_id").unwrap_or(2),
            )
        };

        // Rows a newer version wrote stay in the table untouched; see `UnknownTab`.
        let (kept, saved_tabs): (Vec<_>, Vec<_>) = saved_tabs
            .into_iter()
            .partition(|tab| matches!(tab, PersistedTab::Unknown(_)));
        let next_id = next_tab_id(saved_next_id, &kept);

        let (slots, next_id) = if saved_tabs.is_empty() {
            let (first_id, next_id) = if kept.iter().any(|tab| tab.id() == 1) {
                (next_id, next_id + 1)
            } else {
                (1, next_id)
            };
            (
                vec![TabSlot::new(TabContent::Chart(Box::new(
                    ChartWorkspace::empty(
                        first_id,
                        Timeframe::DAY_1,
                        Arc::clone(&watchlist),
                        quote_book.clone(),
                        quote_coordinator.clone(),
                        store.clone(),
                    ),
                )))],
                next_id,
            )
        } else {
            let mut has_portfolio = false;
            let mut has_pine = false;
            let tabs = saved_tabs
                .into_iter()
                .filter_map(|saved| match saved {
                    PersistedTab::Chart(workspace) => Some(TabSlot::new(TabContent::Chart(
                        Box::new(ChartWorkspace::restored(
                            *workspace,
                            Arc::clone(&watchlist),
                            quote_book.clone(),
                            quote_coordinator.clone(),
                            store.clone(),
                            &creation.egui_ctx,
                        )),
                    ))),
                    PersistedTab::Special(PersistedSpecialTab {
                        id,
                        kind: PersistedSpecialTabKind::Portfolio,
                    }) if !has_portfolio => {
                        has_portfolio = true;
                        Some(TabSlot::new(TabContent::Portfolio(Box::new(
                            PortfolioTab::new(id, portfolio_quotes.clone()),
                        ))))
                    }
                    PersistedTab::Special(PersistedSpecialTab {
                        id,
                        kind: PersistedSpecialTabKind::Pine,
                    }) if !has_pine => {
                        has_pine = true;
                        Some(TabSlot::new(TabContent::Pine(Box::new(PineStudio::new(
                            id,
                            store.clone(),
                            editor_themes.clone(),
                        )))))
                    }
                    PersistedTab::Special(_) | PersistedTab::Unknown(_) => None,
                })
                .collect();
            (tabs, next_id)
        };

        let work_area = native_bridge::main_work_area().map(|[x, y, width, height]| {
            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))
        });
        // Where the user left the window, if that still fits these displays.
        let saved_window = lock(&store).setting::<SavedWindow>(saved_window::KEY);
        let first_window = saved_window
            .as_ref()
            .and_then(|saved| {
                Placement::from_saved(saved, &native_bridge::screen_layout(), work_area)
            })
            .unwrap_or_else(|| Placement::for_work_area(work_area));
        let tabs = TabState::restore(slots, next_id, first_window, tab_title_host, tab_link_host);
        if let Some(saved) = saved_window {
            tabs.windows().seed_saved(saved);
        }
        let sec_contact = lock(&store)
            .setting::<String>(crate::service::fundamentals::CONTACT_KEY)
            .unwrap_or_default();
        let fundamentals =
            crate::host::fundamentals::FundamentalsHost::start(&creation.egui_ctx, &sec_contact);
        if let Some(fundamentals) = &fundamentals {
            mcp.attach_fundamentals(fundamentals);
        }
        Self {
            tabs,
            store,
            watchlist,
            quote_book,
            quote_coordinator,
            card_env: PortfolioCardEnv::new(Arc::clone(&portfolio), portfolio_quotes.clone()),
            portfolio_quotes,
            portfolio,
            paper,
            broker_host,
            trading_hub,
            settings_host,
            snapshots,
            liquidations: crate::host::liquidation::LiquidationHost::default(),
            fundamentals,
            financials: Default::default(),
            taker_flow: crate::host::taker_flow::TakerFlowHost::new(
                crate::service::taker_flow::euro_rate(fx_rates),
            ),
            depth: crate::host::depth::DepthHost::default(),
            editor_themes,
            mcp,
            alerts,
            pine_host,
            _pine_worker: pine_worker,
            check_legacy_alerts: true,
            updates,
            setup,
            reopen_on_exit: false,
            sync,
            script_signature: 0,
            notifier,
            actions,
            session: SessionState::new(kept),
            graphics_prefs,
            ui_mode,
            phone_page: mobile::PhonePage::default(),
            sheet_rect: egui::Rect::NOTHING,
        }
    }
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

    /// Tells egui how much of the screen the system's own bars take, which is what
    /// `Context::content_rect` subtracts from: the phone layout draws inside that, so the status
    /// bar stays visible and tappable instead of being covered by the app's painting.
    ///
    /// Android reports the content rectangle of its window (`AndroidApp::content_rect`); every
    /// other platform leaves the insets empty, so the desktop's root viewport is unchanged.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        #[cfg(target_os = "android")]
        {
            // Read before this frame's widgets run: what was focused when the last frame ended. The
            // keyboard's text is compared against the same field only while it is being typed into.
            input::FOCUSED.store(
                ctx.memory(|memory| memory.focused().is_some()),
                std::sync::atomic::Ordering::Relaxed,
            );
            // The pass counter the inset cache is keyed by: one JNI round trip a pass, and none
            // while the bars keep their size.
            crate::safe_area::PASS.store(
                ctx.cumulative_pass_nr(),
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        let _ = ctx;
        if let Some(insets) = crate::safe_area::insets_cached() {
            raw_input.safe_area_insets = Some(insets);
        }
        // The text a paste or a keystroke brings in is not read here: it arrives through the IME's
        // own `TextInputState`, which the soft keyboard writes to and `input::typed_events` turns
        // into events. egui-winit's `Event::Paste` only ever comes from a Ctrl+V, and a phone has no
        // Ctrl — so there is no empty one to look for and fill in.
        //
        // A phone has no physical keys: what the soft keyboard composed is read from the shell and
        // pushed as the IME events egui's fields take. A desktop adds nothing here.
        raw_input.events.extend(input::typed_events());
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::ui::theme::sync(ctx);
        self.process_commands(ctx);
        crate::graphics::apply_surface(frame, self.graphics_prefs);
        // The two layouts ask for opposite windows: the desktop one per tab, the phone's none at
        // all (its page is the root viewport itself).
        if self.is_phone() {
            self.sync_phone_viewports(ctx);
        } else {
            self.sync_viewports(ctx);
            self.sync_settings_viewport(ctx);
            self.sync_alerts_viewport(ctx);
        }
        self.financials.sync_viewport(
            ctx,
            self.fundamentals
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
        self.tick_sync(ctx);
        self.tick_editor_themes();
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
        if self.is_phone() {
            // The root viewport is the app here, so the page is drawn in it rather than asked for
            // as a window of its own.
            self.ui_phone(ui);
            // The same one call the desktop path makes: the banner is drawn from inside it now, so
            // there is no second `show_banner` to make here.
            self.tick_alerts(&ctx);
            return;
        }
        self.sync_viewports(&ctx);
        self.sync_settings_viewport(&ctx);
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
