//! What a chart studies its market with: the built-in indicators and the scripts put on it. They
//! are the chart's, not the market's. A market that gives indicators less than whole bars (a
//! prediction market has one value per bar, a CoinMarketCap gauge nothing) does not take the
//! others away: they wait, unseen and not running, until the chart shows a market they work on.

use super::Chart;
use crate::model::IndicatorConfig;
use crate::model::pine::instance::PineInstance;
use degenview_market_core::IndicatorFeed;

/// What a chart had when it came to a market that some of it does not work on.
pub(in crate::workspace) struct Studies {
    /// What the market shown gives: the indicators that work on it are the chart's own now, and
    /// what is held of them here is out of date.
    feed: IndicatorFeed,
    indicators: IndicatorConfig,
    scripts: Vec<PineInstance>,
}

impl Chart {
    /// Fits the indicators and scripts to the market the chart was just given: puts aside those
    /// that do not work on it, and puts back those that waited and do.
    pub(super) fn fit_studies(&mut self) {
        let feed = self.source.indicator_feed();
        let fitted = self
            .waiting_studies
            .as_ref()
            .map_or(IndicatorFeed::Bars, |waiting| waiting.feed);
        if feed == fitted {
            return;
        }
        let (indicators, scripts) = self.studies();
        let scripts = scripts.to_vec();
        self.indicators = IndicatorConfig::default().with_those_on(feed, &indicators);
        if self.source.takes_scripts() {
            self.waiting_studies = None;
            self.chart.set_pine_instances(scripts);
        } else {
            self.waiting_studies = Some(Studies {
                feed,
                indicators,
                scripts,
            });
            self.chart.set_pine_instances(Vec::new());
        }
    }

    /// The indicators and scripts the chart has, on it or waiting: what is saved of it.
    pub(in crate::workspace) fn studies(&self) -> (IndicatorConfig, &[PineInstance]) {
        match &self.waiting_studies {
            Some(waiting) => (
                waiting
                    .indicators
                    .with_those_on(waiting.feed, &self.indicators),
                &waiting.scripts,
            ),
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
    use crate::model::{BuiltIn, DrawingCommand, IndicatorConfig};
    use crate::ui::chart::indicator_action::Action;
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

    /// A Bitcoin chart with an EMA of 200, volume in a colour of its own, trend flips and a hidden
    /// script whose pane is a third high.
    fn studied() -> ChartWorkspace {
        let mut workspace = empty_workspace(1);
        chart_with_drawings(&mut workspace, BITCOIN.1, &[]);
        let chart = &mut workspace.charts[0];
        chart.indicators.show_ema = true;
        chart.indicators.ema_period = 200;
        chart.indicators.show_volume = true;
        chart.indicators.volume_up = Some([1, 2, 3, 255]);
        chart.indicators.show_trend_flips = true;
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

    /// What of [`studied`] draws and runs on `source`.
    fn drawn_on(source: DataSource) -> (IndicatorConfig, Vec<PineInstance>) {
        let mut indicators = IndicatorConfig::default();
        if source.is_prediction_market() {
            indicators.show_ema = true;
            indicators.ema_period = 200;
        }
        (indicators, Vec::new())
    }

    fn show(workspace: &mut ChartWorkspace, (source, symbol): (DataSource, &str)) {
        let id = workspace.charts[0].id;
        let item = WatchlistInstrument::from_market(source, symbol, symbol);
        assert!(workspace.replace_chart_market(id, &item, None, &egui::Context::default()));
    }

    #[test]
    fn a_market_shown_in_passing_takes_no_indicator_off_the_chart() {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        for passing in [&[GAUGE][..], &[PREDICTION], &[GAUGE, PREDICTION, GAUGE]] {
            for market in passing {
                show(&mut workspace, *market);
                let chart = &workspace.charts[0];
                assert_eq!((chart.source, chart.symbol.as_str()), *market);
                assert_eq!(
                    on_chart(chart),
                    drawn_on(market.0),
                    "only what {market:?} gives enough for"
                );
            }
            show(&mut workspace, ETHER);
            assert_eq!(workspace.charts[0].symbol, ETHER.1);
            assert_eq!(on_chart(&workspace.charts[0]), had, "after {passing:?}");
        }
    }

    #[test]
    fn what_waits_is_saved_and_opened_with_the_chart() {
        for passing in [GAUGE, PREDICTION] {
            saved_and_opened_on(passing);
        }
    }

    fn saved_and_opened_on(passing: (DataSource, &str)) {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        show(&mut workspace, passing);
        let listed = workspace.chart_summaries().remove(0);
        assert!(listed.pine_instances.is_empty(), "no script is applied");
        assert_eq!(listed.indicators, drawn_on(passing.0).0);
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
        assert_eq!(opened.charts[0].source, passing.0);
        assert_eq!(on_chart(&opened.charts[0]), drawn_on(passing.0));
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

    /// Bollinger Bands put on a prediction market, and its EMA set and taken off there, are the
    /// chart's like anywhere else: in the session, on the next market and on the ones after.
    #[test]
    fn what_is_done_on_a_prediction_market_goes_on_with_what_waits() {
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        show(&mut workspace, PREDICTION);
        let id = workspace.charts[0].id;
        assert!(workspace.apply_indicator_action(id, &Action::Add(BuiltIn::Bollinger)));
        assert!(workspace.apply_indicator_action(id, &Action::EmaPeriod(50)));
        let mut expected = had.0;
        expected.show_bollinger = true;
        expected.ema_period = 50;
        let saved = workspace.persisted().charts.remove(0);
        assert_eq!(saved.indicators, expected);
        assert_eq!(saved.pine_instances, had.1);

        show(&mut workspace, GAUGE);
        assert_eq!(on_chart(&workspace.charts[0]), drawn_on(GAUGE.0));
        show(&mut workspace, BITCOIN);
        assert_eq!(on_chart(&workspace.charts[0]), (expected, had.1.clone()));

        show(&mut workspace, PREDICTION);
        assert!(workspace.apply_indicator_action(id, &Action::Remove(BuiltIn::Ema)));
        show(&mut workspace, ETHER);
        expected.show_ema = false;
        assert_eq!(on_chart(&workspace.charts[0]), (expected, had.1));
    }

    /// Undo on the market an EMA was added on takes it off there, without the volume that waits.
    #[test]
    fn undo_across_a_prediction_market_brings_back_each_markets_own() {
        let ctx = egui::Context::default();
        let mut workspace = studied();
        let had = on_chart(&workspace.charts[0]);
        show(&mut workspace, PREDICTION);
        let id = workspace.charts[0].id;
        assert!(workspace.apply_indicator_action(id, &Action::Add(BuiltIn::Bollinger)));
        workspace.undo(&ctx);
        assert_eq!(on_chart(&workspace.charts[0]), drawn_on(PREDICTION.0));
        workspace.undo(&ctx);
        assert_eq!(on_chart(&workspace.charts[0]), had);
        workspace.redo(&ctx);
        workspace.redo(&ctx);
        assert!(workspace.charts[0].indicators.show_bollinger);
        assert!(!workspace.charts[0].indicators.show_volume);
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
