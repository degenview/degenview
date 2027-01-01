//! The hours of its day a stock chart shows: TradingView's Regular, Extended, 24 hours and
//! 23 hours. The choice is the chart's; a market or timeframe that cannot show it shows the most
//! of it that it can, and the choice waits for one that has all of it.

use super::super::*;
use crate::model::timezone::ChartTimezone;
use crate::service::keychain::api_keys::alpaca_credentials;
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
            self.source.session_choices(&self.symbol)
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
    /// button and its menu end up. Hours the chart's provider lacks move it to Alpaca, or ask for
    /// Alpaca's key, which is what the returned action opens.
    pub(crate) fn set_session(
        &mut self,
        chart_id: u64,
        session: SessionMode,
        ctx: &egui::Context,
    ) -> Option<WorkspaceAction> {
        self.set_session_with(chart_id, session, ctx, || alpaca_credentials().is_some())
    }

    /// [`Self::set_session`], with whether Alpaca can be asked given by the caller: reading it
    /// goes to the Keychain.
    fn set_session_with(
        &mut self,
        chart_id: u64,
        session: SessionMode,
        ctx: &egui::Context,
        alpaca_ready: impl FnOnce() -> bool,
    ) -> Option<WorkspaceAction> {
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id && chart.is_market())?;
        let (source, symbol) = chart.source.session_market(&chart.symbol, session)?;
        if source != chart.source {
            if !alpaca_ready() {
                return Some(WorkspaceAction::OpenAlpacaSettings);
            }
            let mut item = self.favorite_item(chart);
            item.instrument = InstrumentId::new(source, &symbol);
            self.replace_market_showing(chart_id, &item, session, ctx);
            return None;
        }
        // The bars are other bars, so the view, the rulers, the replay's position and the history
        // paged in start again, as for a change of timeframe.
        let shared = self.shared_timeframe;
        let chart = self.charts.iter_mut().find(|chart| chart.id == chart_id)?;
        if chart.session == session {
            return None;
        }
        chart.session = session;
        chart.last_paper_quote = None;
        chart.drop_rulers();
        let timeframe = chart.timeframe_in(shared);
        chart.reload(timeframe, ctx);
        self.replay.rebase_on_new_bars(Some(chart_id));
        self.forget_views(Some(chart_id));
        self.link_state.series_changed();
        None
    }

    /// Applies the sessions picked on the charts since the last frame. The chart picked on is the
    /// focused one from then on, as after any click on it.
    pub(in crate::workspace) fn apply_session_requests(
        &mut self,
        ctx: &egui::Context,
    ) -> Vec<WorkspaceAction> {
        let picks: Vec<(u64, SessionMode)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| Some((chart.id, chart.chart.take_session_request()?)))
            .collect();
        let mut actions = Vec::new();
        for (chart_id, session) in picks {
            actions.extend(self.set_session(chart_id, session, ctx));
            self.focused = Some(chart_id);
        }
        actions
    }

    /// Applies the time zones picked from the bottom-row clock on the charts since the last
    /// frame. Changes take effect immediately and are persisted to the store.
    pub(in crate::workspace) fn apply_timezone_requests(&mut self) {
        let picks: Vec<(u64, ChartTimezone)> = self
            .charts
            .iter_mut()
            .filter_map(|chart| Some((chart.id, chart.chart.take_timezone_request()?)))
            .collect();
        for (_chart_id, tz) in picks {
            crate::model::timezone::set_active_timezone(tz);
            if let Ok(store) = self.store.lock() {
                let _ = store.set_chart_timezone(tz);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market_core::{DataSource, InstrumentId};

    fn rig(ctx: &egui::Context, source: DataSource, symbol: &str) -> (ChartWorkspace, u64) {
        let mut workspace = empty_workspace(1);
        let id = workspace
            .add_chart_for(&InstrumentId::new(source, symbol), ctx)
            .chart_id;
        workspace.reload_for_timeframe(Timeframe::HOUR_1, ctx);
        (workspace, id)
    }

    #[test]
    fn a_chosen_session_loads_its_own_bars_and_is_saved_with_the_chart() {
        let ctx = egui::Context::default();
        let (mut workspace, id) = rig(&ctx, DataSource::Yahoo, "AAPL");
        workspace.charts[0].candles = vec![candle(0, 1.0)];
        assert_eq!(workspace.charts[0].grid(), Grid::UsEquities);

        workspace.set_session(id, SessionMode::Extended, &ctx);

        let chart = &workspace.charts[0];
        assert!(chart.candles.is_empty(), "the regular bars are not these");
        assert_eq!(chart.grid(), Grid::UsExtended);
        assert_eq!(chart.chart.session(), SessionMode::Extended);
        assert_eq!(chart.persisted().session, SessionMode::Extended);
        let restored = Chart::restored(chart.persisted(), Timeframe::HOUR_1, &ctx);
        assert_eq!(restored.grid(), Grid::UsExtended);
    }

    #[test]
    fn a_daily_chart_shows_the_regular_session_and_keeps_the_choice() {
        let ctx = egui::Context::default();
        let (mut workspace, id) = rig(&ctx, DataSource::Yahoo, "AAPL");
        workspace.set_session(id, SessionMode::Extended, &ctx);

        workspace.pick_timeframe(Timeframe::DAY_1, &ctx);
        let shared = workspace.shared_timeframe;
        assert_eq!(workspace.charts[0].chart.session(), SessionMode::Regular);
        assert!(workspace.charts[0].sessions_offered(shared).is_empty());

        workspace.pick_timeframe(Timeframe::HOUR_1, &ctx);
        assert_eq!(workspace.charts[0].chart.session(), SessionMode::Extended);
    }

    #[test]
    fn a_market_without_other_hours_offers_none() {
        let ctx = egui::Context::default();
        let (mut workspace, id) = rig(&ctx, DataSource::Binance, "BTCUSDT");
        workspace.set_session(id, SessionMode::Extended, &ctx);
        let shared = workspace.shared_timeframe;
        assert!(workspace.charts[0].sessions_offered(shared).is_empty());
        assert_eq!(workspace.charts[0].grid(), Grid::Utc);
    }

    #[test]
    fn hours_the_provider_lacks_move_the_chart_to_alpaca_and_undo_puts_both_back() {
        let ctx = egui::Context::default();
        let (mut workspace, id) = rig(&ctx, DataSource::Yahoo, "BRK-B");
        workspace.set_session(id, SessionMode::Extended, &ctx);
        let shared = workspace.shared_timeframe;
        assert_eq!(workspace.charts[0].sessions_offered(shared).len(), 4);

        let action = workspace.set_session_with(id, SessionMode::Hours24, &ctx, || true);

        assert!(action.is_none());
        let chart = &workspace.charts[0];
        assert_eq!(
            (chart.source, chart.symbol.as_str()),
            (DataSource::Alpaca, "BRK.B")
        );
        assert_eq!(chart.chart.session(), SessionMode::Hours24);

        workspace.undo(&ctx);
        let chart = &workspace.charts[0];
        assert_eq!(
            (chart.source, chart.symbol.as_str()),
            (DataSource::Yahoo, "BRK-B")
        );
        assert_eq!(chart.chart.session(), SessionMode::Extended);
    }

    #[test]
    fn without_an_alpaca_key_the_night_asks_for_one_and_leaves_the_chart() {
        let ctx = egui::Context::default();
        let (mut workspace, id) = rig(&ctx, DataSource::Yahoo, "AAPL");

        let action = workspace.set_session_with(id, SessionMode::Hours23, &ctx, || false);

        assert!(matches!(action, Some(WorkspaceAction::OpenAlpacaSettings)));
        let chart = &workspace.charts[0];
        assert_eq!(chart.source, DataSource::Yahoo);
        assert_eq!(chart.session, SessionMode::Regular);
    }
}
