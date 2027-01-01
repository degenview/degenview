//! Panning and zooming shared between the charts of the tab, and through Tab Linking with the
//! focused charts of other tabs.

use super::market::Bars;
use crate::model::chart::sync::ChartSyncSettings;
use crate::model::tab::link::LinkSignal;
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::displayed_candles;
use eframe::egui;

/// Who follows whom during this frame.
pub(super) struct Navigation {
    /// What the tab's charts share; `None` with nothing shared or no other chart to follow.
    charts: Option<ChartSyncSettings>,
    /// Tab Linking: the one chart that moves with the group and speaks for the tab, and what the
    /// group shares.
    group: Option<(u64, ChartSyncSettings)>,
}

impl Navigation {
    /// What the group shares with chart `chart_id`, if it is the one that follows it.
    fn group_of(&self, chart_id: u64) -> Option<ChartSyncSettings> {
        self.group
            .filter(|(follower, _)| *follower == chart_id)
            .map(|(_, shared)| shared)
    }
}

/// What came of it while the cards were drawn.
#[derive(Default)]
pub(super) struct Navigated {
    /// The user navigated a chart that others follow.
    moved: bool,
    /// The chart that follows the group had no bars to follow with.
    group_waits: bool,
}

impl ChartWorkspace {
    /// A change of what the group shares is dealt with when the next event arrives, not here: a
    /// tab that was hidden when the switches changed must still hear what was said while it was.
    pub(super) fn read_navigation(&self) -> Navigation {
        let linked = self.market_charts() > 1 && self.sync.is_linked();
        let group = self.link_view_settings();
        Navigation {
            charts: linked.then_some(self.sync),
            group: self
                .resolved_focused_id()
                .filter(|_| group.is_linked())
                .map(|focused| (focused, group)),
        }
    }

    /// Before a chart is drawn: moves it to where the others, then the group, went.
    pub(super) fn follow_navigation(
        &mut self,
        index: usize,
        bars: &Bars,
        navigation: &Navigation,
        navigated: &mut Navigated,
    ) {
        let chart = &mut self.charts[index];
        let candles = displayed_candles(&chart.candles, bars.cut_ms);
        let market = (chart.symbol.as_str(), chart.source);
        if let Some(shared) = navigation.charts {
            let hub = &mut self.sync_hub;
            chart
                .chart
                .follow_sync(hub, chart.id, shared, market, candles);
        }
        if let Some(shared) = navigation.group_of(chart.id) {
            if candles.is_empty() {
                navigated.group_waits = true;
            } else {
                // A follower's move is made before the frame's baseline, so it is never announced
                // back.
                let hub = &mut self.link_state.hub;
                chart
                    .chart
                    .follow_sync(hub, chart.id, shared, market, candles);
            }
        }
    }

    /// After a chart was drawn: tells the group, then the others, where the user took it.
    pub(super) fn publish_navigation(
        &mut self,
        index: usize,
        navigation: &Navigation,
        navigated: &mut Navigated,
    ) {
        let chart = &mut self.charts[index];
        if navigation.group_of(chart.id).is_some()
            && let Some(change) = chart.chart.link_change()
        {
            self.link_state.outbox.push(LinkSignal::View(change));
        }
        if let Some(shared) = navigation.charts {
            navigated.moved |= chart
                .chart
                .publish_sync(&mut self.sync_hub, chart.id, shared);
        }
    }

    pub(super) fn end_navigation(&mut self, ctx: &egui::Context, navigated: &Navigated) {
        self.sync_hub.end_frame();
        self.link_state.end_frame(navigated.group_waits);
        if navigated.moved {
            // Charts drawn before the one being navigated hear of it one frame later: ask for it
            // at once.
            ctx.request_repaint();
        }
    }
}
