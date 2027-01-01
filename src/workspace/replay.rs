//! Replay: the bar, its timeline, and starting, stepping and stopping it.

use super::ChartWorkspace;
use super::chart::Chart;
use crate::i18n::tr;
use crate::model::{
    ClockCommand, ReplayCommand, ReplayEngine, ReplayError, ReplayInterval, ReplayStart,
    ReplayStatus, ReplayView,
};
use crate::ui::ReplayGap;
use crate::ui::replay::bar::{self, ReplayBarAction, ReplayBarInput};
use crate::ui::replay::date_sheet::{self, ReplayDateSheetState};
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use eframe::egui;
use std::time::{Duration, Instant};

/// The bars a replay steps through: whose they are and how they are cut.
#[derive(Clone, Copy, Debug)]
pub(super) struct ReplaySource {
    /// `None` once the chart ids no longer mean what they did (another layout was opened).
    chart_id: Option<u64>,
    timeframe: Timeframe,
    grid: Grid,
}

/// The newest open time a bar of `timeframe` can have and be over by `end_ms`.
fn newest_over_by(end_ms: i64, timeframe: Timeframe, grid: Grid) -> i64 {
    let start = grid.bucket_start_ms(timeframe, end_ms);
    if grid.session_end_ms(timeframe, start) <= end_ms {
        grid.next_bucket_start_ms(timeframe, start) - 1
    } else {
        start - 1
    }
}

/// The tab's replay: one clock for every chart, when it last stepped, whether it waits for bars
/// reloaded at a new timeframe, and the date sheet that picks its start.
pub(super) struct ReplayState {
    engine: ReplayEngine,
    last_step: Instant,
    /// The timeframe changed under a replay: its bars are being reloaded, and the replay moves
    /// onto them once they are in.
    rebase: bool,
    /// The chart whose bars the replay steps through.
    source: Option<ReplaySource>,
    date_sheet: ReplayDateSheetState,
}

impl Default for ReplayState {
    fn default() -> Self {
        Self {
            engine: ReplayEngine::default(),
            last_step: Instant::now(),
            rebase: false,
            source: None,
            date_sheet: ReplayDateSheetState::default(),
        }
    }
}

impl ReplayState {
    pub(super) fn status(&self) -> ReplayStatus {
        self.engine.status
    }

    /// A replay is running (playing, paused or finished): the charts show history up to its
    /// position.
    pub(super) fn is_active(&self) -> bool {
        self.engine.is_active()
    }

    /// The replay bar is up, running or not.
    pub(super) fn is_bar_visible(&self) -> bool {
        self.engine.is_bar_visible()
    }

    /// The user is picking the replay's start on a chart.
    pub(super) fn is_selecting_start(&self) -> bool {
        self.engine.status == ReplayStatus::SelectingStart
    }

    /// A replay runs or its start is being picked: what the charts show is history, so nothing
    /// may act on the live market from them.
    pub(super) fn is_engaged(&self) -> bool {
        self.is_active() || self.is_selecting_start()
    }

    /// The time the charts are cut at: the replay's position while it runs, else none.
    pub(super) fn cut_ms(&self) -> Option<i64> {
        if self.engine.is_active() {
            self.engine.current_ms()
        } else {
            None
        }
    }

    /// Starts the replay at the bar at or before `ms` of `timeline`.
    pub(super) fn start(
        &mut self,
        ms: i64,
        symbol: &str,
        timeline: Vec<i64>,
        source: Option<ReplaySource>,
    ) {
        self.source = source;
        self.engine.start(ms, symbol, timeline);
    }

    /// The moment the replay has reached: when the bar it is on is over, on the market whose
    /// bars it steps through.
    pub(super) fn end_ms(&self) -> Option<i64> {
        let ms = self.cut_ms()?;
        self.source
            .map(|source| source.grid.session_end_ms(source.timeframe, ms))
    }

    /// The newest open time `chart` may show. On the chart the replay steps through that is
    /// [`Self::cut_ms`]; on every other, the bars that are over by [`Self::end_ms`], by the
    /// boundaries the chart's market cuts them on: providers stamp the same day differently, so
    /// even a chart on the same timeframe is not cut by open time.
    pub(super) fn cut_for(&self, chart: &Chart, shared: Timeframe) -> Option<i64> {
        let ms = self.cut_ms()?;
        let grid = chart.grid();
        let cut_as = (chart.timeframe_in(shared), grid);
        match (self.source, self.end_ms()) {
            // The chart stepped through, on the bars it is stepped by.
            (Some(source), _)
                if source.chart_id == Some(chart.id)
                    && (source.timeframe, source.grid) == cut_as =>
            {
                Some(ms)
            }
            (Some(_), Some(end)) => Some(newest_over_by(end, cut_as.0, cut_as.1)),
            _ => Some(ms),
        }
    }

    /// Tells a chart's card where the replay stands: the newest bar it may show, the moment
    /// compared markets are cut at and the pass its scripts run in. Returns the cut.
    pub(super) fn apply_to(&self, chart: &mut Chart, shared: Timeframe) -> Option<i64> {
        let cut = self.cut_for(chart, shared);
        let gap = chart.replay_gap(chart.timeframe_in(shared), cut);
        chart.chart.set_series_cutoff(cut);
        chart.chart.set_replay_end(self.end_ms());
        chart.chart.set_replay_pass(self.engine.pass());
        chart.chart.set_replay_gap(gap);
        cut
    }

    /// Whether `chart_id` is the chart the replay steps through.
    pub(super) fn steps_through(&self, chart_id: u64) -> bool {
        self.source.and_then(|source| source.chart_id) == Some(chart_id)
    }

    /// Forgets which chart the replay came from: it is gone, or the tab's chart ids were given
    /// out afresh.
    pub(super) fn forget_source_chart(&mut self) {
        if let Some(source) = &mut self.source {
            source.chart_id = None;
        }
    }

    /// Ends picking a start on a chart: back to the replay that was paused, or to the bar.
    pub(super) fn cancel_selection(&mut self) {
        self.engine.cancel_selection();
    }

    /// The date sheet that picks the start is up.
    pub(super) fn is_choosing_date(&self) -> bool {
        self.date_sheet.is_open()
    }

    /// Whether the replay waits for the bars of another market or timeframe.
    pub(super) fn is_rebasing(&self) -> bool {
        self.rebase
    }

    /// A timeframe changed, on `reloaded` alone or (`None`) on every chart. A replay that has a
    /// session and steps through one of them waits for the new bars and then moves onto them
    /// (`tick_replay`); another chart's change leaves it alone.
    pub(super) fn rebase_on_new_bars(&mut self, reloaded: Option<u64>) {
        let steps_through = match (reloaded, self.source.and_then(|source| source.chart_id)) {
            (Some(reloaded), Some(source)) => reloaded == source,
            _ => true,
        };
        self.rebase |= steps_through && self.engine.session.is_some();
    }

    #[cfg(test)]
    pub(super) fn engine_mut(&mut self) -> &mut ReplayEngine {
        &mut self.engine
    }
}

impl ChartWorkspace {
    /// The timeframe of the bars the replay steps through; the tab's while none runs.
    pub fn replay_timeframe(&self) -> Timeframe {
        match self.replay.source {
            Some(source) if self.replay.engine.session.is_some() => source.timeframe,
            _ => self.timeframe(),
        }
    }

    fn replay_source(&self, chart_id: Option<u64>) -> Option<ReplaySource> {
        let chart = self
            .charts
            .iter()
            .find(|chart| Some(chart.id) == chart_id)?;
        Some(ReplaySource {
            chart_id: Some(chart.id),
            timeframe: chart.timeframe_in(self.shared_timeframe),
            grid: chart.grid(),
        })
    }

    pub(super) fn start_replay_on(
        &mut self,
        chart_id: Option<u64>,
        ms: i64,
        symbol: &str,
        timeline: Vec<i64>,
    ) {
        let source = self.replay_source(chart_id);
        self.replay.start(ms, symbol, timeline, source);
    }

    pub fn replay_view(&self) -> ReplayView {
        self.replay.engine.view(self.replay.rebase)
    }

    /// Runs a command of the replay clock for an agent, through the engine the replay bar drives.
    pub fn replay_command(&mut self, command: ReplayCommand) -> Result<ReplayView, ReplayError> {
        let view = self.run_replay_command(command);
        // The tab may not be on screen, and a snapshot of it reads what its cards were told.
        for chart in &mut self.charts {
            self.replay.apply_to(chart, self.shared_timeframe);
        }
        view
    }

    fn run_replay_command(&mut self, command: ReplayCommand) -> Result<ReplayView, ReplayError> {
        if let ReplayCommand::Start { chart_id, at } = command {
            let mut previous_focus = None;
            if let Some(chart_id) = chart_id {
                if !self
                    .charts
                    .iter()
                    .any(|chart| chart.id == chart_id && chart.is_market())
                {
                    return Err(ReplayError::NoSuchChart);
                }
                previous_focus = Some(self.focused);
                self.focus_chart(chart_id);
            }
            let (symbol, timeline) = self.focused_chart_data();
            let Some(first) = timeline.first().copied() else {
                // A refused start leaves the user's chart where it was.
                if let Some(previous) = previous_focus {
                    self.focused = previous;
                }
                return Err(ReplayError::NoCandles);
            };
            let requested = match at {
                ReplayStart::First => first,
                ReplayStart::At(time) => time,
            };
            self.start_replay_on(self.resolved_focused_id(), requested, &symbol, timeline);
            self.replay.rebase = false;
            self.replay.last_step = Instant::now();
            return Ok(self.replay_view());
        }
        let clock = match command {
            ReplayCommand::Start { .. } => unreachable!("handled above"),
            ReplayCommand::Play => ClockCommand::Play,
            ReplayCommand::Pause => ClockCommand::Pause,
            ReplayCommand::StepForward(steps) => ClockCommand::StepForward(steps),
            ReplayCommand::StepBack(steps) => ClockCommand::StepBack(steps),
            ReplayCommand::Restart => ClockCommand::Restart,
            ReplayCommand::Seek(time) => ClockCommand::Seek(time),
            ReplayCommand::SetSpeed(speed) => ClockCommand::SetSpeed(speed),
            ReplayCommand::Stop => ClockCommand::Stop,
        };
        if !self.replay.engine.apply(clock) {
            return Err(ReplayError::NotRunning);
        }
        if clock == ClockCommand::Play {
            self.replay.last_step = Instant::now();
        }
        Ok(self.replay_view())
    }

    /// Timeline the replay bar builds from the focused chart's candle opens.
    pub(super) fn replay_timeline(&self) -> Vec<i64> {
        self.resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .map(|chart| chart.candles.iter().map(|kline| kline.open_time).collect())
            .unwrap_or_default()
    }

    pub(super) fn toggle_replay(&mut self) {
        if self.replay.engine.is_bar_visible() {
            self.replay.engine.stop();
        } else {
            self.replay.engine.open();
        }
    }

    /// After a timeframe change: once the chart the replay steps through has its new bars, back
    /// to the moment the replay had reached, the replay moves onto them: to the last that was
    /// over by then (candles cut at the old timeframe's cursor would otherwise hide a chart
    /// whose bars begin later, and the old open time can be a moment already past or still to
    /// come on bars of another length). A source chart that is gone is replaced by the focused
    /// one.
    fn finish_replay_rebase(&mut self) {
        let source = self.replay.source;
        let chart = source
            .and_then(|source| source.chart_id)
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .or_else(|| self.focused_market_chart())
            .or_else(|| self.charts.iter().find(|chart| chart.is_market()));
        let Some(chart) = chart else {
            self.replay.rebase = false;
            return;
        };
        if chart.loading {
            return;
        }
        let chart_id = chart.id;
        let timeframe = chart.timeframe_in(self.shared_timeframe);
        // When the bar the replay is on is over, as it was cut.
        let over = self
            .replay
            .engine
            .session
            .as_ref()
            .map(|session| session.current_ms)
            .zip(source)
            .map(|(ms, source)| source.grid.session_end_ms(source.timeframe, ms));
        let target = over.map(|over| newest_over_by(over, timeframe, chart.grid()));
        // A reload brings the newest candles only: wait for the older ones to reach the moment,
        // or the replay would be carried forward to where they begin.
        if chart.replay_gap(timeframe, target) == Some(ReplayGap::Loading) {
            return;
        }
        let symbol = chart.symbol.clone();
        let timeline: Vec<i64> = chart.candles.iter().map(|kline| kline.open_time).collect();
        self.replay.rebase = false;
        self.replay.source = self.replay_source(Some(chart_id));
        if timeline.is_empty() {
            self.replay.engine.stop();
            self.say(
                tr!(
                    "Replay stopped: no {timeframe} history to replay.",
                    timeframe = timeframe.label()
                ),
                true,
            );
            return;
        }
        let covered = match target {
            Some(target) => self.replay.engine.rebase_at(timeline, target),
            None => self.replay.engine.rebase(timeline),
        };
        if let Some(session) = &mut self.replay.engine.session {
            session.symbol = symbol;
        }
        if !covered {
            self.say(
                tr!(
                    "{timeframe} history starts after the replay position, so the replay moved to its first bar.",
                    timeframe = timeframe.label()
                ),
                false,
            );
        }
        self.replay.last_step = Instant::now();
    }

    /// Moves a replay that waits for new bars onto them, once they are here.
    pub(super) fn settle_replay(&mut self) {
        if self.replay.rebase {
            if self.replay.engine.session.is_none() {
                self.replay.rebase = false;
            } else {
                self.finish_replay_rebase();
            }
        }
    }

    pub(super) fn tick_replay(&mut self) {
        self.settle_replay();
        if self.replay.rebase || self.replay.engine.status != ReplayStatus::Playing {
            return;
        }
        let delay = self
            .replay
            .engine
            .session
            .as_ref()
            .map_or(1_000, |session| session.speed.delay_ms());
        if self.replay.last_step.elapsed() >= Duration::from_millis(delay) {
            self.replay.last_step = Instant::now();
            self.replay.engine.step_forward();
        }
    }

    /// The grid of the bars the replay bar names, when they are days or longer: those the replay
    /// steps through, whichever chart has the focus.
    fn replay_daily(&self) -> Option<Grid> {
        match self.replay.source {
            Some(source) if self.replay.engine.session.is_some() => {
                (!source.timeframe.is_intraday()).then_some(source.grid)
            }
            _ => self.focused_daily(),
        }
    }

    /// The focused chart's grid when its bars are days or longer, for a replay started on it.
    fn focused_daily(&self) -> Option<Grid> {
        let id = self.resolved_focused_id()?;
        let chart = self.charts.iter().find(|chart| chart.id == id)?;
        (!chart.timeframe_in(self.shared_timeframe).is_intraday()).then(|| chart.grid())
    }

    pub(super) fn focused_chart_data(&self) -> (String, Vec<i64>) {
        self.resolved_focused_id()
            .and_then(|id| self.charts.iter().find(|chart| chart.id == id))
            .map(|chart| {
                (
                    chart.symbol.clone(),
                    chart.candles.iter().map(|kline| kline.open_time).collect(),
                )
            })
            .unwrap_or_default()
    }

    fn start_replay_first(&mut self) {
        let (symbol, timeline) = self.focused_chart_data();
        if let Some(first) = timeline.first().copied() {
            self.start_replay_on(self.resolved_focused_id(), first, &symbol, timeline);
        }
    }

    fn start_replay_random(&mut self) {
        let (symbol, timeline) = self.focused_chart_data();
        if timeline.is_empty() {
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos() as usize)
            .unwrap_or(0);
        // Leave the final fifth available to play through, as the Swift replay picker does.
        let eligible = ((timeline.len() as f64) * 0.8).ceil().max(1.0) as usize;
        let index = nanos % eligible;
        let picked = timeline[index];
        self.start_replay_on(self.resolved_focused_id(), picked, &symbol, timeline);
    }

    /// The date sheet over the window, while it is open; a chosen date starts the replay there.
    pub(super) fn show_replay_date_sheet(&mut self, ctx: &egui::Context) {
        if !self.replay.date_sheet.is_open() {
            return;
        }
        let timeline = self.replay_timeline();
        if let Some(date_sheet::ReplayDateSheetResult::Start(ms)) =
            date_sheet::show(ctx, &mut self.replay.date_sheet, &timeline)
        {
            let (symbol, timeline) = self.focused_chart_data();
            self.start_replay_on(self.resolved_focused_id(), ms, &symbol, timeline);
        }
    }

    pub(super) fn show_replay_bar(&mut self, ui: &mut egui::Ui) {
        let available = [ReplayInterval::Automatic, ReplayInterval::ChartBar];
        let input = ReplayBarInput {
            daily: self.replay_daily(),
            engine: &self.replay.engine,
            is_preparing: self.replay.rebase,
            notice: None,
            resolved_interval: None,
            available_intervals: &available,
        };
        let actions = bar::show(ui, &input);
        self.apply_replay_actions(actions);
    }

    fn apply_replay_actions(&mut self, actions: Vec<ReplayBarAction>) {
        for action in actions {
            match action {
                ReplayBarAction::SelectOnChart => self.replay.engine.begin_selecting(),
                ReplayBarAction::CancelSelection => self.replay.engine.cancel_selection(),
                ReplayBarAction::ReturnToLive => self.replay.engine.stop(),
                ReplayBarAction::ChangeStart => self.replay.engine.begin_selecting(),
                ReplayBarAction::Restart => self.replay.engine.restart(),
                ReplayBarAction::StepBack => {
                    self.replay.engine.step_backward();
                }
                ReplayBarAction::StepForward => {
                    self.replay.engine.step_forward();
                }
                ReplayBarAction::TogglePlayback => {
                    if self.replay.engine.status == ReplayStatus::Playing {
                        self.replay.engine.pause();
                    } else {
                        self.replay.engine.play();
                    }
                }
                ReplayBarAction::Seek(fraction) => self.replay.engine.scrub(fraction),
                ReplayBarAction::SeekDone => self.replay.engine.settle(),
                ReplayBarAction::SetSpeed(speed) => self.replay.engine.set_speed(speed),
                ReplayBarAction::SetInterval(interval) => self.replay.engine.set_interval(interval),
                ReplayBarAction::FirstBar => self.start_replay_first(),
                ReplayBarAction::RandomBar => self.start_replay_random(),
                ReplayBarAction::ChooseDate => {
                    let timeline = self.replay_timeline();
                    let daily = self.focused_daily();
                    self.replay.date_sheet.open(&timeline, daily);
                }
                ReplayBarAction::DismissNotice => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ReplaySpeed;
    use crate::service::work_queue::wait_until;
    use crate::workspace::chart::snapshot::select_tests::{HOUR, Rig};
    use crate::workspace::test_support::{candle, empty_workspace};
    use degenview_market_core::{DataSource, InstrumentId};

    fn rig() -> (ChartWorkspace, u64) {
        let ctx = egui::Context::default();
        let mut workspace = empty_workspace(9);
        let chart_id = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "BTCUSDT"), &ctx)
            .chart_id;
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles = (0..10)
            .map(|n| candle(1_000 + n * 100, 100.0 + n as f64))
            .collect();
        (workspace, chart_id)
    }

    #[test]
    fn the_replay_bar_names_the_bars_replayed_whichever_chart_has_the_focus() {
        let (mut workspace, source) = rig();
        let ctx = egui::Context::default();
        let other = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        for chart in &mut workspace.charts {
            chart.own_timeframe = Some(if chart.id == source {
                Timeframe::DAY_1
            } else {
                Timeframe::HOUR_1
            });
        }
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(source),
                at: ReplayStart::First,
            })
            .unwrap();
        workspace.focus_chart(other);
        assert!(workspace.replay_daily().is_some());
    }

    #[test]
    fn an_agent_starts_steps_seeks_and_stops_the_replay() {
        let (mut workspace, chart_id) = rig();
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);
        assert_eq!(
            workspace.replay_command(ReplayCommand::Play),
            Err(ReplayError::NotRunning)
        );

        let view = workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(chart_id),
                at: ReplayStart::At(1_250),
            })
            .unwrap();
        assert_eq!(view.status, ReplayStatus::Paused);
        assert_eq!(view.bar_index, Some(2), "the bar at or before the time");
        assert_eq!(view.current_ms, Some(1_200));
        assert_eq!(view.bars_total, 10);
        assert_eq!(view.symbol.as_deref(), Some("BTCUSDT"));

        let view = workspace
            .replay_command(ReplayCommand::StepForward(3))
            .unwrap();
        assert_eq!(view.bar_index, Some(5));
        let view = workspace
            .replay_command(ReplayCommand::StepBack(2))
            .unwrap();
        assert_eq!(view.bar_index, Some(3));
        // Stepping stops at the end rather than running past it.
        let view = workspace
            .replay_command(ReplayCommand::StepForward(500))
            .unwrap();
        assert_eq!(view.bar_index, Some(9));
        assert_eq!(view.status, ReplayStatus::Completed);

        let view = workspace
            .replay_command(ReplayCommand::Seek(1_410))
            .unwrap();
        assert_eq!(view.bar_index, Some(4));
        assert_eq!(view.status, ReplayStatus::Paused);
        let view = workspace.replay_command(ReplayCommand::Restart).unwrap();
        assert_eq!(
            view.bar_index,
            Some(2),
            "back to the chosen start, not the first bar"
        );

        let view = workspace
            .replay_command(ReplayCommand::SetSpeed(ReplaySpeed::Ten))
            .unwrap();
        assert_eq!(view.speed, Some(ReplaySpeed::Ten));
        let view = workspace.replay_command(ReplayCommand::Play).unwrap();
        assert_eq!(view.status, ReplayStatus::Playing);
        let view = workspace.replay_command(ReplayCommand::Pause).unwrap();
        assert_eq!(view.status, ReplayStatus::Paused);

        let view = workspace.replay_command(ReplayCommand::Stop).unwrap();
        assert_eq!(view.status, ReplayStatus::Inactive);
        assert_eq!(view.current_ms, None);
    }

    #[test]
    fn a_replay_needs_a_real_chart_with_candles_and_cuts_what_the_tools_read() {
        let (mut workspace, chart_id) = rig();
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: Some(999),
                at: ReplayStart::First
            }),
            Err(ReplayError::NoSuchChart)
        );
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == chart_id)
            .unwrap()
            .candles
            .clear();
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::First
            }),
            Err(ReplayError::NoCandles)
        );
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);

        let (mut workspace, chart_id) = rig();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::At(1_300),
            })
            .unwrap();
        // The candle tools read what the replay shows: nothing after its position.
        let data = workspace.chart_data(chart_id).unwrap();
        assert_eq!(data.replay_ms, Some(1_300));
        assert_eq!(data.candles.last().map(|bar| bar.open_time), Some(1_300));
    }

    #[test]
    fn a_refused_start_leaves_the_focused_chart_alone() {
        let ctx = egui::Context::default();
        let (mut workspace, first) = rig();
        let second = workspace
            .add_chart_for(&InstrumentId::new(DataSource::Binance, "ETHUSDT"), &ctx)
            .chart_id;
        workspace.focus_chart(first);
        assert_eq!(workspace.focused, Some(first));
        // The second chart has no candles yet (it is still loading).
        assert_eq!(
            workspace.replay_command(ReplayCommand::Start {
                chart_id: Some(second),
                at: ReplayStart::First
            }),
            Err(ReplayError::NoCandles)
        );
        assert_eq!(workspace.focused, Some(first), "focus is not moved");
        assert_eq!(workspace.replay_view().status, ReplayStatus::Inactive);
        // A start that works does move it.
        workspace
            .charts
            .iter_mut()
            .find(|chart| chart.id == second)
            .unwrap()
            .candles = (0..5).map(|n| candle(1_000 + n * 100, 10.0)).collect();
        workspace
            .replay_command(ReplayCommand::Start {
                chart_id: Some(second),
                at: ReplayStart::First,
            })
            .unwrap();
        assert_eq!(workspace.focused, Some(second));
    }

    /// Labels the bar it runs on as the newest: one on a run over the history, one more for each
    /// bar that comes after it.
    const LABELS_THE_NEWEST: &str = "//@version=6\nindicator(\"Newest\", overlay = true)\n\
        if barstate.islast\n    label.new(bar_index, high, \"here\")\nplot(close)\n";

    /// The labels each chart's script has drawn, once the run each has now has gone over the first
    /// `bars` bars.
    fn labels_over(rig: &mut Rig, scripts: [u64; 2], bars: usize) -> [usize; 2] {
        wait_until("a script never ran over the bars shown", || {
            rig.frame(Vec::new());
            rig.ids.iter().all(|id| {
                let views = rig.workspace.pine_instance_views(*id, None, false);
                let run = views.and_then(|views| views.into_iter().next()?.run);
                run.is_some_and(|run| run.bar_count == bars)
            })
        });
        [0, 1].map(|index| {
            let card = &rig.workspace.charts[index].chart;
            card.pine_visual_for_tests(scripts[index]).labels
        })
    }

    #[test]
    fn scripts_run_afresh_when_a_replay_starts_jumps_or_ends() {
        let mut rig = Rig::new(&["BTCUSDT", "ETHUSDT"]);
        rig.workspace.shared_timeframe = Timeframe::HOUR_1;
        let scripts = [0, 1].map(|index| {
            let card = &mut rig.workspace.charts[index].chart;
            card.add_pine_instance(None, "Newest", LABELS_THE_NEWEST)
        });
        assert_eq!(labels_over(&mut rig, scripts, 300), [1, 1]);
        let run = |rig: &mut Rig, command| {
            rig.workspace.replay_command(command).expect("a replay");
        };

        run(
            &mut rig,
            ReplayCommand::Start {
                chart_id: None,
                at: ReplayStart::At(149 * HOUR),
            },
        );
        assert_eq!(labels_over(&mut rig, scripts, 150), [1, 1]);
        // Each step is the newest bar as it comes, so its label joins those before it.
        run(&mut rig, ReplayCommand::StepForward(1));
        assert_eq!(labels_over(&mut rig, scripts, 151), [2, 2]);
        run(&mut rig, ReplayCommand::StepForward(1));
        assert_eq!(labels_over(&mut rig, scripts, 152), [3, 3]);
        // The bars jumped over never were the newest, and neither were those left behind.
        run(&mut rig, ReplayCommand::Seek(199 * HOUR));
        assert_eq!(labels_over(&mut rig, scripts, 200), [1, 1]);
        run(&mut rig, ReplayCommand::StepForward(1));
        assert_eq!(labels_over(&mut rig, scripts, 201), [2, 2]);

        // Dragging the timeline is one jump, made where it is let go.
        let slide = |rig: &mut Rig, action| rig.workspace.apply_replay_actions(vec![action]);
        slide(&mut rig, ReplayBarAction::Seek(210.0 / 299.0));
        assert_eq!(labels_over(&mut rig, scripts, 211), [3, 3]);
        slide(&mut rig, ReplayBarAction::Seek(220.0 / 299.0));
        assert_eq!(labels_over(&mut rig, scripts, 221), [4, 4]);
        slide(&mut rig, ReplayBarAction::SeekDone);
        assert_eq!(labels_over(&mut rig, scripts, 221), [1, 1]);

        run(&mut rig, ReplayCommand::Stop);
        assert_eq!(labels_over(&mut rig, scripts, 300), [1, 1]);
    }
}
