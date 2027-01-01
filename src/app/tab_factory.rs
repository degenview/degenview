//! Makes tabs: each kind from the handles it is built on, for a new tab and for one restored.

use super::session::{PersistedSpecialTab, PersistedSpecialTabKind, PersistedTab};
use super::tabs::{TabContent, TabSlot};
use crate::host::editor_theme::EditorThemeHost;
use crate::model::watchlist::WatchlistInstrument;
use crate::pine_studio::PineStudio;
use crate::service::portfolio::quotes::PortfolioQuoteFeed;
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::watchlist::WatchlistStore;
use crate::ui::portfolio::tab::PortfolioTab;
use crate::workspace::{ChartWorkspace, PersistedWorkspace};
use degenview_market_core::Timeframe;
use eframe::egui;
use std::sync::{Arc, Mutex};

pub(super) struct TabFactory {
    pub(super) store: SharedStore,
    pub(super) watchlist: Arc<Mutex<WatchlistStore>>,
    pub(super) quote_book: WatchlistQuoteBook,
    pub(super) quote_coordinator: WatchlistQuoteCoordinator,
    pub(super) portfolio_quotes: PortfolioQuoteFeed,
    pub(super) editor_themes: EditorThemeHost,
}

impl TabFactory {
    /// A chart tab with no chart: it opens on the empty page, as a new Swift tab does.
    pub(super) fn empty_chart(&self, id: u64) -> TabSlot {
        chart(ChartWorkspace::empty(
            id,
            Timeframe::DAY_1,
            Arc::clone(&self.watchlist),
            self.quote_book.clone(),
            self.quote_coordinator.clone(),
            self.store.clone(),
        ))
    }

    /// A workspace on one market, for [`chart`] to put in a tab.
    pub(super) fn market_workspace(
        &self,
        id: u64,
        item: &WatchlistInstrument,
        ctx: &egui::Context,
    ) -> ChartWorkspace {
        ChartWorkspace::new_for_watchlist(
            id,
            item,
            Arc::clone(&self.watchlist),
            self.quote_book.clone(),
            self.quote_coordinator.clone(),
            self.store.clone(),
            ctx,
        )
    }

    fn restored_chart(&self, saved: PersistedWorkspace, ctx: &egui::Context) -> TabSlot {
        chart(ChartWorkspace::restored(
            saved,
            Arc::clone(&self.watchlist),
            self.quote_book.clone(),
            self.quote_coordinator.clone(),
            self.store.clone(),
            ctx,
        ))
    }

    pub(super) fn portfolio(&self, id: u64) -> TabSlot {
        TabSlot::new(TabContent::Portfolio(Box::new(PortfolioTab::new(
            id,
            self.portfolio_quotes.clone(),
        ))))
    }

    pub(super) fn pine(&self, id: u64) -> TabSlot {
        TabSlot::new(TabContent::Pine(Box::new(PineStudio::new(
            id,
            self.store.clone(),
            self.editor_themes.clone(),
        ))))
    }

    /// The saved tabs, in order. There is one Portfolio and one Pine Studio at most: a second row
    /// of either is left out.
    pub(super) fn restore(&self, saved: Vec<PersistedTab>, ctx: &egui::Context) -> Vec<TabSlot> {
        let mut has_portfolio = false;
        let mut has_pine = false;
        saved
            .into_iter()
            .filter_map(|saved| match saved {
                PersistedTab::Chart(workspace) => Some(self.restored_chart(*workspace, ctx)),
                PersistedTab::Special(PersistedSpecialTab {
                    id,
                    kind: PersistedSpecialTabKind::Portfolio,
                }) if !has_portfolio => {
                    has_portfolio = true;
                    Some(self.portfolio(id))
                }
                PersistedTab::Special(PersistedSpecialTab {
                    id,
                    kind: PersistedSpecialTabKind::Pine,
                }) if !has_pine => {
                    has_pine = true;
                    Some(self.pine(id))
                }
                PersistedTab::Special(_) | PersistedTab::Unknown(_) => None,
            })
            .collect()
    }
}

pub(super) fn chart(workspace: ChartWorkspace) -> TabSlot {
    TabSlot::new(TabContent::Chart(Box::new(workspace)))
}
