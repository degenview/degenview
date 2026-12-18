//! The strategy report panel, docked under a chart tab's charts: which chart and strategy it shows,
//! and what it reads of that strategy's runs.
//!
//! The report is the chart card's run of the instance as it is applied now
//! (`ChartCard::current_pine_status`), read every frame, so a change of inputs, a new bar or a new
//! run shows at once and a run of another market or timeframe never does; nothing is computed
//! here. Which chart and strategy it shows is kept for the session only, like the logs pane's.

use crate::i18n::tr;
use crate::pine_studio::drawer::Coverage;
use crate::ui::ChartCard;
use crate::ui::pine::logs_view::ScriptEntry;
use crate::ui::pine::strategy_report_view::{self as report_view, Header, ReportAction, Shown};
use crate::workspace::ChartWorkspace;
use crate::workspace::chart::Chart;
use crate::workspace::pine::logs::script_entries;
use degenview_market_core::Timeframe;
use eframe::egui;

/// What the panel keeps between frames.
#[derive(Default)]
pub(in crate::workspace) struct ReportPane {
    /// The chart the panel shows, when open.
    pub(in crate::workspace) chart: Option<u64>,
    /// The strategy instance on that chart it shows.
    pub(in crate::workspace) instance: Option<u64>,
}

/// Whether the instance `id` on `card` declares a `strategy()`, which has a report. Read from the
/// declaration, so a hidden strategy (which does not run) is one too.
pub(in crate::workspace) fn is_strategy(card: &ChartCard, id: u64) -> bool {
    card.pine_instances()
        .iter()
        .find(|instance| instance.id == id)
        .is_some_and(|instance| card.declaration(instance).strategy)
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

/// What the panel shows of the instance `id` on `chart`, drawn on `timeframe`: the report of the
/// run of the instance as it is applied now, or why there is none.
pub(in crate::workspace) fn shown(chart: &Chart, timeframe: Timeframe, id: u64) -> Shown<'_> {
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
    let candles = &chart.candles;
    let Some(status) =
        card.current_pine_status(instance, &chart.symbol, chart.source, timeframe, candles)
    else {
        return Shown::Running;
    };
    match (&status.output.strategy, status.error) {
        // The figures up are the run's before, of other inputs or properties: this one failed.
        (_, Some(error)) if status.stale => Shown::Failed(&error.message),
        (Some(_), _) => {
            let magnifier = card.current_pine_magnifier(
                instance,
                &chart.symbol,
                chart.source,
                timeframe,
                candles,
            );
            let coverage = card
                .current_pine_computed(instance, &chart.symbol, chart.source, timeframe, candles)
                .and_then(|(output, bars)| Coverage::of(output, bars, false))
                .map(|coverage| coverage.with_magnifier(magnifier));
            Shown::Report(status.output, coverage)
        }
        (None, Some(error)) => Shown::Failed(&error.message),
        (None, None) => Shown::Running,
    }
}

impl ChartWorkspace {
    /// Opens the panel on `instance` of `chart_id`. An open panel is only pointed elsewhere, never
    /// opened twice.
    pub(in crate::workspace) fn open_strategy_report(&mut self, chart_id: u64, instance: u64) {
        self.context.report.chart = Some(chart_id);
        self.context.report.instance = Some(instance);
    }

    /// What the panel shows now, `None` while it is closed or its chart is gone.
    pub(in crate::workspace) fn report_shown(&self) -> Option<Shown<'_>> {
        let chart = &self.charts[self.chart_index(self.context.report.chart?)?];
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        Some(match self.context.report.instance {
            Some(id) => shown(chart, timeframe, id),
            None => Shown::Removed,
        })
    }

    pub(in crate::workspace) fn show_report_panel(&mut self, ui: &mut egui::Ui) {
        let Some(chart_id) = self.context.report.chart else {
            return;
        };
        let Some(index) = self.chart_index(chart_id) else {
            return;
        };
        let chart = &self.charts[index];
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        let market = format!("{} \u{b7} {}", chart.display_title(), timeframe.label());
        let strategies = strategy_entries(&chart.chart);
        let Some(body) = self.report_shown() else {
            return;
        };
        let has_settings = self
            .context
            .report
            .instance
            .is_some_and(|id| is_strategy(&chart.chart, id));
        let header = Header {
            market: &market,
            strategies: &strategies,
            selected: self.context.report.instance,
            has_settings,
        };
        let action = report_view::show(ui, &header, body);
        if let Some(action) = action {
            self.apply_report_action(action);
        }
    }

    pub(in crate::workspace) fn apply_report_action(&mut self, action: ReportAction) {
        match action {
            ReportAction::Close => self.context.report = ReportPane::default(),
            ReportAction::Select(id) => self.context.report.instance = Some(id),
            ReportAction::ShowTrade(span) => {
                if let Some(chart) = self.context.report.chart {
                    self.scroll_chart_to(chart, span);
                }
            }
            ReportAction::Properties { anchor } => {
                if let (Some(chart), Some(instance)) =
                    (self.context.report.chart, self.context.report.instance)
                {
                    self.open_strategy_properties(chart, instance, anchor);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
