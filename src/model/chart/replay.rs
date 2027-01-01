use crate::i18n::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum ReplayStatus {
    #[default]
    Inactive,
    Ready,
    SelectingStart,
    Paused,
    Playing,
    Completed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ReplayInterval {
    Automatic,
    OneMinute,
    FiveMinutes,
    FifteenMinutes,
    ThirtyMinutes,
    OneHour,
    OneDay,
    ChartBar,
}

impl ReplayInterval {
    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => tr!("Auto"),
            Self::OneMinute => "1m",
            Self::FiveMinutes => "5m",
            Self::FifteenMinutes => "15m",
            Self::ThirtyMinutes => "30m",
            Self::OneHour => "1h",
            Self::OneDay => "1D",
            Self::ChartBar => tr!("1 bar"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ReplaySpeed {
    Half,
    Normal,
    Double,
    Five,
    Ten,
    Twenty,
    Fifty,
    Max,
}

impl ReplaySpeed {
    pub const ALL: [Self; 8] = [
        Self::Half,
        Self::Normal,
        Self::Double,
        Self::Five,
        Self::Ten,
        Self::Twenty,
        Self::Fifty,
        Self::Max,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Half => "0.5×",
            Self::Normal => "1×",
            Self::Double => "2×",
            Self::Five => "5×",
            Self::Ten => "10×",
            Self::Twenty => "20×",
            Self::Fifty => "50×",
            Self::Max => tr!("Max"),
        }
    }

    pub fn delay_ms(self) -> u64 {
        match self {
            Self::Half => 2_000,
            Self::Normal => 1_000,
            Self::Double => 500,
            Self::Five => 200,
            Self::Ten => 100,
            Self::Twenty => 50,
            Self::Fifty => 20,
            Self::Max => 1,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ReplaySession {
    pub status: ReplayStatus,
    pub symbol: String,
    pub start_ms: i64,
    pub current_ms: i64,
    pub bar_index: usize,
    pub interval: ReplayInterval,
    pub speed: ReplaySpeed,
}

/// Where an agent starts a replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayStart {
    /// The chart's first bar.
    First,
    /// The bar at or before this time (epoch milliseconds); earlier than the first bar is the
    /// first bar.
    At(i64),
}

/// What an agent may ask of the replay clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayCommand {
    /// Starts (or restarts) the replay on a chart, the focused one when none is named. Paused.
    Start {
        chart_id: Option<u64>,
        at: ReplayStart,
    },
    Play,
    Pause,
    StepForward(usize),
    StepBack(usize),
    /// Back to the chosen start.
    Restart,
    /// To the bar at or before this time.
    Seek(i64),
    SetSpeed(ReplaySpeed),
    /// Back to live.
    Stop,
}

/// Why an agent's replay command was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplayError {
    NoSuchChart,
    /// The chart has no candles yet (it may still be loading).
    NoCandles,
    /// There is no replay to act on.
    NotRunning,
}

/// What an agent may ask of a running replay clock. Starting one needs a chart's bars, so that is
/// the workspace's business.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockCommand {
    Play,
    Pause,
    StepForward(usize),
    StepBack(usize),
    /// Back to the chosen start.
    Restart,
    /// To the bar at or before this time (epoch milliseconds).
    Seek(i64),
    SetSpeed(ReplaySpeed),
    /// Back to live.
    Stop,
}

/// The replay clock as an agent may read it.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplayView {
    pub status: ReplayStatus,
    pub symbol: Option<String>,
    pub start_ms: Option<i64>,
    pub current_ms: Option<i64>,
    pub bar_index: Option<usize>,
    pub bars_total: usize,
    pub speed: Option<ReplaySpeed>,
    /// The timeframe changed under the replay and its bars are being reloaded.
    pub preparing: bool,
}

/// One deterministic replay clock for a tab. Charts are gated by this single
/// timestamp rather than independent indices.
#[derive(Default)]
pub struct ReplayEngine {
    pub status: ReplayStatus,
    pub session: Option<ReplaySession>,
    pub timeline: Vec<i64>,
    /// Counts the times the cursor was put somewhere instead of stepping there; see [`Self::pass`].
    passes: u64,
    /// The cursor was dragged off its bar and has not been let go; see [`Self::scrub`].
    scrubbed: bool,
}

impl ReplayEngine {
    pub fn view(&self, preparing: bool) -> ReplayView {
        let session = self.session.as_ref();
        ReplayView {
            status: self.status,
            symbol: session.map(|session| session.symbol.clone()),
            start_ms: session.map(|session| session.start_ms),
            current_ms: session.map(|session| session.current_ms),
            bar_index: session.map(|session| session.bar_index),
            bars_total: self.timeline.len(),
            speed: session.map(|session| session.speed),
            preparing,
        }
    }

    /// Runs a clock command. `false` when there is no replay to act on.
    pub fn apply(&mut self, command: ClockCommand) -> bool {
        if self.session.is_none() {
            return false;
        }
        match command {
            ClockCommand::Play => self.play(),
            ClockCommand::Pause => self.pause(),
            ClockCommand::StepForward(steps) => {
                for _ in 0..steps {
                    if !self.step_forward() {
                        break;
                    }
                }
            }
            ClockCommand::StepBack(steps) => {
                for _ in 0..steps {
                    if !self.step_backward() {
                        break;
                    }
                }
            }
            ClockCommand::Restart => self.restart(),
            ClockCommand::Seek(time) => {
                let last = self.timeline.len().saturating_sub(1);
                if last == 0 {
                    self.seek(0.0);
                } else {
                    let index = self
                        .timeline
                        .partition_point(|candidate| *candidate <= time)
                        .saturating_sub(1);
                    self.seek(index as f64 / last as f64);
                }
            }
            ClockCommand::SetSpeed(speed) => self.set_speed(speed),
            ClockCommand::Stop => self.stop(),
        }
        true
    }

    pub fn is_bar_visible(&self) -> bool {
        self.status != ReplayStatus::Inactive
    }

    pub fn is_active(&self) -> bool {
        self.session.is_some()
            && !matches!(self.status, ReplayStatus::Inactive | ReplayStatus::Ready)
    }

    /// Which pass over the history this is, `None` without a replay. A pass begins where the
    /// cursor is put (a start, a seek, a restart) and goes on as it steps from there: the bars a
    /// script sees arrive one by one are those of one pass.
    pub fn pass(&self) -> Option<u64> {
        self.is_active().then_some(self.passes)
    }

    pub fn current_ms(&self) -> Option<i64> {
        self.session.as_ref().map(|session| session.current_ms)
    }

    pub fn open(&mut self) {
        if self.status == ReplayStatus::Inactive {
            self.status = ReplayStatus::Ready;
        }
    }

    pub fn begin_selecting(&mut self) {
        self.status = ReplayStatus::SelectingStart;
        if let Some(session) = &mut self.session {
            session.status = ReplayStatus::SelectingStart;
        }
    }

    pub fn start(&mut self, requested_ms: i64, symbol: &str, timeline: Vec<i64>) {
        let mut valid = timeline;
        valid.sort_unstable();
        valid.dedup();
        if valid.is_empty() {
            return;
        }
        let index = Self::index_at_or_before(requested_ms, &valid).unwrap_or(0);
        let (interval, speed) = self
            .session
            .as_ref()
            .map_or((ReplayInterval::Automatic, ReplaySpeed::Normal), |s| {
                (s.interval, s.speed)
            });
        self.timeline = valid;
        self.passes += 1;
        self.scrubbed = false;
        self.session = Some(ReplaySession {
            status: ReplayStatus::Paused,
            symbol: symbol.to_owned(),
            start_ms: requested_ms,
            current_ms: self.timeline[index],
            bar_index: index,
            interval,
            speed,
        });
        self.status = ReplayStatus::Paused;
    }

    pub fn play(&mut self) {
        if self.status == ReplayStatus::Paused {
            self.status = ReplayStatus::Playing;
            if let Some(session) = &mut self.session {
                session.status = ReplayStatus::Playing;
            }
        }
    }

    pub fn pause(&mut self) {
        if self.status == ReplayStatus::Playing {
            self.status = ReplayStatus::Paused;
            if let Some(session) = &mut self.session {
                session.status = ReplayStatus::Paused;
            }
        }
    }

    pub fn step_forward(&mut self) -> bool {
        self.settle();
        let Some(session) = &mut self.session else {
            return false;
        };
        if self.timeline.is_empty() {
            return false;
        }
        let next = session.bar_index + 1;
        if next >= self.timeline.len() {
            session.status = ReplayStatus::Completed;
            self.status = ReplayStatus::Completed;
            return false;
        }
        session.bar_index = next;
        session.current_ms = self.timeline[next];
        true
    }

    pub fn step_backward(&mut self) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        if session.bar_index == 0 {
            return false;
        }
        session.bar_index -= 1;
        session.current_ms = self.timeline[session.bar_index];
        session.status = ReplayStatus::Paused;
        self.status = ReplayStatus::Paused;
        true
    }

    /// Puts the cursor at `fraction` of the timeline.
    pub fn seek(&mut self, fraction: f64) {
        self.scrub(fraction);
        self.settle();
    }

    /// Moves the cursor to `fraction` of the timeline while it is being dragged. However many bars
    /// it passes, the drag is one jump: the next pass begins where it is let go ([`Self::settle`]).
    pub fn scrub(&mut self, fraction: f64) {
        if self.session.is_none() || self.timeline.is_empty() {
            return;
        }
        let index =
            ((fraction.clamp(0.0, 1.0)) * (self.timeline.len() - 1) as f64).round() as usize;
        self.scrubbed |= self.put_at(index);
    }

    /// The cursor stays where it was put: another pass, if that is another bar.
    pub fn settle(&mut self) {
        if std::mem::take(&mut self.scrubbed) {
            self.passes += 1;
        }
    }

    pub fn set_speed(&mut self, speed: ReplaySpeed) {
        if let Some(session) = &mut self.session {
            session.speed = speed;
        }
    }

    pub fn set_interval(&mut self, interval: ReplayInterval) {
        if let Some(session) = &mut self.session {
            session.interval = interval;
        }
    }

    pub fn stop(&mut self) {
        self.session = None;
        self.timeline.clear();
        self.status = ReplayStatus::Inactive;
    }

    /// Carries the session over to `timeline`, the bars of another timeframe: the cursor keeps
    /// its time (snapped to a bar that exists now), the start keeps its own, and the pass, playing
    /// or picking a start carry on. Returns false when the new bars begin after the cursor, which
    /// then jumps to their first bar instead.
    pub fn rebase(&mut self, timeline: Vec<i64>) -> bool {
        let Some(session) = &self.session else {
            return true;
        };
        let cursor = session.current_ms;
        self.rebase_at(timeline, cursor)
    }

    /// [`Self::rebase`], with the cursor put at or before `cursor`: on bars of another length
    /// the same moment is another open time.
    pub fn rebase_at(&mut self, timeline: Vec<i64>, cursor: i64) -> bool {
        if self.session.is_none() {
            return true;
        }
        let before = self.status;
        let mut valid = timeline;
        valid.sort_unstable();
        valid.dedup();
        if valid.is_empty() {
            return true;
        }
        let covered = valid[0] <= cursor;
        let index = Self::index_at_or_before(cursor, &valid).unwrap_or(0);
        self.timeline = valid;
        let moved = self.put_at(index);
        if !covered {
            self.scrubbed |= moved;
            self.settle();
        }
        if self.status == ReplayStatus::Paused
            && matches!(before, ReplayStatus::Playing | ReplayStatus::SelectingStart)
        {
            self.status = before;
            if let Some(session) = &mut self.session {
                session.status = before;
            }
        }
        covered
    }

    /// Cancel a start selection: back to Paused if a session exists, else Ready.
    pub fn cancel_selection(&mut self) {
        if self.session.is_some() {
            self.status = ReplayStatus::Paused;
            if let Some(session) = &mut self.session {
                session.status = ReplayStatus::Paused;
            }
        } else {
            self.status = ReplayStatus::Ready;
        }
    }

    /// Seek back to the chosen start point (not the first bar).
    pub fn restart(&mut self) {
        let start = self.session.as_ref().map(|session| session.start_ms);
        let Some(start) = start else {
            return;
        };
        let Some(index) = Self::index_at_or_before(start, &self.timeline) else {
            return;
        };
        self.scrubbed |= self.put_at(index);
        self.settle();
    }

    /// Puts the cursor on bar `index`. Says whether that is another time.
    fn put_at(&mut self, index: usize) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        if self.timeline.is_empty() {
            return false;
        }
        let index = index.min(self.timeline.len() - 1);
        session.bar_index = index;
        let moved = session.current_ms != self.timeline[index];
        session.current_ms = self.timeline[index];
        session.status = if index == self.timeline.len() - 1 {
            ReplayStatus::Completed
        } else {
            ReplayStatus::Paused
        };
        self.status = session.status;
        moved
    }

    fn index_at_or_before(date: i64, dates: &[i64]) -> Option<usize> {
        dates
            .partition_point(|candidate| *candidate <= date)
            .checked_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeline() -> Vec<i64> {
        (0..5).map(|i| 1_000 + i * 100).collect()
    }

    #[test]
    fn choosing_an_initial_start_does_not_mark_the_chart_as_replaying() {
        let mut engine = ReplayEngine::default();
        engine.open();
        engine.begin_selecting();
        assert!(!engine.is_active());
        engine.start(1_000, "BTCUSDT", timeline());
        assert!(engine.is_active());
    }

    #[test]
    fn start_seeks_to_first_bar_at_or_before_request() {
        let mut engine = ReplayEngine::default();
        engine.start(1_150, "BTCUSDT", timeline());
        assert_eq!(engine.status, ReplayStatus::Paused);
        assert_eq!(engine.session.as_ref().unwrap().bar_index, 1);
        assert_eq!(engine.current_ms(), Some(1_100));
    }

    #[test]
    fn steps_forward_and_completes_at_end() {
        let mut engine = ReplayEngine::default();
        engine.start(1_000, "BTCUSDT", timeline());
        for _ in 0..4 {
            assert!(engine.step_forward());
        }
        assert!(!engine.step_forward());
        assert_eq!(engine.status, ReplayStatus::Completed);
    }

    #[test]
    fn steps_backward_and_seek() {
        let mut engine = ReplayEngine::default();
        engine.start(1_000, "BTCUSDT", timeline());
        engine.seek(1.0);
        assert_eq!(engine.session.as_ref().unwrap().bar_index, 4);
        assert!(engine.step_backward());
        assert_eq!(engine.session.as_ref().unwrap().bar_index, 3);
    }

    #[test]
    fn a_pass_goes_on_while_it_steps_and_ends_where_the_cursor_is_put() {
        let mut engine = ReplayEngine::default();
        assert_eq!(engine.pass(), None);
        engine.start(1_000, "BTCUSDT", timeline());
        let started = engine.pass();
        assert!(started.is_some());
        engine.play();
        engine.step_forward();
        engine.step_forward();
        engine.step_backward();
        assert_eq!(engine.pass(), started, "stepping");
        engine.seek(0.25);
        assert_eq!(engine.pass(), started, "put where it already was");

        engine.seek(1.0);
        let sought = engine.pass();
        assert_ne!(sought, started);
        engine.restart();
        let restarted = engine.pass();
        assert_ne!(restarted, sought);

        // A drag is one jump, made where it ends.
        for fraction in [0.25, 0.5, 0.75] {
            engine.scrub(fraction);
            assert_eq!(engine.pass(), restarted);
        }
        engine.settle();
        let dropped = engine.pass();
        assert_ne!(dropped, restarted);
        engine.settle();
        assert_eq!(engine.pass(), dropped, "a click on the cursor's own bar");

        engine.stop();
        assert_eq!(engine.pass(), None);
        engine.start(1_000, "BTCUSDT", timeline());
        assert_ne!(engine.pass(), started, "another replay from the same bar");
    }

    #[test]
    fn rebase_keeps_the_cursor_time_on_the_new_bars() {
        let mut engine = ReplayEngine::default();
        engine.start(1_100, "X", timeline());
        engine.seek(0.5); // 1_200
        engine.play();
        let pass = engine.pass();
        // Finer bars: the cursor snaps to the last one at or before 1_200.
        let covered = engine.rebase((0..20).map(|i| 1_000 + i * 50).collect());
        assert!(covered);
        assert_eq!(engine.current_ms(), Some(1_200));
        assert_eq!(engine.status, ReplayStatus::Playing);
        assert_eq!(engine.session.as_ref().map(|s| s.start_ms), Some(1_100));
        // Coarser ones: the bar the moment is in opened before it.
        assert!(engine.rebase(vec![1_000, 1_150, 1_300]));
        assert_eq!(engine.current_ms(), Some(1_150));
        assert_eq!(engine.pass(), pass, "the same moment, so no jump");
    }

    #[test]
    fn rebase_onto_bars_that_start_later_lands_on_the_first_one() {
        let mut engine = ReplayEngine::default();
        engine.start(1_000, "X", timeline());
        let pass = engine.pass();
        assert!(!engine.rebase(vec![5_000, 5_100, 5_200]));
        assert_ne!(engine.pass(), pass, "carried forward to another moment");
        assert_eq!(engine.current_ms(), Some(5_000));
        assert_eq!(engine.status, ReplayStatus::Paused);
    }

    #[test]
    fn rebase_leaves_a_completed_replay_playable_when_there_are_more_bars() {
        let mut engine = ReplayEngine::default();
        engine.start(1_000, "X", timeline());
        engine.seek(1.0);
        assert_eq!(engine.status, ReplayStatus::Completed);
        assert!(engine.rebase((0..20).map(|i| 1_000 + i * 50).collect()));
        assert_eq!(engine.status, ReplayStatus::Paused);
        assert!(engine.rebase(vec![]));
    }
}
