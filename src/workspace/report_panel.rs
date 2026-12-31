//! The strategy report under the charts, as TradingView's: the figures, equity curve and trades of
//! a strategy on the focused chart. It opens when a strategy is added and from a strategy's menu,
//! and can have the chart load more history for the strategy to run over. From the editor it also
//! lists the `alert()` calls an indicator fired.

use super::ChartWorkspace;
use crate::i18n::tr;
use crate::pine_studio::drawer::{self, Coverage};
use crate::ui::icons::{self, Icon};
use crate::ui::{self, kit};
use degenview_market_core::market::history::{FULL_CANDLES, SCRIPT_DEPTH};
use eframe::egui;
use serde::{Deserialize, Serialize};

/// The history asked for beyond the usual, in the steps the button takes it to.
const DEEPER: [usize; 2] = [20_000, FULL_CANDLES];
const MIN_HEIGHT: f32 = 160.0;
/// The room the charts keep above the report.
const MIN_CHARTS: f32 = 200.0;
const DEFAULT_HEIGHT: f32 = 300.0;
const CLOSE: f32 = 22.0;

/// An open report panel, as the session saves it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PersistedReport {
    /// The history asked for.
    pub bars: usize,
}

#[derive(Default)]
pub(super) struct ReportPanel {
    open: bool,
    /// The history asked for; 0 for what scripts run over anyway.
    bars: usize,
    /// The strategy chosen; the focused chart's first where it has none of this id.
    strategy: Option<u64>,
}

impl ReportPanel {
    pub(super) fn restored(saved: Option<PersistedReport>) -> Self {
        Self {
            open: saved.is_some(),
            bars: saved.map_or(0, |saved| saved.bars.min(FULL_CANDLES)),
            strategy: None,
        }
    }

    pub(super) fn persisted(&self) -> Option<PersistedReport> {
        self.open.then_some(PersistedReport { bars: self.bars })
    }

    /// Opens on `strategy`, or on the one already chosen.
    pub(super) fn open(&mut self, strategy: Option<u64>) {
        self.open = true;
        self.strategy = strategy.or(self.strategy);
    }
}

#[derive(Default)]
struct Asked {
    strategy: Option<u64>,
    more: Option<usize>,
    close: bool,
}

impl ChartWorkspace {
    /// The scripts of the focused chart that have something to report, with their names: its
    /// strategies first, then the indicators that fired `alert()`.
    fn focused_reports(&self) -> Vec<(u64, String)> {
        let Some(chart) = self.focused_market_chart() else {
            return Vec::new();
        };
        let card = &chart.chart;
        let (strategies, others): (Vec<_>, Vec<_>) = card
            .pine_instances()
            .iter()
            .partition(|instance| card.declaration(instance).strategy);
        let alerting = others.into_iter().filter(|instance| {
            card.pine_status(instance.id)
                .is_some_and(|status| !status.output.alerts.is_empty())
        });
        strategies
            .into_iter()
            .chain(alerting)
            .map(|instance| (instance.id, instance.name.clone()))
            .collect()
    }

    /// Has the focused chart load the history the report asks for, and no other chart.
    fn ask_report_history(&mut self) {
        let focused = self.resolved_focused_id();
        let wanted = if self.report.open {
            self.report.bars
        } else {
            0
        };
        for chart in &mut self.charts {
            chart.wanted_depth = if Some(chart.id) == focused { wanted } else { 0 };
        }
    }

    /// The panel. Drawn after the side panels, so it spans the charts only.
    pub(super) fn show_report_panel(&mut self, ui: &mut egui::Ui) {
        self.ask_report_history();
        if !self.report.open {
            return;
        }
        let strategies = self.focused_reports();
        let shown = strategies
            .iter()
            .find(|(id, _)| Some(*id) == self.report.strategy)
            .or_else(|| strategies.first())
            .cloned();
        let max = (ui.available_height() - MIN_CHARTS).max(MIN_HEIGHT);
        let mut asked = Asked::default();
        egui::Panel::bottom(egui::Id::unique(("strategy_report", self.id)))
            .resizable(true)
            .default_size(DEFAULT_HEIGHT.min(max))
            .min_size(MIN_HEIGHT)
            .max_size(max)
            .frame(egui::Frame::new().fill(ui::theme::chrome()))
            .show(ui, |ui| {
                ui.take_available_space();
                self.report_body(ui, &strategies, shown.as_ref(), &mut asked);
            });
        if let Some(strategy) = asked.strategy {
            self.report.strategy = Some(strategy);
        }
        if let Some(bars) = asked.more {
            self.report.bars = bars;
        }
        if asked.close {
            self.report.open = false;
        }
    }

    fn report_body(
        &self,
        ui: &mut egui::Ui,
        strategies: &[(u64, String)],
        shown: Option<&(u64, String)>,
        asked: &mut Asked,
    ) {
        let chart = self.focused_market_chart();
        let run = chart.zip(shown).and_then(|(chart, (id, _))| {
            let (output, bars) = chart.chart.pine_computed_of(*id)?;
            Some((chart, output, bars))
        });
        let coverage = run.and_then(|(chart, output, bars)| {
            let ran = output.strategy.as_ref()?.equity.len();
            let bars = &bars[..ran.min(bars.len())];
            Some(Coverage {
                bars: bars.len(),
                from_ms: bars.first()?.open_time,
                to_ms: bars.last()?.open_time,
                loading: chart.is_loading_older() && chart.candles.len() < chart.wanted_depth,
            })
        });
        let daily = run.and_then(|(chart, ..)| chart.chart.daily_grid(&chart.symbol, chart.source));
        let more = chart
            .filter(|chart| chart.has_older_history())
            .and_then(|chart| {
                let held = chart
                    .candles
                    .len()
                    .max(chart.wanted_depth)
                    .max(SCRIPT_DEPTH);
                DEEPER.into_iter().find(|step| *step > held)
            });
        let more_label = tr!("Load more bars");
        let more_width = more.map_or(0.0, |_| kit::push_button_width(ui, None, more_label) + 8.0);
        let picker = (strategies.len() > 1).then(|| {
            let names: Vec<String> = strategies.iter().map(|(_, name)| name.clone()).collect();
            let width = kit::fitted_picker_width(ui, 0.0, &names);
            (names, width)
        });
        let picker_width = picker.as_ref().map_or(0.0, |(_, width)| width + 8.0);
        let name = match shown {
            Some((_, name)) if picker.is_none() => name.as_str(),
            _ => "",
        };
        drawer::report(
            ui,
            drawer::ReportRun {
                visual: run.map(|(_, output, _)| output),
                coverage,
                daily,
                applied: shown.is_some(),
            },
            name,
            picker_width + more_width + CLOSE,
            |ui| {
                if let (Some((names, width)), Some((id, _))) = (&picker, shown) {
                    let selected = strategies
                        .iter()
                        .position(|(candidate, _)| candidate == id)
                        .unwrap_or_default();
                    if let Some(index) = kit::menu_picker_fitted(ui, *width, names, selected, true)
                    {
                        asked.strategy = strategies.get(index).map(|(id, _)| *id);
                    }
                    ui.add_space(6.0);
                }
                if let Some(step) = more {
                    if kit::push_button(ui, None, more_label, true).clicked() {
                        asked.more = Some(step);
                    }
                    ui.add_space(6.0);
                }
                let (rect, response) =
                    ui.allocate_exact_size(egui::Vec2::splat(CLOSE), egui::Sense::click());
                let response = response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr!("Hide panel"));
                if response.hovered() {
                    ui.painter().rect_filled(rect, 5.0, ui::theme::ink(14));
                }
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(10.0)),
                    Icon::Xmark,
                    ui::theme::text_secondary(),
                );
                asked.close = ui::accessibility::label(response, tr!("Hide panel")).clicked();
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pine::command::NewScript;
    use crate::workspace::test_support::empty_workspace;
    use degenview_market_core::{DataSource, InstrumentId};

    fn chart(workspace: &mut ChartWorkspace, symbol: &str) -> u64 {
        let instrument = InstrumentId::new(DataSource::Binance, symbol);
        workspace
            .add_chart_for(&instrument, &egui::Context::default())
            .chart_id
    }

    #[test]
    fn adding_a_strategy_opens_the_report_and_adding_an_indicator_does_not() {
        let mut workspace = empty_workspace(7);
        let chart = chart(&mut workspace, "BTCUSDT");
        let indicator = "//@version=6\nindicator(\"I\")\nplot(close)\n";
        workspace.add_script(chart, NewScript::new(None, "I", indicator));
        assert_eq!(workspace.report.persisted(), None);

        let strategy = "//@version=6\nstrategy(\"S\")\nplot(close)\n";
        workspace.add_script(chart, NewScript::new(None, "S", strategy));
        assert!(workspace.report.persisted().is_some());
        assert!(workspace.report.strategy.is_some(), "on the strategy added");
    }

    #[test]
    fn the_open_report_asks_the_focused_chart_alone_for_the_history_asked_for() {
        let mut workspace = empty_workspace(7);
        let btc = chart(&mut workspace, "BTCUSDT");
        let eth = chart(&mut workspace, "ETHUSDT");
        workspace.focused = Some(btc);
        let wanted = |workspace: &ChartWorkspace, id: u64| {
            workspace
                .charts
                .iter()
                .find(|chart| chart.id == id)
                .map(|chart| chart.wanted_depth)
        };
        workspace.report = ReportPanel::restored(Some(PersistedReport { bars: 20_000 }));
        workspace.ask_report_history();
        assert_eq!(wanted(&workspace, btc), Some(20_000));
        assert_eq!(wanted(&workspace, eth), Some(0));

        workspace.focused = Some(eth);
        workspace.ask_report_history();
        assert_eq!(wanted(&workspace, btc), Some(0));
        assert_eq!(wanted(&workspace, eth), Some(20_000));

        workspace.report.open = false;
        workspace.ask_report_history();
        assert_eq!(wanted(&workspace, eth), Some(0), "closed, it asks nothing");
    }
}
