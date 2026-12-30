//! "Go to" on a chart of this tab: the sheet, loading the history that reaches the date asked
//! for, and moving the chart there.

use super::ChartWorkspace;
use super::chart::{Reach, displayed_candles};
use crate::i18n::tr;
use crate::model::chart::go_to::GoTo;
use crate::model::timezone::bar_local_ms;
use crate::ui::Scrolled;
use crate::ui::chart::go_to_sheet::{self, Answer, BarTime, GoToSheet, Progress};
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{DataSource, Timeframe};
use eframe::egui;

/// The tab's "Go to" sheet and what it is waiting for.
#[derive(Default)]
pub(super) struct GoToState {
    sheet: GoToSheet,
    /// The chart the sheet is about, while it is up.
    open: Option<u64>,
    /// What was asked for, until the chart's history reaches it.
    pending: Option<Pending>,
    /// Why the last request did not move the chart.
    failed: Option<(GoTo, &'static str)>,
}

/// A request and the series it was made of: another market or timeframe has another history.
struct Pending {
    target: GoTo,
    market: (DataSource, String),
    timeframe: Timeframe,
}

impl GoToState {
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

impl ChartWorkspace {
    /// Puts the sheet up for `chart_id`.
    pub(super) fn open_go_to(&mut self, chart_id: u64) {
        // A portfolio card has no bars to go through.
        if !self
            .charts
            .iter()
            .any(|chart| chart.id == chart_id && chart.card.is_none())
        {
            return;
        }
        self.focus_chart(chart_id);
        self.close_go_to();
        self.ready_go_to(chart_id);
        self.go_to.open = Some(chart_id);
    }

    /// Hands the sheet what it asks by on `chart_id` as that chart now is.
    fn ready_go_to(&mut self, chart_id: u64) {
        let shared = self.shared_timeframe;
        let Some(chart) = self.charts.iter().find(|chart| chart.id == chart_id) else {
            return;
        };
        let calendar = Calendar {
            grid: chart.grid(),
            timeframe: chart.timeframe_in(shared),
        };
        let candles = displayed_candles(&chart.candles, self.replay.cut_for(chart, shared));
        let bar = |epoch_ms| BarTime {
            local_ms: bar_local_ms(epoch_ms, calendar),
            epoch_ms,
        };
        let shown = chart
            .chart
            .shown_span(candles)
            .map(|(first, last)| (bar(first), bar(last)));
        self.go_to.sheet.latest_ms = candles.last().map(|last| bar(last.open_time).local_ms);
        self.go_to.sheet.open(calendar.is_dated(), shown);
    }

    /// The charts whose "Go to" button was clicked.
    pub(super) fn take_go_to_requests(&mut self) {
        let asked = self
            .charts
            .iter_mut()
            .filter_map(|chart| chart.chart.take_go_to_request().then_some(chart.id))
            .last();
        if let Some(chart_id) = asked {
            self.open_go_to(chart_id);
        }
    }

    pub(super) fn close_go_to(&mut self) {
        self.stop_going();
        self.go_to.open = None;
    }

    /// Gives up on what was asked: no more history is loaded for it.
    fn stop_going(&mut self) {
        self.go_to.pending = None;
        self.go_to.failed = None;
        for chart in &mut self.charts {
            chart.seek = None;
        }
    }

    /// The sheet over the window, while it is up. After the charts are drawn, so a price-based
    /// chart has its bars rebuilt from the history that just arrived.
    pub(super) fn show_go_to(&mut self, ctx: &egui::Context) {
        let Some(chart_id) = self.go_to.open else {
            return;
        };
        let Some(index) = self.chart_index(chart_id) else {
            self.close_go_to();
            return;
        };
        self.advance_go_to(ctx);
        if self.go_to.open.is_none() {
            return;
        }
        // The interval can change under the sheet: a linked tab, or an MCP client.
        let daily = !self.charts[index]
            .timeframe_in(self.shared_timeframe)
            .is_intraday();
        if daily != self.go_to.sheet.is_daily() {
            self.stop_going();
            self.ready_go_to(chart_id);
        }
        let progress = match (&self.go_to.pending, self.go_to.failed) {
            (Some(_), _) => Progress::Loading,
            (None, Some((target, message))) => Progress::Failed(target, message),
            (None, None) => Progress::Idle,
        };
        match go_to_sheet::show(ctx, &mut self.go_to.sheet, progress) {
            Some(Answer::Go(target)) => {
                self.ask_to_go(chart_id, target);
                self.advance_go_to(ctx);
                ctx.request_repaint();
            }
            Some(Answer::Stop) => self.stop_going(),
            Some(Answer::Close) => self.close_go_to(),
            None => {}
        }
    }

    pub(super) fn ask_to_go(&mut self, chart_id: u64, target: GoTo) {
        self.stop_going();
        let shared = self.shared_timeframe;
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        chart.seek_back_to(target.earliest());
        self.go_to.open = Some(chart_id);
        self.go_to.pending = Some(Pending {
            target,
            market: (chart.source, chart.symbol.clone()),
            timeframe: chart.timeframe_in(shared),
        });
    }

    /// Moves the chart once its history reaches what was asked, or says why it will not.
    fn advance_go_to(&mut self, ctx: &egui::Context) {
        let Some(index) = self.go_to.open.and_then(|id| self.chart_index(id)) else {
            return;
        };
        let Some(pending) = &self.go_to.pending else {
            return;
        };
        let shared = self.shared_timeframe;
        let chart = &mut self.charts[index];
        let timeframe = chart.timeframe_in(shared);
        if pending.market.0 != chart.source
            || pending.market.1 != chart.symbol
            || pending.timeframe != timeframe
        {
            self.close_go_to();
            return;
        }
        let target = pending.target;
        let failed = match chart.reach(timeframe, target.earliest()) {
            Reach::Waiting => return,
            Reach::Failed => tr!("Older history could not be loaded. Try again."),
            Reach::Ready => {
                let replay_ms = self.replay.cut_for(chart, shared);
                let candles = displayed_candles(&chart.candles, replay_ms);
                let grid = chart.grid();
                let moved = chart.chart.go_to(target, candles, grid, timeframe);
                self.close_go_to();
                match moved {
                    Scrolled::Done => {}
                    Scrolled::BeforeHistory => self.say(
                        tr!("This chart has no bars that far back, so it went to the oldest one."),
                        false,
                    ),
                    Scrolled::NoBars => self.say(tr!("The chart has no bars to scroll to."), true),
                }
                ctx.request_repaint();
                return;
            }
        };
        self.stop_going();
        self.go_to.failed = Some((target, failed));
    }
}

#[cfg(test)]
mod tests;
