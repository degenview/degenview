//! The hours of its day a stock chart shows: TradingView's Regular, Extended, 24 hours and
//! 23 hours. The choice is the chart's; what a market or timeframe cannot show of it is the
//! regular session, and the choice waits for one that can.

use super::super::*;
use degenview_market_core::VenueSymbol;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::session::SessionMode;

impl Chart {
    /// Takes up the hours the chart shows at `timeframe`, which a fetch for it asks for.
    pub(in crate::workspace) fn show_session_of(&mut self, timeframe: Timeframe) {
        self.shown_session = self
            .source
            .session_shown(&self.symbol, timeframe, self.session);
        self.chart.set_session(self.shown_session);
    }

    /// The hours the chart can be switched between at its timeframe: none from a day up.
    pub(in crate::workspace) fn sessions_offered(
        &self,
        shared: Timeframe,
    ) -> &'static [SessionMode] {
        if self.is_market() && self.timeframe_in(shared).is_intraday() {
            self.source.sessions(&self.symbol)
        } else {
            &[]
        }
    }

    /// Where the candles held are cut.
    pub(in crate::workspace) fn grid(&self) -> Grid {
        self.source.session_grid(&self.symbol, self.shown_session)
    }

    /// What a request for this chart's candles names.
    pub(in crate::workspace) fn venue_symbol(&self) -> VenueSymbol {
        VenueSymbol::new(self.source, &self.symbol).in_session(self.shown_session)
    }
}

impl ChartWorkspace {
    /// Switches the hours a chart shows and loads their candles: the one place the chart's session
    /// button and its menu end up. The bars are other bars, so the view, the rulers, the replay's
    /// position and the history paged in start again, as for a change of timeframe.
    pub(crate) fn set_session(
        &mut self,
        chart_id: u64,
        session: SessionMode,
        ctx: &egui::Context,
    ) {
        let shared = self.shared_timeframe;
        let Some(chart) = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && chart.is_market())
        else {
            return;
        };
        if chart.session == session {
            return;
        }
        chart.session = session;
        chart.last_paper_quote = None;
        chart.drop_rulers();
        let timeframe = chart.timeframe_in(shared);
        chart.reload(timeframe, ctx);
        self.replay.rebase_on_new_bars(Some(chart_id));
        self.forget_views(Some(chart_id));
        self.link_state.series_changed();
    }

    /// Applies the sessions picked on the charts since the last frame. The chart picked on is the
    /// focused one from then on, as after any click on it.
    pub(in crate::workspace) fn apply_session_requests(&mut self, ctx: &egui::Context) {
        let picks: Vec<(u64, SessionMode)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| Some((chart.id, chart.chart.take_session_request()?)))
            .collect();
        for (chart_id, session) in picks {
            self.set_session(chart_id, session, ctx);
            self.focused = Some(chart_id);
        }
    }
}
