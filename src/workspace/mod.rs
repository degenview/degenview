use crate::clock::now_ms;
use crate::host::calendar::CalendarHost;
use crate::host::fundamentals::FundamentalsHost;
use crate::host::news::NewsHost;
use crate::host::paper::PaperHost;
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::model::IndicatorKey;
use crate::model::alert::PriceAlert;
use crate::model::chart::sync::SyncHub;
use crate::model::drawings::market::MarketDrawings;
use crate::model::drawings::synced::SyncedDrawing;
use crate::model::tab::link::LinkColor;
use crate::model::tab::title::{MAX_CUSTOM_TITLE_CHARS, TabChart};
use crate::model::watchlist::{EntryId, WatchlistInstrument};
use crate::model::{ChartSyncSettings, Drawing, DrawingCommand, LayoutSnapshot};
use crate::service::live::LiveFeed;
use crate::service::live::trades::TradeFeed;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::indicator_picker::PickerPlace;
use crate::store::watchlist::WatchlistStore;
use crate::ui::alert::editor;
use crate::ui::chart::indicator_host;
use crate::ui::chart::settings::overlay_popover::OverlaySettingsPopover;
use crate::ui::chart::settings::{self as chart_settings, ChartSettingsState};
use crate::ui::chart::symbol_picker::SymbolPicker;
use crate::ui::indicator_picker::IndicatorPicker;
use crate::ui::paper::chart_trading::PaperOverlayAction;
use crate::ui::pine::settings_popover::PineSettingsPopover;
use crate::ui::watchlist::sidebar::WatchlistSidebarState;
use crate::ui::workspace::interval_jump::IntervalJump;
use crate::ui::{self, CrosshairInfo, replay::bar, workspace::tool_sidebar};
use alerts::AlertUi;
use chart::context::ContextState;
use chart::snapshot::SnapshotState;
use chart::{Chart, displayed_candles};
use degenview_chart_core::grid::{ChartColumn, resolved as resolved_columns};
use degenview_market_core::lock::lock;
use degenview_market_core::{DataSource, InstrumentId, Listing, Timeframe};
use drawing::is_lockable;
use drawing::tools::DrawingTools;
use eframe::egui;
use empty_page::EmptyPageCache;
use layout::session::LayoutSession;
pub use pine::setup::AddOutcome;
use replay::ReplayState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use trade::TradeSide;
use undo::UndoHistory;
use watchlist::WatchlistPane;

mod alerts;
mod calendar;
mod chart;
mod drawing;
mod empty_page;
mod events;
mod go_to;
mod grid;
mod input;
mod layout;
mod market_flow;
mod news;
mod overlay;
mod pine;
mod replay;
mod tab_link;
#[cfg(test)]
mod test_support;
mod timeframe;
mod toolbar;
mod trade;
mod tradingview;
mod undo;
mod watchlist;

pub use chart::collection::{ChartSummary, ChartTypeError};
pub(crate) use chart::listing::StockListings;
pub use chart::snapshot::CaptureError;
pub use pine::{
    IndicatorError, IndicatorOutcome, PineChartTarget, PineInstanceView, RemoveOutcome,
};
// Named only by the MCP host's tests; it is the type of `PineInstanceView::run`.
#[cfg(test)]
pub use pine::PineRunView;

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceAction {
    OpenPortfolio,
    /// Open the Pine Studio tab.
    OpenPineScripts,
    /// Open the Pine Studio on the source of a Pine logs message.
    OpenPineSource(crate::model::pine::logs_view::SourceTarget),
    OpenAlerts,
    /// Show a stock's financials, in their window.
    /// Show a stock's financials, at `place` when the asker meant a particular page.
    OpenFinancials(
        InstrumentId,
        Option<crate::ui::fundamentals::financials::Place>,
    ),
    /// The price-alert sheet's Save: queue the alert for the runtime. `baseline` is the price
    /// the sheet last showed.
    SavePriceAlert {
        alert: Box<PriceAlert>,
        baseline: Option<f64>,
    },
    /// Save a Pine alert from an applied chart script.
    SavePineAlert(Box<crate::model::alert::pine::PineAlertSubscription>),
    /// An alert sheet's "Add in Settings".
    OpenWebhookSettings,
    /// Open Settings on the SEC EDGAR page (the watchlist's "Set up SEC EDGAR").
    OpenSecSettings,
    /// Open Settings on the Alpaca page (the symbol picker's "Get deeper stock history with Alpaca" notice).
    OpenAlpacaSettings,
    /// Open Settings on the Oanda page (the symbol picker's "Set up Oanda to search forex" notice).
    OpenOandaSettings,
    /// Open Settings on the Tiingo page (the symbol picker's "Set up Tiingo to search forex" notice).
    OpenTiingoSettings,
    /// Open Settings on the Bitpanda page.
    OpenBitpandaSettings,
    /// Open Settings on the Twelve Data page.
    OpenTwelveDataSettings,
    /// Open Settings on the Brokers page (the live trading panel).
    OpenBrokerSettings,
    /// Open Settings on the Snapshots page (the camera menu's "Configure Snapshots…").
    OpenSnapshotSettings,
    /// Pause or resume a price alert (its line on a chart).
    SetAlertState {
        id: crate::model::alert::AlertId,
        state: crate::model::alert::AlertState,
    },
    /// Delete a price alert (its line on a chart).
    DeleteAlert(crate::model::alert::AlertId),
    /// An alert's line was dragged to a new level: queue the alert as changed. `baseline` is the
    /// market's last price in the alert's currency, which arms it for the side it now watches.
    /// Unlike a save from the sheet it asks for nothing: the alert already exists.
    MoveAlert {
        alert: Box<PriceAlert>,
        baseline: Option<f64>,
    },
    OpenWatchlistInNewTab(WatchlistInstrument),
    /// An import added Pine scripts to the library, which iCloud Sync should look at.
    ScriptsImported,
}

/// What a saved workspace holds for one chart (defined in `model`; re-exported so the store and
/// importers can keep their `crate::workspace::PersistedChart` path).
pub use crate::model::PersistedChart;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PersistedWorkspace {
    pub id: u64,
    pub timeframe: Timeframe,
    pub watchlist_visible: bool,
    /// Tabs saved before this preference was persisted showed the detail card.
    #[serde(default = "WatchlistSidebarState::default_shows_detail")]
    pub watchlist_shows_detail: bool,
    /// The sidebar shows its list as a heatmap.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub watchlist_heatmap: bool,
    /// The list this tab's sidebar shows. Device-local; missing or deleted lists use Favorites.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watchlist_selected_list: Option<EntryId>,
    /// The tab shows its news panel.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub news_visible: bool,
    pub charts: Vec<PersistedChart>,
    pub columns: Vec<ChartColumn>,
    pub focused: Option<u64>,
    /// The id the tab's next chart or column gets. Saved because a removed chart's id is gone from
    /// `charts` but not from what refers to it. Rows from before this field have 0.
    #[serde(default)]
    pub next_id: u64,
    /// Which parts of horizontal navigation the charts share. Rows from before linked charts
    /// have none and open linked, the default.
    #[serde(default)]
    pub sync: ChartSyncSettings,
    /// The saved layout this tab has open, so a restart shows its name again instead of
    /// "Unnamed". Rows from before this field, and tabs on no layout, have none.
    #[serde(default)]
    pub active_view: Option<u64>,
    /// A title the user gave this tab, shown in place of the symbol and price. Device-local:
    /// the `tab` table never syncs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    /// The Tab Linking colour this tab is tagged with. Device-local like the title: the `tab`
    /// table never syncs. A colour this build does not know reads as not linked.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "LinkColor::lenient"
    )]
    pub link: Option<LinkColor>,
    /// What the tab last saved or opened, written only while it holds edits that are not saved,
    /// so a restart does not count them as saved. Device-local like the title.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "UnsavedBase::lenient"
    )]
    pub unsaved: Option<UnsavedBase>,
    /// What an unnamed tab shares "within the layout": there is no layout to hold it until the
    /// first save. Device-local like the title.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient_shared"
    )]
    pub shared: Vec<SyncedDrawing>,
    /// The user chose "New layout" on an empty tab, so the next asset opened here stays unnamed
    /// instead of reloading the last saved layout. Device-local.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_blank: bool,
}

/// A row this build cannot read costs that drawing, not the tab.
fn lenient_shared<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<SyncedDrawing>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value::<SyncedDrawing>(value).ok())
        .filter(SyncedDrawing::is_sound)
        .collect())
}

/// The saved state a tab's unsaved edits started from. Each part is absent when the tab has no
/// unsaved edit of that kind.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct UnsavedBase {
    /// The layout fingerprint as last saved or opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<LayoutSnapshot>,
    /// Each chart's drawings as last saved or opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawings: Option<BTreeMap<u64, MarketDrawings>>,
}

impl UnsavedBase {
    /// A base this build cannot read costs the unsaved mark, not the tab.
    fn lenient<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Self>, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(serde_json::from_value(value).ok())
    }
}

impl crate::store::Document for PersistedWorkspace {
    fn document_id(&self) -> String {
        self.id.to_string()
    }
}

pub struct ChartWorkspace {
    id: u64,
    /// The timeframe of every chart that has none of its own (all of them while the layout's
    /// timeframes are linked). [`ChartWorkspace::timeframe`] is the one the tab reports.
    shared_timeframe: Timeframe,
    charts: Vec<Chart>,
    columns: Vec<ChartColumn>,
    /// Which parts of horizontal navigation the charts share. Saved with the layout.
    sync: ChartSyncSettings,
    /// Carries one chart's navigation to the others of this workspace, and no further.
    sync_hub: SyncHub,
    focused: Option<u64>,
    next_id: u64,
    indicator_picker: IndicatorPicker,
    symbol_picker: SymbolPicker,
    /// The "Change interval" box a typed digit opens; `None` while closed.
    interval_jump: Option<IntervalJump>,
    /// How portfolio cards reach the app's portfolios; set by the window that draws this tab.
    card_env: Option<PortfolioCardEnv>,
    /// The live candle streams, by listing and the candle length streamed.
    live_feeds: HashMap<(Listing, Timeframe), LiveFeed>,
    /// The charts' hold on each source's shared trade socket (`service::live::trades`): the
    /// markets of the stock charts that follow its trades.
    trade_feeds: HashMap<DataSource, TradeFeed>,
    /// The candles of every overlay market on this workspace's charts, fetched once per market.
    overlay_hub: overlay::OverlayHub,
    settings_chart: Option<u64>,
    /// Settings pages that a chart's error card asked for, until the app is told.
    error_outbox: Vec<WorkspaceAction>,
    /// The Inputs and Style popover of an applied script, up beside its chip or settings row.
    script_popover: Option<PineSettingsPopover>,
    /// Scripts being set up by clicking their chart.
    script_setups: pine::setup::ScriptSetups,
    /// The indicator selected from its chip, and its chart.
    selected_indicator: Option<(u64, IndicatorKey)>,
    /// What lay over the charts when the last frame ended: what the user saw as they pressed.
    over_charts: grid::OverCharts,
    /// The settings of a compared market, up beside its row on the chart's overlay card.
    overlay_popover: Option<OverlaySettingsPopover>,
    /// The armed tool, the strip's options, the selection and the dialogs about drawings.
    tools: DrawingTools,
    /// The chart a header ✕ asked to remove, awaiting confirmation.
    removing_chart: Option<u64>,
    /// A grid preset that closes charts; waiting for the confirmation.
    applying_preset: Option<degenview_chart_core::grid::Preset>,
    settings_state: ChartSettingsState,
    crosshair: Option<CrosshairInfo>,
    /// Drawing, indicator, market and view edits as undoable steps.
    history: UndoHistory,
    /// The replay clock, its bar and its date sheet.
    replay: ReplayState,
    go_to: go_to::GoToState,
    watchlist: Arc<Mutex<WatchlistStore>>,
    quote_book: WatchlistQuoteBook,
    /// What the stock charts are listed as, for their headers.
    listings: chart::listing::StockListings,
    quote_coordinator: WatchlistQuoteCoordinator,
    /// The watchlist sidebar and what it asks of the tab.
    watchlist_pane: WatchlistPane,
    /// The market-flow panel: shown or not, its mode and filters. A tab starts without it.
    market_flow: market_flow::MarketFlowPane,
    /// Where stock charts read their corporate events; set by the window that draws this tab.
    fundamentals: Option<FundamentalsHost>,
    /// Where charts read economic releases; set by the window that draws this tab.
    calendar: Option<CalendarHost>,
    /// The economic calendar panel, while it is open.
    calendar_panel: Option<crate::ui::calendar::panel::PanelState>,
    /// The news feeds; set by the window that draws this tab.
    news: Option<NewsHost>,
    /// The news panel, while it is open. Saved with the tab.
    news_panel: Option<crate::ui::news::panel::PanelState>,
    /// The order sheet and the orders panel, and the venue they trade on.
    trade: TradeSide,
    /// The chart menu's state: the open menu, its messages, and the panels it toggles.
    context: ContextState,
    /// The snapshot being made, and what it waits for.
    snapshot: SnapshotState,
    /// The snapshot settings all windows share (set by the app).
    snapshots: Option<crate::host::snapshot::SnapshotHost>,
    /// Doji, the assistant: the toolbar's button shows and hides its window.
    doji: Option<std::sync::Arc<std::sync::Mutex<crate::host::doji::DojiHost>>>,
    /// The bell's count and the price-alert sheet.
    alerts: AlertUi,
    /// What the empty page reads from the database and Keychain, loaded once per visit.
    empty_page: EmptyPageCache,
    /// Saved-layout persistence + the tab's relation to the layout library.
    store: SharedStore,
    /// What the user typed as this tab's title; `None` shows the symbol, price and layout.
    custom_title: Option<String>,
    /// The Tab Linking group this tab is in, if any. Membership is the tab's own; the switches
    /// belong to the colour and live in `TabLinkHost`.
    link: Option<LinkColor>,
    link_state: tab_link::LinkState,
    /// The open layout, what was last saved of it, its prompts and its autosave.
    layout: LayoutSession,
    /// The drawings this tab shares between charts.
    shared: drawing::shared::SharedDrawings,
    /// The chart drag in progress over the grid: where it would land, and the new-column preview.
    grid_drag: ui::workspace::grid::drop::GridDrag,
    /// The edge of the grid being dragged, if any.
    grid_resize: Option<ui::workspace::grid::splitter::EdgeDrag>,
    /// Choosing what a content tool places: the picture that waits, the sheet, the worker.
    content: drawing::content::ContentFlow,
    /// The TradingView import, while its sheet is open.
    tradingview: Option<crate::host::tradingview::TradingViewImport>,
}

impl ChartWorkspace {
    #[allow(clippy::too_many_arguments)]
    pub fn new_for_watchlist(
        id: u64,
        item: &WatchlistInstrument,
        watchlist: Arc<Mutex<WatchlistStore>>,
        quote_book: WatchlistQuoteBook,
        quote_coordinator: WatchlistQuoteCoordinator,
        store: SharedStore,
        ctx: &egui::Context,
    ) -> Self {
        if let Some(card) = item.card {
            let mut workspace = Self::empty(
                id,
                Timeframe::DAY_1,
                watchlist,
                quote_book,
                quote_coordinator,
                store,
            );
            workspace.add_card(card);
            workspace.set_baseline();
            return workspace;
        }
        let mut workspace = Self::empty(
            id,
            Timeframe::DAY_1,
            watchlist,
            quote_book,
            quote_coordinator,
            store,
        );
        workspace.add_chart_from_instrument(item, ctx);
        workspace.set_baseline();
        workspace
    }

    /// A tab with no chart yet: it shows the empty page (search, favorites, recents, saved
    /// layouts) until one is added, the way a fresh Swift tab does.
    pub fn empty(
        id: u64,
        timeframe: Timeframe,
        watchlist: Arc<Mutex<WatchlistStore>>,
        quote_book: WatchlistQuoteBook,
        quote_coordinator: WatchlistQuoteCoordinator,
        store: SharedStore,
    ) -> Self {
        let mut workspace = Self::blank(
            id,
            timeframe,
            watchlist,
            quote_book,
            quote_coordinator,
            store,
        );
        workspace.set_baseline();
        workspace
    }

    fn blank(
        id: u64,
        timeframe: Timeframe,
        watchlist: Arc<Mutex<WatchlistStore>>,
        quote_book: WatchlistQuoteBook,
        quote_coordinator: WatchlistQuoteCoordinator,
        store: SharedStore,
    ) -> Self {
        Self {
            id,
            shared_timeframe: timeframe,
            charts: Vec::new(),
            columns: Vec::new(),
            sync: ChartSyncSettings::default(),
            sync_hub: SyncHub::default(),
            focused: None,
            next_id: 1,
            indicator_picker: IndicatorPicker::new(
                store.clone(),
                PickerPlace::Chart,
                egui::Id::unique(("indicator_picker", id)),
            ),
            symbol_picker: SymbolPicker::new(store.clone()),
            interval_jump: None,
            card_env: None,
            live_feeds: HashMap::new(),
            trade_feeds: HashMap::new(),
            overlay_hub: overlay::OverlayHub::new(),
            settings_chart: None,
            error_outbox: Vec::new(),
            script_popover: None,
            script_setups: Default::default(),
            selected_indicator: None,
            over_charts: Default::default(),
            overlay_popover: None,
            tools: DrawingTools::default(),
            removing_chart: None,
            applying_preset: None,
            settings_state: ChartSettingsState::default(),
            crosshair: None,
            history: UndoHistory::default(),
            replay: ReplayState::default(),
            go_to: Default::default(),
            watchlist,
            quote_book,
            listings: chart::listing::StockListings::default(),
            quote_coordinator,
            watchlist_pane: WatchlistPane::default(),
            market_flow: market_flow::MarketFlowPane::default(),
            fundamentals: None,
            calendar: None,
            calendar_panel: None,
            news: None,
            news_panel: None,
            trade: TradeSide::default(),
            context: ContextState::default(),
            snapshot: SnapshotState::default(),
            snapshots: None,
            doji: None,
            alerts: AlertUi::default(),
            empty_page: EmptyPageCache::default(),
            store,
            custom_title: None,
            link: None,
            link_state: Default::default(),
            layout: LayoutSession::default(),
            shared: Default::default(),
            grid_drag: ui::workspace::grid::drop::GridDrag::default(),
            grid_resize: None,
            content: drawing::content::ContentFlow::default(),
            tradingview: None,
        }
    }

    pub fn restored(
        saved: PersistedWorkspace,
        watchlist: Arc<Mutex<WatchlistStore>>,
        quote_book: WatchlistQuoteBook,
        quote_coordinator: WatchlistQuoteCoordinator,
        store: SharedStore,
        ctx: &egui::Context,
    ) -> Self {
        let PersistedWorkspace {
            id,
            timeframe,
            watchlist_visible,
            watchlist_shows_detail,
            watchlist_heatmap,
            watchlist_selected_list,
            news_visible,
            charts,
            columns,
            focused,
            next_id,
            sync,
            active_view,
            custom_title,
            link,
            unsaved,
            shared,
            start_blank,
        } = saved;

        // The layout may have been deleted (here or on another Mac) since the tab was saved.
        let active_view = active_view.and_then(|id| {
            store
                .lock()
                .ok()?
                .saved_views()
                .into_iter()
                .find(|view| view.id == id)
        });

        let mut workspace = Self::blank(
            id,
            timeframe,
            watchlist,
            quote_book,
            quote_coordinator,
            store,
        );
        workspace.watchlist_pane.set_visible(watchlist_visible);
        workspace.news_panel = news_visible.then(Default::default);
        workspace
            .watchlist_pane
            .set_shows_detail(watchlist_shows_detail);
        workspace
            .watchlist_pane
            .set_shows_heatmap(watchlist_heatmap);
        workspace
            .watchlist_pane
            .restore_selected_list(watchlist_selected_list);
        workspace.sync = sync;
        workspace.focused = focused;
        workspace.custom_title = custom_title.filter(|title| !title.trim().is_empty());
        workspace.link = link;
        if let Some(view) = active_view {
            workspace.layout.set_active_view(view.id, view.name);
        } else {
            workspace.layout.set_start_blank(start_blank);
        }
        workspace.charts = charts
            .into_iter()
            .map(|saved| Chart::restored(saved, timeframe, ctx))
            .collect();
        let chart_ids: Vec<u64> = workspace.charts.iter().map(|chart| chart.id).collect();
        // A row from before the counter was saved has only its charts to go by, and the script
        // alerts still bound to one that was removed.
        let alerted: Vec<u64> = lock(&workspace.store)
            .pine_subscriptions()
            .iter()
            .filter(|alert| alert.workspace_id == Some(id))
            .map(|alert| alert.chart_id)
            .collect();
        workspace.reserve_ids(next_id.checked_sub(1));
        workspace.reserve_ids(chart_ids.iter().copied().chain(alerted));
        workspace.columns = resolved_columns(Some(&columns), &chart_ids, &mut workspace.next_id);
        if workspace
            .focused
            .is_none_or(|id| !workspace.charts.iter().any(|c| c.id == id))
        {
            workspace.focused = workspace.charts.first().map(|chart| chart.id);
        }
        workspace.take_library_scripts();
        workspace.restore_baseline(unsaved);
        workspace.shared = drawing::shared::SharedDrawings::with_unsaved(shared);
        workspace.follow_shared_drawings();
        workspace
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn title(&self) -> String {
        let Some(chart) = self
            .resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
        else {
            // No chart yet: the layout's name, or "New tab" for a blank page. (The layout menu
            // still calls an unsaved layout "Unnamed", as Swift does.)
            return self
                .layout
                .active_view_name()
                .unwrap_or(crate::i18n::tr!("New tab"))
                .to_owned();
        };
        if chart.card.is_some() {
            // A card has no timeframe to name.
            return chart.display_title();
        }
        format!(
            "{} · {}",
            chart.display_title(),
            chart.timeframe_in(self.shared_timeframe).label()
        )
    }

    /// The focused chart's market, when it is one (a portfolio card has none). The strip's
    /// logo, price and change follow it, so a layout with several charts is represented by the
    /// one the user last clicked, or the first.
    pub fn focused_instrument(&self) -> Option<InstrumentId> {
        let chart = self.focused_market_chart()?;
        Some(InstrumentId::new(chart.source, &chart.symbol))
    }

    fn focused_market_chart(&self) -> Option<&Chart> {
        let id = self.resolved_focused_id()?;
        self.charts
            .iter()
            .find(|chart| chart.id == id && chart.is_market())
    }

    #[cfg(test)]
    pub fn custom_title(&self) -> Option<&str> {
        self.custom_title.as_deref()
    }

    /// The Tab Linking colour this tab is tagged with.
    pub fn link(&self) -> Option<LinkColor> {
        self.link
    }

    /// Tags the tab with a colour, or unlinks it. Only the tag changes: the chart, its symbol,
    /// timeframe and viewport are left exactly as they are, and the tab's tag is not part of any
    /// layout. Returns whether it changed.
    pub fn set_link(&mut self, link: Option<LinkColor>) -> bool {
        if self.link == link {
            return false;
        }
        self.link = link;
        if link.is_none() {
            // Unlinking stops what the tab would have announced, at once.
            self.link_state.outbox.take();
            self.link_state.probation = None;
        }
        true
    }

    /// Sets or clears the tab's own title (blank clears). Not part of the layout: it belongs
    /// to the tab and is saved with the session.
    pub fn set_custom_title(&mut self, title: Option<String>) {
        self.custom_title = title
            .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|title| !title.is_empty())
            .map(|title| title.chars().take(MAX_CUSTOM_TITLE_CHARS).collect());
    }

    /// What the strip needs to describe this tab: the focused chart's market and the layout.
    /// `None` for a blank tab or when a card has the focus.
    pub fn tab_chart(&self) -> Option<TabChart> {
        let chart = self.focused_market_chart()?;
        Some(TabChart {
            source: chart.source,
            symbol: chart.symbol.clone(),
            title: chart.display_title(),
            layout: self.layout.active_view_name().map(str::to_owned),
            custom_title: self.custom_title.clone(),
        })
    }

    // MARK: Saved layouts

    // MARK: Chart lifecycle

    // MARK: Search sheet

    // MARK: Watchlist navigation

    // MARK: Live feed

    // MARK: Drawings

    // MARK: Replay

    // MARK: Drag reorder

    // MARK: Panels

    // MARK: Grid

    /// Draws the workspace. The paper host is passed as its shared handle and locked only around
    /// the parts that edit it: the order sheet and the venue pill read it through the trading hub,
    /// which locks the same mutex, so a guard held across the whole frame would deadlock them.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        paper: &std::sync::Arc<std::sync::Mutex<PaperHost>>,
    ) -> Vec<WorkspaceAction> {
        let ctx = ui.ctx().clone();
        // Everything below the tab strip: the favorites bar may be moved over all of it.
        let window = ui.max_rect();
        self.note_press(&ctx);
        self.update_market_data(&ctx);
        {
            let mut host = lock(paper);
            self.sync_paper_quotes(&mut host);
            self.configure_paper_cards(&host);
        }
        self.configure_broker_cards();
        self.sync_extended_quotes();
        self.sync_market_states();
        self.sync_stock_listings(&ctx);
        // First: egui closes a popup on Escape as it draws and leaves the key to whatever draws
        // after, so a menu must have taken the key before the rail and the grid are drawn.
        self.reserve_escape_for_favorites_menu(&ctx);
        self.reserve_escape_for_tool_menus(&ctx);
        self.reserve_escape_for_interval_jump(&ctx);
        self.handle_keyboard(ui);
        self.handle_clipboard(ui);
        self.tick_content(&ctx);
        self.tick_replay();

        ctx.request_repaint_after(Duration::from_millis(250));

        let mut actions = egui::Panel::top("workspace_toolbar")
            .exact_size(ui::kit::bar::HEIGHT)
            .frame(egui::Frame::new().fill(ui::theme::chrome()))
            .show(ui, |ui| self.show_toolbar(ui, &ctx))
            .inner;

        if self.replay.is_bar_visible() {
            egui::Panel::top("replay_bar")
                .exact_size(bar::preferred_height(
                    self.replay.status(),
                    ui.available_width(),
                    false,
                ))
                .frame(
                    egui::Frame::new()
                        .fill(ui::theme::chrome())
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| self.show_replay_bar(ui));
        }

        let rail_actions = egui::Panel::left("tool_rail")
            .exact_size(tool_sidebar::WIDTH)
            .resizable(false)
            .frame(egui::Frame::new().fill(ui::theme::chrome()))
            .show(ui, |ui| self.show_tool_rail(ui))
            .inner;
        actions.extend(rail_actions);

        self.show_watchlist_panel(ui, &ctx);
        self.show_calendar_panel(ui);
        self.show_news_panel(ui);
        self.show_market_flow_panel(ui, &ctx);

        actions.extend(self.show_trade_panels(ui, paper));

        self.show_broker_dialogs(&ctx);
        self.sync_context_panels();
        if self.context.tree_chart.is_some() {
            egui::Panel::right(egui::Id::unique(("object_tree", self.id)))
                .resizable(true)
                .default_size(280.0)
                .min_size(220.0)
                .max_size(520.0)
                .frame(
                    egui::Frame::new()
                        .fill(ui::theme::chrome())
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| self.show_tree_panel(ui));
        }
        if self.context.stats_chart.is_some() {
            egui::Panel::right(egui::Id::unique(("session_stats", self.id)))
                .resizable(true)
                .default_size(340.0)
                .min_size(280.0)
                .max_size(560.0)
                .frame(
                    egui::Frame::new()
                        .fill(ui::theme::chrome())
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| self.show_stats_panel(ui));
        }
        if self.context.logs.chart.is_some() {
            egui::Panel::right(egui::Id::unique(("pine_logs", self.id)))
                .resizable(true)
                .default_size(320.0)
                .min_size(260.0)
                .max_size(640.0)
                .frame(
                    egui::Frame::new()
                        .fill(ui::theme::chrome())
                        .inner_margin(egui::Margin::ZERO),
                )
                .show(ui, |ui| self.show_logs_panel(ui));
        }
        self.show_script_dock(ui);
        if self.context.table_chart.is_some() {
            egui::Panel::bottom(egui::Id::unique(("chart_table", self.id)))
                .resizable(true)
                .default_size(260.0)
                .min_size(150.0)
                .frame(egui::Frame::new().fill(ui::kit::window()))
                .show(ui, |ui| self.show_table_panel(ui));
        }
        if self.context.report.chart.is_some() {
            // What is left once the table has its room: the charts above keep `CHARTS_MIN` (less
            // only when the panel's own minimum needs it), and the panel never takes more than
            // `REPORT_SHARE` of the tab.
            const REPORT_MIN_HEIGHT: f32 = 160.0;
            const CHARTS_MIN: f32 = 120.0;
            const REPORT_SHARE: f32 = 0.7;
            let left = ui.available_rect_before_wrap().height();
            let tallest = (left - CHARTS_MIN)
                .min(ui.max_rect().height() * REPORT_SHARE)
                .max(REPORT_MIN_HEIGHT);
            egui::Panel::bottom(egui::Id::unique(("strategy_report", self.id)))
                .resizable(true)
                .default_size(300.0)
                .min_size(REPORT_MIN_HEIGHT)
                .max_size(tallest)
                .frame(egui::Frame::new().fill(ui::theme::background()))
                .show(ui, |ui| self.show_report_panel(ui));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(ui::theme::background()))
            .show(ui, |ui| self.render_grid(ui, &mut lock(paper), window));
        if let Some(item) = self.watchlist_pane.take_new_tab_request() {
            actions.push(WorkspaceAction::OpenWatchlistInNewTab(item));
        }
        if std::mem::take(&mut self.snapshot.settings_requested) {
            actions.push(WorkspaceAction::OpenSnapshotSettings);
        }

        actions.extend(self.show_symbol_picker(&ctx));
        self.show_interval_jump(&ctx);
        self.show_tradingview_import(&ctx, &mut actions);
        if self.indicator_picker.is_open() {
            let target = self.indicator_target();
            match indicator_host::show(&mut self.indicator_picker, &ctx, target.as_ref()) {
                Some(indicator_host::Output::Apply { action, .. }) => {
                    if let Some(chart_id) = self.resolved_focused_id() {
                        self.apply_indicator_action(chart_id, &action);
                    }
                }
                Some(indicator_host::Output::OpenPineStudio) => {
                    actions.push(WorkspaceAction::OpenPineScripts);
                }
                None => {}
            }
        }
        // Before the sheet, so the popover takes an Esc the sheet would otherwise act on.
        self.show_script_popover(&ctx);
        self.show_overlay_popover(&ctx);
        self.show_drawing_properties(&ctx);
        self.show_template_save(&ctx);
        self.confirm_drawings_removal(&ctx);
        self.confirm_locked_removal(&ctx);
        if self.settings_chart.is_some() {
            actions.extend(self.show_settings_window(&ctx));
        }
        if let Some(chart_id) = self.removing_chart {
            self.confirm_chart_removal(&ctx, chart_id);
        }
        if let Some(preset) = self.applying_preset {
            self.confirm_preset(&ctx, preset);
        }
        self.show_setup_dialog(&ctx);
        actions.extend(self.show_alert_editor(&ctx));
        actions.extend(self.show_pine_alert_editor(&ctx));
        // Before the notices (in the context UI), so a result is drawn over the window.
        self.show_studio(&ctx);
        actions.extend(self.show_context_ui(&ctx, &mut lock(paper)));
        actions.extend(self.take_logs_actions());
        actions.append(&mut self.error_outbox);
        actions.extend(self.take_financials_requests());
        self.take_event_settings_requests();
        self.take_calendar_requests();
        self.take_news_requests();
        if self.watchlist_pane.take_sec_settings_request() {
            actions.push(WorkspaceAction::OpenSecSettings);
        }
        self.show_replay_date_sheet(&ctx);
        self.take_go_to_requests();
        self.show_go_to(&ctx);
        ui::kit::focus::note_typing(&ctx, self.typing_id());
        self.note_over_charts(&ctx);
        actions
    }
}

impl Drop for ChartWorkspace {
    fn drop(&mut self) {
        self.quote_coordinator.release(self.id);
        self.quote_coordinator.release(editor::quote_owner(self.id));
        self.quote_coordinator
            .release(crate::ui::chart::symbol_picker::quote_owner(self.id));
        self.quote_coordinator
            .release(trade::paper::paper_quote_owner(self.id));
        self.quote_coordinator
            .release(chart::extended::extended_quote_owner(self.id));
        self.quote_coordinator
            .release(chart::market_state::market_state_owner(self.id));
        // The rows of other windows stop reading this workspace's charts.
        self.quote_book
            .observe_charts(self.id, std::collections::HashMap::new(), 0);
    }
}

#[cfg(test)]
mod tree_scenarios;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::paper::PaperHost;
    use crate::model::{IndicatorConfig, SavedView};
    use crate::workspace::test_support::empty_workspace;

    #[test]
    fn closing_the_sidebar_stops_its_quote_demand_at_once() {
        let workspace = empty_workspace(1);
        let btc = degenview_market_core::InstrumentId::new(
            degenview_market_core::DataSource::Binance,
            "BTCUSDT",
        );
        workspace
            .quote_coordinator
            .set_sidebar_demand(workspace.id, vec![btc], true);
        assert!(workspace.quote_coordinator.has_subscriptions());
        workspace.suspend_watchlist_demand();
        assert!(!workspace.quote_coordinator.has_subscriptions());
    }

    /// One frame of the whole workspace (the rail and the grid, in the order the app draws them),
    /// returning where a screen reader is told each widget is.
    fn workspace_frame(
        ctx: &egui::Context,
        workspace: &mut ChartWorkspace,
        paper: &Arc<Mutex<PaperHost>>,
        time: &mut f64,
        events: Vec<egui::Event>,
    ) -> std::collections::HashMap<String, egui::Pos2> {
        *time += 0.016;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            time: Some(*time),
            events,
            focused: true,
            ..Default::default()
        };
        let mut output = ctx.run_ui(raw, |ui| {
            workspace.ui(ui, paper);
        });
        output.textures_delta.clear();
        let mut labels = std::collections::HashMap::new();
        if let Some(update) = &output.platform_output.accesskit_update {
            for (_, node) in &update.nodes {
                if let (Some(label), Some(bounds)) = (node.label(), node.bounds()) {
                    labels.insert(
                        label.to_owned(),
                        egui::pos2(
                            ((bounds.x0 + bounds.x1) / 2.0) as f32,
                            ((bounds.y0 + bounds.y1) / 2.0) as f32,
                        ),
                    );
                }
            }
        }
        labels
    }

    /// A workspace of one chart with prices, run whole, frame by frame.
    struct Floating {
        ctx: egui::Context,
        workspace: ChartWorkspace,
        paper: Arc<Mutex<PaperHost>>,
        chart: u64,
        time: f64,
    }

    impl Floating {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut workspace = empty_workspace(1);
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
            workspace.charts[0].candles = (0..40)
                .map(|index| {
                    crate::workspace::test_support::candle(
                        index * 86_400_000,
                        100.0 + (index % 7) as f64,
                    )
                })
                .collect();
            let store: SharedStore = Arc::new(Mutex::new(
                crate::store::Store::open_in_memory().expect("in-memory store"),
            ));
            let chart = workspace.charts[0].id;
            let mut floating = Self {
                ctx,
                workspace,
                paper: Arc::new(Mutex::new(PaperHost::load(store))),
                chart,
                time: 0.0,
            };
            floating.settle(Vec::new());
            floating
        }

        /// One frame with `events`, then enough quiet ones for what they opened to settle.
        /// Returns where each labelled widget then is.
        fn settle(
            &mut self,
            mut events: Vec<egui::Event>,
        ) -> std::collections::HashMap<String, egui::Pos2> {
            let mut labels = Default::default();
            for _ in 0..5 {
                labels = workspace_frame(
                    &self.ctx,
                    &mut self.workspace,
                    &self.paper,
                    &mut self.time,
                    std::mem::take(&mut events),
                );
            }
            labels
        }

        fn press(&mut self, pos: egui::Pos2) {
            self.settle(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.settle(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }

        fn escape(&mut self) {
            self.settle(vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }

        fn drawings(&self) -> usize {
            self.workspace.charts[0].drawings.len()
        }

        fn select_a_rectangle(&mut self) {
            let anchor = |day: i64, price| crate::model::Anchor {
                time_ms: day * 86_400_000,
                price,
            };
            let drawing = crate::model::Drawing::build(
                crate::model::Tool::Rectangle,
                7,
                &[anchor(18, 101.0), anchor(28, 103.0)],
                crate::model::Tool::Rectangle.default_style(),
            )
            .expect("rectangle");
            self.workspace.apply_drawing_commands(
                self.chart,
                vec![crate::model::DrawingCommand::Add(drawing)],
            );
            self.workspace.select_drawings(self.chart, vec![7]);
            self.settle(Vec::new());
        }

        fn rect(&self, id: egui::Id) -> egui::Rect {
            self.ctx
                .memory(|memory| memory.area_rect(id))
                .expect("it is on screen")
        }

        /// The toolbar's Delete, its last button.
        fn delete_button(&self) -> egui::Pos2 {
            let toolbar = self.rect(egui::Id::unique("drawing-toolbar"));
            egui::pos2(toolbar.right() - 19.0, toolbar.center().y)
        }

        /// Stars a tool and puts the favorites bar over `at`; returns the bar's layer id.
        fn put_favorites_bar_over(&mut self, at: egui::Pos2) -> egui::Id {
            use crate::model::drawings::favorites::{BarPrefs, Region};
            self.workspace
                .toggle_favorite(crate::model::Tool::Brush.into());
            let size = crate::ui::workspace::favorites_bar::bar_size(1);
            let window = Region {
                origin: [0.0, 0.0],
                size: [1200.0, 800.0],
            };
            let prefs = BarPrefs::default().moved_to(
                [at.x - size.x / 2.0, at.y - size.y / 2.0],
                window,
                size.into(),
            );
            lock(&self.workspace.store)
                .set_favorites_bar(prefs)
                .expect("saved");
            self.settle(Vec::new());
            let id = egui::Id::unique(("favorites-bar", self.workspace.id));
            assert!(self.rect(id).contains(at), "the bar is over the point");
            id
        }
    }

    #[test]
    fn a_pasted_posts_preview_question_is_above_its_toolbar() {
        let mut floating = Floating::new();
        floating.settle(vec![egui::Event::Paste(
            "https://x.com/degenview/status/1750000000000000000".to_owned(),
        )]);
        assert_eq!(floating.drawings(), 1, "the card is placed");
        assert!(
            floating.workspace.content.links.consent.is_some(),
            "and previews are asked about"
        );
        let delete = floating.delete_button();
        floating.press(delete);
        assert_eq!(floating.drawings(), 1, "the question takes the press");
        let cancel = floating.settle(Vec::new())[crate::i18n::tr!("Cancel")];
        floating.press(cancel);
        assert!(floating.workspace.content.links.consent.is_none());
        floating.press(delete);
        assert_eq!(floating.drawings(), 0, "with it answered, that is Delete");
    }

    #[test]
    fn escape_on_a_sheet_leaves_the_chart_under_it_alone() {
        let mut floating = Floating::new();
        floating.settle(vec![egui::Event::Paste(
            "https://x.com/degenview/status/1750000000000000000".to_owned(),
        )]);
        let selected = floating.workspace.tools.selection().cloned();
        let (chart, card) = selected
            .as_ref()
            .and_then(|(chart, ids)| ids.first().map(|id| (*chart, *id)))
            .expect("the pasted card is selected");

        // The question about previews, drawn before the chart.
        assert!(floating.workspace.content.links.consent.is_some());
        floating.escape();
        assert!(floating.workspace.content.links.consent.is_none());
        assert_eq!(floating.workspace.tools.selection(), selected.as_ref());

        // The sheet asking for another link.
        floating.workspace.link_requested(
            &floating.ctx.clone(),
            chart,
            card,
            crate::ui::LinkRequest::Replace,
        );
        floating.settle(Vec::new());
        assert!(floating.workspace.content.sheet_open());
        floating.escape();
        assert!(!floating.workspace.content.sheet_open());
        assert_eq!(floating.workspace.tools.selection(), selected.as_ref());

        // A dialog drawn after the chart.
        floating.workspace.removing_chart = Some(chart);
        floating.settle(Vec::new());
        floating.escape();
        assert!(floating.workspace.removing_chart.is_none());
        assert_eq!(floating.workspace.tools.selection(), selected.as_ref());

        floating.escape();
        assert_eq!(floating.workspace.tools.selection(), None);

        // Select portion is a mode of the chart as well.
        floating.workspace.begin_portion_selection();
        floating.workspace.removing_chart = Some(chart);
        floating.settle(Vec::new());
        floating.escape();
        assert!(floating.workspace.removing_chart.is_none());
        assert!(floating.workspace.is_selecting_portion());
        floating.escape();
        assert!(!floating.workspace.is_selecting_portion());
    }

    #[test]
    fn the_toolbar_stays_over_a_favorites_bar_that_appears_after_it() {
        let mut floating = Floating::new();
        floating.select_a_rectangle();
        let delete = floating.delete_button();
        floating.put_favorites_bar_over(delete);
        floating.press(delete);
        assert_eq!(floating.drawings(), 0);
    }

    #[test]
    fn drawing_properties_is_above_the_favorites_bar() {
        let mut floating = Floating::new();
        floating.select_a_rectangle();
        floating
            .workspace
            .open_drawing_properties(floating.chart, 7);
        floating.settle(Vec::new());
        let dialog = egui::Id::unique(("drawing-properties", 7_u64));
        let at = floating.rect(dialog).center();
        floating.put_favorites_bar_over(at);
        assert_eq!(
            floating.ctx.layer_id_at(at).map(|layer| layer.id),
            Some(dialog),
            "the pointer is the dialog's"
        );
    }

    #[test]
    fn escape_shuts_the_interval_box_and_leaves_the_armed_tool_in_hand() {
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        workspace.arm_tool(crate::model::Tool::TrendLine);
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![Event::Text("5".into())],
        );
        assert!(workspace.interval_jump.is_some(), "a digit opens the box");
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        assert!(ctx.text_edit_focused(), "the box has the keyboard");
        let key = |pressed| Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![key(true), key(false)],
        );
        assert!(workspace.interval_jump.is_none(), "Escape shuts the box");
        assert_eq!(
            workspace.tools.active_tool(),
            crate::model::Tool::TrendLine,
            "and only the box: the tool is still in hand"
        );
    }

    #[test]
    fn a_digit_typed_after_clicking_the_chart_opens_the_interval_box() {
        use egui::{Event, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let spot = egui::pos2(600.0, 450.0);
        let button = |pressed| Event::PointerButton {
            pos: spot,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(spot)],
            vec![button(true)],
            vec![button(false)],
        ] {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, events);
        }
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![Event::Text("5".into())],
        );
        assert!(
            workspace.interval_jump.is_some(),
            "a click on the chart leaves the keyboard to the shortcuts"
        );
    }

    #[test]
    fn letters_typed_on_the_chart_search_for_them_and_escape_keeps_the_tool() {
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        workspace.arm_tool(crate::model::Tool::TrendLine);
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        // A letter a frame, as fast as the search can be typed into.
        for letter in ["e", "t", "h", "5"] {
            let typed = vec![Event::Text(letter.into())];
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, typed);
        }
        assert!(workspace.symbol_picker.is_open());
        assert_eq!(workspace.symbol_picker.query(), "eth5");
        assert!(workspace.interval_jump.is_none());
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, vec![escape]);
        assert!(
            !workspace.symbol_picker.is_open(),
            "Escape shuts the search"
        );
        assert_eq!(
            workspace.tools.active_tool(),
            crate::model::Tool::TrendLine,
            "and only the search: the tool is still in hand"
        );
    }

    #[test]
    fn a_selected_table_cell_keeps_the_digits_typed_for_it() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        // What the drawing layer leaves each frame while a cell of a table is selected.
        crate::ui::mark_table_cell_selected(&ctx);
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![egui::Event::Text("5".into())],
        );
        assert!(workspace.interval_jump.is_none());
    }

    #[test]
    fn a_selected_table_cell_is_its_own_windows() {
        let ctx = egui::Context::default();
        let other = egui::ViewportId::from_hash_of("another window");
        let in_window = |viewport: egui::ViewportId, run: &mut dyn FnMut()| {
            let raw = egui::RawInput {
                viewport_id: viewport,
                viewports: std::iter::once((viewport, Default::default())).collect(),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |_| run());
            output.textures_delta.clear();
        };
        in_window(egui::ViewportId::ROOT, &mut || {
            crate::ui::mark_table_cell_selected(&ctx);
        });
        in_window(other, &mut || {
            assert!(!crate::ui::take_table_cell_selected(&ctx), "not its cell");
        });
        in_window(egui::ViewportId::ROOT, &mut || {
            assert!(crate::ui::table_cell_selected(&ctx), "still selected here");
        });
    }

    #[test]
    fn the_interval_box_goes_once_something_else_takes_the_keyboard() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        let digit = || vec![egui::Event::Text("5".into())];
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, digit());
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        assert!(workspace.interval_jump.is_some());
        workspace.open_symbol_picker();
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        assert!(
            workspace.interval_jump.is_none(),
            "the search has the keyboard, so no box is left under it"
        );
    }

    #[test]
    fn a_press_on_the_interval_box_leaves_its_field_the_keyboard() {
        use egui::{Event, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![Event::Text("5".into())],
        );
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let area = ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("interval-jump")))
            .expect("the box is up");
        // Its title, above the field.
        let title = area.center_top() + egui::vec2(0.0, 18.0);
        let button = |pressed| Event::PointerButton {
            pos: title,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(title)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
            Vec::new(),
        ] {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, events);
        }
        assert!(workspace.interval_jump.is_some());
        assert!(ctx.text_edit_focused(), "the field has the keyboard again");
    }

    #[test]
    fn a_digit_typed_over_a_chart_menu_opens_no_interval_box() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        let chart_id = workspace.charts[0].id;
        workspace.open_context_menu(
            chart_id,
            crate::ui::ContextRequest {
                at: egui::pos2(600.0, 400.0),
                time_ms: None,
                price: None,
                target: crate::model::chart::context::Target::Background,
                button: None,
            },
        );
        workspace_frame(
            &ctx,
            &mut workspace,
            &paper,
            &mut time,
            vec![egui::Event::Text("5".into())],
        );
        assert!(workspace.context_menu_open());
        assert!(workspace.interval_jump.is_none());
    }

    #[test]
    fn escape_shuts_an_open_tool_menu_before_it_puts_the_tool_down() {
        use egui::{Event, Key, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let mut time = 0.0;
        let mut labels = Default::default();
        workspace.arm_tool(crate::model::Tool::TrendLine);
        for _ in 0..4 {
            labels = workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let tile = labels[crate::model::Tool::TrendLine.label()];
        // The tile is lit, so the click opens its menu instead of arming.
        let button = |pressed| Event::PointerButton {
            pos: tile,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(tile)],
            vec![button(true)],
            vec![button(false)],
        ] {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, events);
        }
        for _ in 0..3 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        assert!(egui::Popup::is_any_open(&ctx), "the tile's menu is open");

        let escape = || {
            let key = |pressed| Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            vec![key(true), key(false)]
        };
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, escape());
        assert!(
            !egui::Popup::is_any_open(&ctx),
            "the first Escape shuts the menu"
        );
        assert_eq!(
            workspace.tools.active_tool(),
            crate::model::Tool::TrendLine,
            "and only the menu: the tool is still in hand"
        );
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, escape());
        assert_eq!(workspace.tools.active_tool(), crate::model::Tool::Cursor);
    }

    #[test]
    fn escape_for_a_popup_in_drawing_properties_leaves_the_chart_alone() {
        use egui::{Event, Key, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let chart = workspace.charts[0].id;
        let drawing = crate::workspace::test_support::rectangle(7, 0);
        workspace.apply_drawing_commands(chart, vec![crate::model::DrawingCommand::Add(drawing)]);
        workspace.select_drawings(chart, vec![7]);
        workspace.arm_tool(crate::model::Tool::TrendLine);
        workspace.open_drawing_properties(chart, 7);
        let mut time = 0.0;
        let mut labels = Default::default();
        for _ in 0..4 {
            labels = workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let swatch = labels[crate::i18n::tr!("Fill color")];
        let button = |pressed| Event::PointerButton {
            pos: swatch,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![Event::PointerMoved(swatch)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
            Vec::new(),
        ] {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, events);
        }
        assert!(egui::Popup::is_any_open(&ctx), "the picker is open");
        assert_eq!(workspace.tools.active_tool(), crate::model::Tool::TrendLine);
        let selected = workspace.tools.selection().cloned();

        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, vec![escape]);
        assert!(!egui::Popup::is_any_open(&ctx), "Esc shuts the picker");
        assert!(workspace.tools.properties_open(), "the dialog stays");
        assert_eq!(workspace.tools.active_tool(), crate::model::Tool::TrendLine);
        assert_eq!(workspace.tools.selection().cloned(), selected);
    }

    #[test]
    fn a_press_on_the_chart_closes_drawing_properties() {
        use egui::{Event, Modifiers, PointerButton};
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let chart = workspace.charts[0].id;
        let drawing = crate::workspace::test_support::rectangle(7, 0);
        workspace.apply_drawing_commands(chart, vec![crate::model::DrawingCommand::Add(drawing)]);
        workspace.select_drawings(chart, vec![7]);
        workspace.open_drawing_properties(chart, 7);
        let mut time = 0.0;
        for _ in 0..4 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let pos = egui::pos2(120.0, 300.0);
        for pressed in [true, false] {
            let events = vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ];
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, events);
        }
        assert!(!workspace.tools.properties_open());
    }

    #[test]
    fn escape_closes_the_question_about_locked_drawings_and_keeps_the_selection() {
        use egui::{Event, Key, Modifiers};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(1);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let paper = Arc::new(Mutex::new(PaperHost::load(store)));
        let chart = workspace.charts[0].id;
        let mut locked = crate::workspace::test_support::rectangle(7, 0);
        locked.set_locked(true);
        let other = crate::workspace::test_support::rectangle(8, 100);
        workspace.apply_drawing_commands(
            chart,
            vec![
                crate::model::DrawingCommand::Add(locked),
                crate::model::DrawingCommand::Add(other),
            ],
        );
        workspace.select_drawings(chart, vec![7, 8]);
        workspace.remove_drawings(chart, vec![7, 8]);
        assert!(workspace.tools.has_dialog(), "it asks");
        let mut time = 0.0;
        for _ in 0..4 {
            workspace_frame(&ctx, &mut workspace, &paper, &mut time, Vec::new());
        }
        let escape = Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        workspace_frame(&ctx, &mut workspace, &paper, &mut time, vec![escape]);
        assert!(!workspace.tools.has_dialog(), "Esc shuts the question");
        assert_eq!(workspace.tools.selected_on(chart), [7, 8]);
        assert_eq!(workspace.charts[0].drawings.len(), 2, "nothing went");
    }

    #[test]
    fn watchlist_tab_is_titled_by_the_row_not_the_opaque_symbol() {
        let ctx = egui::Context::default();
        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let book = WatchlistQuoteBook::default();
        let mut item = WatchlistInstrument::new(
            InstrumentId::new(
                DataSource::Polymarket,
                "71321045679252212594626385532706912750",
            ),
            "Will it rain tomorrow?",
            "Yes",
        );
        item.display_name = Some("Will it rain tomorrow?".to_owned());
        let workspace = ChartWorkspace::new_for_watchlist(
            3,
            &item,
            Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
            book.clone(),
            WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
            store,
            &ctx,
        );
        assert!(workspace.title().starts_with("Will it rain tomorrow?"));
        assert!(!workspace.is_dirty());
    }

    #[test]
    fn a_new_tab_has_no_chart_and_is_clean() {
        let workspace = empty_workspace(3);
        assert!(workspace.charts.is_empty());
        assert!(workspace.columns.is_empty());
        assert_eq!(workspace.focused, None);
        assert!(!workspace.is_dirty(), "an empty tab has nothing to save");
        assert_eq!(workspace.title(), "New tab");
    }

    #[test]
    fn an_empty_tab_survives_a_restart_empty() {
        let workspace = empty_workspace(4);
        let encoded = serde_json::to_string(&workspace.persisted()).expect("serialize");
        let decoded: PersistedWorkspace = serde_json::from_str(&encoded).expect("deserialize");
        assert!(decoded.charts.is_empty());
        let restored = ChartWorkspace::restored(
            decoded,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &egui::Context::default(),
        );
        assert_eq!(restored.id(), 4);
        assert!(restored.charts.is_empty());
        assert_eq!(restored.focused, None);
    }

    #[test]
    fn persisted_workspace_round_trips() {
        let saved = PersistedWorkspace {
            id: 7,
            timeframe: Timeframe::HOUR_1,
            watchlist_visible: false,
            news_visible: false,
            watchlist_shows_detail: false,
            watchlist_heatmap: false,
            watchlist_selected_list: Some(123),
            charts: vec![
                PersistedChart {
                    session: Default::default(),
                    timeframe: None,
                    id: 1,
                    symbol: "BTCUSDT".into(),
                    source: DataSource::Binance,
                    log_scale: false,
                    scale_mode: None,
                    scale_inverted: false,
                    y_zoom: 1.0,
                    indicators: IndicatorConfig::default(),
                    appearance: crate::model::ChartAppearance::default(),
                    drawings: Default::default(),
                    pine_instances: Vec::new(),
                    candle_count: 0,
                    viewport: Default::default(),
                    title: None,
                    pm_series: Vec::new(),
                    image_url: None,
                    card: None,
                    overlays: Default::default(),
                    legend_collapsed: false,
                },
                PersistedChart {
                    session: Default::default(),
                    timeframe: None,
                    id: 2,
                    symbol: "ETHUSDT".into(),
                    source: DataSource::Coinbase,
                    log_scale: true,
                    scale_mode: None,
                    scale_inverted: false,
                    y_zoom: 1.5,
                    indicators: IndicatorConfig {
                        show_rsi: true,
                        ..IndicatorConfig::default()
                    },
                    appearance: crate::model::ChartAppearance {
                        bullish: Some([12, 34, 56]),
                        bearish: Some([210, 87, 65]),
                        axis_decimals: Some(3),
                        axis_small_prices: crate::model::SmallPrices::Decimals,
                        style: crate::model::ChartStyle {
                            chart_type: crate::model::ChartType::Renko,
                            ..crate::model::ChartStyle::default()
                        },
                        canvas: crate::model::ChartCanvas {
                            margins: crate::model::chart::canvas::ChartMargins {
                                top: 20,
                                bottom: 15,
                                right: 7,
                            },
                            ..crate::model::ChartCanvas::default()
                        },
                    },
                    drawings: Default::default(),
                    pine_instances: vec![crate::model::pine::instance::PineInstance::new(
                        1,
                        Some("s".into()),
                        "RSI",
                        "plot(close)",
                    )],
                    candle_count: 0,
                    viewport: Default::default(),
                    title: None,
                    pm_series: Vec::new(),
                    image_url: None,
                    card: None,
                    overlays: Default::default(),
                    legend_collapsed: false,
                },
            ],
            columns: vec![ChartColumn::new(10, vec![1]), ChartColumn::new(11, vec![2])],
            focused: Some(2),
            next_id: 5,
            sync: ChartSyncSettings {
                timeframe: true,
                relinked: false,
                horizontal_position: true,
                horizontal_zoom: false,
                symbol: false,
            },
            active_view: Some(42),
            custom_title: Some("Earnings".into()),
            link: Some(LinkColor::Orange),
            unsaved: None,
            shared: Vec::new(),
            start_blank: false,
        };
        let encoded = serde_json::to_string(&saved).expect("serialize workspace");
        let decoded: PersistedWorkspace =
            serde_json::from_str(&encoded).expect("deserialize workspace");
        assert_eq!(decoded, saved);

        // A row from before custom titles has none and decodes; no title writes no key.
        let mut json: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        json.as_object_mut().unwrap().remove("custom_title");
        let old: PersistedWorkspace = serde_json::from_value(json).expect("old row decodes");
        assert_eq!(old.custom_title, None);
        assert!(
            !serde_json::to_string(&old)
                .unwrap()
                .contains("custom_title")
        );
    }

    #[test]
    fn a_tab_link_survives_a_save_and_old_or_unreadable_values_mean_not_linked() {
        let mut workspace = empty_workspace(8);
        assert_eq!(workspace.persisted().link, None);
        assert!(workspace.set_link(Some(LinkColor::Violet)));
        assert!(!workspace.set_link(Some(LinkColor::Violet)), "no change");
        let saved = workspace.persisted();
        assert_eq!(saved.link, Some(LinkColor::Violet));
        let mut json = serde_json::to_value(&saved).unwrap();
        assert_eq!(json["link"], "violet");
        let decoded: PersistedWorkspace = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(decoded.link, Some(LinkColor::Violet));

        // A row from before Tab Linking has no key, and an unlinked tab writes none.
        json.as_object_mut().unwrap().remove("link");
        let old: PersistedWorkspace = serde_json::from_value(json.clone()).expect("old row");
        assert_eq!(old.link, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("\"link\""));

        // A colour from a newer build, a wrong type or a null must not make the row undecodable:
        // a tab table with a bad row is never overwritten.
        for bad in [
            serde_json::json!("magenta"),
            serde_json::json!(7),
            serde_json::json!({"x": 1}),
            serde_json::Value::Null,
        ] {
            json["link"] = bad;
            let row: PersistedWorkspace = serde_json::from_value(json.clone()).expect("decodes");
            assert_eq!(row.link, None);
        }
    }

    #[test]
    fn the_tab_describes_its_focused_market_and_layout() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        assert_eq!(workspace.tab_chart(), None, "a blank tab has no market");
        assert_eq!(workspace.focused_instrument(), None);

        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let eth = InstrumentId::new(DataSource::Binance, "ETHUSDT");
        workspace.add_chart_for(&btc, &ctx);
        workspace.add_chart_for(&eth, &ctx);
        let eth_id = workspace.charts[1].id;
        workspace.focused = Some(eth_id);
        assert_eq!(workspace.focused_instrument(), Some(eth.clone()));

        workspace.layout.set_active_view(1, "Layout 1".into());
        let chart = workspace.tab_chart().expect("market tab");
        assert_eq!(chart.layout.as_deref(), Some("Layout 1"));
        assert_eq!(chart.symbol, "ETHUSDT");
        assert_eq!(chart.source, DataSource::Binance);

        // A renamed layout shows at once; the symbol is not part of the layout's identity.
        workspace.layout.set_active_view(1, "Swing".into());
        workspace.focused = Some(workspace.charts[0].id);
        let chart = workspace.tab_chart().expect("market tab");
        assert_eq!(chart.layout.as_deref(), Some("Swing"));
        assert_eq!(chart.symbol, "BTCUSDT");

        // A focus that points nowhere falls back to the first chart.
        workspace.focused = Some(9999);
        assert_eq!(workspace.focused_instrument(), Some(btc));
    }

    #[test]
    fn a_custom_title_is_tidied_saved_and_independent_of_the_symbol() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        workspace.set_custom_title(Some("  Swing   setups \n".into()));
        assert_eq!(workspace.custom_title(), Some("Swing setups"));
        assert_eq!(
            workspace.tab_chart().unwrap().custom_title.as_deref(),
            Some("Swing setups")
        );

        let restored = ChartWorkspace::restored(
            workspace.persisted(),
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &ctx,
        );
        assert_eq!(restored.custom_title(), Some("Swing setups"));

        // Another symbol in the same tab keeps the title.
        workspace.charts[0].symbol = "ETHUSDT".into();
        assert_eq!(workspace.custom_title(), Some("Swing setups"));

        workspace.set_custom_title(Some("   ".into()));
        assert_eq!(workspace.custom_title(), None);
        workspace.set_custom_title(Some("x".repeat(500)));
        assert_eq!(
            workspace.custom_title().map(|title| title.chars().count()),
            Some(MAX_CUSTOM_TITLE_CHARS)
        );
        workspace.set_custom_title(None);
        assert_eq!(workspace.custom_title(), None);
    }

    #[test]
    fn linked_charts_are_saved_with_the_layout_and_restored() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        for symbol in ["BTCUSDT", "ETHUSDT"] {
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx);
        }
        let both = ChartSyncSettings {
            timeframe: true,
            relinked: false,
            horizontal_position: true,
            horizontal_zoom: true,
            symbol: false,
        };
        assert_eq!(workspace.sync, both, "new tabs start linked both ways");
        workspace.mark_clean();
        workspace.set_sync(both, &egui::Context::default());
        assert!(!workspace.is_dirty(), "keeping the default is no change");
        workspace.set_sync(ChartSyncSettings::UNLINKED, &egui::Context::default());
        assert!(workspace.is_dirty(), "unlinking is a change to the layout");

        let decoded: PersistedWorkspace =
            serde_json::from_str(&serde_json::to_string(&workspace.persisted()).expect("encode"))
                .expect("decode");
        let restored = ChartWorkspace::restored(
            decoded,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &ctx,
        );
        assert_eq!(
            restored.sync,
            ChartSyncSettings::UNLINKED,
            "the choice to unlink survives a restart"
        );

        let one_off = ChartSyncSettings {
            timeframe: true,
            relinked: false,
            horizontal_zoom: false,
            ..both
        };
        workspace.set_sync(one_off, &egui::Context::default());
        assert_eq!(
            workspace.persisted().sync,
            one_off,
            "a change persists as well"
        );
    }

    #[test]
    fn a_restart_keeps_the_open_layout_and_its_name() {
        let ctx = egui::Context::default();
        let workspace = empty_workspace(8);
        let view: SavedView = serde_json::from_str(
            r#"{"id":77,"name":"Swing setups","timeframe":"Hour","created_at_ms":1000,"charts":[]}"#,
        )
        .expect("layout");
        workspace
            .store
            .lock()
            .expect("store")
            .replace_saved_views(&[view])
            .expect("save layout");

        let restore = |active_view: Option<u64>| {
            let mut saved = workspace.persisted();
            saved.active_view = active_view;
            ChartWorkspace::restored(
                saved,
                workspace.watchlist.clone(),
                workspace.quote_book.clone(),
                workspace.quote_coordinator.clone(),
                workspace.store.clone(),
                &ctx,
            )
        };

        let restored = restore(Some(77));
        assert_eq!(restored.layout.active_view_id(), Some(77));
        assert_eq!(restored.layout.active_view_name(), Some("Swing setups"));
        assert_eq!(restored.persisted().active_view, Some(77));

        let deleted = restore(Some(78));
        assert_eq!(
            deleted.layout.active_view_id(),
            None,
            "a deleted layout is not reopened"
        );
        assert_eq!(deleted.layout.active_view_name(), None);
        assert_eq!(restore(None).layout.active_view_id(), None);
    }

    #[test]
    fn a_stored_chart_opens_on_the_script_as_saved_since_and_is_no_edit() {
        use crate::model::pine::script::ScriptType;
        let ctx = egui::Context::default();
        let root = std::env::temp_dir().join(format!("degenview-reopen-{}", std::process::id()));
        let mut scripts = crate::store::scripts::ScriptStore::new(
            root.join("Scripts"),
            root.join("ScriptMetadata"),
        );
        let script = scripts
            .create("Reopened", ScriptType::Indicator, None, true)
            .expect("script");
        let mut workspace = empty_workspace(19);
        workspace.add_chart_with_symbol("BTCUSDT", DataSource::Binance, &ctx);
        workspace.charts[0].chart.add_pine_instance(
            Some(script.id.clone()),
            "Reopened",
            &script.source,
        );
        assert!(workspace.save_named("Nico".to_owned(), None));
        let layout = workspace.layout.active_view_id().expect("saved");
        let session = workspace.persisted();

        let newer = "//@version=6\nindicator(\"Reopened\")\nplot(open)\n";
        scripts.save(&script.id, newer).expect("save");
        let source = |workspace: &ChartWorkspace| {
            workspace.charts[0].chart.pine_instances()[0].source.clone()
        };

        let restored = ChartWorkspace::restored(
            session,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &ctx,
        );
        assert_eq!(&*source(&restored), newer);
        assert_eq!(restored.layout.active_view_id(), Some(layout));
        assert!(!restored.is_dirty());

        workspace.request_open_saved_view(layout, &ctx);
        assert_eq!(&*source(&workspace), newer);
        assert!(!workspace.is_dirty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_layout_row_from_before_linked_charts_opens_linked() {
        let json = r#"{"id":4,"timeframe":"Hour","watchlist_visible":true,"charts":[],"columns":[],"focused":null}"#;
        let saved: PersistedWorkspace = serde_json::from_str(json).expect("old row");
        assert!(saved.sync.horizontal_position && saved.sync.horizontal_zoom);
        let view: SavedView = serde_json::from_str(
            r#"{"id":1,"name":"BTC","timeframe":"Hour","created_at_ms":1000,"charts":[]}"#,
        )
        .expect("old layout");
        assert_eq!(view.sync, ChartSyncSettings::default());
        assert!(view.sync.is_linked());
    }

    #[test]
    fn toggling_a_link_never_moves_a_chart() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        for symbol in ["BTCUSDT", "ETHUSDT"] {
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx);
        }
        for chart in &mut workspace.charts {
            chart
                .chart
                .restore_viewport(crate::model::chart::viewport::SavedViewport {
                    right_offset: 12.0,
                    price_range: None,
                    margin_folded: false,
                });
        }
        let before = workspace.persisted().charts;
        workspace.set_sync(ChartSyncSettings::UNLINKED, &egui::Context::default());
        workspace.set_sync(
            ChartSyncSettings {
                timeframe: true,
                relinked: false,
                horizontal_position: true,
                horizontal_zoom: false,
                symbol: false,
            },
            &egui::Context::default(),
        );
        workspace.set_sync(ChartSyncSettings::default(), &egui::Context::default());
        let after = workspace.persisted().charts;
        for (before, after) in before.iter().zip(&after) {
            assert_eq!(before.viewport, after.viewport);
            assert_eq!(before.candle_count, after.candle_count);
        }
    }
}
