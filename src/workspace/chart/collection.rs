//! The workspace's charts as a collection: adding, finding, replacing, removing and describing them.

use super::{Chart, displayed_candles};
use crate::host::portfolio::card::PortfolioCardEnv;
use crate::host::trading::TradingHub;
use crate::i18n::tr;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::pine::bundled;
use crate::model::portfolio::card::PortfolioCard;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{ChartType, Drawing, IndicatorConfig};
use crate::service::provider_message;
use crate::workspace::{ChartWorkspace, WorkspaceAction};
use degenview_chart_core::grid;
use degenview_market::venue::search::SearchResult;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, InstrumentId, Kline, Timeframe};
use eframe::egui;
use std::sync::Arc;

/// Why [`ChartWorkspace::set_chart_type_for_mcp`] refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartTypeError {
    NoSuchChart,
    /// The market cannot draw this type; says why.
    Unsupported(&'static str),
}

/// What a remote caller (the MCP server) may see of one chart: identity and state, never candles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChartSummary {
    pub id: u64,
    pub instrument: InstrumentId,
    /// This chart's own timeframe, which need not be the focused chart's.
    pub timeframe: Timeframe,
    pub display_symbol: String,
    /// What a person is told the chart is: `display_symbol`, or the title where the id says
    /// nothing.
    pub market_name: String,
    pub is_line_chart: bool,
    /// How the chart draws its bars (candles for a market that draws a line).
    pub chart_type: crate::model::ChartType,
    pub loading: bool,
    pub error: Option<String>,
    pub focused: bool,
    pub indicators: IndicatorConfig,
    /// `(instance id, script name)` of each applied Pine script.
    pub pine_instances: Vec<(u64, String)>,
    /// The ids of the bundled indicators drawn on the chart: applied, with their eye on.
    pub bundled_shown: Vec<&'static str>,
}

/// What the MCP candle and drawing tools read off one market chart. Borrowed from the workspace,
/// so nothing is cloned until a tool decides what it returns.
pub struct ChartData<'a> {
    pub instrument: InstrumentId,
    pub timeframe: Timeframe,
    pub chart_type: crate::model::ChartType,
    /// The hours of the day the candles cover.
    pub session: SessionMode,
    /// The market's own candles, cut at the replay position as the chart shows them.
    pub candles: &'a [Kline],
    /// The replay position, when replay hides the bars after it.
    pub replay_ms: Option<i64>,
    pub drawings: &'a [Drawing],
    /// The id the chart's next new drawing takes.
    pub next_drawing_id: u64,
}

/// The result of [`ChartWorkspace::add_chart_for`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddChartOutcome {
    pub chart_id: u64,
    /// False when the market was already charted here and that chart was reused.
    pub created: bool,
}

impl ChartWorkspace {
    /// How many charts show a market: the ones that can be linked (cards show no time axis).
    pub(in crate::workspace) fn market_charts(&self) -> usize {
        self.charts.iter().filter(|chart| chart.is_market()).count()
    }

    pub fn chart_count(&self) -> usize {
        self.charts.len()
    }

    /// Every chart's identity and state, in layout order (column by column). No market data.
    pub fn chart_summaries(&self) -> Vec<ChartSummary> {
        let focused = self.resolved_focused_id();
        let ordered = self
            .columns
            .iter()
            .flat_map(|column| column.chart_ids().iter())
            .filter_map(|id| self.charts.iter().find(|chart| chart.id == *id))
            .filter(|chart| chart.is_market());
        ordered
            .map(|chart| ChartSummary {
                id: chart.id,
                timeframe: chart.timeframe_in(self.shared_timeframe),
                instrument: InstrumentId::new(chart.source, &chart.symbol),
                display_symbol: chart.source.display_symbol(&chart.symbol),
                market_name: chart.market_name(),
                is_line_chart: chart.source.is_line_chart(),
                chart_type: chart.chart.effective_chart_type(chart.source),
                loading: chart.loading,
                error: chart.error.as_ref().map(provider_message::message),
                focused: focused == Some(chart.id),
                indicators: chart.indicators,
                pine_instances: chart
                    .chart
                    .pine_instances()
                    .iter()
                    .map(|instance| (instance.id, instance.name.clone()))
                    .collect(),
                bundled_shown: chart
                    .chart
                    .pine_instances()
                    .iter()
                    .filter(|instance| instance.visible)
                    .filter_map(|instance| {
                        let id = instance
                            .script_id
                            .as_deref()?
                            .strip_prefix(bundled::SCRIPT_ID_PREFIX)?;
                        bundled::find(id).map(|indicator| indicator.id)
                    })
                    .collect(),
            })
            .collect()
    }

    /// A market chart's candles and drawings, for the MCP tools. `None` for an unknown chart or a
    /// portfolio card.
    pub fn chart_data(&self, chart_id: u64) -> Option<ChartData<'_>> {
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id && chart.is_market())?;
        let replay_ms = self.replay.cut_for(chart, self.shared_timeframe);
        Some(ChartData {
            timeframe: chart.timeframe_in(self.shared_timeframe),
            instrument: InstrumentId::new(chart.source, &chart.symbol),
            chart_type: chart.chart.effective_chart_type(chart.source),
            session: chart.shown_session,
            candles: displayed_candles(&chart.candles, replay_ms),
            replay_ms,
            drawings: &chart.drawings,
            next_drawing_id: chart.drawings.next_id(),
        })
    }

    /// The bars a market chart of a constructed type draws, cut at the replay position like
    /// [`Self::chart_data`]'s candles; `None` for a chart that draws its candles, an unknown chart
    /// or a portfolio card. Indicators and scripts read these, not the candles.
    pub fn constructed_bars(&self, chart_id: u64) -> Option<Vec<Kline>> {
        let data = self.chart_data(chart_id)?;
        let chart = self.charts.iter().find(|chart| chart.id == chart_id)?;
        chart
            .chart
            .constructed_bars(data.candles, (&chart.symbol, chart.source))
    }

    /// Adds a chart for `instrument` through the same path as the Add Chart sheet: an existing
    /// chart of the same market is reused (and focused) instead of duplicated, an empty unnamed
    /// tab opens the market into the last-used saved layout (when one exists), otherwise a new
    /// chart is placed in the grid, focused, and starts fetching.
    pub fn add_chart_for(
        &mut self,
        instrument: &InstrumentId,
        ctx: &egui::Context,
    ) -> AddChartOutcome {
        if self.charts.is_empty()
            && self.layout.active_view_id().is_none()
            && let Some(outcome) = self.open_in_last_layout(instrument, ctx)
        {
            return outcome;
        }
        if let Some(existing) = self
            .charts
            .iter()
            .find(|chart| InstrumentId::new(chart.source, &chart.symbol).is_same_market(instrument))
        {
            let chart_id = existing.id;
            self.focus_chart(chart_id);
            return AddChartOutcome {
                chart_id,
                created: false,
            };
        }
        self.add_chart_with_symbol(&instrument.symbol, instrument.source, ctx);
        let chart_id = self.charts.last().map_or(0, |chart| chart.id);
        AddChartOutcome {
            chart_id,
            created: true,
        }
    }

    /// Adds a portfolio card to the grid, or focuses the one already showing the same kind for
    /// the same portfolio. Cards have no market, so nothing is fetched.
    pub fn add_card(&mut self, card: PortfolioCard) -> AddChartOutcome {
        if let Some(existing) = self
            .charts
            .iter()
            .find(|chart| chart.card.is_some_and(|shown| shown.same_card(&card)))
        {
            let chart_id = existing.id;
            self.focus_chart(chart_id);
            return AddChartOutcome {
                chart_id,
                created: false,
            };
        }
        let id = self.fresh_id();
        self.charts.push(Chart::portfolio_card(id, card));
        self.place_in_grid(id);
        self.focused = Some(id);
        AddChartOutcome {
            chart_id: id,
            created: true,
        }
    }

    /// Moves the counter past `used`. It only ever goes up: a script alert, or an automation
    /// client, goes on naming a chart that was removed, and must not find another one there.
    pub(in crate::workspace) fn reserve_ids(&mut self, used: impl IntoIterator<Item = u64>) {
        for id in used {
            self.next_id = self.next_id.max(id.saturating_add(1));
        }
    }

    pub(in crate::workspace) fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Sets a chart's price-scale mode: the one place the corner menu, the shortcuts and the
    /// price-axis menu all end up. A view, not data: nothing is refetched, rerun or redrawn
    /// beyond the next frame, and the horizontal position and the drawings stay as they are.
    pub(crate) fn set_scale_mode(&mut self, chart_id: u64, mode: PriceScaleMode) {
        if let Some(chart) = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && chart.is_market())
        {
            chart.scale_mode = mode;
        }
    }

    /// Sets whether a chart's price scale grows downward. Like the mode a view, and one that
    /// combines with every mode, so setting it never touches [`Chart::scale_mode`].
    pub(crate) fn set_scale_inverted(&mut self, chart_id: u64, inverted: bool) {
        if let Some(chart) = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && chart.is_market())
        {
            chart.scale_inverted = inverted;
        }
    }

    pub(in crate::workspace) fn resolved_focused_id(&self) -> Option<u64> {
        if let Some(id) = self.focused
            && self.charts.iter().any(|chart| chart.id == id)
        {
            return Some(id);
        }
        self.charts.first().map(|chart| chart.id)
    }

    /// A chart on `symbol` that starts fetching, in the look the user chose for new charts (see
    /// `default_chart_template`), or the app's own when none is chosen. Charts that are restored
    /// or duplicated keep their own look and do not come through here.
    pub(in crate::workspace) fn new_chart(
        &self,
        id: u64,
        symbol: impl Into<String>,
        source: DataSource,
        ctx: &egui::Context,
    ) -> Chart {
        // With unlinked timeframes a new chart starts on the one the user is looking at.
        let timeframe = self.timeframe();
        let mut chart = Chart::new(id, symbol, source, timeframe, ctx);
        chart.own_timeframe = (timeframe != self.shared_timeframe).then_some(timeframe);
        let chosen = degenview_market_core::lock::lock(&self.store).default_chart_template_cached();
        if let Some(look) = &chosen.look {
            let has_volume = chart.chart.has_volume(source);
            let scope =
                crate::model::chart::template::scope_for_new_chart(look, source, has_volume);
            chart.chart.apply_template(look, scope);
        }
        chart
    }

    pub(in crate::workspace) fn add_chart_with_symbol(
        &mut self,
        symbol: &str,
        source: DataSource,
        ctx: &egui::Context,
    ) {
        let id = self.fresh_id();
        let chart = self.new_chart(id, symbol, source, ctx);
        self.charts.push(chart);
        self.place_in_grid(id);
        self.focused = Some(id);
    }

    /// A second chart like `chart_id`, with its drawings, indicators, scripts and view, under an
    /// id of its own. Not yet in the grid. Alerts watch the chart they were made on, so a copy has
    /// none. `None` for what a tab holds one of ([`Chart::can_copy`]).
    pub(in crate::workspace) fn copy_chart(
        &mut self,
        chart_id: u64,
        ctx: &egui::Context,
    ) -> Option<u64> {
        let mut saved = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id && chart.can_copy())?
            .persisted();
        saved.id = self.fresh_id();
        saved.drawings.regroup();
        let id = saved.id;
        self.charts
            .push(Chart::restored(saved, self.shared_timeframe, ctx));
        Some(id)
    }

    /// Adds a copy of a chart to the grid and turns to it.
    pub(in crate::workspace) fn duplicate_chart(&mut self, chart_id: u64, ctx: &egui::Context) {
        if let Some(copy) = self.copy_chart(chart_id, ctx) {
            self.place_in_grid(copy);
            self.focused = Some(copy);
            self.follow_shared_drawings();
        }
    }

    pub(in crate::workspace) fn add_from_search(
        &mut self,
        result: &SearchResult,
        ctx: &egui::Context,
    ) {
        let was_empty = self.charts.is_empty();
        let instrument = InstrumentId::new(result.source, &result.full_symbol);
        let outcome = self.add_chart_for(&instrument, ctx);
        if result.source.is_opaque(&result.full_symbol)
            && !result.source.is_prediction_market()
            && let Some(chart) = self
                .charts
                .iter_mut()
                .find(|chart| chart.id == outcome.chart_id)
        {
            // The id is an address (DEXScreener) or a number (Hyperliquid's `@107`) and should
            // never become the card title. Keep the search result's BASE/QUOTE label alongside it.
            chart.chart.set_title(Some(result.symbol.clone()));
        }
        if result.source.is_prediction_market()
            && let Some(chart) = self
                .charts
                .iter_mut()
                .find(|chart| chart.id == outcome.chart_id)
        {
            chart.image_url = result
                .event
                .as_ref()
                .and_then(|event| event.image_url.clone());
        }
        if !outcome.created {
            return;
        }
        if result.source.is_prediction_market() {
            self.title_prediction(outcome.chart_id, result, ctx);
        }
        // Only carry metadata to sibling panes when this pick seeded a linked saved layout on an
        // empty tab; adding a chart to a populated workspace keeps the existing panes as they are.
        if was_empty && self.layout.active_view_id().is_some() && self.sync.symbol {
            self.follow_symbol(outcome.chart_id, ctx);
        }
    }

    /// Gives the chart for a prediction-market pick its event title and, when several choices
    /// were ticked, their lines; the choices need a second fetch.
    pub(in crate::workspace) fn title_prediction(
        &mut self,
        chart_id: u64,
        result: &SearchResult,
        ctx: &egui::Context,
    ) {
        let shared = self.shared_timeframe;
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        let (title, series) = match &result.event {
            Some(event) if !event.title.is_empty() => (event.title.clone(), event.series.clone()),
            Some(event) => (result.symbol.clone(), event.series.clone()),
            None => (result.symbol.clone(), Vec::new()),
        };
        chart.set_prediction(title, series);
        chart.fetch(chart.timeframe_in(shared), ctx);
    }

    /// The macOS-style alert behind a header ✕.
    pub(in crate::workspace) fn confirm_chart_removal(
        &mut self,
        ctx: &egui::Context,
        chart_id: u64,
    ) {
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            self.removing_chart = None;
            return;
        };
        let title = tr!("Remove {chart}?", chart = chart.display_title());
        let result = crate::ui::kit::confirm(
            ctx,
            egui::Id::unique("remove-chart"),
            &crate::ui::kit::Confirm {
                icon: crate::ui::icons::Icon::Trash,
                title: &title,
                message: tr!(
                    "The chart leaves this tab. You can add it again from the symbol search."
                ),
                destructive: tr!("Remove"),
            },
        );
        if result == Some(crate::ui::kit::ConfirmOutcome::Confirmed) {
            self.remove_chart(chart_id);
        }
        if result.is_some() {
            self.removing_chart = None;
        }
    }

    /// Switches a market chart's type, as the chart's type menu does. `Ok(false)` when it already
    /// drew that type; the reason is given when the market cannot draw it.
    pub fn set_chart_type_for_mcp(
        &mut self,
        chart_id: u64,
        chart_type: ChartType,
    ) -> Result<bool, ChartTypeError> {
        let chart = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id && chart.is_market())
            .ok_or(ChartTypeError::NoSuchChart)?;
        let has_volume = chart.chart.has_volume(chart.source);
        if let Some(reason) = chart_type.unsupported_reason(chart.source, has_volume) {
            return Err(ChartTypeError::Unsupported(reason));
        }
        if chart.chart.effective_chart_type(chart.source) == chart_type {
            return Ok(false);
        }
        chart.chart.set_chart_type(chart_type);
        Ok(true)
    }

    /// The market chart a command that names none means: the focused one. `None` when that is a
    /// portfolio card, or the tab has no chart.
    pub fn focused_market_chart_id(&self) -> Option<u64> {
        self.focused_market_chart().map(|chart| chart.id)
    }

    /// Puts `item` on a market chart, as picking it in the symbol search does: one undo step,
    /// linked charts and tabs follow. `Ok`'s flag is false when nothing changed; `None` for an
    /// unknown chart or a portfolio card.
    pub fn set_symbol_for_mcp(
        &mut self,
        chart_id: u64,
        item: &WatchlistInstrument,
        ctx: &egui::Context,
    ) -> Option<bool> {
        if !self
            .charts
            .iter()
            .any(|chart| chart.id == chart_id && chart.is_market())
        {
            return None;
        }
        let changed = self.replace_chart_market(chart_id, item, None, ctx);
        if changed {
            self.announce_market(item);
        }
        Some(changed)
    }

    /// Removes a market chart (and with it its drawings) as the chart's Remove button does once
    /// confirmed. `false` for an unknown chart or a portfolio card.
    pub fn remove_market_chart(&mut self, chart_id: u64) -> bool {
        if !self
            .charts
            .iter()
            .any(|chart| chart.id == chart_id && chart.is_market())
        {
            return false;
        }
        self.remove_chart(chart_id);
        true
    }

    pub(in crate::workspace) fn remove_chart(&mut self, chart_id: u64) {
        self.sync_hub.forget(chart_id);
        self.overlay_hub.forget_chart(chart_id);
        self.script_setups.forget_chart(chart_id);
        self.charts.retain(|chart| chart.id != chart_id);
        self.reconcile_selection();
        self.history.forget_chart(chart_id);
        if self.focused == Some(chart_id) {
            self.focused = grid::neighbour(&self.columns, chart_id);
        }
        grid::remove(&mut self.columns, chart_id);
        // The replay moves onto another chart's bars.
        if self.replay.steps_through(chart_id) {
            self.replay.rebase_on_new_bars(None);
            self.replay.forget_source_chart();
        }
    }

    pub(in crate::workspace) fn focus_chart(&mut self, chart_id: u64) {
        if self.focused == Some(chart_id) {
            return;
        }
        if self.charts.iter().any(|chart| chart.id == chart_id) {
            self.focused = Some(chart_id);
        }
    }

    /// Shows `item` on the chart, keeping its settings and place in the grid; its drawings are the
    /// market's own (see `Chart::file_drawings`). Returns
    /// whether the market changed; the chart already showing it is only focused.
    pub(in crate::workspace) fn switch_chart(
        &mut self,
        chart_id: u64,
        item: &WatchlistInstrument,
        ctx: &egui::Context,
    ) -> bool {
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return false;
        };
        let instrument = &item.instrument;
        let already_showing = chart.source == instrument.source
            && InstrumentId::new(chart.source, &chart.symbol).is_same_market(instrument);
        if already_showing {
            self.focus_chart(chart_id);
            return false;
        }
        chart.replace_market(item);
        self.market_changed(chart_id, ctx);
        true
    }

    /// The chart shows another market than its candles: [`Self::reload_market`], and turns to it.
    pub(in crate::workspace) fn market_changed(&mut self, chart_id: u64, ctx: &egui::Context) {
        self.reload_market(chart_id, ctx);
        self.focus_chart(chart_id);
    }

    /// Loads the candles of the market the chart was given, and forgets what refers to the old
    /// ones (the views a zoom could go back to, the series Tab Linking compares).
    pub(in crate::workspace) fn reload_market(&mut self, chart_id: u64, ctx: &egui::Context) {
        self.follow_shared_drawings();
        let shared = self.shared_timeframe;
        if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
            let timeframe = chart.timeframe_in(shared);
            chart.chart.reset_view();
            chart.chart.abort_drawing();
            chart.fetch(timeframe, ctx);
        }
        // The replay moves onto the new market's bars at the moment it had reached. Until then
        // the charts stay cut by the bars it came from.
        self.replay.rebase_on_new_bars(Some(chart_id));
        self.tools.forget_chart(chart_id);
        self.link_state.series_changed();
        self.forget_views(Some(chart_id));
    }

    /// What a button of a chart's error card asked for: another attempt at its candles, or the
    /// provider's Settings page.
    pub(in crate::workspace) fn recover_chart(
        &mut self,
        chart_id: u64,
        action: crate::ui::ErrorAction,
        ctx: &egui::Context,
    ) {
        use crate::ui::ErrorAction;
        match action {
            ErrorAction::Retry => {
                let shared = self.shared_timeframe;
                if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
                    chart.fetch(chart.timeframe_in(shared), ctx);
                }
            }
            ErrorAction::OpenSettings(source) => {
                self.error_outbox.extend(settings_action(source));
            }
        }
    }

    /// Gives the cards on this tab their portfolios. Cheap to call every frame.
    pub fn set_card_env(&mut self, env: &PortfolioCardEnv) {
        if self.card_env.is_none() {
            self.card_env = Some(env.clone());
        }
    }

    /// Gives this tab the venues it can trade on. Cheap to call every frame.
    pub fn set_trading_hub(&mut self, hub: &Arc<TradingHub>) {
        self.trade.set_hub(hub);
    }

    /// The identity a chart has in a watchlist: its market, or its card's placeholder.
    pub(in crate::workspace) fn chart_instrument(chart: &Chart) -> InstrumentId {
        chart.card.as_ref().map_or_else(
            || InstrumentId::new(chart.source, &chart.symbol),
            PortfolioCard::instrument_id,
        )
    }

    /// The watchlist row that stands for `chart`.
    pub(in crate::workspace) fn favorite_item(&self, chart: &Chart) -> WatchlistInstrument {
        if let Some(card) = chart.card {
            let scope = self
                .card_env
                .as_ref()
                .map_or_else(Vec::new, PortfolioCardEnv::portfolios);
            return WatchlistInstrument::for_card(card, &card.scope_name(&scope));
        }
        let title = chart.display_title();
        // A stock's chart is titled by its ticker; its row carries the company as a search hit does.
        let title =
            match crate::service::discovery::names::stock_company(chart.source, &chart.symbol)
                .filter(|_| {
                    chart.source.is_named_by_listing(&chart.symbol) && chart.chart.title().is_none()
                }) {
                Some(company) => format!(
                    "{title}{}{company}",
                    degenview_market::venue::search::NAME_SEPARATOR
                ),
                None => title,
            };
        let mut item = WatchlistInstrument::from_market(chart.source, &title, &chart.symbol);
        item.image_url = chart.image_url.clone();
        item
    }
}

/// The app's request to open the Settings page of `source`, for the providers that have one.
fn settings_action(source: DataSource) -> Option<WorkspaceAction> {
    match source {
        DataSource::Alpaca => Some(WorkspaceAction::OpenAlpacaSettings),
        DataSource::Oanda => Some(WorkspaceAction::OpenOandaSettings),
        DataSource::Tiingo => Some(WorkspaceAction::OpenTiingoSettings),
        DataSource::Bitpanda => Some(WorkspaceAction::OpenBitpandaSettings),
        DataSource::TwelveData => Some(WorkspaceAction::OpenTwelveDataSettings),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The error card offers Open Settings for every provider the picker has a page for; a
    /// provider missing here would show a button that does nothing.
    #[test]
    fn every_provider_with_a_settings_page_can_be_opened_from_its_error_card() {
        for source in DataSource::ALL {
            assert_eq!(
                crate::ui::has_settings_page(source),
                settings_action(source).is_some(),
                "{source:?}"
            );
        }
    }
    use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
    use crate::store::SharedStore;
    use crate::store::watchlist::WatchlistStore;
    use crate::workspace::PersistedWorkspace;
    use crate::workspace::test_support::empty_workspace;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_new_chart_starts_from_the_default_template_and_the_others_keep_their_look() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        let before =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let app_look = crate::model::ChartAppearance::default();
        let look_of = |workspace: &ChartWorkspace, id: u64| {
            workspace
                .charts
                .iter()
                .find(|chart| chart.id == id)
                .expect("chart")
                .chart
                .appearance()
        };
        assert_eq!(
            look_of(&workspace, before.chart_id),
            app_look,
            "none chosen yet: the app's look"
        );

        let preset = &crate::model::chart::template::BUILT_INS[3];
        degenview_market_core::lock::lock(&workspace.store)
            .set_default_chart_template(Some(preset.id))
            .expect("chosen");
        let after =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx);
        assert_eq!(
            look_of(&workspace, after.chart_id).canvas,
            preset.appearance().canvas
        );
        assert_ne!(preset.appearance().canvas, app_look.canvas);
        assert_eq!(
            look_of(&workspace, before.chart_id).canvas,
            app_look.canvas,
            "an open chart is left alone"
        );

        // Choosing none puts the app's look back for the next chart.
        degenview_market_core::lock::lock(&workspace.store)
            .set_default_chart_template(None)
            .expect("cleared");
        let last =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        assert_eq!(look_of(&workspace, last.chart_id), app_look);
    }

    #[test]
    fn a_new_chart_on_a_market_that_cannot_draw_the_templates_type_keeps_its_own() {
        use crate::model::chart::template::ChartAppearanceTemplate;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let look = crate::model::ChartAppearance {
            bullish: Some([1, 2, 3]),
            style: crate::model::ChartStyle {
                chart_type: ChartType::Renko,
                ..Default::default()
            },
            ..Default::default()
        };
        {
            let store = degenview_market_core::lock::lock(&workspace.store);
            store
                .replace_chart_templates(&[ChartAppearanceTemplate {
                    id: 2_000,
                    name: "Renko".into(),
                    description: None,
                    appearance: look,
                    created_at: 1,
                    updated_at: 1,
                }])
                .expect("saved");
            store
                .set_default_chart_template(Some(2_000))
                .expect("chosen");
        }
        let prediction = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Polymarket, "111"), &ctx)
            .chart_id;
        let appearance = workspace
            .charts
            .iter()
            .find(|chart| chart.id == prediction)
            .expect("chart")
            .chart
            .appearance();
        assert_eq!(appearance.bullish, Some([1, 2, 3]), "the colors come");
        assert_ne!(
            appearance.style.chart_type,
            ChartType::Renko,
            "a line has no types"
        );
    }

    #[test]
    fn a_symbol_set_from_outside_is_one_undo_step_on_a_market_chart() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(11);
        let chart = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let item = WatchlistInstrument::from_market(DataSource::Binance, "ETHUSDT", "ETHUSDT");
        assert_eq!(workspace.focused_market_chart_id(), Some(chart));
        assert_eq!(workspace.set_symbol_for_mcp(chart, &item, &ctx), Some(true));
        assert_eq!(workspace.chart_summaries()[0].instrument.symbol, "ETHUSDT");
        assert_eq!(
            workspace.set_symbol_for_mcp(chart, &item, &ctx),
            Some(false)
        );
        assert_eq!(workspace.set_symbol_for_mcp(chart + 1, &item, &ctx), None);
        workspace.undo(&ctx);
        assert_eq!(workspace.chart_summaries()[0].instrument.symbol, "BTCUSDT");
    }

    #[test]
    fn add_chart_for_places_focuses_and_reuses() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        assert!(workspace.chart_summaries().is_empty());

        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let first = workspace.add_chart_for(&btc, &ctx);
        assert!(first.created);
        assert!(workspace.is_dirty());
        assert_eq!(workspace.chart_count(), 1);

        // Adding the same market again (any spelling the provider treats alike) reuses it.
        let again =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "btcusdt"), &ctx);
        assert_eq!(
            again,
            AddChartOutcome {
                chart_id: first.chart_id,
                created: false
            }
        );
        assert_eq!(workspace.chart_count(), 1);

        let eth =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Coinbase, "ETH-USD"), &ctx);
        assert!(eth.created);
        assert_ne!(eth.chart_id, first.chart_id);

        let summaries = workspace.chart_summaries();
        assert_eq!(summaries.len(), 2);
        let ids: Vec<u64> = summaries.iter().map(|chart| chart.id).collect();
        assert!(ids.contains(&first.chart_id) && ids.contains(&eth.chart_id));
        let focused: Vec<_> = summaries.iter().filter(|chart| chart.focused).collect();
        assert_eq!(focused.len(), 1);
        assert_eq!(focused[0].id, eth.chart_id);
        assert_eq!(focused[0].display_symbol, "ETH-USD");
        assert!(!focused[0].is_line_chart);
    }

    #[test]
    fn a_portfolio_card_is_added_once_and_is_not_a_market() {
        use crate::model::portfolio::card::{CardKind, PortfolioCard};
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let btc = workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        workspace.mark_clean();

        let allocation = PortfolioCard::new(CardKind::Allocation, None);
        let first = workspace.add_card(allocation);
        assert!(first.created);
        assert!(workspace.is_dirty(), "adding a card changes the layout");
        assert_eq!(workspace.chart_count(), 2);

        // The same kind for the same portfolio is focused, not duplicated; another scope is new.
        let again = workspace.add_card(PortfolioCard::new(CardKind::Allocation, None));
        assert_eq!((again.chart_id, again.created), (first.chart_id, false));
        let scoped = workspace.add_card(PortfolioCard::new(CardKind::Allocation, Some(3)));
        assert!(scoped.created);

        // Cards stay out of everything that reads a market: MCP, scripts, paper, live feeds.
        let summaries = workspace.chart_summaries();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, btc.chart_id);
        assert_eq!(workspace.legacy_alert_charts().len(), 1);
        let card_chart = workspace
            .charts
            .iter()
            .find(|chart| chart.id == first.chart_id)
            .unwrap();
        assert!(!card_chart.is_market());
        assert!(
            card_chart.inbox.is_none() && !card_chart.loading,
            "a card never fetches"
        );
    }

    #[test]
    fn a_card_survives_a_save_and_changing_its_range_marks_the_layout() {
        use crate::model::portfolio::card::{CardKind, PortfolioCard};
        use crate::model::portfolio::statistics::PortfolioHistoryRange;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(10);
        workspace.add_card(PortfolioCard::new(CardKind::TopPerformers, Some(2)));
        workspace.mark_clean();

        let saved = workspace.persisted();
        assert_eq!(
            saved.charts[0]
                .card
                .map(|card| (card.kind, card.portfolio_id)),
            Some((CardKind::TopPerformers, Some(2)))
        );

        workspace.charts[0].card.as_mut().unwrap().range = PortfolioHistoryRange::OneYear;
        assert!(workspace.is_dirty(), "a range is part of the layout");

        let store: SharedStore = Arc::new(Mutex::new(
            crate::store::Store::open_in_memory().expect("in-memory store"),
        ));
        let book = WatchlistQuoteBook::default();
        let restored = ChartWorkspace::restored(
            workspace.persisted(),
            Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
            book.clone(),
            WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
            store,
            &ctx,
        );
        let chart = &restored.charts[0];
        assert!(
            !chart.is_market() && chart.inbox.is_none(),
            "a restored card does not fetch"
        );
        assert_eq!(chart.card.unwrap().range, PortfolioHistoryRange::OneYear);
        assert_eq!(chart.display_title(), "Top Performers");
    }

    #[test]
    fn a_dex_search_result_keeps_its_pair_address_and_shows_its_ticker() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        let result = SearchResult {
            etf: false,
            symbol: "MCADE/USDC".into(),
            full_symbol: "7pWfX2LongPairAddress".into(),
            source: DataSource::DexScreener,
            price: Some(0.01),
            event: None,
            base: None,
            quote: None,
            names: Default::default(),
        };

        workspace.add_from_search(&result, &ctx);

        assert_eq!(workspace.charts[0].symbol, "7pWfX2LongPairAddress");
        assert_eq!(workspace.charts[0].display_title(), "MCADE/USDC");
        assert_eq!(
            workspace.persisted().charts[0].title.as_deref(),
            Some("MCADE/USDC")
        );
    }

    #[test]
    fn a_numbered_spot_pair_shows_its_pair_and_a_named_market_its_own_name() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        let hit = |symbol: &str, id: &str| SearchResult {
            etf: false,
            symbol: symbol.into(),
            full_symbol: id.into(),
            source: DataSource::Hyperliquid,
            price: None,
            event: None,
            base: None,
            quote: None,
            names: Default::default(),
        };

        workspace.add_from_search(&hit("HYPE/USDC", "@107"), &ctx);
        workspace.add_from_search(&hit("BTC", "BTC"), &ctx);

        assert_eq!(workspace.charts[0].symbol, "@107");
        assert_eq!(workspace.charts[0].display_title(), "HYPE/USDC");
        assert_eq!(workspace.persisted().charts[1].title, None);
    }

    #[test]
    fn added_charts_persist_and_restore() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(3);
        let outcome =
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "SOLUSDT"), &ctx);
        let persisted = workspace.persisted();
        assert_eq!(persisted.charts.len(), 1);
        assert_eq!(persisted.charts[0].id, outcome.chart_id);
        assert_eq!(persisted.charts[0].symbol, "SOLUSDT");
    }

    /// One frame in which `key` goes down with Option held, through the workspace's own keyboard
    /// handler.
    fn press_option(workspace: &mut ChartWorkspace, ctx: &egui::Context, key: egui::Key) {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        });
        let mut output = ctx.run_ui(input, |ui| workspace.handle_keyboard(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn option_r_resets_the_focused_charts_view() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(3);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        workspace.charts[0].chart.place_prices_for_test(1.0, 2.0);

        press_option(&mut workspace, &ctx, egui::Key::R);
        assert!(workspace.charts[0].chart.prices_are_autoscaled());
    }

    #[test]
    fn option_r_works_with_the_plot_focused_but_not_while_typing_or_under_a_dialog() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(3);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let autoscaled =
            |workspace: &ChartWorkspace| workspace.charts[0].chart.prices_are_autoscaled();
        let place = |workspace: &mut ChartWorkspace| {
            workspace.charts[0].chart.place_prices_for_test(1.0, 2.0);
        };

        // Tab reaches the plot: focused, and no text is being typed.
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("plot")));
        place(&mut workspace);
        press_option(&mut workspace, &ctx, egui::Key::R);
        assert!(autoscaled(&workspace));

        let mut text = String::new();
        let field = egui::Id::unique("field");
        ctx.memory_mut(|memory| memory.request_focus(field));
        let mut output = ctx.run_ui(Default::default(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(field));
        });
        output.textures_delta.clear();
        place(&mut workspace);
        press_option(&mut workspace, &ctx, egui::Key::R);
        assert!(!autoscaled(&workspace), "a text field keeps the key");

        ctx.memory_mut(|memory| memory.surrender_focus(field));
        // The modal counts from the frame after it is first drawn.
        for _ in 0..2 {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                egui::Modal::new(egui::Id::unique("dialog")).show(ui.ctx(), |ui| {
                    ui.label("dialog");
                });
            });
            output.textures_delta.clear();
        }
        press_option(&mut workspace, &ctx, egui::Key::R);
        assert!(!autoscaled(&workspace), "a dialog keeps the key");
    }

    #[test]
    fn option_l_and_option_p_switch_the_focused_charts_scale_and_press_again_to_go_back() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(3);
        let id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let mode = |workspace: &ChartWorkspace| workspace.charts[0].scale_mode;
        assert_eq!(workspace.resolved_focused_id(), Some(id));

        press_option(&mut workspace, &ctx, egui::Key::L);
        assert_eq!(mode(&workspace), PriceScaleMode::Logarithmic);
        press_option(&mut workspace, &ctx, egui::Key::L);
        assert_eq!(mode(&workspace), PriceScaleMode::Regular);
        press_option(&mut workspace, &ctx, egui::Key::P);
        assert_eq!(mode(&workspace), PriceScaleMode::Percent);
        press_option(&mut workspace, &ctx, egui::Key::L);
        assert_eq!(mode(&workspace), PriceScaleMode::Logarithmic);
    }

    #[test]
    fn each_chart_keeps_its_own_scale_mode_through_a_restart_and_marks_the_layout_changed() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        let ids: Vec<u64> = ["BTCUSDT", "ETHUSDT", "SOLUSDT", "XRPUSDT"]
            .into_iter()
            .map(|symbol| {
                workspace
                    .add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx)
                    .chart_id
            })
            .collect();
        workspace.mark_clean();
        for (id, mode) in ids.iter().zip(PriceScaleMode::ALL) {
            workspace.set_scale_mode(*id, mode);
        }
        assert!(workspace.is_dirty(), "a scale mode is part of the layout");

        let persisted = workspace.persisted();
        for (saved, mode) in persisted.charts.iter().zip(PriceScaleMode::ALL) {
            assert_eq!(saved.scale_mode, Some(mode));
            assert_eq!(
                saved.log_scale,
                mode == PriceScaleMode::Logarithmic,
                "the switch older builds read says the same"
            );
        }
        let decoded: PersistedWorkspace =
            serde_json::from_str(&serde_json::to_string(&persisted).expect("encode"))
                .expect("decode");
        let restored = ChartWorkspace::restored(
            decoded,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &ctx,
        );
        let modes: Vec<PriceScaleMode> = restored.charts.iter().map(|c| c.scale_mode).collect();
        assert_eq!(modes, PriceScaleMode::ALL);

        // Changing one chart leaves the others as they were; the same mode again changes nothing.
        workspace.mark_clean();
        workspace.set_scale_mode(ids[0], PriceScaleMode::Regular);
        assert!(!workspace.is_dirty());
        workspace.set_scale_mode(ids[0], PriceScaleMode::Percent);
        assert_eq!(workspace.charts[0].scale_mode, PriceScaleMode::Percent);
        assert_eq!(workspace.charts[1].scale_mode, PriceScaleMode::Percent);
        assert_eq!(workspace.charts[3].scale_mode, PriceScaleMode::Logarithmic);
    }

    #[test]
    fn a_layout_saved_before_the_scale_modes_opens_with_the_log_switch_it_had() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        for symbol in ["BTCUSDT", "ETHUSDT"] {
            workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, symbol), &ctx);
        }
        // What v0.5 wrote: the on/off switch, and no mode.
        let mut row = serde_json::to_value(workspace.persisted()).expect("encode");
        for (chart, log) in row["charts"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip([true, false])
        {
            let chart = chart.as_object_mut().unwrap();
            chart.remove("scale_mode");
            chart.insert("log_scale".to_owned(), log.into());
        }
        let decoded: PersistedWorkspace = serde_json::from_value(row).expect("decode");
        let restored = ChartWorkspace::restored(
            decoded,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &ctx,
        );
        let modes: Vec<PriceScaleMode> = restored.charts.iter().map(|c| c.scale_mode).collect();
        assert_eq!(
            modes,
            [PriceScaleMode::Logarithmic, PriceScaleMode::Regular]
        );
    }

    #[test]
    fn a_portfolio_card_has_no_price_scale_to_set() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        let id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        workspace.charts[0].card = Some(PortfolioCard::new(
            crate::model::portfolio::card::CardKind::Allocation,
            None,
        ));
        workspace.set_scale_mode(id, PriceScaleMode::Percent);
        assert_eq!(workspace.charts[0].scale_mode, PriceScaleMode::Regular);
    }

    /// An up-and-down run of daily bars with real ranges, so built bars differ from the candles.
    fn wavy_candles() -> Vec<Kline> {
        (0..80)
            .map(|n| {
                let close = 100.0 + (n as f64 * 0.45).sin() * 12.0 + n as f64 * 0.3;
                Kline {
                    open_time: 1_700_000_000_000 + n * 86_400_000,
                    close_time: 1_700_000_000_000 + (n + 1) * 86_400_000 - 1,
                    open: close - 1.5,
                    high: close + 3.0,
                    low: close - 3.0,
                    close,
                    volume: 5.0,
                }
            })
            .collect()
    }

    /// An agent told that RSI cannot be put on a prediction market is sent to its values.
    #[test]
    fn a_pine_indicator_refused_on_a_prediction_market_can_still_be_read() {
        use crate::host::mcp::chart::{apply_indicator, indicator_readings};
        use crate::mcp::bridge::McpError;
        use crate::mcp::indicator::{Reading, ReadingRequest};
        use crate::mcp::tools::McpIndicator;

        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Kalshi, "KXFED-27"), &ctx)
            .chart_id;
        workspace.charts[0].candles = wavy_candles();
        let refused = apply_indicator(&mut workspace, chart_id, McpIndicator::Rsi, None);
        let Err(McpError::Unsupported(reason)) = refused else {
            panic!("not refused as unsupported");
        };
        assert!(
            reason.contains("degenview_get_indicator_values"),
            "{reason}"
        );
        let request = ReadingRequest {
            readings: vec![Reading::Rsi],
            ema_period: 20,
            limit: 1,
            before: None,
        };
        let read = indicator_readings(&workspace, chart_id, &request).unwrap();
        assert!(read.series[0].values[0].is_some());
    }

    #[test]
    fn indicator_readings_use_the_bars_a_constructed_chart_draws() {
        use crate::host::mcp::chart::indicator_readings;
        use crate::mcp::indicator::{Reading, ReadingRequest};
        use crate::model::{RSI_PERIOD, rsi};
        use crate::model::{ReplayCommand, ReplayStart};

        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let candles = wavy_candles();
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles = candles.clone();
        let request = ReadingRequest {
            readings: vec![Reading::Rsi],
            ema_period: 20,
            limit: 1000,
            before: None,
        };
        let last_rsi = |bars: &[Kline]| rsi(bars, RSI_PERIOD).last().copied().flatten();

        // Plain candles: the market's own bars, as before.
        assert!(workspace.constructed_bars(chart_id).is_none());
        let plain = indicator_readings(&workspace, chart_id, &request).unwrap();
        assert_eq!(plain.chart_type, "candles");
        assert_eq!(plain.loaded_bars, candles.len());
        assert_eq!(
            plain.series[0].values.last().copied().flatten(),
            last_rsi(&candles)
        );

        for chart_type in [ChartType::HeikinAshi, ChartType::Renko] {
            workspace
                .set_chart_type_for_mcp(chart_id, chart_type)
                .unwrap();
            let built = workspace
                .constructed_bars(chart_id)
                .unwrap_or_else(|| panic!("{chart_type:?} builds its own bars"));
            assert!(!built.is_empty(), "{chart_type:?}");
            let read = indicator_readings(&workspace, chart_id, &request).unwrap();
            assert_eq!(read.chart_type, chart_type.slug());
            assert_eq!(read.loaded_bars, built.len(), "{chart_type:?}");
            assert_eq!(read.times.len(), built.len().min(1000));
            assert_eq!(
                read.series[0].values.last().copied().flatten(),
                last_rsi(&built),
                "{chart_type:?} is read over the built bars"
            );
            assert_ne!(
                read.series[0].values.last().copied().flatten(),
                last_rsi(&candles),
                "{chart_type:?} must not be the candles' value"
            );
        }

        // Replay cuts the candles first, and the bars are built from what is shown.
        workspace
            .set_chart_type_for_mcp(chart_id, ChartType::HeikinAshi)
            .unwrap();
        let full = workspace.constructed_bars(chart_id).unwrap();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::At(candles[40].open_time),
            })
            .unwrap();
        let cut = workspace.constructed_bars(chart_id).unwrap();
        assert_eq!(cut.len(), 41);
        assert!(cut.len() < full.len());
        let read = indicator_readings(&workspace, chart_id, &request).unwrap();
        assert_eq!(read.loaded_bars, 41);
        assert_eq!(
            read.series[0].values.last().copied().flatten(),
            last_rsi(&cut)
        );
    }
}
