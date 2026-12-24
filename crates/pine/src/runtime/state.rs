//! Everything a script run accumulates, plus the alert event and `request.security` site the
//! state holds. Ported from `PineRuntimeState.swift`, `PineAlertEvent.swift`, `PineSecuritySite.swift`.

use std::sync::Arc;

use super::arrays::Array;
use super::collection_history::HistoricalReads;
use super::fast_hash::FastMap;
use super::rewind::{Log, SiteMark, StateMark, Table};

use super::containers::{Map, Matrix, Object};
use super::reclaim::Schedule;
use super::site_value::SiteValue;
use super::value::RuntimeValue;
use crate::builtins::alert::frequency::AlertFrequency;
use crate::builtins::ta;
use crate::outputs::{
    ArrowOutput, BoxOutput, CandleOutput, ColorOutput, FillOutput, HorizontalLine, LabelOutput,
    LineOutput, LinefillOutput, MarkerOutput, PlotOutput, PolylineOutput, TableOutput,
    TablePosition,
};
use crate::strategy::broker::Broker;
use degenview_alert_core::PineAlertSignalKind;
use degenview_bars::alert_message::AlertMessageContext;
use degenview_market_core::Kline;

/// What is left of a deleted table. As on TradingView, a script can still ask something of its
/// handle: `table.cell` and `table.clear` check the grid it had, and `table.set_position` deletes
/// the table where it is moved to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeletedTable {
    pub columns: usize,
    pub rows: usize,
    /// Where it was last put.
    pub position: TablePosition,
    pub force_overlay: bool,
}

/// An `alert()` / `alertcondition()` that fired.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertEvent {
    pub id: usize,
    /// Call-site key, so `alert.freq_once_per_bar` can fire once per bar per call.
    pub site: usize,
    pub kind: PineAlertSignalKind,
    /// The UTF-16 source offset of the signal, or `usize::MAX` for one from an import.
    pub signal_site: usize,
    /// The bar values available for a condition's customized message.
    pub context: Option<AlertMessageContext>,
    pub bar: usize,
    pub time: i64,
    /// When the bar closes, in the feed's own time (the same clock as `time`).
    pub close_time: i64,
    pub message: String,
    pub frequency: AlertFrequency,
    /// Whether the execution ran on a realtime bar. Historical executions never notify.
    pub is_realtime: bool,
    /// Whether the execution was the bar's closing one.
    pub is_confirmed: bool,
}

/// A confirmed bar of the series a script (or a request's expression) runs on, with the bar length
/// in force when it ran: a bar after a gap in the data is longer than the one before.
#[derive(Clone, Debug)]
pub struct LoggedBar {
    pub bar: Kline,
    pub seconds: f64,
}

/// Which series of which request a [`SecuritySite`] belongs to: the call site, and what it asked
/// for there. One call reads many series when its arguments vary, in a loop over symbols or
/// timeframes above all, and each keeps a state of its own.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SiteId {
    /// The call site's key (`Session::site_key`).
    pub site: usize,
    /// The index of what was asked for in `Session::request_contexts`.
    pub context: usize,
}

/// The series a request asks for, which decides what its state holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RequestContext {
    pub symbol: String,
    /// The requested bar length, as `f64::to_bits`.
    pub interval: u64,
}

/// The arguments TradingView takes as `simple`: a call site passes the same ones on every bar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FixedOptions {
    pub gaps_on: bool,
    pub lookahead_on: bool,
    pub recent_bars: usize,
}

/// What one series of a `request.security` call site remembers between chart bars.
#[derive(Clone, Debug)]
pub struct SecuritySite {
    /// Open of the higher-timeframe bucket the chart bars are currently in; for another symbol's
    /// series read with `lookahead_on`, of the candle the last historical bar was in.
    pub bucket: Option<i64>,
    /// The confirmed chart bars of that bucket so far, folded into one candle.
    pub accumulated: Option<Kline>,
    /// Whether `accumulated` holds bars whose bucket has not been completed yet.
    pub has_pending_bars: bool,
    /// Whether the history from before the chart's first bar has been fed in.
    pub is_warmed_up: bool,
    /// The open of the newest candle of another symbol's series the site has taken in.
    pub completed_through: Option<i64>,
    /// Where the newest `calc_bars_count` buckets of the requested timeframe begin, for a request
    /// that limits them: earlier chart bars read `na`. Found on the first call, counting the live
    /// bar that follows the history among the chart's bars.
    pub window_start: Option<i64>,
    /// The data source's whole candle of the bucket the chart's first bar opens inside, when the
    /// source has it: the chart's bars hold only the rest of it.
    pub first_candle: Option<Kline>,
    /// What `lookahead_on` returned on historical bars of the bucket opening at `.0`: the
    /// expression on that bucket as it ended, evaluated on the bucket's first call and reused.
    pub ahead: Option<(i64, SiteValue)>,
    /// Every candle of the series this site evaluates the expression on, known before the run
    /// reached them: what a request nested in the expression reads ahead in. Kept only for a script
    /// that looks ahead.
    pub known: Option<Arc<Vec<Kline>>>,
    /// The expression's own state, not shared with the chart script.
    pub state: Box<RuntimeState>,
    /// The higher-timeframe candles this site has completed, which a request inside its expression
    /// replays when that inner call skipped some of them. Kept only for scripts that request.
    pub bars: Log<LoggedBar>,
    /// The expression's value on the last completed higher-timeframe bar.
    pub last_result: SiteValue,
    /// The chart bar this site last answered, and what it answered, for a second call.
    pub processed_bar: Option<i64>,
    pub bar_result: SiteValue,
    /// Checkpoints not yet rewound (`rewind`).
    pub(super) marks: Vec<SiteMark>,
}

impl Default for SecuritySite {
    fn default() -> Self {
        Self {
            bucket: None,
            accumulated: None,
            has_pending_bars: false,
            is_warmed_up: false,
            completed_through: None,
            window_start: None,
            first_candle: None,
            ahead: None,
            known: None,
            state: Box::new(RuntimeState::before_first_bar()),
            bars: Log::default(),
            last_result: SiteValue::na(),
            processed_bar: None,
            bar_result: SiteValue::na(),
            marks: Vec::new(),
        }
    }
}

/// Everything a script run accumulates. There is one for the chart and one per request site; what
/// may have to be undone (a realtime tick, a request's developing candle) runs on it between
/// `checkpoint` and `rewind` (see `runtime::rewind`), never on a copy.
#[derive(Clone, Debug, Default)]
pub struct RuntimeState {
    pub variables: FastMap<String, RuntimeValue>,
    pub histories: FastMap<String, Log<RuntimeValue>>,
    /// The bar a function-local series (`fn:<site>:<name>` in `histories`) was last written on, so
    /// several calls in one bar leave one value.
    pub local_history_bar: FastMap<String, i64>,
    /// This bar's value of every `expression[n]` whose base is not a plain name, by history key.
    pub expression_values: FastMap<String, RuntimeValue>,
    /// Complete state for each `ta.*` call site. It belongs to the working state so an
    /// unconfirmed realtime tick is rolled back together with variables and containers.
    pub ta_states: FastMap<usize, ta::State>,
    /// The seeded generators of `math.random`. Not marked: an unconfirmed bar's draws stay drawn.
    pub random: crate::builtins::random::Generators,
    /// The `once` structures (by site key) whose block has run; they never run it again. A scan of a
    /// short list: a script has a handful of them, and a set here made `RuntimeState` large enough to
    /// slow four sessions running at once by 11% (`simultaneous_x4`, when each tick copied it).
    pub once_finished: Vec<usize>,
    pub plots: FastMap<usize, PlotOutput>,
    pub hlines: FastMap<usize, HorizontalLine>,
    pub markers: FastMap<usize, MarkerOutput>,
    pub arrows: FastMap<usize, ArrowOutput>,
    pub backgrounds: FastMap<usize, ColorOutput>,
    pub bar_colors: FastMap<usize, ColorOutput>,
    pub fills: FastMap<usize, FillOutput>,
    // Reference-typed objects live in the state so realtime rollback restores them
    // together with the variables that point at them. The collections and objects among them are
    // freed once nothing reaches them (`runtime::reclaim`).
    pub arrays: Table<Array>,
    pub maps: Table<Map>,
    pub matrices: Table<Matrix>,
    /// Instances of script-defined types, by handle.
    pub instances: Table<Object>,
    /// What every series `request.security` call sites read remembers.
    pub securities: FastMap<SiteId, SecuritySite>,
    pub lines: FastMap<usize, LineOutput>,
    pub labels: FastMap<usize, LabelOutput>,
    pub boxes: FastMap<usize, BoxOutput>,
    pub linefills: FastMap<usize, LinefillOutput>,
    pub polylines: FastMap<usize, PolylineOutput>,
    pub tables: Table<TableOutput>,
    /// The deleted tables a handle may still name (`runtime::reclaim` drops the others).
    pub deleted_tables: Table<DeletedTable>,
    pub candles: FastMap<usize, CandleOutput>,
    pub alerts: Vec<AlertEvent>,
    pub broker: Broker,
    pub next_reference: usize,
    /// The copies slices came apart onto (`array::detach_slices`). No name holds one, and an
    /// unconfirmed tick does not roll one back: its elements, or for a slice of a slice its end.
    pub(crate) detached_copies: Vec<usize>,
    /// The collections the running bar has read from a history (`runtime::collection_history`).
    pub(crate) historical: HistoricalReads,
    /// When the unreachable collections are next looked for (`runtime::reclaim`).
    pub(crate) sweep: Schedule,
    pub bar_index: i64,
    pub instructions: usize,
    /// Checkpoints not yet rewound (`rewind`).
    pub(crate) marks: Vec<StateMark>,
}

impl RuntimeState {
    /// A state about to run its series' first bar. Every bar advances `bar_index` before it runs,
    /// so the first executes as bar 0, on the chart and in a request alike.
    pub fn before_first_bar() -> Self {
        Self {
            bar_index: -1,
            ..Self::default()
        }
    }
}
