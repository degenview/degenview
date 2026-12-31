//! What a chart studies its market with: the built-in indicators and the scripts put on it. They
//! are the chart's, not the market's. A market that takes none (a prediction market, a
//! CoinMarketCap gauge) does not take them away: they wait, unseen and not running, until the
//! chart shows a market that takes them.

use super::Chart;
use crate::model::IndicatorConfig;
use crate::model::pine::instance::PineInstance;

pub(in crate::workspace) struct Studies {
    indicators: IndicatorConfig,
    scripts: Vec<PineInstance>,
}

impl Chart {
    /// Fits the indicators and scripts to the market the chart was just given: puts them aside on
    /// one that takes none, and puts back those that waited on one that does.
    pub(super) fn fit_studies(&mut self) {
        if self.source.takes_indicators() {
            if let Some(waiting) = self.waiting_studies.take() {
                self.indicators = waiting.indicators;
                self.chart.set_pine_instances(waiting.scripts);
            }
        } else if self.waiting_studies.is_none() {
            // Only the first such market puts them aside: from one to the next they go on waiting.
            self.waiting_studies = Some(Studies {
                indicators: std::mem::take(&mut self.indicators),
                scripts: self.chart.pine_instances().to_vec(),
            });
            self.chart.set_pine_instances(Vec::new());
        }
    }

    /// The indicators and scripts the chart has, on it or waiting: what is saved of it.
    pub(in crate::workspace) fn studies(&self) -> (IndicatorConfig, &[PineInstance]) {
        match &self.waiting_studies {
            Some(waiting) => (waiting.indicators, &waiting.scripts),
            None => (self.indicators, self.chart.pine_instances()),
        }
    }

    /// Lets `update` change the scripts the chart has, on it or waiting. Returns whether it
    /// changed any.
    pub(in crate::workspace) fn update_scripts(
        &mut self,
        mut update: impl FnMut(&mut PineInstance) -> bool,
    ) -> bool {
        let mut changed = self.chart.update_pine_instances(&mut update);
        for script in self.waiting_studies.iter_mut().flat_map(|w| &mut w.scripts) {
            changed |= update(script);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use crate::model::pine::instance::PineInstance;
    use crate::model::pine::script::SavedScript;
    use crate::model::watchlist::WatchlistInstrument;
    use crate::model::{DrawingCommand, IndicatorConfig};
    use crate::workspace::ChartWorkspace;
    use crate::workspace::chart::Chart;
    use crate::workspace::test_support::{
        chart_with_drawings, drawing_ids, empty_workspace, rectangle,
    };
    use degenview_market_core::DataSource;
    use eframe::egui;

    const GAUGE: (DataSource, &str) = (DataSource::CoinMarketCap, "fear-greed");
    const PREDICTION: (DataSource, &str) = (DataSource::Polymarket, "some-market");
    const BITCOIN: (DataSource, &str) = (DataSource::Binance, "BTCUSDT");
    const ETHER: (DataSource, &str) = (DataSource::Binance, "ETHUSDT");

    /// A Bitcoin chart with an EMA of 200 and a hidden script whose pane is a third high.
    fn studied() -> ChartWorkspace {
        let mut workspace = empty_workspace(1);
        chart_with_drawings(&mut workspace, BITCOIN.1, &[]);
        let chart = &mut workspace.charts[0];
        chart.indicators.show_ema = true;
        chart.indicators.ema_period = 200;
        let script = chart.chart.add_pine_instance(
            None,
            "Mine",
            "//@version=6\nindicator(\"Mine\")\nplot(close)",
        );
        let mut scripts = chart.chart.pine_instances().to_vec();
        for instance in scripts.iter_mut().filter(|instance| instance.id == script) {
            instance.visible = false;
            instance.pane.share = Some(0.33);
        }
        chart.chart.set_pine_instances(scripts);
        workspace
    }

    fn on_chart(chart: &Chart) -> (IndicatorConfig, Vec<PineInstance>) {
        (chart.indicators, chart.chart.pine_instances().to_vec())
    }

    fn show(workspace: &mut ChartWorkspace, (source, symbol): (DataSource, &str)) {
        let id = workspace.charts[0].id;
        let item = WatchlistInstrument::from_market(source, symbol, symbol);
        assert!(workspace.replace_chart_market(id, &item, None, &egui::Context::default()));
    }

    #[test]
    fn a_gauge_shown_in_passing_takes_no_indicator_off_the_chart() {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        for passing in [&[GAUGE][..], &[PREDICTION], &[GAUGE, PREDICTION, GAUGE]] {
            for market in passing {
                show(&mut workspace, *market);
                let chart = &workspace.charts[0];
                assert_eq!((chart.source, chart.symbol.as_str()), *market);
                assert_eq!(
                    on_chart(chart),
                    (IndicatorConfig::default(), Vec::new()),
                    "nothing is drawn or runs on {market:?}"
                );
            }
            show(&mut workspace, ETHER);
            assert_eq!(workspace.charts[0].symbol, ETHER.1);
            assert_eq!(on_chart(&workspace.charts[0]), had, "after {passing:?}");
        }
    }

    #[test]
    fn what_waits_behind_a_gauge_is_saved_and_opened_with_the_chart() {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        show(&mut workspace, GAUGE);
        let listed = workspace.chart_summaries().remove(0);
        assert!(listed.pine_instances.is_empty(), "nothing is applied");
        assert_eq!(listed.indicators, IndicatorConfig::default());
        // As the session stores it and iCloud carries it.
        let stored = serde_json::to_string(&workspace.persisted()).unwrap();
        let saved = serde_json::from_str(&stored).unwrap();

        let mut opened = ChartWorkspace::restored(
            saved,
            workspace.watchlist.clone(),
            workspace.quote_book.clone(),
            workspace.quote_coordinator.clone(),
            workspace.store.clone(),
            &egui::Context::default(),
        );
        assert_eq!(opened.charts[0].source, GAUGE.0);
        assert_eq!(
            on_chart(&opened.charts[0]),
            (IndicatorConfig::default(), Vec::new())
        );
        show(&mut opened, BITCOIN);
        assert_eq!(on_chart(&opened.charts[0]), had);
    }

    #[test]
    fn a_drawing_on_a_scripts_pane_waits_with_its_script() {
        let mut workspace = studied();
        let pane = workspace.charts[0].chart.pine_instances()[0].id;
        let mut drawing = rectangle(1, 100);
        drawing.set_pane(Some(pane));
        workspace
            .apply_drawing_commands(workspace.charts[0].id, vec![DrawingCommand::Add(drawing)]);
        show(&mut workspace, GAUGE);
        workspace.follow_shared_drawings();
        let stored = workspace.persisted().charts.remove(0);
        show(&mut workspace, BITCOIN);
        workspace.follow_shared_drawings();
        assert_eq!(drawing_ids(&workspace, stored.id), [1]);

        // And for the app started again while the gauge showed.
        let ctx = egui::Context::default();
        let mut reopened = empty_workspace(2);
        reopened
            .charts
            .push(Chart::restored(stored, workspace.shared_timeframe, &ctx));
        reopened.follow_shared_drawings();
        show(&mut reopened, BITCOIN);
        reopened.follow_shared_drawings();
        assert_eq!(drawing_ids(&reopened, reopened.charts[0].id), [1]);
    }

    #[test]
    fn a_script_saved_while_it_waits_comes_back_as_saved() {
        let mut workspace = studied();
        let mut scripts = workspace.charts[0].chart.pine_instances().to_vec();
        scripts[0].script_id = Some("mine".to_owned());
        workspace.charts[0].chart.set_pine_instances(scripts);
        show(&mut workspace, GAUGE);
        let saved = SavedScript {
            id: "mine".to_owned(),
            name: "Renamed".to_owned(),
            source: "//@version=6\nindicator(\"Mine\")\nplot(open)".to_owned(),
        };
        assert!(workspace.script_saved(&saved));
        assert!(!workspace.script_saved(&saved), "nothing left to change");
        assert!(workspace.charts[0].chart.pine_instances().is_empty());

        show(&mut workspace, BITCOIN);
        let script = &workspace.charts[0].chart.pine_instances()[0];
        assert_eq!(
            (&*script.source, &script.name),
            (&*saved.source, &saved.name)
        );
        assert!(!script.visible, "the person's own settings stay");
        assert_eq!(script.pane.share, Some(0.33));
    }

    #[test]
    fn a_setting_changed_on_a_gauge_does_not_replace_what_waits() {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        show(&mut workspace, GAUGE);
        workspace.charts[0].indicators.ema_period = 50;
        show(&mut workspace, PREDICTION);
        show(&mut workspace, BITCOIN);
        assert_eq!(on_chart(&workspace.charts[0]), had);
    }

    #[test]
    fn indicators_taken_off_do_not_come_back_from_an_earlier_visit() {
        let mut workspace = studied();
        show(&mut workspace, GAUGE);
        show(&mut workspace, BITCOIN);
        workspace.charts[0].indicators = IndicatorConfig::default();
        workspace.charts[0].chart.set_pine_instances(Vec::new());
        show(&mut workspace, GAUGE);
        show(&mut workspace, BITCOIN);
        assert_eq!(
            on_chart(&workspace.charts[0]),
            (IndicatorConfig::default(), Vec::new())
        );
    }

    #[test]
    fn undo_and_redo_across_a_gauge_keep_what_was_set_since() {
        let ctx = egui::Context::default();
        let mut workspace = studied();
        show(&mut workspace, GAUGE);
        show(&mut workspace, BITCOIN);
        // The period records no step of its own.
        workspace.charts[0].indicators.ema_period = 50;
        let had = on_chart(&workspace.charts[0]);
        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].source, GAUGE.0);
        assert!(workspace.charts[0].chart.pine_instances().is_empty());
        workspace.undo(&ctx);
        assert_eq!(workspace.charts[0].symbol, BITCOIN.1);
        assert_eq!(on_chart(&workspace.charts[0]), had);
        workspace.redo(&ctx);
        assert_eq!(workspace.charts[0].indicators, IndicatorConfig::default());
        workspace.redo(&ctx);
        assert_eq!(on_chart(&workspace.charts[0]), had);
    }

    #[test]
    fn a_layout_is_unsaved_after_a_gauge_only_while_the_gauge_shows() {
        let mut workspace = studied();
        let saved = workspace.layout_snapshot();
        show(&mut workspace, GAUGE);
        assert_ne!(workspace.layout_snapshot(), saved);
        show(&mut workspace, BITCOIN);
        assert_eq!(workspace.layout_snapshot(), saved);
    }
}
