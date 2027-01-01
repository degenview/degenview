//! Interprets a compiled Pine program bar by bar. Ported from `PineRuntimeSession.swift` +
//! `+Expressions`/`+Statements`/`+Calls`/`+Market`. Builtin handlers live in their own modules
//! (`builtins::array`, `strategy::builtins`, `ta`, `math`, `strings`, …); the plain-value builtins
//! are `scalar`'s.

use degenview_market_core::market::bucket::Grid;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use super::arrays::Array;
use super::fast_hash::FastMap;
use super::request::{LoadedHistory, Requests, RunningSeries};
use super::state::{AlertEvent, RuntimeState};
use super::support::LibraryLinkage;
use super::types::{Flow, RuntimeFunction};
use super::value::RuntimeValue;
use crate::builtins::random::Generator;
use crate::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use crate::logs::BarTimes;
use crate::outputs::drawings;
use crate::time::bucket::{seconds_of, timeframe_of};
use crate::{Diagnostic, Limits};
use degenview_market_core::market::bucket::Calendar;
use degenview_market_core::{Kline, Timeframe};

mod bookkeeping;
mod build;
mod calls;
mod expressions;
mod hooks;
mod running;
mod scalar;
pub(crate) mod slice_claims;
mod statements;

/// The `strategy.*` readings a strategy keeps a history of, so `strategy.position_size[1]` works.
const STRATEGY_SERIES: [&str; 5] = [
    "strategy.position_size",
    "strategy.position_avg_price",
    "strategy.equity",
    "strategy.netprofit",
    "strategy.openprofit",
];

/// Namespaces whose members are values the engine computes, not named constants.
const VARIABLE_NAMESPACES: [&str; 8] = [
    "ta",
    "syminfo",
    "barstate",
    "timeframe",
    "chart",
    "request",
    "ticker",
    "math",
];

pub(crate) const INTERNAL_PREFIX: &str = "\u{0}";
const DEFAULT_MINTICK: f64 = 0.01;

/// What a hooked session carries: a debugger or a profiler, never both. A session without either
/// has `hooks: None`, the one thing the statement loop tests.
enum Hooks {
    Debug(crate::debug::DebugRuntime),
    Profile(crate::profile::ProfileRuntime),
}

pub struct Session {
    pub program: CompiledProgram,
    pub inputs: HashMap<String, InputValue>,
    pub limits: Limits,
    pub symbol: SymbolInfo,
    pub functions: FastMap<String, RuntimeFunction>,
    pub methods: FastMap<String, Vec<RuntimeFunction>>,
    /// The script's own top-level functions and methods in declaration order, which is what a call's
    /// `target` indexes.
    pub(crate) callables: Vec<RuntimeFunction>,
    /// Functions declared more than once with different parameter types, by registry key.
    pub overloads: FastMap<String, Vec<RuntimeFunction>>,
    pub types: FastMap<String, Vec<crate::syntax::ast::TypeField>>,
    pub enums: FastMap<String, Vec<crate::syntax::ast::EnumMember>>,
    /// Call site of each `input.*` call to the id of its input, which values are kept under.
    pub input_ids: HashMap<usize, String>,
    /// The variables those calls declare: the same on every bar.
    pub input_variables: HashSet<String>,
    pub linkage: LibraryLinkage,
    pub library_constants: FastMap<String, RuntimeValue>,
    pub constants_in_progress: HashSet<String>,
    /// Whether `working` is marked: it holds a bar that is not confirmed on top of the confirmed
    /// ones, which `discard_uncommitted` takes back (`runtime::rewind`). A history replay runs
    /// unmarked, as it settles a failure by running again.
    uncommitted: bool,
    /// The bar-by-bar state of the series now running ([`RunningSeries`]), which a request's
    /// expression has its own of, as of `intrabar`.
    pub working: RuntimeState,
    /// What else belongs to the series now running: the chart's, or a request's.
    pub(crate) series: RunningSeries,
    /// What the script's requests share, and the provider they read other series from.
    pub(crate) requests: Requests,
    /// Frees the collections and objects a state can no longer reach.
    pub(crate) reclaim: super::reclaim::Reclaimer,
    pub intrabar: FastMap<String, RuntimeValue>,
    /// What a `varip` variable or `varip` field holds beyond a handle, taken at the end of each
    /// unconfirmed tick and put back at the start of the next, because the objects live in the
    /// rolled-back state. Cleared with `intrabar`.
    intrabar_objects: Vec<IntrabarObject>,
    /// Scratch for the key a `varip` name is kept under, so reading it does not allocate.
    intrabar_key: String,
    /// The arrays a `var` has claimed on the running bar (`slice_claims`).
    pub(crate) slice_claims: slice_claims::SliceClaims,
    /// Set when the script fails at run time: it stays stopped, as in TradingView, until `reset`.
    halted: Option<Diagnostic>,
    /// True while `load_history` replays bars: a failed bar is then settled once, afterwards, instead
    /// of keeping a copy of the state before every bar.
    bulk_replay: bool,
    /// For each script type with a `varip` field, those fields' names. Empty for most scripts.
    varip_fields: Vec<(String, Vec<String>)>,
    pub last_open_time: Option<i64>,
    /// The chart's foreground and background (`chart.fg_color`, `chart.bg_color`).
    pub theme: crate::compiler::program::ChartTheme,
    /// Builtin variables the program reads a history of (`hlcc4[1]`, `ta.tr[1]`,
    /// `strategy.closedtrades[1]`) that `commit_histories` does not record on its own. Each is read at
    /// the end of every confirmed bar and kept like a variable. Empty for most scripts.
    history_builtins: Vec<String>,
    /// The builtin functions' names that a function of the script or a library has: a bare call of
    /// one is the builtin. Empty for most scripts.
    pub(crate) builtin_named: HashSet<String>,
    /// Tests only: ignore every call's `route` and `target`, so a run can be compared with the
    /// chain's, which finds functions and methods by name.
    #[cfg(any(test, feature = "corpus"))]
    pub(crate) ignore_routes: bool,
    pub last_bar_index: i64,
    pub last_bar_time: Option<i64>,
    pub first_bar_time: Option<i64>,
    /// Where the history the chart was loaded with ends (`load_history`): the close of its last bar,
    /// the open of the live bar that may follow. None until a history is loaded.
    pub(crate) loaded_history: Option<LoadedHistory>,
    /// The wall-clock time of the run (the app's update), when known. Not reset with the history.
    pub now_ms: Option<i64>,
    pub visible_range: Option<(i64, i64)>,
    pub last_committed_open_time: Option<i64>,
    pub once_per_bar_ledger: HashSet<usize>,
    pub emitted_alerts: Vec<AlertEvent>,
    /// The messages of `log.*()` calls. Not part of the rolled-back state: a realtime bar's messages
    /// outlive the bar's rollback.
    pub logs: crate::logs::LogSink,
    pub mintick: f64,
    /// The footprints `request.footprint()` built. Not part of the rolled-back state: they follow
    /// from the candles, and a handle names a bar, not an object.
    pub(crate) footprints: crate::footprint::call::FootprintCache,
    /// Whether the script runs for an alert, not on a chart (`runtime.calculation.mode`).
    pub(crate) alert_mode: bool,
    /// The length of the chart's own bars when it cannot be read off their open times: a
    /// price-based chart's bars follow price, not time.
    pub fixed_bar_seconds: Option<f64>,
    /// The timeframe the chart is set to, when the host says. Its length alone would not tell a
    /// `30D` chart from a monthly one.
    pub configured_timeframe: Option<Timeframe>,
    pub(crate) drawing_limits: drawings::DrawingLimits,
    supplied_mintick: Option<f64>,
    /// What `math.random` without a seed draws from: made again from `random_seed` when the run
    /// starts over, so replaying the history gives the same values.
    pub(crate) unseeded: Generator,
    random_seed: i64,
    pub(crate) deadline_at: Option<Instant>,
    /// What the deadline is set and checked by: `Instant::now`, except in a test that must not
    /// depend on how fast the machine is.
    clock: fn() -> Instant,
    cancellation: Option<Arc<AtomicBool>>,
    /// The `break` or `continue` on its way out of a structure used for its value
    /// ([`Session::leave_value`]), until the statement holding that structure takes it.
    leaving: Option<Flow>,
    /// The `var` and `varip` names a loop initializes, each with where those loops start: a
    /// reassignment of one fills it ([`Session::run_loop_initializer`]).
    loop_initialized: FastMap<String, Vec<usize>>,
    /// The loop now initializing a `var`, if one is ([`Session::run_loop_initializer`]).
    first_pass: Option<FirstPass>,
    /// Present only in a debugging or profiling session; every hook below tests it and does nothing
    /// otherwise.
    hooks: Option<Box<Hooks>>,
}

/// Each of a function's locals with what the variable of that name held when its call began (None:
/// no such variable), in `RuntimeFunction::saved_order`.
pub(crate) type SavedNames = Vec<(String, Option<RuntimeValue>)>;

/// A loop that initializes a `var` runs only until one of its passes reaches the end of the body.
struct FirstPass {
    /// Where that loop starts in the source, and how many calls deep it is: a loop a library has at
    /// the same offset runs in a call.
    loop_at: usize,
    depth: usize,
    ended: bool,
}

struct Step {
    flow: Flow,
    value: RuntimeValue,
}

impl Step {
    fn normal(value: RuntimeValue) -> Self {
        Self {
            flow: Flow::Normal,
            value,
        }
    }
}

#[derive(Debug)]
pub enum RunError {
    /// `execute` refused a bar that opened before, or is, the one most recently committed. Not a
    /// script failure: the feed repeated or reordered itself.
    Rejection,
    Script(Diagnostic),
}

impl From<Diagnostic> for RunError {
    fn from(diagnostic: Diagnostic) -> Self {
        Self::Script(diagnostic)
    }
}

impl Session {
    /// Where `bar` ends, exclusive. A time-based bar ends where its own close says: a month of 31
    /// days, the bucket a day cuts short (the last of a `59s` day lasts 24 s) and a bar a provider
    /// stamps at its own offset all differ from `bar_seconds`. A price-based chart's bars have no
    /// close of their own (their times say nothing of the timeframe), and a bar with no usable close
    /// is as long as `bar_seconds`, a month, quarter or year the calendar's (`bucket::close_time`).
    pub(crate) fn bar_end(&self, bar: &Kline) -> i64 {
        if let Some(close) = self
            .stock_calendar()
            .and_then(|calendar| calendar.closes_at(bar.open_time))
        {
            close
        } else if self.fixed_bar_seconds.is_none() && bar.close_time > bar.open_time {
            bar.close_time + 1
        } else {
            crate::time::bucket::close_time(
                self.symbol.grid,
                bar.open_time,
                self.series.bar_seconds,
            )
        }
    }

    /// The `time` of the running series' bar stamped `open_time`, as a script reads it. A stock's
    /// day, week or month is stamped at a midnight and opens with its first session, 09:30 New
    /// York (TradingView).
    pub(crate) fn bar_opens(&self, open_time: i64) -> i64 {
        self.stock_calendar()
            .map_or(open_time, |calendar| calendar.opens_at(open_time))
    }

    /// When the running series' bar stamped `open_time` is, for what is written on it.
    pub(crate) fn bar_times(&self, open_time: i64) -> BarTimes {
        BarTimes {
            stamp_ms: open_time,
            opens_ms: self.bar_opens(open_time),
        }
    }

    /// [`Self::bar_opens`] of a bar of the chart, which inside a request is not the running series:
    /// `last_bar_time` and the visible range are the chart's wherever they are read.
    pub(crate) fn chart_opens(&self, open_time: i64) -> i64 {
        if !self.series.is_requested() {
            return self.bar_opens(open_time);
        }
        let seconds = self.series.chart_bar_seconds();
        let trades_in_sessions = seconds >= 86_400.0 && self.symbol.grid.is_us_session();
        trades_in_sessions
            .then(|| self.calendar_of(self.symbol.bar_grid()?, seconds))
            .flatten()
            .map_or(open_time, |calendar| calendar.opens_at(open_time))
    }

    /// [`Self::calendar`] of a series of a stock's days, weeks or months, whose stamps are not when
    /// they trade. Asked for on every bar, so other series are told apart without building one.
    fn stock_calendar(&self) -> Option<Calendar> {
        let grid = self.series.requested_grid().unwrap_or(self.symbol.grid);
        (grid.is_us_session() && self.series.bar_seconds >= 86_400.0)
            .then(|| self.calendar())
            .flatten()
    }

    /// The calendar the running series' bars follow: none on a price-based chart, or for a length
    /// that is no timeframe.
    pub(crate) fn calendar(&self) -> Option<Calendar> {
        // A request's bars are the provider's candles, on their own market, whatever the chart is.
        let grid = self
            .series
            .requested_grid()
            .or_else(|| self.symbol.bar_grid())?;
        self.calendar_of(grid, self.series.bar_seconds)
    }

    fn calendar_of(&self, grid: Grid, seconds: f64) -> Option<Calendar> {
        // The configured timeframe where it is what runs: a request runs another length.
        let timeframe = self
            .configured_timeframe
            .filter(|timeframe| (seconds_of(*timeframe) - seconds).abs() < 0.5)
            .or_else(|| timeframe_of(seconds))?;
        Some(Calendar { grid, timeframe })
    }

    /// The chart's bar length when it is told rather than read off the bars: a price-based
    /// chart's candle length, else the timeframe the chart is set to.
    pub(crate) fn known_bar_seconds(&self) -> Option<f64> {
        self.fixed_bar_seconds
            .or(self.configured_timeframe.map(seconds_of))
    }

    pub fn reset(&mut self, inputs: Option<HashMap<String, InputValue>>) {
        if let Some(inputs) = inputs {
            self.inputs = inputs;
        }
        self.restart_state();
        self.requests.unload_chart();
        self.logs.restart();
        self.unseeded = Generator::seeded(self.random_seed);
        self.series.bar_seconds = self.known_bar_seconds().unwrap_or(0.0);
        self.last_bar_index = -1;
        self.last_bar_time = None;
        self.first_bar_time = None;
        self.series.known = None;
        self.loaded_history = None;
        self.mintick = self.supplied_mintick.unwrap_or(DEFAULT_MINTICK);
        self.deadline_at = None;
    }

    /// Back to before the first bar: the script's state, and the bookkeeping that belongs to it.
    /// Leaves the chart's own facts (bar length, mintick, the logs) as they are.
    fn restart_state(&mut self) {
        self.working = self.fresh_state();
        self.uncommitted = false;
        self.intrabar.clear();
        self.intrabar_objects.clear();
        self.requests.restart_run();
        self.halted = None;
        self.last_open_time = None;
        self.last_committed_open_time = None;
        self.once_per_bar_ledger.clear();
        self.emitted_alerts.clear();
        self.footprints.clear();
        self.series.bars.clear();
    }

    /// Installs a cooperative cancellation flag. Long history runs and instruction-heavy bars
    /// check it without requiring an async runtime.
    pub fn set_cancellation(&mut self, cancellation: Arc<AtomicBool>) {
        self.cancellation = Some(cancellation);
    }
}

/// What a tick leaves for the next one on a bar that has not closed (see
/// `Session::capture_intrabar_objects`).
#[derive(Clone, Debug)]
pub(crate) enum IntrabarObject {
    Array(usize, Array),
    Map(usize, super::containers::Map),
    Matrix(usize, super::containers::Matrix),
    Object(usize, super::containers::Object),
    Fields {
        id: usize,
        type_name: String,
        fields: Vec<(String, RuntimeValue)>,
    },
}

#[cfg(test)]
mod market_tests;
#[cfg(test)]
mod tests;
