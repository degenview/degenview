//! Interprets a compiled Pine program bar by bar. Ported from `PineRuntimeSession.swift` +
//! `+Expressions`/`+Statements`/`+Calls`/`+Market`. Builtin handlers live in their own modules
//! (`builtins::array`, `strategy::builtins`, `ta`, `math`, `strings`, …); the plain-value builtins
//! are `scalar`'s.

use degenview_market_core::market::bucket::Grid;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

use super::arrays::Array;
use super::fast_hash::FastMap;
use super::state::{AlertEvent, FixedOptions, RequestContext, RuntimeState, SiteId};
use super::support::{LibraryLinkage, SecurityDataProvider};
use super::types::{Flow, RuntimeFunction};
use super::value::RuntimeValue;
use crate::builtins::random::Generator;
use crate::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use crate::logs::BarTimes;
use crate::outputs::drawings;
use crate::time::bucket::{seconds_of, timeframe_of};
use crate::{Diagnostic, Limits};
use degenview_bars::ChartKind;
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
    pub security_data: Option<Box<dyn SecurityDataProvider>>,
    pub security_series: HashMap<super::support::SecurityKey, SeriesAnswer>,
    /// How long a series the provider did not give is not asked for again (see [`SeriesAnswer`]).
    pub security_retry_after: Duration,
    /// How old a series the provider gave may be before a realtime tick asks for it again, so a
    /// finer or foreign series learns of the candles that opened since (see [`SeriesAnswer`]).
    pub security_live_refresh: Duration,
    pub library_constants: FastMap<String, RuntimeValue>,
    pub constants_in_progress: HashSet<String>,
    /// Whether `working` is marked: it holds a bar that is not confirmed on top of the confirmed
    /// ones, which `discard_uncommitted` takes back (`runtime::rewind`). A history replay runs
    /// unmarked, as it settles a failure by running again.
    uncommitted: bool,
    pub working: RuntimeState,
    /// Frees the collections and objects a state can no longer reach.
    pub(crate) reclaim: super::reclaim::Reclaimer,
    pub intrabar: FastMap<String, RuntimeValue>,
    /// What a `varip` variable or `varip` field holds beyond a handle, taken at the end of each
    /// unconfirmed tick and put back at the start of the next, because the objects live in the
    /// rolled-back state. Cleared with `intrabar`.
    intrabar_objects: Vec<IntrabarObject>,
    /// The same for the requests: what the last live tick of a candle left
    /// (`detached_copies_written`), by the call sites that lead to the request and then by the
    /// candle's open time. Not part of a site's own state, which a rewind may drop with the site.
    pub(crate) request_carried: FastMap<Vec<SiteId>, FastMap<i64, CarriedCandle>>,
    /// The requests now running, outermost first.
    pub(crate) request_path: Vec<SiteId>,
    /// Everything requests have asked for in this run: a [`SiteId`] names one by its index, so a
    /// call does not copy its symbol on every bar. Never rolled back, so the ids stay.
    pub(crate) request_contexts: Vec<RequestContext>,
    /// The `simple` arguments each request call site first passed in this run.
    pub(crate) request_options: FastMap<usize, FixedOptions>,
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
    pub security_globals: Option<FastMap<String, RuntimeValue>>,
    /// For each `request.security` expression, the statements that compute the script variables it
    /// reads, run on the requested series before it (`security_slice`).
    pub(crate) security_slices: super::security_slice::Slices,
    /// The calls of the script's functions now running, outermost first: which slice a request
    /// takes.
    pub(crate) call_path: super::security_slice::CallPath,
    /// The scope of the code that made the request being served: its expression runs there.
    pub(crate) request_scope: Option<String>,
    /// The request expressions that also run on the chart
    /// (`security_slice::changing_requests`). Empty for most scripts.
    pub(crate) changing_requests:
        std::collections::HashMap<Option<String>, HashSet<super::security_slice::ExpressionKey>>,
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
    /// How many `request.*` expressions the running code is inside of.
    pub security_depth: usize,
    pub last_bar_index: i64,
    pub last_bar_time: Option<i64>,
    pub first_bar_time: Option<i64>,
    /// The stamp of the chart's bar after the one about to run, when that bar is there already:
    /// it closes a Renko brick ([`Session::bar_closes`]). Set by what runs the bars, and none
    /// again once the newest has run.
    pub(crate) next_bar_time: Option<i64>,
    /// Where the history the chart was loaded with ends (`load_history`): the close of its last bar,
    /// the open of the live bar that may follow. None until a history is loaded.
    ///
    /// With a live bar after the history it is the moment of the load when `now_ms` is known, which
    /// lies inside that bar: the series a request reads split into history and realtime there, not
    /// where the chart's bars do. That moment is the chart market's own time; a requested market
    /// published later or sooner splits at its own ([`Session::history_end_for`]).
    pub history_end: Option<i64>,
    /// Where the history's last bar closes, and the clock at the load if a live bar followed it.
    history_close: Option<(i64, Option<i64>)>,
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
    /// The confirmed bars of the series now running, kept only for a script that calls
    /// `request.security`: a call site that did not run on a bar still has to see it
    /// (`replay_skipped_bars`). The chart's own bars, or, while a request's expression runs, the
    /// candles that request has completed. Not part of the rolled-back state, as only confirmed
    /// bars are in it.
    pub(crate) series_bars: super::rewind::Log<super::state::LoggedBar>,
    /// The chart variables as of a skipped bar, for the one replayed evaluation that reads them
    /// instead of the current bar's.
    pub(crate) replay_globals: Option<FastMap<String, RuntimeValue>>,
    /// The market grid of the series a request runs on; None on the chart, whose own is
    /// `symbol.grid`.
    pub(crate) request_grid: Option<Grid>,
    /// Whether `series_bars` is kept.
    keeps_series_bars: bool,
    /// When each bar of the chart opens, past and (from `load_history`) future, kept with
    /// `series_bars`: `calc_bars_count` counts buckets in it.
    pub(crate) bar_opens: Vec<i64>,
    /// Every candle of the series now running, known before the run reached them: the chart's bars
    /// as `load_history` was given them, the live one that follows included as it stood then, or,
    /// while a request's expression runs, the candles of that request. A request with `lookahead_on`
    /// on a historical bar reads its higher-timeframe bar as it ended from these, and one still
    /// forming as it stood at the load (TradingView, BTCUSDT 4h with a `"D"` request: every bar of
    /// today reads the day's price at the moment the script was added, not the last closed bar's). None when the program asks for no lookahead (nothing is copied) or the
    /// bars did not come through `load_history`.
    pub(crate) known_bars: Option<Arc<Vec<Kline>>>,
    /// Whether the program has a `request.security` whose `lookahead` is not literally off, which is
    /// when `known_bars` is kept.
    pub(crate) keeps_known_bars: bool,
    /// The chart's bar length in Pine's seconds (a month is 30 days): what `timeframe.in_seconds()`
    /// answers and what other timeframes are compared with. It is a length, not an extent: where a
    /// bar ends is [`Session::bar_end`].
    pub bar_seconds: f64,
    /// The chart's own bar length while a `request.*()` call evaluates on another timeframe, which is
    /// when `bar_seconds` is that timeframe's.
    pub(crate) chart_bar_seconds: Option<f64>,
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
    /// Whether this run has said that it ignores a look ahead.
    pub(super) lookahead_warned: bool,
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
    /// Where the loaded history ends for a market published `delay_ms` late
    /// ([`Session::history_end`]): with a live bar, as far as its data had got at the load. A
    /// market no later than the chart's had got at least to the chart's last closed bar; a later
    /// one may not have.
    pub(crate) fn history_end_for(&self, delay_ms: i64) -> Option<i64> {
        self.history_close.map(|(end, at)| match at {
            None => end,
            Some(at) if delay_ms > self.symbol.data_delay_ms => at.saturating_sub(delay_ms),
            Some(at) => end.max(at.saturating_sub(delay_ms)),
        })
    }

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
            crate::time::bucket::close_time(self.symbol.grid, bar.open_time, self.bar_seconds)
        }
    }

    /// The `time` of the running series' bar stamped `open_time`, as a script reads it. A stock's
    /// day, week or month is stamped at a midnight and opens with its first session, 09:30 New
    /// York (TradingView).
    pub(crate) fn bar_opens(&self, open_time: i64) -> i64 {
        if self.runs_on_bricks() {
            return self.brick_opens(open_time, self.bar_seconds);
        }
        self.stock_calendar()
            .map_or(open_time, |calendar| calendar.opens_at(open_time))
    }

    /// The `time_close` of the running series' `bar`, None where it is `na`. A Renko brick closes
    /// a millisecond before the next one opens, and the forming one has no close (TradingView,
    /// `NASDAQ:AAPL` 1D). Here a brick whose candle has closed has none either until another
    /// follows: nothing says when it ends. The other price-based charts were not measured and keep
    /// the end of the candle.
    pub(crate) fn bar_closes(&self, bar: &Kline) -> Option<i64> {
        if self.runs_on_bricks() {
            return self.next_bar_time.map(|next| self.bar_opens(next) - 1);
        }
        Some(self.bar_end(bar))
    }

    /// Whether the running series is a Renko chart's own: a request's bars are the market's.
    fn runs_on_bricks(&self) -> bool {
        self.request_grid.is_none() && self.symbol.chart == ChartKind::Renko
    }

    /// When the brick stamped `open_time` opens, on a chart of `seconds` candles: with its candle,
    /// plus its place among the bricks of that candle in milliseconds (TradingView).
    fn brick_opens(&self, open_time: i64, seconds: f64) -> i64 {
        let grid = self.symbol.grid;
        let Some(calendar) = (grid.is_us_session() && seconds >= 86_400.0)
            .then(|| self.calendar_of(grid, seconds))
            .flatten()
        else {
            return open_time;
        };
        // A day is stamped on a whole minute: what is past it is the brick's place.
        let place = open_time.rem_euclid(60_000);
        calendar.opens_at(open_time - place) + place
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
        let Some(seconds) = self.chart_bar_seconds else {
            return self.bar_opens(open_time);
        };
        if self.symbol.chart == ChartKind::Renko {
            return self.brick_opens(open_time, seconds);
        }
        let trades_in_sessions = seconds >= 86_400.0 && self.symbol.grid.is_us_session();
        trades_in_sessions
            .then(|| self.calendar_of(self.symbol.bar_grid()?, seconds))
            .flatten()
            .map_or(open_time, |calendar| calendar.opens_at(open_time))
    }

    /// [`Self::calendar`] of a series of a stock's days, weeks or months, whose stamps are not when
    /// they trade. Asked for on every bar, so other series are told apart without building one.
    fn stock_calendar(&self) -> Option<Calendar> {
        let grid = self.request_grid.unwrap_or(self.symbol.grid);
        (grid.is_us_session() && self.bar_seconds >= 86_400.0)
            .then(|| self.calendar())
            .flatten()
    }

    /// The calendar the running series' bars follow: none on a price-based chart, or for a length
    /// that is no timeframe.
    pub(crate) fn calendar(&self) -> Option<Calendar> {
        // A request's bars are the provider's candles, on their own market, whatever the chart is.
        let grid = self.request_grid.or_else(|| self.symbol.bar_grid())?;
        self.calendar_of(grid, self.bar_seconds)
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
        self.security_series.clear();
        if let Some(provider) = &self.security_data {
            provider.replay_started();
        }
        self.logs.restart();
        self.lookahead_warned = false;
        self.unseeded = Generator::seeded(self.random_seed);
        self.bar_seconds = self.known_bar_seconds().unwrap_or(0.0);
        self.last_bar_index = -1;
        self.last_bar_time = None;
        self.first_bar_time = None;
        self.known_bars = None;
        self.bar_opens.clear();
        self.history_end = None;
        self.history_close = None;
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
        self.request_carried.clear();
        self.request_path.clear();
        self.request_contexts.clear();
        self.request_options.clear();
        self.halted = None;
        self.last_open_time = None;
        self.last_committed_open_time = None;
        self.once_per_bar_ledger.clear();
        self.emitted_alerts.clear();
        self.footprints.clear();
        self.series_bars.clear();
        // A rebuild is a new run: what the provider could not give is asked for again, what it
        // gave is kept.
        self.security_series
            .retain(|_, answer| answer.candles.is_some());
    }

    /// Installs a cooperative cancellation flag. Long history runs and instruction-heavy bars
    /// check it without requiring an async runtime.
    pub fn set_cancellation(&mut self, cancellation: Arc<AtomicBool>) {
        self.cancellation = Some(cancellation);
    }
}

/// What the provider answered for one series, and when. A series it gave is a fact about the run
/// and is kept; one it did not give (a failed request, a provider out of reach) is only how things
/// stood at `asked`, so it is asked for again once [`Session::security_retry_after`] has passed, and
/// at once after a rebuild. Candles of none (`Some` of an empty list) is an answer, not a failure.
pub struct SeriesAnswer {
    pub candles: Option<Arc<Vec<Kline>>>,
    /// The open of the chart's last bar when `candles` were given: they hold nothing newer than
    /// that chart reached.
    pub reaches: Option<i64>,
    /// Whether the last ask got no answer; `candles` are then the ones kept from before, if any.
    pub failed: bool,
    pub asked: Instant,
    /// A tick of a chart bar still forming read `candles`, so the newest of them may be half
    /// formed: the bar's close asks again before it takes them into a request's history.
    pub read_live: bool,
}

/// How long a series the provider gave is trusted on a realtime tick before it is asked for again:
/// the host's own cache answers a second ask inside its 30 s lifetime, so a shorter window would
/// only repeat what it holds.
pub(super) const SECURITY_LIVE_REFRESH: Duration = Duration::from_secs(30);

/// How long the provider is left alone after it gave no series: one ask a window bounds what a
/// failing provider costs a live chart (each ask spends the host's retries).
pub(super) const SECURITY_RETRY_AFTER: Duration = Duration::from_secs(15);

/// What the last live tick of a request's candle left: where the candle closes, and what goes back.
pub(crate) type CarriedCandle = (i64, Vec<IntrabarObject>);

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
