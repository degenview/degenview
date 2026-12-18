//! Pine scripts and built-in indicators on a chart: the views the app and MCP take, and applying, changing and removing them.

pub(in crate::workspace) mod logs;
pub(in crate::workspace) mod report;
mod scripts;
mod selection;
pub mod setup;

use super::ChartWorkspace;
use super::chart::Chart;
use super::undo::Snapshot;
use crate::host::pine::subscription::ChartFeed;
use crate::model::alert::pine::ChartKey;
use crate::model::chart::session_choice;
use crate::model::indicators::catalog::EntryKey;
use crate::model::pine::bundled::{self, BundledIndicator};
use crate::model::pine::command::{NewScript, ScriptChange, ScriptCommand};
use crate::model::pine::logs_view::SourceTarget;
use crate::model::{BuiltIn, EMA_PERIODS, IndicatorConfig, IndicatorKey};
use crate::ui::chart::settings::ChartSettingsState;
use crate::ui::pine::settings_popover::{self, PineSettingsPopover};
use crate::ui::{self};
use crate::workspace::WorkspaceAction;
use crate::workspace::pine::setup::AddOutcome;
use degenview_market_core::lock::lock;
use degenview_market_core::{InstrumentId, Timeframe};
use eframe::egui;

/// What a script alert watches on `chart`: its market, over the hours it shows. An alert armed on
/// extended hours does not run on the regular session, as one armed on 5m does not on 1h.
pub(super) fn alert_key(chart: &Chart) -> String {
    session_choice::encode(
        &InstrumentId::new(chart.source, &chart.symbol).key(),
        chart.shown_session,
    )
}

/// The focused chart's identity, read by the Pine integration (alert subscription + tick loop).
pub struct PineChartTarget {
    pub on: ChartKey,
    pub instrument: InstrumentId,
    /// What a script alert on the chart watches ([`alert_key`]).
    pub symbol_key: String,
    pub timeframe: Timeframe,
    pub construction: Option<crate::model::chart::synthetic::Construction>,
    pub instances: Vec<crate::model::pine::instance::PineInstance>,
}

/// What a chart's run of one applied Pine script produced for the script, inputs and bars the chart
/// has now. A script runs only while its chart is drawn, so a chart nobody has looked at since one
/// of those changed has none.
#[derive(Clone, Debug)]
pub struct PineRunView {
    /// The last run's failure; the chart keeps showing the previous good output meanwhile.
    pub error: Option<degenview_pine::syntax::token::Diagnostic>,
    pub bar_count: usize,
    pub is_strategy: bool,
    /// The backtest report, only when it was asked for (it can be large).
    pub strategy: Option<degenview_pine::strategy::StrategyReport>,
}

/// One Pine script applied to a chart, with the context it runs in.
#[derive(Clone, Debug)]
pub struct PineInstanceView {
    pub chart_id: u64,
    pub instrument: InstrumentId,
    pub timeframe: Timeframe,
    pub instance: crate::model::pine::instance::PineInstance,
    pub run: Option<PineRunView>,
    /// What the script lets the user restyle, whatever bars it last ran over; `None` until it has
    /// run.
    pub style_rows: Option<Vec<degenview_pine::outputs::style_overrides::StyleRow>>,
}

/// What [`ChartWorkspace::remove_indicator`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed,
    /// It was not on the chart, so nothing changed.
    NotApplied,
}

/// What [`ChartWorkspace::apply_indicator`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndicatorOutcome {
    Added,
    /// Already applied; it was shown again or its EMA period changed.
    Updated,
    AlreadyApplied,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndicatorError {
    NoSuchChart,
    /// Any indicator on a chart that takes none (prediction markets, CoinMarketCap).
    UnsupportedOnLineChart,
    /// A period for an indicator that has none (only EMA takes one).
    NoParameters,
    /// An EMA period outside `EMA_PERIODS`.
    InvalidEmaPeriod,
}

impl ChartWorkspace {
    /// The Pine scripts applied to a chart (or just `only` instance), with each one's latest run.
    /// `None` when the chart does not exist. Cloning the strategy report is opt-in.
    pub fn pine_instance_views(
        &self,
        chart_id: u64,
        only: Option<u64>,
        with_report: bool,
    ) -> Option<Vec<PineInstanceView>> {
        let chart = self.charts.iter().find(|chart| chart.id == chart_id)?;
        let instrument = InstrumentId::new(chart.source, &chart.symbol);
        Some(
            chart
                .chart
                .pine_instances()
                .iter()
                .filter(|instance| only.is_none_or(|id| instance.id == id))
                .map(|instance| PineInstanceView {
                    chart_id,
                    instrument: instrument.clone(),
                    timeframe: chart.timeframe_in(self.shared_timeframe),
                    instance: instance.clone(),
                    run: chart
                        .chart
                        .current_pine_status(
                            instance,
                            &chart.symbol,
                            chart.source,
                            chart.timeframe_in(self.shared_timeframe),
                            &chart.candles,
                        )
                        .map(|status| PineRunView {
                            error: status.error.cloned(),
                            bar_count: status.output.bar_count,
                            is_strategy: status.output.strategy.is_some(),
                            // A failed run's report is never the run before's figures.
                            strategy: if with_report && !status.stale {
                                status.output.strategy.clone()
                            } else {
                                None
                            },
                        }),
                    style_rows: chart.chart.pine_style_rows(instance.id),
                })
                .collect(),
        )
    }

    /// Whether anything a chart shows is the user's own data: its market, a market compared on
    /// it, or a series one of its scripts asked for. False for a chart that does not exist.
    pub fn shows_own_data(&self, chart_id: u64) -> bool {
        self.charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .is_some_and(|chart| {
                chart.source.reads_own_data(&chart.symbol)
                    || chart.overlays.iter().any(|overlay| {
                        let instrument = &overlay.instrument;
                        instrument.source.reads_own_data(&instrument.symbol)
                    })
                    || chart.chart.pine_reads_own_data()
            })
    }

    /// Whether any chart here [shows own data](Self::shows_own_data).
    pub fn shows_any_own_data(&self) -> bool {
        self.charts
            .iter()
            .any(|chart| self.shows_own_data(chart.id))
    }

    /// Applies a built-in indicator to a chart, as the chart's indicator menu does: it is drawn
    /// (shown again if its eye was off), and an EMA takes `ema_period`. Each indicator exists
    /// once per chart, so applying one again only updates it. Returns the chart's resulting
    /// configuration.
    pub fn apply_indicator(
        &mut self,
        chart_id: u64,
        kind: BuiltIn,
        ema_period: Option<usize>,
    ) -> Result<(IndicatorOutcome, IndicatorConfig), IndicatorError> {
        let chart = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .ok_or(IndicatorError::NoSuchChart)?;
        if !chart.takes_indicators() {
            return Err(IndicatorError::UnsupportedOnLineChart);
        }
        if let Some(period) = ema_period {
            if kind != BuiltIn::Ema {
                return Err(IndicatorError::NoParameters);
            }
            if !EMA_PERIODS.contains(&period) {
                return Err(IndicatorError::InvalidEmaPeriod);
            }
        }
        let before = chart.indicators;
        kind.set_applied(&mut chart.indicators, true);
        if let Some(period) = ema_period {
            chart.indicators.ema_period = period;
        }
        let outcome = if !kind.applied(&before) {
            IndicatorOutcome::Added
        } else if chart.indicators != before {
            IndicatorOutcome::Updated
        } else {
            IndicatorOutcome::AlreadyApplied
        };
        Ok((outcome, chart.indicators))
    }

    /// Takes a built-in indicator off a chart (its chip's close button). A hidden indicator
    /// counts as applied. Returns the chart's resulting configuration.
    pub fn remove_indicator(
        &mut self,
        chart_id: u64,
        kind: BuiltIn,
    ) -> Result<(RemoveOutcome, IndicatorConfig), IndicatorError> {
        let chart = self
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .ok_or(IndicatorError::NoSuchChart)?;
        if !kind.applied(&chart.indicators) {
            return Ok((RemoveOutcome::NotApplied, chart.indicators));
        }
        kind.set_applied(&mut chart.indicators, false);
        Ok((RemoveOutcome::Removed, chart.indicators))
    }

    /// Applies a bundled indicator the way a built-in one is applied: once per chart, shown again
    /// if its eye was off. An undoable step.
    pub fn apply_bundled_indicator(
        &mut self,
        chart_id: u64,
        indicator: &'static BundledIndicator,
    ) -> Result<IndicatorOutcome, IndicatorError> {
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .ok_or(IndicatorError::NoSuchChart)?;
        if !chart.takes_indicators() {
            return Err(IndicatorError::UnsupportedOnLineChart);
        }
        let script_id = bundled::script_id(indicator);
        // The picker may have added it more than once: it is on the chart when any copy is drawn.
        let copies: Vec<(u64, bool)> = chart
            .chart
            .pine_instances()
            .iter()
            .filter(|instance| instance.script_id.as_deref() == Some(script_id.as_str()))
            .map(|instance| (instance.id, instance.visible))
            .collect();
        if copies.iter().any(|(_, visible)| *visible) {
            return Ok(IndicatorOutcome::AlreadyApplied);
        }
        match copies.first() {
            Some((instance, _)) => {
                self.edit_script(chart_id, &ScriptCommand::show(*instance, true));
                Ok(IndicatorOutcome::Updated)
            }
            None => self
                .insert_script(chart_id, bundled_script(indicator))
                .map(|_| IndicatorOutcome::Added)
                .ok_or(IndicatorError::NoSuchChart),
        }
    }

    /// Takes every copy of a bundled indicator off a chart, as one undo step. A hidden copy
    /// counts as on the chart.
    pub fn remove_bundled_indicator(
        &mut self,
        chart_id: u64,
        indicator: &'static BundledIndicator,
    ) -> Result<RemoveOutcome, IndicatorError> {
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .ok_or(IndicatorError::NoSuchChart)?;
        let script_id = bundled::script_id(indicator);
        let copies: Vec<u64> = chart
            .chart
            .pine_instances()
            .iter()
            .filter(|instance| instance.script_id.as_deref() == Some(script_id.as_str()))
            .map(|instance| instance.id)
            .collect();
        if copies.is_empty() {
            return Ok(RemoveOutcome::NotApplied);
        }
        let before = Snapshot::scripts_of(chart);
        self.history.record(chart_id, before);
        if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
            for instance in copies {
                chart.chart.remove_pine_instance(instance);
            }
        }
        Ok(RemoveOutcome::Removed)
    }

    /// Puts what a person just added first among the indicator picker's recents.
    pub(in crate::workspace) fn used_indicator(&self, key: &EntryKey) {
        if let Ok(store) = self.store.lock() {
            let _ = store.record_recent_indicator(key);
        }
    }

    /// The chart the indicator picker adds to: the focused market chart, with what is already on
    /// it. `None` when the focused chart is a portfolio card.
    pub fn indicator_target(&self) -> Option<ui::chart::indicator_host::Target> {
        let id = self.resolved_focused_id()?;
        let chart = self
            .charts
            .iter()
            .find(|chart| chart.id == id && chart.is_market())?;
        Some(ui::chart::indicator_host::Target {
            config: chart.indicators,
            source: chart.source,
            on_chart: chart
                .chart
                .pine_instances()
                .iter()
                .filter_map(|instance| instance.script_id.clone())
                .collect(),
        })
    }

    /// Does what a chart's indicator chips, menus or the indicator picker asked for on
    /// `chart_id`: every action there is, so none can be dropped on the way. Returns whether the
    /// chart's indicators or scripts were added, taken off or changed, or points are being asked.
    pub fn apply_indicator_action(
        &mut self,
        chart_id: u64,
        action: &ui::chart::indicator_action::Action,
    ) -> bool {
        use ui::chart::indicator_action::Action;
        // A chart that takes no indicators (a prediction market, a gauge) can still be told to
        // take one off, to clear what an older layout left on it; adding is refused.
        let takes_indicators = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .is_some_and(Chart::takes_indicators);
        match action {
            Action::Add(kind) => {
                let added = takes_indicators
                    && self.edit_built_ins(chart_id, |config| kind.set_applied(config, true));
                if added {
                    self.used_indicator(&EntryKey::Native(*kind));
                }
                added
            }
            Action::Remove(kind) => {
                self.edit_built_ins(chart_id, |config| kind.set_applied(config, false))
            }
            Action::AddScript(_) | Action::AddBundled(_) if !takes_indicators => false,
            Action::AddScript(script) => {
                let script = NewScript::new(Some(script.id.clone()), &script.name, &script.source);
                self.add_script(chart_id, script) != AddOutcome::Refused
            }
            Action::AddBundled(indicator) => {
                self.add_script(chart_id, bundled_script(indicator)) != AddOutcome::Refused
            }
            Action::RemoveScript(id) => {
                self.cancel_pending_script(chart_id, *id)
                    || self
                        .edit_script(chart_id, &ScriptCommand::Remove(*id))
                        .is_some()
            }
            Action::ToggleVisible(IndicatorKey::Script(id)) => {
                self.toggle_script(chart_id, *id);
                true
            }
            Action::ToggleVisible(IndicatorKey::BuiltIn(kind)) => {
                self.edit_built_ins(chart_id, |config| kind.toggle_visible(config))
            }
            Action::EmaPeriod(period) => {
                self.edit_built_ins(chart_id, |config| config.ema_period = *period)
            }
            Action::OpenIndicatorSettings => {
                self.settings_state = ChartSettingsState::default();
                self.settings_chart = Some(chart_id);
                false
            }
            Action::ConfigureScript(id, anchor) => {
                self.toggle_script_popover(chart_id, *id, *anchor);
                false
            }
            Action::OpenSource(id) => {
                self.open_instance_source(chart_id, *id);
                false
            }
            Action::Select(kind) => {
                self.select_indicator(chart_id, *kind);
                false
            }
            Action::ConfigureOverlay(id, anchor) => {
                self.toggle_overlay_popover(chart_id, *id, *anchor);
                false
            }
            Action::Overlay(command) => {
                self.apply_overlay_command(chart_id, *command);
                true
            }
            Action::OverlayToPane(id) => self.move_overlay_to_pane(chart_id, *id),
        }
    }

    /// Asks for the editor on the saved script an instance came from.
    fn open_instance_source(&mut self, chart_id: u64, instance_id: u64) {
        let target = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| {
                chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|instance| instance.id == instance_id)
            })
            .and_then(|instance| {
                Some(SourceTarget {
                    script_id: Some(instance.saved_script_id()?.to_owned()),
                    library: None,
                    offset: 0,
                    // Nothing ran at this position, so an edit since is nothing to warn about.
                    ran_source: None,
                })
            });
        if let Some(target) = target {
            self.context
                .logs
                .ask(WorkspaceAction::OpenPineSource(target));
        }
    }

    /// The focused chart's identity for the Pine integration (alert subscription creation).
    pub fn focused_pine_target(&self) -> Option<PineChartTarget> {
        let id = self.resolved_focused_id()?;
        let chart = self.charts.iter().find(|chart| chart.id == id)?;
        Some(PineChartTarget {
            on: self.chart_key(chart.id),
            instrument: InstrumentId::new(chart.source, &chart.symbol),
            symbol_key: alert_key(chart),
            timeframe: chart.timeframe_in(self.shared_timeframe),
            construction: chart.chart.construction(chart.source),
            instances: chart.chart.pine_instances().to_vec(),
        })
    }

    fn chart_key(&self, chart_id: u64) -> ChartKey {
        ChartKey {
            workspace_id: self.id(),
            chart_id,
        }
    }

    /// The chart context used to verify an alert saved before independent snapshots.
    pub fn legacy_alert_charts(&self) -> Vec<ChartFeed> {
        self.charts
            .iter()
            .filter(|chart| chart.is_market())
            .map(|chart| ChartFeed {
                on: self.chart_key(chart.id),
                symbol_key: alert_key(chart),
                timeframe: chart
                    .timeframe_in(self.shared_timeframe)
                    .interval()
                    .to_owned(),
                construction: chart.chart.construction(chart.source),
                instances: chart.chart.pine_instances().to_vec(),
            })
            .collect()
    }

    /// Puts the script settings away because something else took the chart's attention, except a
    /// docked panel: that one stays until its own close button, since it points at nothing.
    pub(in crate::workspace) fn dismiss_script_popover(&mut self) {
        if !self
            .script_popover
            .as_ref()
            .is_some_and(PineSettingsPopover::is_docked)
        {
            self.script_popover = None;
        }
    }

    /// Opens an applied script's Inputs and Style popover beside `anchor`, or puts it away when it
    /// is already up for that script.
    pub(super) fn toggle_script_popover(
        &mut self,
        chart_id: u64,
        instance_id: u64,
        anchor: egui::Rect,
    ) {
        if self
            .script_popover
            .as_ref()
            .is_some_and(|popover| popover.is_for(chart_id, instance_id))
        {
            self.script_popover = None;
            return;
        }
        self.open_script_popover(chart_id, instance_id, anchor);
    }

    /// Opens a strategy's settings on their Properties page beside `anchor`; one already up for it
    /// only turns to that page.
    pub(in crate::workspace) fn open_strategy_properties(
        &mut self,
        chart_id: u64,
        instance_id: u64,
        anchor: egui::Rect,
    ) {
        if !self
            .script_popover
            .as_ref()
            .is_some_and(|popover| popover.is_for(chart_id, instance_id))
        {
            self.open_script_popover(chart_id, instance_id, anchor);
        }
        if let Some(popover) = &mut self.script_popover {
            popover.show_page(settings_popover::Page::Properties);
        }
    }

    /// What the bar magnifier of strategy `instance_id` on chart `chart_id` can be: the shorter
    /// timeframes that refine the chart's bars, or why there are none. `None` without that chart,
    /// or when that instance is no strategy.
    pub fn strategy_magnifier_choices(
        &self,
        chart_id: u64,
        instance_id: u64,
    ) -> Option<crate::ui::pine::properties_view::MagnifierChoices> {
        let chart = self.charts.iter().find(|chart| chart.id == chart_id)?;
        report::is_strategy(&chart.chart, instance_id).then(|| {
            chart.chart.magnifier_choices(
                &chart.symbol,
                chart.source,
                chart.timeframe_in(self.shared_timeframe),
            )
        })
    }

    fn open_script_popover(&mut self, chart_id: u64, instance_id: u64, anchor: egui::Rect) {
        // A docked panel stays docked as it moves on to another script.
        let docked = self
            .script_popover
            .as_ref()
            .is_some_and(PineSettingsPopover::is_docked);
        self.script_popover = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| {
                let instance = chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|instance| instance.id == instance_id)?;
                let magnifier = chart.chart.magnifier_choices(
                    &chart.symbol,
                    chart.source,
                    chart.timeframe_in(self.shared_timeframe),
                );
                let mut popover = PineSettingsPopover::open(
                    chart_id,
                    instance,
                    chart.chart.pine_style_rows(instance_id).unwrap_or_default(),
                    magnifier,
                    anchor,
                );
                {
                    let store = lock(&self.store);
                    popover.set_compact(store.script_inputs_compact());
                    popover.set_auto_apply(store.script_inputs_auto_apply());
                }
                popover.set_docked(docked);
                Some(popover)
            });
        if self.script_popover.is_some() {
            self.select_indicator(chart_id, IndicatorKey::Script(instance_id));
        }
    }

    /// Draws the script popover, if one is up and not docked, and applies what it returns.
    pub(super) fn show_script_popover(&mut self, ctx: &egui::Context) {
        // The Confirm Inputs sheet takes over: the same inputs are never edited in two places.
        if self.script_setups.dialog_open() {
            self.script_popover = None;
        }
        if self
            .script_popover
            .as_ref()
            .is_some_and(PineSettingsPopover::is_docked)
        {
            return;
        }
        self.run_script_popover(|popover| popover.show(ctx));
    }

    /// Draws the script settings as a panel beside the charts when they are docked.
    pub(super) fn show_script_dock(&mut self, ui: &mut egui::Ui) {
        if !self
            .script_popover
            .as_ref()
            .is_some_and(PineSettingsPopover::is_docked)
        {
            return;
        }
        if self.script_setups.dialog_open() {
            self.script_popover = None;
            return;
        }
        let id = egui::Id::unique(("pine_script_dock", self.id));
        self.run_script_popover(|popover| {
            egui::Panel::right(id)
                .resizable(true)
                .default_size(settings_popover::DOCK_WIDTH)
                .min_size(settings_popover::DOCK_MIN_WIDTH)
                .max_size(settings_popover::DOCK_MAX_WIDTH)
                .frame(
                    egui::Frame::new()
                        .fill(crate::ui::theme::chrome())
                        .inner_margin(egui::Margin::same(settings_popover::DOCK_PADDING)),
                )
                .show(ui, |ui| popover.show_docked(ui))
                .inner
        });
    }

    /// Takes the open script popover through one frame: `show` draws it, and what it returns is
    /// applied to the script or ends it.
    fn run_script_popover(
        &mut self,
        show: impl FnOnce(&mut PineSettingsPopover) -> settings_popover::Outcome,
    ) {
        let Some(mut popover) = self.script_popover.take() else {
            return;
        };
        let (chart_id, instance_id) = (popover.chart_id(), popover.instance_id());
        let applied = self
            .charts
            .iter()
            .find(|chart| chart.id == chart_id)
            .and_then(|chart| {
                chart
                    .chart
                    .pine_instances()
                    .iter()
                    .find(|instance| instance.id == instance_id)
            });
        let Some(applied) = applied else {
            return;
        };
        popover.follow(applied);
        if let Some(choices) = self.strategy_magnifier_choices(chart_id, instance_id) {
            popover.set_magnifier_choices(choices);
        }
        let (compact, auto_apply) = (popover.is_compact(), popover.is_auto_apply());
        let outcome = show(&mut popover);
        if popover.is_compact() != compact {
            let _ = lock(&self.store).set_script_inputs_compact(popover.is_compact());
        }
        if popover.is_auto_apply() != auto_apply {
            let _ = lock(&self.store).set_script_inputs_auto_apply(popover.is_auto_apply());
        }
        match outcome {
            settings_popover::Outcome::Open => {
                self.script_popover = Some(popover);
            }
            settings_popover::Outcome::Cancel => {}
            settings_popover::Outcome::Apply {
                inputs,
                style,
                properties,
            } => {
                let change = ScriptChange {
                    inputs,
                    style,
                    properties,
                    ..ScriptChange::default()
                };
                self.edit_script(chart_id, &ScriptCommand::Change(instance_id, change));
            }
            settings_popover::Outcome::Live {
                inputs,
                style,
                properties,
            } => {
                self.script_popover = Some(popover);
                let change = ScriptChange {
                    inputs,
                    style,
                    properties,
                    ..ScriptChange::default()
                };
                self.edit_script(chart_id, &ScriptCommand::Change(instance_id, change));
            }
        }
    }
}

/// A bundled indicator as a script to put on a chart.
fn bundled_script(indicator: &BundledIndicator) -> NewScript {
    NewScript::new(
        Some(bundled::script_id(indicator)),
        indicator.name.text(),
        indicator.source,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::DataSource;
    use std::collections::HashMap;

    #[test]
    fn a_script_alert_names_the_hours_its_chart_shows() {
        use degenview_market_core::market::session::SessionMode;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let apple = InstrumentId::new(DataSource::Alpaca, "AAPL");
        workspace.add_chart_for(&apple, &ctx);
        let named = |workspace: &ChartWorkspace| -> Vec<String> {
            workspace
                .legacy_alert_charts()
                .into_iter()
                .map(|feed| feed.symbol_key)
                .collect()
        };
        assert_eq!(named(&workspace), [apple.key()]);
        workspace.charts[0].shown_session = SessionMode::Extended;
        let extended = session_choice::encode(&apple.key(), SessionMode::Extended);
        assert_ne!(extended, apple.key());
        assert_eq!(named(&workspace), [extended]);
    }

    #[test]
    fn hiding_a_built_in_and_changing_the_ema_period_are_undo_steps() {
        use crate::ui::chart::indicator_action::Action;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart = workspace.add_chart_for(&btc, &ctx).chart_id;
        let ema = IndicatorKey::BuiltIn(BuiltIn::Ema);
        workspace.apply_indicator_action(chart, &Action::Add(BuiltIn::Ema));
        let added = workspace.charts[0].indicators;
        let steps = workspace.history.steps();

        // The period it already has is no change, so no step.
        workspace.apply_indicator_action(chart, &Action::EmaPeriod(added.ema_period));
        assert_eq!(workspace.history.steps(), steps);

        workspace.apply_indicator_action(chart, &Action::ToggleVisible(ema));
        workspace.apply_indicator_action(chart, &Action::EmaPeriod(200));
        assert_eq!(workspace.history.steps(), steps + 2);

        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].indicators.ema_period, added.ema_period);
        assert!(BuiltIn::Ema.hidden(&workspace.charts[0].indicators));
        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].indicators, added);
    }

    #[test]
    fn agent_script_changes_are_undoable_and_only_real_changes_take_a_step() {
        use degenview_pine::compiler::program::InputValue;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart_id = workspace.add_chart_for(&btc, &ctx).chart_id;
        let base = workspace.history.steps();

        let inputs = HashMap::from([("len".to_owned(), InputValue::Int(50))]);
        let script = NewScript {
            inputs: inputs.clone(),
            visible: false,
            ..NewScript::new(Some("s1".into()), "SMA", "src")
        };
        assert_eq!(workspace.insert_script(999, script.clone()), None);
        let id = workspace
            .insert_script(chart_id, script)
            .expect("market chart");
        let instance = |workspace: &ChartWorkspace| {
            workspace
                .pine_instance_views(chart_id, None, false)
                .unwrap()
                .into_iter()
                .map(|view| view.instance)
                .collect::<Vec<_>>()
        };
        let applied = instance(&workspace);
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].script_id.as_deref(), Some("s1"));
        assert!(!applied[0].visible);
        assert_eq!(applied[0].input_values(), inputs);

        // Saying what is already true is not a change, so it is not an undo step.
        let change = |id, inputs: &HashMap<String, InputValue>, visible| {
            let change = ScriptChange {
                inputs: Some(inputs.clone()),
                visible: Some(visible),
                ..ScriptChange::default()
            };
            ScriptCommand::Change(id, change)
        };
        assert_eq!(
            workspace.edit_script(chart_id, &change(id, &inputs, false)),
            Some(false)
        );
        assert_eq!(workspace.history.steps(), base + 1);
        assert_eq!(
            workspace.edit_script(chart_id, &ScriptCommand::show(99, true)),
            None
        );
        assert_eq!(
            workspace.edit_script(chart_id, &change(id, &HashMap::new(), true)),
            Some(true)
        );
        assert!(instance(&workspace)[0].visible);
        assert!(instance(&workspace)[0].inputs.is_empty());

        let remove = ScriptCommand::Remove(id);
        assert_eq!(workspace.edit_script(chart_id, &remove), Some(true));
        assert_eq!(workspace.edit_script(chart_id, &remove), None);
        assert!(instance(&workspace).is_empty());

        workspace.undo(&eframe::egui::Context::default());
        assert_eq!(instance(&workspace).len(), 1);
        workspace.undo(&eframe::egui::Context::default());
        assert!(!instance(&workspace)[0].visible);
        assert_eq!(instance(&workspace)[0].input_values(), inputs);
        workspace.undo(&eframe::egui::Context::default());
        assert!(instance(&workspace).is_empty());
    }

    #[test]
    fn mcp_chart_control_changes_timeframe_type_and_removes_charts() {
        use crate::model::ChartType;
        use degenview_market_core::Timeframe;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let gecko = workspace
            .add_chart_for(&InstrumentId::new(DataSource::CoinGecko, "bitcoin"), &ctx)
            .chart_id;

        let before = workspace.timeframe();
        assert!(
            !workspace.set_timeframe_for_mcp(before, &ctx),
            "same timeframe is a no-op"
        );
        let other = if before == Timeframe::WEEK_1 {
            Timeframe::DAY_1
        } else {
            Timeframe::WEEK_1
        };
        assert!(workspace.set_timeframe_for_mcp(other, &ctx));
        assert_eq!(workspace.timeframe(), other);

        assert_eq!(
            workspace.set_chart_type_for_mcp(btc, ChartType::Renko),
            Ok(true)
        );
        assert_eq!(
            workspace.set_chart_type_for_mcp(btc, ChartType::Renko),
            Ok(false)
        );
        let summary = workspace
            .chart_summaries()
            .into_iter()
            .find(|chart| chart.id == btc)
            .unwrap();
        assert_eq!(summary.chart_type, ChartType::Renko);
        // CoinGecko reports no volume, so volume candles are refused with the reason.
        assert!(matches!(
            workspace.set_chart_type_for_mcp(gecko, ChartType::VolumeCandles),
            Err(crate::workspace::ChartTypeError::Unsupported(_))
        ));
        assert_eq!(
            workspace.set_chart_type_for_mcp(999, ChartType::Bars),
            Err(crate::workspace::ChartTypeError::NoSuchChart)
        );

        assert!(workspace.remove_market_chart(btc));
        assert!(!workspace.remove_market_chart(btc));
        assert_eq!(workspace.chart_count(), 1);
    }

    #[test]
    fn remove_indicator_takes_it_off_and_reports_when_it_was_not_there() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        assert_eq!(
            workspace
                .remove_indicator(btc, BuiltIn::Bollinger)
                .unwrap()
                .0,
            RemoveOutcome::NotApplied
        );
        workspace
            .apply_indicator(btc, BuiltIn::Bollinger, None)
            .unwrap();
        // A hidden indicator is still applied, so it can be removed.
        BuiltIn::Bollinger.toggle_visible(&mut workspace.charts[0].indicators);
        let (outcome, config) = workspace.remove_indicator(btc, BuiltIn::Bollinger).unwrap();
        assert_eq!(outcome, RemoveOutcome::Removed);
        assert!(!config.show_bollinger);
        assert_eq!(
            workspace
                .remove_indicator(btc, BuiltIn::Bollinger)
                .unwrap()
                .0,
            RemoveOutcome::NotApplied
        );
        assert_eq!(
            workspace.remove_indicator(999, BuiltIn::Bollinger),
            Err(IndicatorError::NoSuchChart)
        );
    }

    #[test]
    fn apply_indicator_adds_updates_and_validates() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;

        let (outcome, config) = workspace
            .apply_indicator(btc, BuiltIn::Bollinger, None)
            .unwrap();
        assert_eq!(outcome, IndicatorOutcome::Added);
        assert!(config.show_bollinger);
        assert_eq!(
            workspace
                .apply_indicator(btc, BuiltIn::Bollinger, None)
                .unwrap()
                .0,
            IndicatorOutcome::AlreadyApplied
        );

        // EMA: added with a period, then re-configured; an unknown period changes nothing.
        let (outcome, config) = workspace
            .apply_indicator(btc, BuiltIn::Ema, Some(50))
            .unwrap();
        assert_eq!((outcome, config.ema_period), (IndicatorOutcome::Added, 50));
        let (outcome, config) = workspace
            .apply_indicator(btc, BuiltIn::Ema, Some(200))
            .unwrap();
        assert_eq!(
            (outcome, config.ema_period),
            (IndicatorOutcome::Updated, 200)
        );
        assert_eq!(
            workspace.apply_indicator(btc, BuiltIn::Ema, Some(21)),
            Err(IndicatorError::InvalidEmaPeriod)
        );
        assert_eq!(workspace.chart_summaries()[0].indicators.ema_period, 200);

        // Only EMA takes a parameter.
        assert_eq!(
            workspace.apply_indicator(btc, BuiltIn::TrendFlips, Some(20)),
            Err(IndicatorError::NoParameters)
        );
        assert!(!workspace.chart_summaries()[0].indicators.show_trend_flips);

        // A hidden indicator is shown again by applying it.
        BuiltIn::Bollinger.toggle_visible(&mut workspace.charts[0].indicators);
        assert!(workspace.charts[0].indicators.hide_bollinger);
        assert_eq!(
            workspace
                .apply_indicator(btc, BuiltIn::Bollinger, None)
                .unwrap()
                .0,
            IndicatorOutcome::Updated
        );
        assert!(!workspace.charts[0].indicators.hide_bollinger);

        assert_eq!(
            workspace.apply_indicator(999, BuiltIn::Bollinger, None),
            Err(IndicatorError::NoSuchChart)
        );
    }

    #[test]
    fn rsi_is_the_bundled_pane_indicator_applied_once_and_shown_again() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let rsi = bundled::find("rsi").unwrap();

        assert_eq!(
            workspace.remove_bundled_indicator(btc, rsi),
            Ok(RemoveOutcome::NotApplied)
        );
        assert_eq!(
            workspace.apply_bundled_indicator(btc, rsi),
            Ok(IndicatorOutcome::Added)
        );
        let chart = &workspace.charts[0];
        assert_eq!(chart.chart.pine_instances().len(), 1, "a pane, not a flag");
        assert_eq!(
            chart.chart.pine_instances()[0].script_id.as_deref(),
            Some("builtin:rsi")
        );
        assert_eq!(workspace.chart_summaries()[0].bundled_shown, ["rsi"]);
        assert_eq!(
            workspace.apply_bundled_indicator(btc, rsi),
            Ok(IndicatorOutcome::AlreadyApplied)
        );
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 1);

        // A hidden one is not drawn, still counts as on the chart, and applying shows it again.
        let instance = workspace.charts[0].chart.pine_instances()[0].id;
        workspace.charts[0].chart.set_pine_visible(instance, false);
        assert!(workspace.chart_summaries()[0].bundled_shown.is_empty());
        assert_eq!(
            workspace.apply_bundled_indicator(btc, rsi),
            Ok(IndicatorOutcome::Updated)
        );
        assert_eq!(workspace.chart_summaries()[0].bundled_shown, ["rsi"]);

        assert_eq!(
            workspace.remove_bundled_indicator(btc, rsi),
            Ok(RemoveOutcome::Removed)
        );
        assert!(workspace.charts[0].chart.pine_instances().is_empty());
        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 1);
        assert_eq!(
            workspace.apply_bundled_indicator(999, rsi),
            Err(IndicatorError::NoSuchChart)
        );
    }

    #[test]
    fn applying_a_bundled_indicator_counts_any_visible_copy() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let rsi = bundled::find("rsi").unwrap();
        // The picker adds another copy of a bundled indicator each time it is asked.
        assert!(
            workspace
                .apply_indicator_action(btc, &ui::chart::indicator_action::Action::AddBundled(rsi))
        );
        assert!(
            workspace
                .apply_indicator_action(btc, &ui::chart::indicator_action::Action::AddBundled(rsi))
        );
        let ids: Vec<u64> = workspace.charts[0]
            .chart
            .pine_instances()
            .iter()
            .map(|instance| instance.id)
            .collect();
        assert_eq!(ids.len(), 2);
        let visible = |workspace: &ChartWorkspace| -> Vec<bool> {
            workspace.charts[0]
                .chart
                .pine_instances()
                .iter()
                .map(|instance| instance.visible)
                .collect()
        };

        workspace.charts[0].chart.set_pine_visible(ids[0], false);
        assert_eq!(
            workspace.apply_bundled_indicator(btc, rsi),
            Ok(IndicatorOutcome::AlreadyApplied),
            "one is drawn: nothing to do"
        );
        assert_eq!(
            visible(&workspace),
            [false, true],
            "the hidden one stays hidden"
        );

        workspace.charts[0].chart.set_pine_visible(ids[1], false);
        assert_eq!(
            workspace.apply_bundled_indicator(btc, rsi),
            Ok(IndicatorOutcome::Updated)
        );
        assert_eq!(
            visible(&workspace),
            [true, false],
            "exactly one is shown again"
        );
        assert_eq!(workspace.charts[0].chart.pine_instances().len(), 2);
    }

    #[test]
    fn rsi_is_added_beside_the_panes_a_chart_already_has() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        for id in ["stochastic", "rsi", "macd"] {
            workspace
                .apply_bundled_indicator(btc, bundled::find(id).unwrap())
                .unwrap();
        }
        let ids: Vec<_> = workspace.charts[0]
            .chart
            .pine_instances()
            .iter()
            .filter_map(|instance| instance.script_id.clone())
            .collect();
        assert_eq!(ids, ["builtin:stochastic", "builtin:rsi", "builtin:macd"]);
    }

    /// A workspace restored from what `saved` holds, as a restart does.
    fn reopened(
        workspace: &ChartWorkspace,
        saved: crate::workspace::PersistedWorkspace,
        ctx: &egui::Context,
    ) -> ChartWorkspace {
        ChartWorkspace::restored(
            saved,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            ctx,
        )
    }

    #[test]
    fn a_layout_saved_with_the_old_rsi_flag_opens_with_the_rsi_pane() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        let btc = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        workspace.insert_script(
            btc,
            NewScript::new(
                Some("script".into()),
                "Mine",
                "//@version=6\nindicator(\"Mine\")\nplot(close)",
            ),
        );
        let mut saved = workspace.persisted();
        saved.charts[0].indicators.show_rsi = true;
        saved.charts[0].indicators.show_ema = true;

        let restored = reopened(&workspace, saved, &ctx);
        let chart = &restored.charts[0];
        let scripts: Vec<_> = chart
            .chart
            .pine_instances()
            .iter()
            .map(|instance| (instance.script_id.clone().unwrap(), instance.visible))
            .collect();
        assert_eq!(
            scripts,
            [
                ("script".to_owned(), true),
                ("builtin:rsi".to_owned(), true)
            ],
            "the user's script is kept and the RSI is a pane beside it"
        );
        assert!(!chart.indicators.show_rsi, "the flag is spent");
        assert!(chart.indicators.show_ema, "the other built-ins stay");

        // Saved again it holds the pane and no flag, so the next open adds nothing.
        let saved_again = restored.persisted();
        assert!(!saved_again.charts[0].indicators.show_rsi);
        let reopened_again = reopened(&restored, saved_again, &ctx);
        assert_eq!(reopened_again.charts[0].chart.pine_instances().len(), 2);

        // A flag another build wrote back beside the pane does not add a second one.
        let mut mixed = restored.persisted();
        mixed.charts[0].indicators.show_rsi = true;
        let reopened_mixed = reopened(&restored, mixed, &ctx);
        assert_eq!(reopened_mixed.charts[0].chart.pine_instances().len(), 2);
    }

    #[test]
    fn an_rsi_hidden_with_its_eye_opens_as_a_hidden_pane() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(5);
        workspace.add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx);
        let mut saved = workspace.persisted();
        saved.charts[0].indicators.show_rsi = true;
        saved.charts[0].indicators.hide_rsi = true;

        let restored = reopened(&workspace, saved, &ctx);
        let instances = restored.charts[0].chart.pine_instances();
        assert_eq!(instances.len(), 1);
        assert!(!instances[0].visible);
        assert!(!restored.charts[0].indicators.hide_rsi);
    }

    #[test]
    fn a_line_chart_takes_no_indicator() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(6);
        for (source, symbol) in [
            (DataSource::Polymarket, "some-market"),
            (DataSource::Kalshi, "some-event"),
            (DataSource::CoinMarketCap, "fear-greed"),
        ] {
            let market = workspace
                .add_chart_for(&InstrumentId::new(source, symbol), &ctx)
                .chart_id;
            for kind in BuiltIn::ALL {
                assert_eq!(
                    workspace.apply_indicator(market, kind, None),
                    Err(IndicatorError::UnsupportedOnLineChart),
                    "{kind:?} on {source:?}"
                );
            }
            assert_eq!(
                workspace.insert_script(
                    market,
                    NewScript::new(
                        Some("s".into()),
                        "S",
                        "//@version=6\nindicator(\"S\")\nplot(close)",
                    ),
                ),
                None
            );
            assert!(!workspace.history.can_undo(), "nothing was recorded");
        }
    }

    #[test]
    fn indicators_stay_on_their_own_chart_and_persist() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(8);
        let a = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let b = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        workspace
            .apply_indicator(a, BuiltIn::Bollinger, None)
            .unwrap();
        let persisted = workspace.persisted();
        let of = |id| {
            persisted
                .charts
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .indicators
        };
        assert!(of(a).show_bollinger);
        assert!(!of(b).show_bollinger);
    }

    #[test]
    fn only_what_a_person_added_counts_as_recently_used() {
        use crate::model::indicators::catalog::EntryKey;
        use crate::ui::chart::indicator_action::Action;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let chart = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let macd = crate::model::pine::bundled::find("macd").unwrap();
        let recents =
            |workspace: &ChartWorkspace| workspace.store.lock().unwrap().recent_indicators();

        // The calls the MCP tools make, and an add that is refused.
        workspace
            .apply_indicator(chart, BuiltIn::Bollinger, None)
            .unwrap();
        workspace.insert_script(
            chart,
            NewScript::new(Some("s1".into()), "One", "indicator(\"One\")\nplot(close)"),
        );
        assert!(!workspace.apply_indicator_action(999, &Action::AddBundled(macd)));
        assert!(!workspace.apply_indicator_action(999, &Action::Add(BuiltIn::Ema)));
        assert_eq!(recents(&workspace), []);

        assert!(workspace.apply_indicator_action(chart, &Action::AddBundled(macd)));
        assert!(workspace.apply_indicator_action(chart, &Action::Add(BuiltIn::Ema)));
        assert_eq!(
            recents(&workspace),
            [EntryKey::Native(BuiltIn::Ema), EntryKey::Bundled("macd")]
        );
    }

    #[test]
    fn indicator_actions_apply_to_the_chart_they_name_only() {
        use crate::ui::chart::indicator_action::Action;
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let a = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        let b = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        let macd = crate::model::pine::bundled::find("macd").unwrap();

        assert!(workspace.apply_indicator_action(b, &Action::AddBundled(macd)));
        let scripts = |workspace: &ChartWorkspace, id: u64| -> Vec<Option<String>> {
            workspace
                .charts
                .iter()
                .find(|chart| chart.id == id)
                .unwrap()
                .chart
                .pine_instances()
                .iter()
                .map(|instance| instance.script_id.clone())
                .collect()
        };
        assert_eq!(scripts(&workspace, b), [Some("builtin:macd".to_owned())]);
        assert!(scripts(&workspace, a).is_empty());

        // A native one flips its flag, and takes it off again.
        assert!(workspace.apply_indicator_action(a, &Action::Add(BuiltIn::Bollinger)));
        assert!(workspace.charts[0].indicators.show_bollinger);
        assert!(workspace.apply_indicator_action(a, &Action::Remove(BuiltIn::Bollinger)));
        assert!(!workspace.charts[0].indicators.show_bollinger);

        // Opening a window changes nothing on the chart; neither does a missing chart.
        assert!(!workspace.apply_indicator_action(a, &Action::OpenIndicatorSettings));
        assert!(!workspace.apply_indicator_action(999, &Action::Add(BuiltIn::Bollinger)));
        assert!(!workspace.apply_indicator_action(999, &Action::AddBundled(macd)));

        // A line chart takes nothing.
        let line = workspace
            .add_chart_for(
                &InstrumentId::new(DataSource::Polymarket, "some-market"),
                &ctx,
            )
            .chart_id;
        assert!(!workspace.apply_indicator_action(line, &Action::AddBundled(macd)));
        assert!(!workspace.apply_indicator_action(line, &Action::Add(BuiltIn::Bollinger)));
        assert!(
            !workspace
                .charts
                .iter()
                .any(|c| c.id == line && c.indicators.show_bollinger)
        );
    }

    #[test]
    fn hiding_reordering_and_pane_buttons_are_undo_steps() {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(7);
        let btc = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let chart_id = workspace.add_chart_for(&btc, &ctx).chart_id;
        let first = workspace
            .insert_script(chart_id, NewScript::new(None, "A", "plot(close)"))
            .unwrap();
        let second = workspace
            .insert_script(chart_id, NewScript::new(None, "B", "plot(close)"))
            .unwrap();
        let order = |workspace: &ChartWorkspace| {
            workspace.charts[0]
                .chart
                .pine_instances()
                .iter()
                .map(|instance| instance.id)
                .collect::<Vec<_>>()
        };
        let base = workspace.history.steps();

        workspace.toggle_script(chart_id, first);
        assert!(!workspace.charts[0].chart.pine_instances()[0].visible);
        assert_eq!(workspace.history.steps(), base + 1);

        let moved = ScriptCommand::MoveTo(second, 0);
        assert_eq!(workspace.edit_script(chart_id, &moved), Some(true));
        assert_eq!(order(&workspace), [second, first]);
        assert_eq!(workspace.edit_script(chart_id, &moved), Some(false));
        assert_eq!(workspace.history.steps(), base + 2);

        workspace.undo(&ctx);
        assert_eq!(order(&workspace), [first, second]);
        workspace.undo(&ctx);
        assert!(workspace.charts[0].chart.pine_instances()[0].visible);
    }

    #[test]
    fn a_chart_shows_own_data_through_its_market_or_a_compared_one() {
        let mut workspace = empty_workspace(1);
        let ctx = eframe::egui::Context::default();
        let bitcoin = InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let sales = InstrumentId::new(DataSource::Custom, "SALES");
        let chart = workspace.add_chart_for(&bitcoin, &ctx).chart_id;
        let own = workspace.add_chart_for(&sales, &ctx).chart_id;

        assert!(!workspace.shows_own_data(chart));
        assert!(workspace.shows_own_data(own));
        assert!(!workspace.shows_own_data(99));
        let formula = InstrumentId::new(DataSource::Formula, "CUSTOM:SALES/BINANCE:BTCUSDT");
        let ratio = workspace.add_chart_for(&formula, &ctx).chart_id;
        assert!(workspace.shows_own_data(ratio));
        workspace.add_overlay(chart, sales, None).expect("compared");
        assert!(workspace.shows_own_data(chart));
    }
}
