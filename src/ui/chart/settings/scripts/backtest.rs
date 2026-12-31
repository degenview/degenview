//! The Scripts page's Backtest section: the report of each strategy running on the chart, and what
//! stands in its place while there is none of the strategy as it is applied now.

use super::super::ChartSettingsContext;
use crate::i18n::tr;
use crate::model::pine::instance::PineInstance;
use crate::pine_studio::drawer;
use crate::ui::chart::card::ChartCard;
use crate::ui::kit;
use crate::ui::settings::card;
use crate::ui::theme;
use degenview_market_core::{DataSource, Kline, Timeframe};
use degenview_pine::compiler::program::VisualOutput;
use eframe::egui::{Sense, Ui, vec2};
use std::time::Duration;

/// How often a report being replaced is looked at again.
const REPLACED_CHECK: Duration = Duration::from_millis(100);
/// The room the loader stands in.
const RUNNING_HEIGHT: f32 = 120.0;

/// The market a chart draws, which is what its scripts run over.
#[derive(Clone, Copy)]
pub(crate) struct Market<'a> {
    pub(crate) symbol: &'a str,
    pub(crate) source: DataSource,
    pub(crate) timeframe: Timeframe,
    pub(crate) candles: &'a [Kline],
}

/// What the section shows of one strategy.
#[derive(Clone, Copy)]
pub(crate) enum Backtest<'a> {
    Report {
        visual: &'a VisualOutput,
        /// Whether it is the report of the strategy as it is applied now. Otherwise it is the one
        /// being replaced, kept up faded and untouchable for the moment a quick run takes.
        current: bool,
    },
    /// The strategy is running, and the last report was of something else (other inputs, another
    /// source, timeframe or market).
    Running,
    /// The last run stopped with this error. The figures of the last good one, which the chart
    /// keeps drawn, are not this one's.
    Failed(&'a str),
}

/// What there is to show of `instance` on a chart of `market`: `None` for a script that is no
/// strategy, and for one that does not run (switched off, or with no candles to run over).
pub(crate) fn of<'a>(
    card: &'a ChartCard,
    market: Market,
    instance: &PineInstance,
) -> Option<Backtest<'a>> {
    let Market {
        symbol,
        source,
        timeframe,
        candles,
    } = market;
    if !instance.visible || candles.is_empty() || !card.declaration(instance).strategy {
        return None;
    }
    let report = |visual: &'a VisualOutput, current| {
        visual
            .strategy
            .is_some()
            .then_some(Backtest::Report { visual, current })
    };
    if let Some(status) = card.current_pine_status(instance, symbol, source, timeframe, candles) {
        return match status.error {
            Some(error) => Some(Backtest::Failed(&error.message)),
            None => report(status.output, true),
        };
    }
    let replaced = card
        .outgoing_pine_status(instance.id, symbol, source, timeframe, candles)
        .filter(|status| status.error.is_none())
        .and_then(|status| report(status.output, false));
    Some(replaced.unwrap_or(Backtest::Running))
}

/// One backtest per strategy running on the chart, so several never hide behind "the first one".
pub(super) fn section(ui: &mut Ui, c: &ChartSettingsContext, instances: &[PineInstance]) {
    let market = Market {
        symbol: c.symbol,
        source: c.source,
        timeframe: c.timeframe,
        candles: c.candles,
    };
    let backtests: Vec<(&PineInstance, Backtest)> = instances
        .iter()
        .filter_map(|instance| Some((instance, of(c.card, market, instance)?)))
        .collect();
    if backtests.is_empty() {
        return;
    }
    ui.add_space(20.0);
    card::section_title(ui, tr!("Backtest"), None);
    for (instance, backtest) in &backtests {
        // What is unfolded in one strategy's report is not in the next one's.
        ui.push_id(instance.id, |ui| {
            if backtests.len() > 1 {
                ui.label(kit::text(
                    &instance.name,
                    kit::size::SUBHEADLINE + 1.0,
                    kit::SEMIBOLD,
                    theme::text_secondary(),
                ));
            }
            show(ui, c, *backtest);
        });
        ui.add_space(8.0);
    }
}

fn show(ui: &mut Ui, c: &ChartSettingsContext, backtest: Backtest) {
    match backtest {
        Backtest::Report { visual, current } => {
            // A scope either way, so what is unfolded in the report stays so as it turns current.
            ui.scope(|ui| {
                if !current {
                    ui.disable();
                    // The wait that turns this into the loader is timed, so ask to be woken.
                    ui.ctx().request_repaint_after(REPLACED_CHECK);
                }
                let daily = c.card.daily_grid(c.symbol, c.source);
                drawer::report_content(ui, Some(visual), daily);
            });
        }
        Backtest::Running => {
            let size = vec2(ui.available_width(), RUNNING_HEIGHT);
            let (area, _) = ui.allocate_exact_size(size, Sense::hover());
            kit::loading::message(ui, area, tr!("Evaluating…"));
        }
        Backtest::Failed(error) => {
            ui.label(kit::text(
                tr!("Script stopped with an error"),
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_primary(),
            ));
            ui.label(kit::text(
                error,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            ));
        }
    }
}
