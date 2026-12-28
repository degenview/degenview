//! Which timeframe each chart of a tab is on.
//!
//! The tab has one shared timeframe. While the layout's timeframes are linked (the default) every
//! chart is on it. Unlinked, a chart can hold one of its own (`Chart::own_timeframe`), and what
//! the toolbar, a linked tab or the tab's title speak of is the focused chart's.

use super::ChartWorkspace;
use super::chart::Chart;
use crate::model::ChartSyncSettings;
use crate::store::timeframe_picker::TimeframeEdit;
use crate::ui::workspace::interval_jump::{self, IntervalJump};
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{InstrumentId, Listing, Timeframe};
use eframe::egui;

impl Chart {
    /// The timeframe this chart is on, in a tab whose shared one is `shared`.
    pub(super) fn timeframe_in(&self, shared: Timeframe) -> Timeframe {
        self.own_timeframe.unwrap_or(shared)
    }

    /// The bars this chart shows in a tab whose shared timeframe is `shared`: what their times are
    /// shown by.
    pub(super) fn calendar_in(&self, shared: Timeframe) -> Calendar {
        Calendar {
            grid: self.grid(),
            timeframe: self.timeframe_in(shared),
        }
    }

    /// Drops the candles of the timeframe the chart was on and asks for `timeframe`'s.
    pub(super) fn reload(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        self.chart.reset_view();
        self.forget_candles();
        self.fetch(timeframe, ctx);
    }
}

impl ChartWorkspace {
    /// The tab's timeframe as the user sees it: the focused chart's, the first market chart's
    /// while a portfolio card is in focus, or the shared one in a tab with none. Never the shared
    /// one beside unlinked charts, which may be on none of it.
    pub fn timeframe(&self) -> Timeframe {
        self.focused_market_chart()
            .or_else(|| self.charts.iter().find(|chart| chart.is_market()))
            .map_or(self.shared_timeframe, |chart| {
                chart.timeframe_in(self.shared_timeframe)
            })
    }

    /// Links or unlinks the charts. Navigation settings move nothing: they take effect with the
    /// next pan or zoom. Linking the symbols or the timeframes puts every chart on the focused
    /// one's at once, so that the switch never says something the charts do not show.
    pub fn set_sync(&mut self, sync: ChartSyncSettings, ctx: &egui::Context) {
        if self.sync == sync {
            return;
        }
        let relink = sync.timeframe && !self.sync.timeframe;
        let link_symbols = sync.symbol && !self.sync.symbol;
        let focused = self.timeframe();
        let relinked = sync.timeframe && (relink || self.sync.relinked);
        self.sync = ChartSyncSettings { relinked, ..sync };
        self.sync_hub.reset();
        if relink {
            self.link_timeframes(focused, ctx);
        }
        if link_symbols {
            self.link_symbols(ctx);
        }
    }

    /// Puts the user's pick on the tab, as the timeframe picker does, and tells the tabs linked
    /// to it. Picking the timeframe it is on reloads and announces nothing.
    pub(super) fn pick_timeframe(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        if self.apply_timeframe(timeframe, ctx) {
            self.announce_timeframe();
        }
    }

    /// Opens the interval box with the digit the person just typed, when nothing else is taking
    /// the keyboard: no text field, popup or picker, and a chart a pick would reach.
    pub(super) fn open_interval_jump_on_typing(&mut self, ui: &egui::Ui) {
        if self.interval_jump.is_some()
            || self.symbol_picker.is_open()
            || self.indicator_picker.is_open()
            || self.market_charts() == 0
            || !self.can_pick_timeframe()
            // What a press of Esc would be for keeps what is typed too.
            || self.covered_for_keys(ui.ctx())
            || !crate::ui::kit::focus::keys_reach(ui)
            // A selected table cell starts editing with what is typed.
            || crate::ui::table_cell_selected(ui.ctx())
        {
            return;
        }
        let seed = ui.input_mut(|input| {
            let modifiers = input.modifiers;
            IntervalJump::take_seed(&mut input.events, modifiers)
        });
        self.interval_jump = seed.map(|seed| IntervalJump::new(seed, self.id));
    }

    /// Closes the interval box on Esc, before the charts are drawn: they would take the same press
    /// to deselect a drawing or put the armed tool down.
    pub(super) fn reserve_escape_for_interval_jump(&mut self, ctx: &egui::Context) {
        if self.interval_jump.is_some() && IntervalJump::take_escape(ctx) {
            self.interval_jump = None;
        }
    }

    /// Draws the interval box while it is open and applies what it asks for.
    pub(super) fn show_interval_jump(&mut self, ctx: &egui::Context) {
        let sources: Vec<Listing> = self
            .charts_a_pick_reaches()
            .map(|chart| InstrumentId::new(chart.source, chart.symbol.as_str()).listing())
            .collect();
        let Some(jump) = self.interval_jump.as_mut() else {
            return;
        };
        let Some(outcome) = jump.show(ctx, &sources) else {
            return;
        };
        self.interval_jump = None;
        match outcome {
            interval_jump::Outcome::Chart(timeframe) => self.pick_timeframe(timeframe, ctx),
            interval_jump::Outcome::ChartAndKeep(timeframe) => {
                self.edit_timeframes(TimeframeEdit::Keep(timeframe));
                self.pick_timeframe(timeframe, ctx);
            }
            interval_jump::Outcome::Close => {}
        }
    }

    /// The market charts a pick would put on another timeframe: all of them while linked,
    /// else the focused one.
    pub(super) fn charts_a_pick_reaches(&self) -> impl Iterator<Item = &Chart> {
        let focused = self.focused_market_chart().map(|chart| chart.id);
        self.charts.iter().filter(move |chart| {
            chart.is_market() && (self.sync.timeframe || Some(chart.id) == focused)
        })
    }

    /// Whether a pick has charts to act on: not with unlinked timeframes while a portfolio card
    /// is in focus, when no chart is selected and the others keep theirs.
    pub(super) fn can_pick_timeframe(&self) -> bool {
        self.sync.timeframe || self.market_charts() == 0 || self.focused_market_chart().is_some()
    }

    /// Every chart while the timeframes are linked (or the tab has none), else the focused
    /// market chart alone. Returns whether the tab's timeframe changed.
    pub(super) fn apply_timeframe(&mut self, timeframe: Timeframe, ctx: &egui::Context) -> bool {
        if !self.can_pick_timeframe() {
            return false;
        }
        let before = self.timeframe();
        let focused = self.focused_market_chart().map(|chart| chart.id);
        match focused.filter(|_| !self.sync.timeframe) {
            Some(chart_id) => self.reload_chart_timeframe(chart_id, timeframe, ctx),
            None => self.reload_for_timeframe(timeframe, ctx),
        }
        self.timeframe() != before
    }

    /// Puts every chart on `timeframe` and reloads its candles. Replay re-bases and rulers (which
    /// measure bars of the old timeframe) go.
    pub(super) fn reload_for_timeframe(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        self.shared_timeframe = timeframe;
        self.replay.rebase_on_new_bars(None);
        self.drop_rulers();
        self.forget_views(None);
        self.link_state.series_changed();
        for chart in &mut self.charts {
            chart.own_timeframe = None;
            chart.reload(timeframe, ctx);
        }
    }

    fn reload_chart_timeframe(&mut self, chart_id: u64, timeframe: Timeframe, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) else {
            return;
        };
        chart.own_timeframe = (timeframe != shared).then_some(timeframe);
        chart.drop_rulers();
        chart.reload(timeframe, ctx);
        self.replay.rebase_on_new_bars(Some(chart_id));
        self.forget_views(Some(chart_id));
        self.link_state.series_changed();
    }

    /// Brings the charts that differ onto `timeframe` and makes it the shared one. A chart
    /// already on it keeps its candles and its place.
    fn link_timeframes(&mut self, timeframe: Timeframe, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        let differing: Vec<u64> = self
            .charts
            .iter()
            .filter(|chart| chart.timeframe_in(shared) != timeframe)
            .map(|chart| chart.id)
            .collect();
        for id in differing {
            self.reload_chart_timeframe(id, timeframe, ctx);
        }
        self.shared_timeframe = timeframe;
        for chart in &mut self.charts {
            chart.own_timeframe = None;
        }
    }

    /// Moves the whole workspace to `timeframe` for an agent. `false` when every chart already
    /// was there, so nothing reloads.
    pub fn set_timeframe_for_mcp(&mut self, timeframe: Timeframe, ctx: &egui::Context) -> bool {
        let shared = self.shared_timeframe;
        if shared == timeframe
            && self
                .charts
                .iter()
                .all(|chart| chart.timeframe_in(shared) == timeframe)
        {
            return false;
        }
        self.reload_for_timeframe(timeframe, ctx);
        self.announce_timeframe();
        true
    }
}

#[cfg(test)]
mod tests;
