//! A market's chart in the grid: what its card is told before it is drawn, the plot, and the
//! header over it.

use super::Pass;
use super::drawings::DrawnBars;
use super::requests::{CardRequests, ChartCommand};
use crate::ui::chart::indicator_action::Action;
use crate::ui::workspace::grid::card;
use crate::ui::{ChartCardAction, ChartPointer};
use crate::workspace::chart::displayed_candles;
use crate::workspace::{ChartWorkspace, events, news};
use degenview_market_core::{InstrumentId, Timeframe};
use eframe::egui;

/// The bars a chart shows this frame.
pub(super) struct Bars {
    timeframe: Timeframe,
    /// Where a replay cuts them, if one does.
    pub(super) cut_ms: Option<i64>,
}

impl ChartWorkspace {
    pub(super) fn draw_market_chart(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        pass: &Pass,
        requests: &mut CardRequests,
    ) -> ChartCardAction {
        let bars = self.set_bars(index);
        self.show_scripts_on(index, pass);
        self.show_countdown(ui.ctx(), index, &bars, pass.now_ms);
        self.follow_navigation(index, &bars, &pass.navigation, &mut requests.navigated);
        self.feed_events(ui.ctx(), index, pass);
        let action = self.draw_plot_and_header(ui, index, &bars, pass, requests);
        self.publish_navigation(index, &pass.navigation, &mut requests.navigated);
        action
    }

    /// Gives the card its timeframe and the cut of a replay.
    fn set_bars(&mut self, index: usize) -> Bars {
        let chart = &mut self.charts[index];
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        let cut_ms = self.replay.cut_for(chart, self.shared_timeframe);
        chart.chart.set_series_cutoff(cut_ms);
        chart.chart.set_replay_end(self.replay.end_ms());
        let gap = chart.replay_gap(timeframe, cut_ms);
        chart.chart.set_replay_gap(gap);
        chart.chart.set_timeframe(timeframe);
        Bars { timeframe, cut_ms }
    }

    /// Tells the card what the workspace is doing with its indicators and scripts.
    fn show_scripts_on(&mut self, index: usize, pass: &Pass) {
        let chart_id = self.charts[index].id;
        let mut setup = self.script_setups.view(chart_id);
        setup.press_spent = self.over_charts.press_spent;
        if pass.sheet_up
            && let Some(pick) = &mut setup.pick
        {
            pick.prompt = None;
        }
        let selected = self.selected_on(chart_id);
        let marked = self.marked_script(chart_id);
        let configuring = self
            .script_popover
            .as_ref()
            .filter(|popover| popover.chart_id() == chart_id)
            .map(|popover| popover.instance_id());
        let card = &mut self.charts[index].chart;
        card.set_setup_view(setup);
        card.set_selected_indicator(selected);
        card.set_configuring(configuring);
        card.set_marked_script(marked);
    }

    fn show_countdown(&mut self, ctx: &egui::Context, index: usize, bars: &Bars, now_ms: i64) {
        let chart = &mut self.charts[index];
        let countdown = chart.bar_countdown(bars.timeframe, bars.cut_ms.is_some(), now_ms);
        chart.chart.set_countdown(countdown);
        // The next frame is wanted when the text changes, not sooner: a tab that is not drawn
        // asks for nothing.
        if let Some(countdown) = countdown {
            ctx.request_repaint_after(countdown.next_repaint());
        }
    }

    /// Hands the card the corporate events, economic releases and news of its market.
    fn feed_events(&mut self, ctx: &egui::Context, index: usize, pass: &Pass) {
        let chart = &mut self.charts[index];
        let instrument = InstrumentId::new(chart.source, &chart.symbol);
        let focused = self.focused == Some(chart.id);
        let card = &mut chart.chart;
        events::feed(self.fundamentals.as_ref(), ctx, card, &instrument, focused);
        events::feed_releases(self.calendar.as_ref(), ctx, card, &instrument);
        news::feed_latest(
            self.news.as_ref(),
            ctx,
            card,
            &instrument,
            &pass.news_filters,
        );
    }

    /// The chart reaches the card's edges and the header is drawn over it afterwards, so its
    /// widgets sit above the plot's own pointer area and its empty space still pans the chart.
    fn draw_plot_and_header(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        bars: &Bars,
        pass: &Pass,
        requests: &mut CardRequests,
    ) -> ChartCardAction {
        let closable = self.charts.len() > 1;
        let plus_held = self.open_plus_level();
        let chart = &mut self.charts[index];
        let chart_id = chart.id;
        let padding = f32::from(card::PADDING);
        let header_rect = egui::Rect::from_min_size(
            ui.available_rect_before_wrap().min + egui::Vec2::splat(padding),
            egui::vec2(
                ui.available_width() - 2.0 * padding,
                chart.chart.header_height(),
            ),
        );
        chart.chart.set_top_inset(padding + header_rect.height());
        chart.chart.set_closable(closable);
        chart.chart.set_plus_held(
            plus_held
                .filter(|(held, _)| *held == chart_id)
                .map(|(_, spot)| spot),
        );
        chart.chart.set_scale_inverted(chart.scale_inverted);
        let asked_for_point = pass.asking_chart == Some(chart_id);
        pass.drawing.give_cursor(&mut chart.chart, asked_for_point);
        pass.picks.show_on(chart_id, &mut chart.chart);

        let drawn = DrawnBars {
            timeframe: bars.timeframe,
            daily: (!bars.timeframe.is_intraday()).then(|| chart.grid()),
            price_step: chart
                .candles
                .last()
                .and_then(|last| chart.source.price_step(&chart.symbol, last.close)),
        };
        let waited = chart.awaited_for();
        let candles = displayed_candles(&chart.candles, bars.cut_ms);
        let mut drawing = pass.drawing.frame(chart_id, &chart.drawings, &drawn);
        let mut picking = pass.picks.frame(chart_id);
        let pointer = chart.chart.body(
            ui,
            &chart.symbol,
            candles,
            waited,
            chart.error.as_ref(),
            chart.scale_mode,
            chart.source,
            &chart.indicators,
            self.crosshair.as_ref(),
            chart_id,
            &mut drawing,
            &mut picking,
        );

        let mut action = ChartCardAction::default();
        let instrument = InstrumentId::new(chart.source, &chart.symbol);
        chart.chart.header(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(header_rect)),
            &chart.symbol,
            chart.source,
            candles,
            bars.cut_ms.is_some(),
            pass.lists.is_favorite(&instrument),
            &pass.lists.memberships(&instrument),
            &mut action,
            chart_id,
        );

        requests.picked.collect(chart_id, &picking);
        let (next_id, own_next_id) = (drawing.next_id, drawing.own_next_id);
        requests.drawings.collect(chart_id, drawing);
        // The frame borrowed the drawings until here.
        chart.drawings.reserve_ids(next_id);
        chart.drawings.reserve_ids(own_next_id);
        action.focus_requested |= pointer.clicked;
        self.collect_pointer(chart_id, pointer, asked_for_point, requests);
        action
    }

    fn collect_pointer(
        &self,
        chart_id: u64,
        pointer: ChartPointer,
        asked_for_point: bool,
        requests: &mut CardRequests,
    ) {
        // A click that only shut a menu or popover lets go of nothing more. Nor does the click
        // that selects an indicator.
        let selects = matches!(pointer.overlay_action, Some(Action::Select(_)));
        requests.deselect_indicator |=
            pointer.clicked && !selects && !asked_for_point && !self.over_charts.press_spent;
        requests.pointer.collect(chart_id, &pointer, self.crosshair);
        let indicator = pointer
            .overlay_action
            .map(|action| ChartCommand::Indicator(chart_id, action));
        let recovery = pointer
            .error_action
            .map(|action| ChartCommand::Recover(chart_id, action));
        requests
            .commands
            .extend(indicator.into_iter().chain(recovery));
    }
}
