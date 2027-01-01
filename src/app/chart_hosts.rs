//! The app-wide hosts a chart tab reads and trades through, in any window.

use crate::host::calendar::CalendarHost;
use crate::host::depth::DepthHost;
use crate::host::fundamentals::FundamentalsHost;
use crate::host::liquidation::LiquidationHost;
use crate::host::news::NewsHost;
use crate::host::paper::PaperHost;
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::host::snapshot::SnapshotHost;
use crate::host::taker_flow::TakerFlowHost;
use crate::host::trading::TradingHub;
use crate::workspace::ChartWorkspace;
use std::sync::{Arc, Mutex};

/// Every window's charts share these. Cheap to clone: each is a handle.
#[derive(Clone)]
pub(super) struct ChartHosts {
    /// How portfolio cards on chart grids reach the portfolios.
    pub(super) card_env: PortfolioCardEnv,
    pub(super) paper: Arc<Mutex<PaperHost>>,
    /// The venues the user trades on (paper and each connected broker), shared with Settings: the
    /// one owner of a venue's lifecycle.
    pub(super) trading_hub: Arc<TradingHub>,
    /// What the user chose about chart snapshots, shared with Settings.
    pub(super) snapshots: SnapshotHost,
    /// The forced-liquidation feed every window's panel reads.
    pub(super) liquidations: LiquidationHost,
    /// The taker-flow feed every window's panel reads.
    pub(super) taker_flow: TakerFlowHost,
    /// The order-book feeds, one per market a panel is looking at.
    pub(super) depth: DepthHost,
    /// Corporate events for stock charts; absent without a cache folder.
    pub(super) fundamentals: Option<FundamentalsHost>,
    /// Economic releases.
    pub(super) calendar: CalendarHost,
    pub(super) news: NewsHost,
}

impl ChartHosts {
    /// Gives a tab these hosts. Cheap to call every frame: a tab keeps the first it was given.
    pub(super) fn attach(&self, workspace: &mut ChartWorkspace) {
        workspace.set_card_env(&self.card_env);
        workspace.set_trading_hub(&self.trading_hub);
        workspace.set_snapshots(&self.snapshots);
        workspace.set_market_flow(&self.liquidations, &self.taker_flow, &self.depth);
        workspace.set_fundamentals(self.fundamentals.as_ref());
        workspace.set_calendar(&self.calendar);
        workspace.set_news(&self.news);
    }
}
