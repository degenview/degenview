//! The strategy report panel, docked under a chart tab's charts: which chart and strategy it shows,
//! and what it reads of that strategy's runs.
//!
//! The report is the chart card's run of the instance as it is applied now
//! (`ChartCard::current_pine_status`), read every frame, so a change of inputs, a new bar or a new
//! run shows at once and a run of another market or timeframe never does; nothing is computed
//! here. Which chart and strategy it shows is kept for the session only, like the logs pane's.

use crate::host::pine::chart::InstanceStatus;
use crate::i18n::tr;
use crate::model::IndicatorKey;
use crate::pine_studio::drawer::Coverage;
use crate::ui::chart::indicator_action::Action;
use crate::ui::pine::logs_view::ScriptEntry;
use crate::ui::pine::strategy_report_view::{self as report_view, Header, ReportAction, Shown};
use crate::ui::{ChartCard, ReplayGap};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::{Chart, displayed_candles};
use crate::workspace::pine::logs::script_entries;
use degenview_market_core::Timeframe;
use eframe::egui;

/// What the open panel shows: it is closed while there is none.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::workspace) struct ReportTarget {
    pub(in crate::workspace) chart: u64,
    /// The strategy instance on that chart.
    pub(in crate::workspace) instance: u64,
}

/// The strategies on `card`, named as the logs pane names its scripts (a repeated name numbered),
/// a hidden one said to be hidden.
pub(in crate::workspace) fn strategy_entries(card: &ChartCard) -> Vec<ScriptEntry> {
    let instances = card.pine_instances();
    script_entries(instances)
        .into_iter()
        .zip(instances)
        .filter(|(_, instance)| card.declaration(instance).strategy)
        .map(|(entry, instance)| ScriptEntry {
            label: if instance.visible {
                entry.label
            } else {
                tr!("{name} (hidden)", name = entry.label)
            },
            id: entry.id,
        })
        .collect()
}

/// Whether instance `id` of `card` is a strategy, by its script's declaration.
pub(in crate::workspace) fn is_strategy(card: &ChartCard, id: u64) -> bool {
    card.pine_instances()
        .iter()
        .find(|instance| instance.id == id)
        .is_some_and(|instance| card.declaration(instance).strategy)
}

/// What the panel shows of the instance `id` on `chart`, drawn on `timeframe` and cut off at
/// `replay_ms` in a replay: the report of the run of the instance as it is applied now, or why
/// there is none.
pub(in crate::workspace) fn shown(
    chart: &Chart,
    timeframe: Timeframe,
    replay_ms: Option<i64>,
    id: u64,
) -> Shown<'_> {
    let card = &chart.chart;
    let Some(instance) = card.pine_instances().iter().find(|i| i.id == id) else {
        return Shown::Removed;
    };
    if !card.declaration(instance).strategy {
        return Shown::NotStrategy;
    }
    if !instance.visible {
        return Shown::Hidden;
    }
    // What the chart draws, which is what its scripts run over.
    let candles = displayed_candles(&chart.candles, replay_ms);
    if candles.is_empty() {
        // With no bars there is no run: one is worth waiting for only while bars are coming.
        let coming =
            chart.loading || chart.replay_gap(timeframe, replay_ms) == Some(ReplayGap::Loading);
        return if coming {
            Shown::Running
        } else {
            Shown::NoBars
        };
    }
    let (symbol, source) = (&chart.symbol, chart.source);
    let Some(status) = card.current_pine_status(instance, symbol, source, timeframe, candles)
    else {
        // A quick run is not worth blanking the panel for: what it replaces stays, marked as old.
        return card
            .outgoing_pine_status(id, symbol, source, timeframe, candles)
            .filter(|status| status.error.is_none())
            .and_then(|status| report_of(chart, status, false))
            .unwrap_or(Shown::Running);
    };
    match status.error {
        // A failed run leaves the last good one's figures on the chart; they are not this one's.
        Some(error) => Shown::Failed(&error.message),
        None => report_of(chart, status, true).unwrap_or(Shown::NotStrategy),
    }
}

/// The report in `status`, a run of a script on `chart`, if it has one.
fn report_of<'a>(chart: &Chart, status: InstanceStatus<'a>, current: bool) -> Option<Shown<'a>> {
    status.output.strategy.as_ref()?;
    Some(Shown::Report {
        visual: status.output,
        coverage: Coverage::of(status.output, status.bars, false)
            .map(|coverage| coverage.with_magnifier(status.magnifier)),
        daily: chart.chart.daily_grid(&chart.symbol, chart.source),
        current,
    })
}

impl ChartWorkspace {
    /// Opens the panel on `instance` of `chart_id`. An open panel is only pointed elsewhere, never
    /// opened twice.
    pub(in crate::workspace) fn open_strategy_report(&mut self, chart_id: u64, instance: u64) {
        self.context.report = Some(ReportTarget {
            chart: chart_id,
            instance,
        });
    }

    /// What the panel shows now, `None` while it is closed or its chart is gone.
    pub(in crate::workspace) fn report_shown(&self) -> Option<Shown<'_>> {
        let target = self.context.report?;
        let chart = &self.charts[self.chart_index(target.chart)?];
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        let replay_ms = self.replay.cut_for(chart, self.shared_timeframe);
        Some(shown(chart, timeframe, replay_ms, target.instance))
    }

    pub(in crate::workspace) fn show_report_panel(&mut self, ui: &mut egui::Ui) {
        let Some(target) = self.context.report else {
            return;
        };
        let Some(index) = self.chart_index(target.chart) else {
            return;
        };
        let chart = &self.charts[index];
        let market = chart.market_title(self.shared_timeframe);
        let strategies = strategy_entries(&chart.chart);
        let Some(body) = self.report_shown() else {
            return;
        };
        let header = Header {
            market: &market,
            strategies: &strategies,
            selected: Some(target.instance),
            has_settings: is_strategy(&chart.chart, target.instance),
        };
        if let Some(action) = report_view::show(ui, &header, body) {
            self.apply_report_action(action);
        }
    }

    pub(in crate::workspace) fn apply_report_action(&mut self, action: ReportAction) {
        let Some(target) = self.context.report else {
            return;
        };
        match action {
            ReportAction::Close => self.context.report = None,
            ReportAction::Select(id) => self.open_strategy_report(target.chart, id),
            ReportAction::Properties { anchor } => {
                self.open_strategy_properties(target.chart, target.instance, anchor);
            }
            ReportAction::ShowTrade(time_ms) => self.scroll_chart_to(target.chart, time_ms),
            ReportAction::Unhide => {
                let toggle = Action::ToggleVisible(IndicatorKey::Script(target.instance));
                self.apply_indicator_action(target.chart, &toggle);
            }
        }
    }
}

#[cfg(test)]
mod tests;
