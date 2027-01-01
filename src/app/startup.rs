//! Building the app: each step starts one part and hands back what the rest is built on. The order
//! in [`DegenViewApp::new`] matters; a step says so where it does.

use super::DegenViewApp;
use super::alert::AlertCoordinator;
use super::background;
use super::chart_hosts::ChartHosts;
use super::commands::ActionQueue;
use super::mcp::McpState;
use super::session::SavedTabs;
use super::tab_factory::TabFactory;
use super::tabs::TabState;
use crate::clock::now_ms;
use crate::graphics::prefs::GraphicsPrefs;
use crate::host::alert::AlertHost;
use crate::host::alert::pine_worker::PineWorker;
use crate::host::app_theme::AppThemeHost;
use crate::host::broker::BrokerHost;
use crate::host::editor_theme::EditorThemeHost;
use crate::host::fundamentals::FundamentalsHost;
use crate::host::paper::PaperHost;
use crate::host::pine::subscription::PineSubscriptionHost;
use crate::host::portfolio::PortfolioHost;
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::host::settings::SettingsHost;
use crate::host::settings::forms::SharedForms;
use crate::host::setup::SetupAssistant;
use crate::host::snapshot::SnapshotHost;
use crate::host::sync::SyncHost;
use crate::host::tab::link::TabLinkHost;
use crate::host::tab::title::TabTitleHost;
use crate::host::tab::window::Placement;
use crate::host::taker_flow::TakerFlowHost;
use crate::host::trading::TradingHub;
use crate::host::update::UpdateHost;
use crate::model::tab::saved_window::{self, SavedWindow};
use crate::native_bridge;
use crate::service::alert::macos_notifications;
use crate::service::annotation::asset_host;
use crate::service::cache;
use crate::service::editor_theme::fonts::{self, FontCatalog};
use crate::service::fx::FxRateService;
use crate::service::notify::Notify;
use crate::service::portfolio::quotes::PortfolioQuoteFeed;
use crate::service::watchlist_quotes::{
    QuoteAccess, WatchlistQuoteBook, WatchlistQuoteCoordinator,
};
use crate::store::SharedStore;
use crate::store::scripts::ScriptStore;
use crate::store::watchlist::WatchlistStore;
use crate::sync::transport::TransportFactory;
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

impl DegenViewApp {
    pub fn new(
        creation: &eframe::CreationContext<'_>,
        store: SharedStore,
        sync_factory: Option<Arc<dyn TransportFactory>>,
    ) -> Self {
        let ctx = &creation.egui_ctx;
        // The saved theme is worn before anything is drawn.
        let app_themes = wear_app_theme(ctx, &store);
        start_services(ctx, &store);
        install_platform(creation);

        let watchlist = Arc::new(Mutex::new(WatchlistStore::new(store.clone())));
        let quotes = Quotes::start(ctx);
        let portfolio = Arc::new(Mutex::new(PortfolioHost::load(store.clone())));
        let paper = Arc::new(Mutex::new(PaperHost::load(store.clone())));
        let (broker_host, trading_hub) = start_trading(ctx, &store, &paper);
        let snapshots = load_snapshots(ctx, &store);
        let tab_titles = TabTitleHost::load(store.clone());
        let tab_links = TabLinkHost::load(store.clone());
        let editor_themes = load_editor_themes(ctx, &store);
        let updates = UpdateHost::load(&store);
        let graphics_prefs = crate::host::settings::graphics::load(&lock(&store));
        let forms = SharedForms::default();
        let mut settings_host = SettingsHost::new(
            forms.clone(),
            snapshots.clone(),
            editor_themes.clone(),
            app_themes.clone(),
            tab_titles.clone(),
        );
        describe_graphics(creation, graphics_prefs, &mut settings_host);

        let mcp = {
            let asked = Notify::from(ctx);
            let access = crate::mcp::state::QuoteAccess {
                book: quotes.book.clone(),
                coordinator: quotes.coordinator.clone(),
            };
            McpState::load(store.clone(), Arc::new(move || asked.notify()), access)
        };
        let alert_host = AlertHost::load(&lock(&store), now_ms());
        let pine_host = Arc::new(Mutex::new(PineSubscriptionHost::load(&lock(&store))));
        let sync = start_sync(ctx, &store, sync_factory);
        let setup = SetupAssistant::new(store.clone(), forms, sync.clone(), ctx);
        let notifier = macos_notifications::default_notifier();
        let alerts = AlertCoordinator::new(
            alert_host,
            Arc::clone(&notifier),
            Arc::clone(&quotes.fx_rates),
            !lock(&pine_host).subscriptions().is_empty(),
        );
        let pine_worker =
            PineWorker::start(store.clone(), notifier.clone(), Some(pine_host.clone()));

        let tab_factory = TabFactory {
            store: store.clone(),
            watchlist: Arc::clone(&watchlist),
            quote_book: quotes.book.clone(),
            quote_coordinator: quotes.coordinator.clone(),
            portfolio_quotes: quotes.portfolio.clone(),
            editor_themes: editor_themes.clone(),
        };
        let (tabs, session) = restore_tabs(ctx, &store, &tab_factory, tab_titles, tab_links);
        let fundamentals = start_fundamentals(ctx, &store, &mcp);

        Self {
            tabs,
            tab_factory,
            store,
            watchlist,
            charts: ChartHosts {
                card_env: PortfolioCardEnv::new(Arc::clone(&portfolio), quotes.portfolio),
                paper,
                trading_hub,
                snapshots,
                liquidations: Default::default(),
                taker_flow: TakerFlowHost::new(crate::service::taker_flow::euro_rate(
                    quotes.fx_rates,
                )),
                depth: Default::default(),
                fundamentals,
                calendar: Default::default(),
                news: Default::default(),
            },
            quote_book: quotes.book,
            quote_coordinator: quotes.coordinator,
            portfolio,
            broker_host,
            settings_host: Arc::new(Mutex::new(settings_host)),
            financials: Default::default(),
            app_themes,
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
            actions: ActionQueue::default(),
            session,
            graphics_prefs,
        }
    }
}

fn wear_app_theme(ctx: &egui::Context, store: &SharedStore) -> AppThemeHost {
    let loaded = lock(store).load_app_themes();
    let mode = loaded.mode;
    let themes = AppThemeHost::new(loaded);
    crate::ui::theme::install(ctx, mode);
    themes.attach(ctx);
    crate::ui::kit::window_text::install(ctx);
    egui_extras::install_image_loaders(ctx);
    themes
}

/// The process-wide services that answer for the whole app, and the script library.
fn start_services(ctx: &egui::Context, store: &SharedStore) {
    asset_host::install(ctx, asset_host::AssetHost::new(store.clone()));
    cache::control::launch(ctx);
    {
        use crate::service::archive;
        archive::set_enabled(lock(store).setting(archive::SETTING_KEY).unwrap_or(false));
        archive::launch();
    }
    crate::service::ibkr::load(&lock(store));
    background::adopt_script_favorites(store);
    // Before the tabs are restored: their charts take the scripts as the library has them.
    if let Some(mut scripts) = ScriptStore::default_location() {
        let _ = scripts.all_scripts();
    }
}

fn install_platform(creation: &eframe::CreationContext<'_>) {
    native_bridge::install(&creation.egui_ctx);
    if crate::ui::window::chrome::rounded_corners()
        && let Some(render_state) = creation.wgpu_render_state.as_ref()
    {
        crate::ui::window::corners::install(render_state);
    }
}

/// The one quote feed of the app, and what is priced with it.
struct Quotes {
    book: WatchlistQuoteBook,
    coordinator: WatchlistQuoteCoordinator,
    fx_rates: Arc<FxRateService>,
    portfolio: PortfolioQuoteFeed,
}

impl Quotes {
    fn start(ctx: &egui::Context) -> Self {
        let book = WatchlistQuoteBook::default();
        let quoted = Notify::from(ctx);
        let coordinator =
            WatchlistQuoteCoordinator::new(book.clone(), Arc::new(move || quoted.notify()));
        crate::ui::chart::symbol_picker::install_quotes(
            ctx,
            QuoteAccess {
                book: book.clone(),
                coordinator: coordinator.clone(),
            },
        );
        let fx_rates = Arc::new(FxRateService::live(
            cache::disk::global().directory(cache::disk::Kind::Fx),
        ));
        let priced = Notify::from(ctx);
        let portfolio = PortfolioQuoteFeed::new(
            book.clone(),
            coordinator.clone(),
            fx_rates.clone(),
            Arc::new(move || priced.notify()),
        );
        Self {
            book,
            coordinator,
            fx_rates,
            portfolio,
        }
    }
}

/// Live trading: shared by every window, outside the paper lock. A broker with saved credentials
/// connects now (on its own thread), so an account is live when it is wanted.
fn start_trading(
    ctx: &egui::Context,
    store: &SharedStore,
    paper: &Arc<Mutex<PaperHost>>,
) -> (Arc<BrokerHost>, Arc<TradingHub>) {
    let brokers = BrokerHost::production(store.clone());
    brokers.attach(ctx);
    // The venues the user chose: connects every saved key and each chosen broker that needs none.
    let hub = TradingHub::new(brokers.clone(), paper.clone(), Some(store.clone()));
    hub.connect_enabled();
    (brokers, hub)
}

fn load_snapshots(ctx: &egui::Context, store: &SharedStore) -> SnapshotHost {
    let snapshots = SnapshotHost::load(store.clone());
    // The secure storage is asked off the window's thread; a window that showed "checking" is
    // drawn again when it answers.
    let checked = crate::host::settings::notify(ctx);
    snapshots
        .secrets()
        .set_on_ready(Arc::new(move || checked.notify()));
    snapshots
}

fn load_editor_themes(ctx: &egui::Context, store: &SharedStore) -> EditorThemeHost {
    let loaded = lock(store).load_editor_themes();
    let listed = crate::host::settings::notify(ctx);
    let catalog = FontCatalog::start(fonts::system_font_dirs(), move || listed.notify());
    let themes = EditorThemeHost::new(loaded, catalog);
    themes.attach(ctx);
    themes
}

/// Tells Settings ▸ Graphics what this launch draws with.
fn describe_graphics(
    creation: &eframe::CreationContext<'_>,
    prefs: GraphicsPrefs,
    settings: &mut SettingsHost,
) {
    let Some(state) = creation.wgpu_render_state.as_ref() else {
        return;
    };
    let info = state.adapter.get_info();
    let adapter = if info.name.is_empty() {
        format!("{:?}", info.device_type)
    } else {
        info.name.clone()
    };
    settings.set_graphics_info(adapter, format!("{:?}", info.backend), prefs.backend);
}

fn start_sync(
    ctx: &egui::Context,
    store: &SharedStore,
    factory: Option<Arc<dyn TransportFactory>>,
) -> SyncHost {
    let synced = crate::host::settings::notify(ctx);
    let backups = crate::paths::data_dir()
        .map(|dir| dir.join("SyncBackups"))
        .unwrap_or_else(|| std::env::temp_dir().join("DegenViewSyncBackups"));
    SyncHost::new(
        store.clone(),
        factory,
        ScriptStore::default_location(),
        backups,
        Arc::new(move || synced.notify()),
    )
}

/// The tabs of the last session, in the window the user left where that still fits these displays;
/// with none saved, one empty chart.
fn restore_tabs(
    ctx: &egui::Context,
    store: &SharedStore,
    factory: &TabFactory,
    titles: TabTitleHost,
    links: TabLinkHost,
) -> (TabState, super::session::SessionState) {
    let saved = SavedTabs::load(&lock(store));
    let (slots, next_id) = if saved.tabs.is_empty() {
        let (first_id, next_id) = saved.first_tab();
        (vec![factory.empty_chart(first_id)], next_id)
    } else {
        (factory.restore(saved.tabs, ctx), saved.next_id)
    };

    let work_area = native_bridge::main_work_area().map(|[x, y, width, height]| {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))
    });
    let saved_window = lock(store).setting::<SavedWindow>(saved_window::KEY);
    let first_window = saved_window
        .as_ref()
        .and_then(|saved| Placement::from_saved(saved, &native_bridge::screen_layout(), work_area))
        .unwrap_or_else(|| Placement::for_work_area(work_area));
    let tabs = TabState::restore(slots, next_id, first_window, titles, links);
    if let Some(saved) = saved_window {
        tabs.windows().seed_saved(saved);
    }
    (tabs, super::session::SessionState::new(saved.kept))
}

/// After the MCP server, which is given the company data too.
fn start_fundamentals(
    ctx: &egui::Context,
    store: &SharedStore,
    mcp: &McpState,
) -> Option<FundamentalsHost> {
    let contact = lock(store)
        .setting::<String>(crate::service::fundamentals::CONTACT_KEY)
        .unwrap_or_default();
    let fundamentals = FundamentalsHost::start(ctx, &contact)?;
    mcp.attach_fundamentals(&fundamentals);
    Some(fundamentals)
}
