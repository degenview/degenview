//! `request.security` and `request.security_lower_tf`, ported from
//! `PineRuntimeSession+Security.swift` + `+ForeignSecurity.swift`. These are the one Pine builtin
//! family that is not a pure `RuntimeState` handler: the `expression` argument is kept unevaluated
//! and runs against a higher (or foreign, or finer) series by swapping `working` for the call site's
//! own `SecuritySite.state` and calling `Session::eval`. The `SecurityDataProvider` supplies the
//! other symbol's / finer-timeframe candles; the chart's own higher timeframe is folded from the
//! chart's bars.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::fast_hash::FastMap;
use super::rewind::Log;
use super::security_slice;
use super::session::{SeriesAnswer, Session};
use super::site_value::SiteValue;
use super::state::{FixedOptions, LoggedBar, RequestContext, RuntimeState, SecuritySite, SiteId};
use super::support::{ChartSpan, MAX_SERIES_CANDLES, SecurityKey, SeriesDepth};
use super::types::{BarFlags, RuntimeContext};
use super::value::{RefKind, RuntimeValue};
use crate::builtins::array;
use crate::logs::{LogLevel, LogRequest};
use crate::syntax::ast::{Argument, Expression, Statement};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::time;
use degenview_bars::session_choice;
use degenview_bars::synthetic::ticker;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::{Calendar, Grid};

/// How many `request.*` expressions may contain one another.
const SECURITY_NESTING_LIMIT: usize = 3;

/// A chart bar (or a candle of the enclosing request) a call site takes in. `skipped_after` is set
/// for a bar the site was not called on, replayed later: how many logged bars came after it.
#[derive(Clone, Copy)]
struct Step<'a> {
    bar: &'a Kline,
    confirmed: bool,
    chart: ChartBar,
    skipped_after: Option<usize>,
}

/// The chart bar a request is evaluated for, which decides the request's `barstate.*`: the series
/// the expression runs on is the same run, so a candle is realtime when the chart bar is and the
/// candle does not end before the chart bar opens (an older candle caught up on a live bar is
/// history), and it is the last when it holds the chart bar's final instant.
#[derive(Clone, Copy)]
struct ChartBar {
    /// When the chart bar opens; `i64::MAX` for history before the chart's first bar.
    start: i64,
    /// When the chart bar closes (exclusive), where its bucket ends: a bar that does not divide the
    /// day is cut at midnight. `i64::MIN` for history before the chart's first bar.
    end: i64,
    /// Where the chart's last bar closes (`i64::MIN` when it is not known): the candle that holds
    /// that instant is the last of the series (`barstate.islast`), whichever chart bar reads it.
    last_end: i64,
    /// Where the history the chart was loaded with ends, when it is known: with a live bar it is the
    /// moment the script was loaded (`Session::history_end`). The candle that closed last by then is
    /// the request's last confirmed history bar (`barstate.islastconfirmedhistory`), and a candle
    /// that ends after it is realtime on a realtime chart bar.
    history_end: Option<i64>,
    /// Where the history the session was loaded with ends (`Session::history_end`), None when it
    /// was never loaded as one: a candle that closed by then is confirmed (`barstate.isconfirmed`).
    loaded_end: Option<i64>,
    realtime: bool,
    /// Whether this is the chart bar's first tick (`barstate.isnew`); true on history.
    new: bool,
    /// Whether the chart bar closes with this execution, so nothing done on it is rolled back.
    confirmed: bool,
    /// Where the market of the series being read cuts its buckets: the chart's own, or another
    /// symbol's.
    series_grid: Grid,
    /// The candles of the series, when the provider holds them (a finer or a foreign request): its
    /// last candle, and the last that closed by the history's end, are not where the chart's own
    /// buckets would put them (a stock has no candle between the close and the next open).
    candles: Option<SeriesEdges>,
}

/// The candles of a requested series that `barstate.islast` and `barstate.islastconfirmedhistory`
/// name, by open time.
#[derive(Clone, Copy)]
struct SeriesEdges {
    last: i64,
    last_confirmed: Option<i64>,
}

impl ChartBar {
    /// History the chart does not show: the candles before its first bar.
    const BEFORE_CHART: Self = Self {
        start: i64::MAX,
        end: i64::MIN,
        last_end: i64::MIN,
        history_end: None,
        loaded_end: None,
        realtime: false,
        new: true,
        confirmed: true,
        series_grid: Grid::Utc,
        candles: None,
    };

    /// The bar `bar` runs as. `history_end` is `Session::history_end`; without it the chart bar
    /// that is the last confirmed history one ends the history. `last_bar_time` is where the chart's
    /// last bar opens, when known; without it only the bar that is the last one has the last candle.
    fn of(
        grid: Grid,
        bar: &Kline,
        seconds: f64,
        flags: &BarFlags,
        history_end: Option<i64>,
        last_bar_time: Option<i64>,
    ) -> Self {
        let end = Self::end_of(grid, bar, seconds);
        let last_end = flags
            .is_last
            .then_some(end)
            .or_else(|| last_bar_time.map(|open| time::bucket::bar_end(grid, open, seconds)))
            .unwrap_or(i64::MIN);
        Self {
            start: bar.open_time,
            end,
            last_end,
            history_end: history_end.or(flags.is_last_confirmed_history.then_some(end)),
            loaded_end: history_end,
            realtime: flags.is_realtime,
            new: flags.is_new,
            confirmed: flags.is_confirmed,
            series_grid: grid,
            candles: None,
        }
    }

    /// This chart bar reading the series `candles` of `interval` seconds, cut on `series_grid`.
    /// `series_end` is where that series' history ends ([`Session::history_end_for`]).
    fn reading(
        mut self,
        candles: &[Kline],
        interval: f64,
        series_grid: Grid,
        series_end: Option<i64>,
    ) -> Self {
        if self.loaded_end.is_some() {
            self.history_end = series_end;
            self.loaded_end = series_end;
        }
        let edges = candles.last().map(|last| SeriesEdges {
            last: last.open_time,
            last_confirmed: self.history_end.and_then(|end| {
                let closed = candles.partition_point(|candle| {
                    time::bucket::end(series_grid, candle.open_time, interval) <= end
                });
                closed.checked_sub(1).map(|index| candles[index].open_time)
            }),
        });
        Self {
            candles: edges,
            series_grid,
            ..self
        }
    }

    /// Whether `candle` of `interval` seconds is complete in the data this run was loaded with: it
    /// ended by the history's end (always, when that is not known). The one still forming on a live
    /// chart bar is not, so it is read as a tick and is not confirmed.
    fn has_closed(&self, candle: &Kline, interval: f64) -> bool {
        self.loaded_end.is_none_or(|end| {
            time::bucket::end(self.series_grid, candle.open_time, interval) <= end
        })
    }

    /// A confirmed chart bar before the one now running, replayed for a site the call skipped.
    fn replayed(grid: Grid, bar: &Kline, seconds: f64, history_end: Option<i64>) -> Self {
        Self {
            start: bar.open_time,
            end: Self::end_of(grid, bar, seconds),
            history_end,
            loaded_end: history_end,
            series_grid: grid,
            ..Self::BEFORE_CHART
        }
    }

    /// Where the bar closes: the end of its bucket, which is not `open_time + seconds` for a length
    /// that does not divide the day (a 5h bar opened at 20:00 closes at midnight) or a calendar month.
    fn end_of(grid: Grid, bar: &Kline, seconds: f64) -> i64 {
        time::bucket::bar_end(grid, bar.open_time, seconds)
    }

    /// The bar states of `candle`, a candle of `interval` seconds, evaluated for this chart bar.
    ///
    /// The last confirmed history bar and the last bar belong to the requested series, not to the
    /// chart bar. The last confirmed history bar is the last candle that closed with the history,
    /// so the one whose successor is not history (a `"1D"` request on a 4h chart, probe P12), and
    /// the last bar is the series' final candle: the one that holds the chart's last instant (a
    /// `"1D"` request with `lookahead_on` reads it on every chart bar of the day, probes A and R4).
    /// A series the provider holds names them by its candles (`SeriesEdges`).
    ///
    /// A candle is realtime on a realtime chart bar when it ends after the history did: one that
    /// closed before the script was loaded is history even inside the live chart bar (probe S2: of
    /// the 15m candles of a live 4h bar only the one forming at load was realtime).
    ///
    /// A candle is new on history and on the first tick of the chart bar that opens it: a chart bar
    /// that starts inside a candle sees that candle as already running.
    ///
    /// A candle is confirmed once it closed, and on history also while it develops (`lookahead_on`)
    /// when it closes by the history's end: the candle is complete in the data, whichever chart bar
    /// reads it. The one still open at the history's end, and one developing in real time, is not
    /// (TradingView-measured: a completed month reads 1 from every chart bar inside it, the final
    /// incomplete month 0, probes A and B; a developing day on a 4h history reads 1, probe R1).
    fn flags_of(&self, candle: &Kline, interval: f64, commit: bool, is_first: bool) -> BarFlags {
        let candle_end = time::bucket::end(self.series_grid, candle.open_time, interval);
        let (is_last, is_last_confirmed_history) = match self.candles {
            Some(edges) => (
                candle.open_time == edges.last,
                edges.last_confirmed == Some(candle.open_time),
            ),
            None => (
                candle.open_time < self.last_end && self.last_end <= candle_end,
                self.history_end.is_some_and(|end| {
                    candle_end <= end
                        && time::bucket::following_end(self.series_grid, candle.open_time, interval)
                            > end
                }),
            ),
        };
        let is_realtime =
            self.realtime && candle_end > self.start.max(self.history_end.unwrap_or(i64::MIN));
        BarFlags {
            is_first,
            is_last,
            is_history: !is_realtime,
            is_realtime,
            is_new: !is_realtime || (self.new && candle.open_time >= self.start),
            is_confirmed: commit || self.loaded_end.is_some_and(|end| candle_end <= end),
            is_last_confirmed_history,
        }
    }
}

/// The session state that belongs to the series now running, which a request's expression swaps for
/// its own (`Session::enter_series`, `leave_series`). `bar_index` and `instructions` of `working`
/// are the request's to advance, and the nesting depth is counted by the caller: neither travels.
struct SeriesFrame {
    /// The bar-by-bar state: the chart's, or the call site's own.
    working: RuntimeState,
    /// The confirmed bars of the series (`Session::series_bars`).
    bars: Log<LoggedBar>,
    /// The chart variables the running expression reads (`Session::security_globals`); none on the
    /// chart itself.
    globals: Option<FastMap<String, RuntimeValue>>,
    /// The `varip` values of the series.
    intrabar: FastMap<String, RuntimeValue>,
    bar_seconds: f64,
    /// The chart's own bar length, known only while a request runs.
    chart_bar_seconds: Option<f64>,
    /// Where the series' market cuts its periods, set only while a request runs
    /// (`Session::series_grid`).
    grid: Option<Grid>,
    /// The series' candles known ahead of the run (`Session::known_bars`).
    known: Option<Arc<Vec<Kline>>>,
}

/// One `request.security` call's resolved arguments. `foreign` holds another symbol's series; it is
/// None for the chart's own symbol.
struct SecurityRequest {
    /// The symbol asked for, as the script wrote it (empty for the chart's own).
    symbol: String,
    interval: f64,
    expression: Expression,
    lookahead_on: bool,
    gaps_on: bool,
    /// `calc_bars_count`: the newest candles of the requested timeframe the request evaluates. 0 is
    /// every one.
    recent_bars: usize,
    foreign: Option<Arc<Vec<Kline>>>,
    /// Where the chart ended when `foreign` was asked for ([`SecurityRequest::may_be_half_formed`]).
    /// None for the chart's own symbol, and for a provider that was not told.
    asked_end: Option<i64>,
    /// Where the series' market cuts its buckets (the chart's for its own symbol).
    grid: Grid,
    /// How late the series' market is published (the chart's for its own symbol).
    data_delay_ms: i64,
}

impl SecurityRequest {
    /// Whether `candle` of `foreign` may be only as far as the chart had come when the series was
    /// asked for, the chart then ending inside it: so it stays until an ask past it succeeds.
    fn may_be_half_formed(&self, candle: &Kline) -> bool {
        self.asked_end.is_some_and(|asked| {
            candle.open_time < asked
                && asked < time::bucket::end(self.grid, candle.open_time, self.interval)
        })
    }
}

// MARK: Entry points

impl Session {
    /// A request inside another request's expression (`dynamic_requests`) runs against the outer
    /// series; the depth is bounded so a function that requests itself cannot run away.
    fn check_nesting(&self, name: &str, range: SourceRange) -> Result<(), Diagnostic> {
        if self.security_depth >= SECURITY_NESTING_LIMIT {
            return Err(Diagnostic::error(
                "PINE4023",
                DiagnosticCategory::Runtime,
                format!("{name} is nested more than {SECURITY_NESTING_LIMIT} requests deep."),
                range,
            ));
        }
        Ok(())
    }

    /// `request.security(symbol, timeframe, expression, ...)`.
    pub(crate) fn security_call(
        &mut self,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.check_nesting("request.security", range)?;
        let Some(request) = self.security_request(arguments, site, context, range)? else {
            // An invalid symbol/timeframe the script asked to ignore: na, shaped like the expression.
            return Ok(RuntimeValue::Na);
        };
        if let Some(candles) = request.foreign.clone() {
            // A finer series is read through the chart bar's intrabars, whichever symbol it is of:
            // the last one stands for the bar, the first with `lookahead_on` (TradingView probe S5:
            // ETHUSDT `"5"` on a live BTCUSDT 1h bar reads its 13:15 candle, and 13:00 with
            // `lookahead_on`, as the chart's own symbol does).
            if request.interval < self.bar_seconds {
                return self.serve_finer_series(&request, &candles, site, context);
            }
            return self.serve_foreign(&request, &candles, site, context);
        }
        if request.interval < self.bar_seconds {
            return self.serve_finer_security(&request, site, range, context);
        }
        self.serve_security(&request, site, context)
    }

    /// The chart's own run of a request's expression that changes a collection or object, after the
    /// request has its value. TradingView does this at every call that runs, whatever the symbol
    /// and timeframe (an invalid symbol too): the chart's objects change with the chart's values,
    /// the result is dropped, `log.*()` writes nothing and `runtime.error()` still stops the
    /// script. An expression that changes nothing does not run here.
    pub(crate) fn run_on_chart(
        &mut self,
        arguments: &[Argument],
        context: &mut RuntimeContext,
    ) -> Result<(), Diagnostic> {
        // Keys are source positions, so each program has its own.
        let Some(expression) = security_slice::request_expression(arguments).filter(|expression| {
            self.changing_requests
                .get(&context.scope)
                .is_some_and(|changing| changing.contains(&security_slice::key(expression)))
        }) else {
            return Ok(());
        };
        self.logs.mute();
        let evaluated = self.eval(expression, context);
        self.logs.unmute();
        evaluated.map(drop)
    }

    /// `request.security` to a timeframe finer than the chart's: the expression runs on the chart
    /// bar's intrabars and the value of the last one stands for the bar, or of the first with
    /// `lookahead_on`, as in Pine (TradingView probe S1: an AAPL 1D chart reads a `"60"` request's
    /// 15:30 candle, and its 9:30 one with `lookahead_on`).
    fn serve_finer_security(
        &mut self,
        request: &SecurityRequest,
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let Some(candles) = self.lower_timeframe_candles(
            None,
            request.interval,
            request.recent_bars,
            &context.flags,
        ) else {
            return Err(Diagnostic::error(
                "PINE4021",
                DiagnosticCategory::Runtime,
                "request.security to a finer timeframe needs that timeframe's candles for this symbol, and none are available.",
                range,
            ));
        };
        self.serve_finer_series(request, &candles, site, context)
    }

    /// The expression on the intrabars `candles` (of any symbol) hold for the chart bar: the value of
    /// the last stands for the bar, or of the first with `lookahead_on`.
    fn serve_finer_series(
        &mut self,
        request: &SecurityRequest,
        candles: &[Kline],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let intrabars = self.serve_intrabars(candles, request, site, context)?;
        Ok(self.pick_intrabar(intrabars, request.lookahead_on))
    }

    /// How many values `expression` yields when it is a tuple: a literal `[a, b]`, or a call of a
    /// script function whose last statement is one. None for a single value or when unknown.
    fn tuple_arity(&self, expression: &Expression, context: &RuntimeContext) -> Option<usize> {
        match expression {
            Expression::Tuple(items, _) => Some(items.len()),
            Expression::Call { name, range, .. } => {
                let function = self.scoped_function(name, *range, context).ok().flatten()?;
                match function.body.last()? {
                    Statement::Expression(Expression::Tuple(items, _)) => Some(items.len()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The first or the last element of the array (or of each array of a tuple) `serve_intrabars`
    /// returned.
    fn pick_intrabar(&self, intrabars: RuntimeValue, first: bool) -> RuntimeValue {
        match intrabars {
            RuntimeValue::Tuple(items) => RuntimeValue::Tuple(
                items
                    .into_iter()
                    .map(|item| self.pick_intrabar(item, first))
                    .collect(),
            ),
            RuntimeValue::Ref(RefKind::Array, id) => self
                .working
                .arrays
                .items(id)
                .and_then(|values| if first { values.first() } else { values.last() })
                .cloned()
                .unwrap_or(RuntimeValue::Na),
            other => other,
        }
    }

    /// `request.security_lower_tf(symbol, timeframe, expression, ...)`.
    pub(crate) fn security_lower_tf_call(
        &mut self,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.check_nesting("request.security_lower_tf", range)?;
        const PARAMETERS: [&str; 7] = [
            "symbol",
            "timeframe",
            "expression",
            "ignore_invalid_symbol",
            "currency",
            "ignore_invalid_timeframe",
            "calc_bars_count",
        ];
        let (values, expression) = self.security_arguments(arguments, &PARAMETERS, context)?;
        let Some(expression) = expression else {
            return Err(Diagnostic::error(
                "PINE4024",
                DiagnosticCategory::Runtime,
                "request.security_lower_tf needs a symbol, a timeframe and an expression.",
                range,
            ));
        };
        self.hold_options("request.security_lower_tf", site, &values, context, range)?;
        if let Some(RuntimeValue::String(text)) = values.get("symbol") {
            let foreign = !(text.is_empty() || *text == self.symbol.ticker_id);
            if foreign
                && self.security_data.is_none()
                && values.get("ignore_invalid_symbol") != Some(&RuntimeValue::Bool(true))
            {
                return Err(self.unserved_symbol(text, range));
            }
        }
        let seconds = values
            .get("timeframe")
            .and_then(RuntimeValue::text_value)
            .and_then(time::seconds_of_timeframe);
        let recent_bars = calc_bars_count(&values);
        let symbol = match values.get("symbol") {
            Some(RuntimeValue::String(text)) if !text.is_empty() => text.clone(),
            _ => self.symbol.ticker_id.clone(),
        };
        let usable = seconds.is_some_and(|seconds| seconds <= self.bar_seconds);
        if !usable
            && self.bar_seconds > 0.0
            && values.get("ignore_invalid_timeframe") != Some(&RuntimeValue::Bool(true))
        {
            return Err(Diagnostic::error(
                "PINE4021",
                DiagnosticCategory::Runtime,
                "request.security_lower_tf needs a timeframe no longer than the chart's.",
                range,
            ));
        }
        if let Some(seconds) = seconds
            && seconds < self.bar_seconds
            && let Some(candles) = self.lower_timeframe_candles(
                values.get("symbol"),
                seconds,
                recent_bars,
                &context.flags,
            )
        {
            let (grid, data_delay_ms) = match values.get("symbol") {
                Some(RuntimeValue::String(text)) => {
                    (self.series_grid(text), self.series_delay_ms(text))
                }
                _ => (self.symbol.grid, self.symbol.data_delay_ms),
            };
            let request = SecurityRequest {
                symbol,
                interval: seconds,
                expression,
                lookahead_on: false,
                gaps_on: false,
                recent_bars,
                foreign: None,
                asked_end: None,
                grid,
                data_delay_ms,
            };
            return self.serve_intrabars(&candles, &request, site, context);
        }
        // The chart's own timeframe: its bars are the candles the count is of.
        if self.outside_calc_window(recent_bars) {
            let columns = self.tuple_arity(&expression, context);
            return Ok(empty_shaped(columns, self));
        }
        // The chart's own timeframe: each chart bar is its own single intrabar.
        let mut intrabars: Option<RuntimeValue> = None;
        if let Some(seconds) = seconds
            && seconds == self.bar_seconds
        {
            intrabars = Some(self.serve_security(
                &SecurityRequest {
                    symbol,
                    interval: seconds,
                    expression: expression.clone(),
                    lookahead_on: false,
                    gaps_on: false,
                    recent_bars,
                    foreign: None,
                    asked_end: None,
                    grid: self.symbol.grid,
                    data_delay_ms: self.symbol.data_delay_ms,
                },
                site,
                context,
            )?);
        }
        let columns = match &intrabars {
            Some(RuntimeValue::Tuple(values)) => Some(values.len()),
            _ => self.tuple_arity(&expression, context),
        };
        if let Some(columns) = columns {
            let Some(RuntimeValue::Tuple(values)) = intrabars else {
                return Ok(RuntimeValue::Tuple(
                    (0..columns).map(|_| self.make_array(Vec::new())).collect(),
                ));
            };
            return Ok(RuntimeValue::Tuple(
                values
                    .into_iter()
                    .map(|value| self.make_array(vec![value]))
                    .collect(),
            ));
        }
        Ok(self.make_array(intrabars.map_or(Vec::new(), |value| vec![value])))
    }
}

/// `symbol` over the regular session, with whatever chart construction it carries.
fn regular_hours(symbol: &str) -> String {
    let (plain, construction) = ticker::split(symbol);
    let plain = session_choice::split(plain).0;
    match construction {
        Some(construction) => ticker::encode(plain, &construction),
        None => plain.to_owned(),
    }
}

impl Session {
    /// The chart bar `bar` that a request now runs for.
    fn chart_bar(&self, bar: &Kline, flags: &BarFlags) -> ChartBar {
        // Inside a request the chart's last bar is not the running series' own: the series' last is
        // the last of its known candles, when they are kept, so that a value read ahead has the same
        // flags whichever bar of the series asks for it; otherwise only the flags say.
        // Nor is it known when it is this bar (a run that is not a loaded history takes each bar as
        // the last so far): the flags say too.
        let series_last = if self.security_depth == 0 {
            self.last_bar_time
        } else {
            self.known_bars
                .as_ref()
                .and_then(|known| known.last())
                .map(|last| last.open_time)
        };
        let last_bar_time = series_last.filter(|last| *last > bar.open_time);
        ChartBar::of(
            self.symbol.grid,
            bar,
            self.bar_seconds,
            flags,
            self.history_end,
            last_bar_time,
        )
    }

    /// Reads the call's arguments; `expression` stays unevaluated. None when the symbol or timeframe
    /// cannot be served and the script passed `ignore_invalid_*`.
    /// Whether `symbol` names the series the chart itself runs on. On a price-based chart the
    /// chart's bars are constructed ones, so even its own symbol is requested from the provider:
    /// `request.security()` on a standard ticker gives the real market data there.
    fn is_chart_series(&self, symbol: &str) -> bool {
        self.symbol.chart.is_standard() && (symbol.is_empty() || symbol == self.symbol.ticker_id)
    }

    /// How late `symbol`'s market is published: the chart's own, or the provider's say for another.
    fn series_delay_ms(&self, symbol: &str) -> i64 {
        if self.is_chart_series(symbol) {
            return self.symbol.data_delay_ms;
        }
        self.security_data
            .as_ref()
            .map_or(0, |provider| provider.data_delay_ms(symbol))
    }

    /// Whether `symbol`'s values are published after the times they describe, where looking ahead
    /// would hand a bar a figure nobody had yet. Says so in the Pine Logs, once a run.
    fn published_later(&mut self, symbol: &str, range: SourceRange) -> bool {
        let later = if self.is_chart_series(symbol) {
            self.symbol.point_in_time
        } else {
            self.security_data
                .as_ref()
                .is_some_and(|provider| provider.point_in_time(symbol))
        };
        if later && !self.lookahead_warned {
            self.lookahead_warned = true;
            let named = if symbol.is_empty() {
                &self.symbol.ticker_id
            } else {
                symbol
            };
            let message = format!(
                "barmerge.lookahead_on is ignored for {named}: its values are published after the \
                 times they describe."
            );
            self.logs.record(LogLevel::Warning, message, None, range);
        }
        later
    }

    /// Where `symbol`'s market cuts its buckets: the chart's own, or the provider's say for another.
    fn series_grid(&self, symbol: &str) -> Grid {
        if self.is_chart_series(symbol) {
            return self.symbol.grid;
        }
        self.security_data
            .as_ref()
            .map_or(Grid::Utc, |provider| provider.grid(symbol))
    }

    fn security_request(
        &mut self,
        arguments: &[Argument],
        site: usize,
        context: &mut RuntimeContext,
        range: SourceRange,
    ) -> Result<Option<SecurityRequest>, Diagnostic> {
        const PARAMETERS: [&str; 9] = [
            "symbol",
            "timeframe",
            "expression",
            "gaps",
            "lookahead",
            "ignore_invalid_symbol",
            "currency",
            "ignore_invalid_timeframe",
            "calc_bars_count",
        ];
        let (values, expression) = self.security_arguments(arguments, &PARAMETERS, context)?;
        let Some(expression) = expression else {
            return Err(Diagnostic::error(
                "PINE4024",
                DiagnosticCategory::Runtime,
                "request.security needs a symbol, a timeframe and an expression.",
                range,
            ));
        };
        self.hold_options("request.security", site, &values, context, range)?;
        let ignore_symbol = values.get("ignore_invalid_symbol") == Some(&RuntimeValue::Bool(true));
        let symbol_name = match values.get("symbol") {
            Some(RuntimeValue::String(name)) => name.clone(),
            _ => {
                if ignore_symbol {
                    return Ok(None);
                }
                return Err(self.unserved_symbol("", range));
            }
        };
        let symbol_name = if symbol_name.is_empty() {
            self.symbol.ticker_id.clone()
        } else {
            symbol_name
        };
        let interval = match self.security_interval(values.get("timeframe"), range) {
            Ok(interval) => interval,
            Err(error) => {
                if values.get("ignore_invalid_timeframe") == Some(&RuntimeValue::Bool(true)) {
                    return Ok(None);
                }
                return Err(error);
            }
        };
        // A day or more is the regular session's candles whatever hours the ticker shows, as on
        // TradingView (probed 2026-12-08): the chart's extended bars are not folded into it.
        let symbol_name = if interval >= 86_400.0 {
            regular_hours(&symbol_name)
        } else {
            symbol_name
        };
        let is_chart_symbol = self.is_chart_series(&symbol_name);
        if !is_chart_symbol && self.security_data.is_none() {
            if ignore_symbol {
                return Ok(None);
            }
            return Err(self.unserved_symbol(&symbol_name, range));
        }
        // Chart bars that straddle the requested candle's boundaries cannot be folded into it: the
        // candle comes from the data source, as another symbol's does.
        let straddles = is_chart_symbol
            && interval > self.bar_seconds
            && self.bar_seconds > 0.0
            && !time::bucket::nests(interval, self.bar_seconds);
        let recent_bars = calc_bars_count(&values);
        let mut asked_end = None;
        let foreign = if !is_chart_symbol || straddles {
            let key = SecurityKey {
                symbol: symbol_name.clone(),
                interval,
                depth: SeriesDepth::of(recent_bars),
            };
            match self.series(
                key.clone(),
                context.flags.is_realtime,
                context.flags.is_confirmed,
            ) {
                Some(candles) => {
                    asked_end = self.asked_end(&key);
                    Some(candles)
                }
                None if straddles => {
                    return Err(self.unfoldable_timeframe(interval, range));
                }
                None => {
                    if ignore_symbol {
                        return Ok(None);
                    }
                    return Err(self.unserved_series(&key, range));
                }
            }
        } else {
            None
        };
        let grid = self.series_grid(&symbol_name);
        let data_delay_ms = self.series_delay_ms(&symbol_name);
        let asked_ahead = values.get("lookahead").and_then(RuntimeValue::text_value)
            == Some("barmerge.lookahead_on");
        let lookahead_on = asked_ahead && !self.published_later(&symbol_name, range);
        Ok(Some(SecurityRequest {
            symbol: if is_chart_symbol {
                String::new()
            } else {
                symbol_name
            },
            interval,
            expression,
            lookahead_on,
            gaps_on: values.get("gaps").and_then(RuntimeValue::text_value)
                == Some("barmerge.gaps_on"),
            recent_bars,
            foreign,
            asked_end,
            grid,
            data_delay_ms,
        }))
    }

    /// The provider's candles for `key`: asked once while it answers, and again once
    /// [`Session::security_retry_after`] has passed if it did not (a series it could not give is a
    /// moment, not a fact; see [`SeriesAnswer`]). A series is asked for again when the chart has
    /// grown past it ([`Session::has_outgrown`]): a bar replay stepping forward, or a history bar
    /// arriving, reaches candles the answer could not hold. On a realtime bar it is also asked for once
    /// [`Session::security_live_refresh`] has passed, since candles open after it was fetched: the
    /// live bar's intrabars (or another symbol's newest candle) would otherwise stay as they were at
    /// the load, and a new live bar would find none (`realtime`: the request is on a realtime bar).
    /// A refresh the provider fails keeps what the run had.
    pub(crate) fn series(
        &mut self,
        key: SecurityKey,
        realtime: bool,
        confirmed: bool,
    ) -> Option<Arc<Vec<Kline>>> {
        let forming = realtime && !confirmed;
        let mut previous = None;
        if let Some(known) = self.security_series.get_mut(&key) {
            known.read_live |= forming;
        }
        if let Some(known) = self.security_series.get(&key) {
            let closing = realtime && confirmed && known.read_live;
            let ask = match &known.candles {
                Some(candles) => {
                    realtime && known.asked.elapsed() >= self.security_live_refresh
                        || closing
                        || self.has_outgrown(&key, known, candles)
                }
                None => known.asked.elapsed() >= self.security_retry_after,
            };
            if !ask {
                return known.candles.clone();
            }
            previous = known
                .candles
                .clone()
                .map(|candles| (candles, known.reaches));
        }
        // The spacing is the nominal length a request's timeframe is compared with.
        let span = match (self.first_bar_time, self.last_bar_time) {
            (Some(start_ms), Some(last)) if self.bar_seconds > 0.0 => Some(ChartSpan {
                start_ms,
                end_ms: self.chart_end(last),
                spacing_ms: (self.bar_seconds * 1000.0).round() as i64,
            }),
            _ => None,
        };
        // Waiting for the provider is not the script's running time.
        let asked = std::time::Instant::now();
        let answer = self
            .security_data
            .as_ref()
            .and_then(|provider| match span {
                Some(span) => provider.candles_over(&key, span),
                None => provider.candles(&key),
            })
            .map(Arc::new);
        if let Some(deadline) = self.deadline_at.as_mut() {
            *deadline += asked.elapsed();
        }
        let failed = answer.is_none();
        let (answer, reaches) = match (answer, previous) {
            (Some(candles), _) => (Some(candles), self.last_bar_time),
            (None, Some((kept, reaches))) => (Some(kept), reaches),
            (None, None) => (None, self.last_bar_time),
        };
        self.security_series.insert(
            key,
            SeriesAnswer {
                candles: answer.clone(),
                reaches,
                failed,
                asked: std::time::Instant::now(),
                read_live: forming,
            },
        );
        answer
    }

    /// Where the chart ended when the series held for `key` was asked for.
    fn asked_end(&self, key: &SecurityKey) -> Option<i64> {
        let reaches = self.security_series.get(key)?.reaches?;
        (self.bar_seconds > 0.0).then(|| self.chart_end(reaches))
    }

    /// Whether the chart has reached candles that `known`, the answer for `key`, may not hold: its
    /// last bar is newer than the one the answer was asked for, and ends after the newest of
    /// `candles` does, or where it does if the answer came before (a day's candle serves all its
    /// hours but the last). A provider that failed to extend the
    /// answer is left alone for [`Session::security_retry_after`].
    fn has_outgrown(&self, key: &SecurityKey, known: &SeriesAnswer, candles: &[Kline]) -> bool {
        let Some(last) = self
            .last_bar_time
            .filter(|last| Some(*last) > known.reaches)
        else {
            return false;
        };
        if known.failed && known.asked.elapsed() < self.security_retry_after {
            return false;
        }
        candles.last().is_none_or(|newest| {
            let grid = self.series_grid(&key.symbol);
            let end = time::bucket::end(grid, newest.open_time, key.interval);
            let reached = self.chart_end(last);
            // A candle asked for while the chart was inside it may be only as far as the chart had
            // come, so it is asked for again on the bar that closes it, not only past it.
            reached > end
                || reached == end && known.reaches.is_none_or(|then| self.chart_end(then) < end)
        })
    }

    /// Where the chart whose last bar opens at `last` ends, exclusive as a provider's range is: the
    /// later of the bar's calendar end (a 31-day month closes a day after "open + 30 days": cut
    /// there the provider never sends that day's candle) and its open plus the chart's length (a
    /// stock's hourly bar opens at :30, off the UTC grid its bucket is cut on).
    fn chart_end(&self, last: i64) -> i64 {
        time::bucket::bar_end(self.symbol.grid, last, self.bar_seconds)
            .max(last + (self.bar_seconds * 1000.0).round() as i64)
    }

    /// The index of the first of `candles` that `calc_bars_count` (`recent_bars`) leaves: the
    /// newest that many which open before the chart ends. None without a count.
    fn first_counted(&self, candles: &[Kline], bar: &Kline, recent_bars: usize) -> Option<usize> {
        (recent_bars > 0).then(|| {
            let end = self.chart_end(self.last_bar_time.unwrap_or(bar.open_time));
            newest_first_index(candles, end - 1, recent_bars)
        })
    }

    /// Where the newest `count` buckets of `interval` seconds begin among the chart's bars, found by
    /// counting the buckets the bars fall in, newest first: the loop is bounded by the chart, not by
    /// the script's `calc_bars_count`. No window (`i64::MIN`) inside another request, whose
    /// candles' bar times are not kept.
    fn window_start(&self, grid: Grid, interval: f64, count: usize) -> i64 {
        if self.security_depth > 0 {
            return i64::MIN;
        }
        let mut window = i64::MIN;
        let mut buckets = 0;
        let mut newest = None;
        for open_time in self.bar_opens.iter().rev() {
            let bucket = time::bucket::start(grid, *open_time, interval);
            if newest == Some(bucket) {
                continue;
            }
            if buckets == count {
                break;
            }
            buckets += 1;
            newest = Some(bucket);
            window = bucket;
        }
        window
    }

    /// Whether the chart bar now running is older than the newest `recent_bars` chart bars, which
    /// `calc_bars_count` limits a request on the chart's own timeframe to (0 is no limit).
    fn outside_calc_window(&self, recent_bars: usize) -> bool {
        recent_bars > 0
            && self.working.bar_index
                < self.last_bar_index - i64::try_from(recent_bars).unwrap_or(i64::MAX) + 1
    }

    /// A candle that the chart's bars cannot be folded into, and the data source has none of.
    fn unfoldable_timeframe(&self, interval: f64, range: SourceRange) -> Diagnostic {
        let label = |seconds: f64| {
            time::timeframe_from_seconds(seconds.round() as i64)
                .unwrap_or_else(|| format!("{seconds}s"))
        };
        Diagnostic::error(
            "PINE4021",
            DiagnosticCategory::Runtime,
            format!(
                "request.security cannot build a {} candle from the chart's {} bars, which straddle its boundaries, and the data source has no {} candles for this symbol.",
                label(interval),
                label(self.bar_seconds),
                label(interval)
            ),
            range,
        )
    }

    fn unserved_symbol(&self, name: &str, range: SourceRange) -> Diagnostic {
        Diagnostic::error(
            "PINE4022",
            DiagnosticCategory::Runtime,
            if name.is_empty() || self.security_data.is_none() {
                "request.security only supports the chart's own symbol (syminfo.tickerid) here."
                    .to_owned()
            } else {
                unserved_symbol_message(name)
            },
            range,
        )
    }

    /// The error of a series its provider gave nothing for: why, where the provider says, else
    /// that the symbol has no data.
    fn unserved_series(&self, key: &SecurityKey, range: SourceRange) -> Diagnostic {
        let reason = self
            .security_data
            .as_ref()
            .and_then(|data| data.unserved_reason(key));
        match reason {
            Some(why) => Diagnostic::error(
                "PINE4022",
                DiagnosticCategory::Runtime,
                format!("No data was loaded for symbol '{}': {why}", key.symbol),
                range,
            ),
            None => self.unserved_symbol(&key.symbol, range),
        }
    }

    fn security_interval(
        &self,
        value: Option<&RuntimeValue>,
        range: SourceRange,
    ) -> Result<f64, Diagnostic> {
        let interval = match value {
            Some(RuntimeValue::String(text)) if !text.is_empty() => {
                time::seconds_of_timeframe(text).ok_or_else(|| {
                    Diagnostic::error(
                        "PINE4021",
                        DiagnosticCategory::Runtime,
                        "request.security needs a timeframe such as \"60\" or \"1D\".",
                        range,
                    )
                })?
            }
            _ => self.bar_seconds,
        };
        if interval <= 0.0 {
            return Err(Diagnostic::error(
                "PINE4021",
                DiagnosticCategory::Runtime,
                "The chart's bar length is not known yet.",
                range,
            ));
        }
        Ok(interval)
    }

    /// The call's arguments by parameter name; the `expression` stays unevaluated.
    fn security_arguments(
        &mut self,
        arguments: &[Argument],
        parameters: &[&str],
        context: &mut RuntimeContext,
    ) -> Result<(HashMap<String, RuntimeValue>, Option<Expression>), Diagnostic> {
        let mut values = HashMap::new();
        let mut expression = None;
        let mut position = 0usize;
        for argument in arguments {
            let name = argument.name.as_deref().or_else(|| {
                let name = parameters.get(position).copied();
                position += 1;
                name
            });
            let Some(name) = name else { continue };
            if name == "expression" {
                expression = Some(argument.value.clone());
            } else {
                values.insert(name.to_owned(), self.eval(&argument.value, context)?);
            }
        }
        Ok((values, expression))
    }

    /// Evaluates the candles the provider holds for the chart's own symbol that closed before the
    /// chart's first bar, so the expression starts with the history TradingView would give it.
    fn warm_up(
        &mut self,
        site: &mut SecuritySite,
        request: &SecurityRequest,
        before: i64,
    ) -> Result<(), Diagnostic> {
        site.is_warmed_up = true;
        let key = SecurityKey {
            symbol: self.symbol.ticker_id.clone(),
            interval: request.interval,
            depth: SeriesDepth::Chart,
        };
        // The candles before the chart's first bar are history: never refreshed.
        let Some(candles) = self.series(key, false, true) else {
            return Ok(());
        };
        for candle in candles.iter() {
            if time::bucket::end(request.grid, candle.open_time, request.interval) > before {
                break;
            }
            if site
                .window_start
                .is_some_and(|window| candle.open_time < window)
            {
                continue;
            }
            site.last_result = self.evaluate_higher_timeframe(
                site,
                candle,
                request,
                ChartBar::BEFORE_CHART,
                true,
            )?;
        }
        // A chart that opens inside a candle holds only the rest of it. The source's candle is the
        // one of that bucket, however it stamps it (Alpaca opens a day at New York midnight, a
        // bucket at UTC's), and is kept under the bucket's own times, as the folded one carries.
        let chart_candle = time::bucket::start(request.grid, before, request.interval);
        if chart_candle < before {
            site.first_candle = candles
                .iter()
                .find(|candle| {
                    time::bucket::start(request.grid, candle.open_time, request.interval)
                        == chart_candle
                })
                .map(|candle| Kline {
                    open_time: chart_candle,
                    close_time: time::bucket::end(request.grid, chart_candle, request.interval),
                    ..candle.clone()
                });
        }
        Ok(())
    }

    /// `folded`, a candle built from the chart's bars, or the data source's whole candle of the same
    /// bucket when the chart opened inside it and the source has it.
    fn whole_candle(site: &SecuritySite, folded: Kline) -> Kline {
        match &site.first_candle {
            Some(whole) if whole.open_time == folded.open_time => whole.clone(),
            _ => folded,
        }
    }

    /// The expression on the higher-timeframe bar the chart bar belongs to, through the call site's
    /// own state.
    fn serve_security(
        &mut self,
        request: &SecurityRequest,
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state, context| {
            session.evaluate_security(request, state, context)
        })
    }

    /// Refuses a call site whose `simple` arguments change, which TradingView refuses when it
    /// compiles. A state per value would replay the whole history on every new one.
    fn hold_options(
        &mut self,
        name: &str,
        site: usize,
        values: &HashMap<String, RuntimeValue>,
        context: &RuntimeContext,
        range: SourceRange,
    ) -> Result<(), Diagnostic> {
        let asks = |argument: &str, value: &str| {
            values.get(argument).and_then(RuntimeValue::text_value) == Some(value)
        };
        let passed = FixedOptions {
            gaps_on: asks("gaps", "barmerge.gaps_on"),
            lookahead_on: asks("lookahead", "barmerge.lookahead_on"),
            recent_bars: calc_bars_count(values),
        };
        let key = self.site_key(site, context);
        let first = *self.request_options.entry(key).or_insert(passed);
        let changed = if first.gaps_on != passed.gaps_on {
            "gaps"
        } else if first.lookahead_on != passed.lookahead_on {
            "lookahead"
        } else if first.recent_bars != passed.recent_bars {
            "calc_bars_count"
        } else {
            return Ok(());
        };
        Err(Diagnostic::error(
            "PINE4046",
            DiagnosticCategory::Runtime,
            format!(
                "Cannot call \"{name}\" with a \"{changed}\" that changes between calls. A \"simple\" value is expected."
            ),
            range,
        ))
    }

    /// The state `site` keeps for what `request` asks for.
    fn site_id(
        &mut self,
        site: usize,
        request: &SecurityRequest,
        context: &RuntimeContext,
    ) -> SiteId {
        let interval = request.interval.to_bits();
        let known = self
            .request_contexts
            .iter()
            .position(|known| known.interval == interval && known.symbol == request.symbol);
        let index = known.unwrap_or_else(|| {
            self.request_contexts.push(RequestContext {
                symbol: request.symbol.clone(),
                interval,
            });
            self.request_contexts.len() - 1
        });
        SiteId {
            site: self.site_key(site, context),
            context: index,
        }
    }

    /// Runs `evaluate` on what the call site `site` remembers of `request`'s series, taken out of the chart's state
    /// meanwhile and put back however it ends: a rewind keeps only the sites it finds. A second
    /// call on one chart bar gets the first one's answer.
    fn through_site(
        &mut self,
        site: usize,
        request: &SecurityRequest,
        context: &mut RuntimeContext,
        evaluate: impl FnOnce(
            &mut Self,
            &mut SecuritySite,
            &mut RuntimeContext,
        ) -> Result<RuntimeValue, Diagnostic>,
    ) -> Result<RuntimeValue, Diagnostic> {
        let key = self.site_id(site, request, context);
        let mut state = self.working.securities.remove(&key).unwrap_or_default();
        self.request_path.push(key);
        let value = if state.processed_bar == Some(context.bar.open_time) {
            Ok(state.bar_result.hand_out(&mut self.working))
        } else {
            evaluate(self, &mut state, context)
        };
        self.request_path.pop();
        self.working.securities.insert(key, state);
        value
    }

    fn evaluate_security(
        &mut self,
        request: &SecurityRequest,
        state: &mut SecuritySite,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bar = context.bar.clone();
        if request.recent_bars > 0 && state.window_start.is_none() {
            state.window_start =
                Some(self.window_start(request.grid, request.interval, request.recent_bars));
        }
        if !state.is_warmed_up {
            // History from before the chart's first bar; the chart's own bars, the ones this site
            // was not called on included, are replayed below.
            let before = self
                .series_bars
                .first()
                .map_or(bar.open_time, |first| first.bar.open_time);
            self.warm_up(state, request, before)?;
        }
        self.replay_skipped_bars(state, request, bar.open_time)?;
        let (result, owns_value) = self.advance_site(
            state,
            request,
            &Step {
                bar: &bar,
                confirmed: context.flags.is_confirmed,
                chart: self.chart_bar(&bar, &context.flags),
                skipped_after: None,
            },
        )?;
        let result = if request.gaps_on && !owns_value {
            SiteValue::na()
        } else {
            result
        };
        let handed = result.hand_out(&mut self.working);
        state.processed_bar = Some(bar.open_time);
        state.bar_result = result;
        Ok(handed)
    }

    /// Takes the confirmed bars of the running series (the chart's, or the candles of the request
    /// this one sits in) before `before` that this site was not called on into its
    /// higher-timeframe candle, as TradingView evaluates the expression on every bar whether or not
    /// the call runs: a call under a condition sees the same candles and builds the same history as
    /// one that always runs.
    fn replay_skipped_bars(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest,
        before: i64,
    ) -> Result<(), Diagnostic> {
        for index in self.skipped_bars(state, before) {
            let LoggedBar { bar, seconds } = self.series_bars[index].clone();
            let skipped_after = self.series_bars.len() - 1 - index;
            self.advance_site(
                state,
                request,
                &Step {
                    bar: &bar,
                    confirmed: true,
                    chart: ChartBar::replayed(self.symbol.grid, &bar, seconds, self.history_end),
                    skipped_after: Some(skipped_after),
                },
            )?;
            state.processed_bar = Some(bar.open_time);
        }
        Ok(())
    }

    /// Where in `series_bars` the bars before `before` lie that `state`'s call was not reached on.
    fn skipped_bars(&self, state: &SecuritySite, before: i64) -> std::ops::Range<usize> {
        let start = state.processed_bar.map_or(0, |seen| {
            self.series_bars
                .partition_point(|logged| logged.bar.open_time <= seen)
        });
        let end = self
            .series_bars
            .partition_point(|logged| logged.bar.open_time < before);
        start..end
    }

    /// The intrabars of the bars the call was not reached on, taken into the site's history as
    /// `replay_skipped_bars` does for a higher timeframe: TradingView evaluates the expression on
    /// every one. `counted` is the first candle `calc_bars_count` leaves.
    fn replay_skipped_intrabars(
        &mut self,
        state: &mut SecuritySite,
        candles: &[Kline],
        each: &SecurityRequest,
        counted: usize,
        before: i64,
    ) -> Result<(), Diagnostic> {
        let (interval, grid) = (each.interval, each.grid);
        let ends = |candle: &Kline| time::bucket::end(grid, candle.open_time, interval);
        let series_end = self.history_end_for(each.data_delay_ms);
        for index in self.skipped_bars(state, before) {
            let LoggedBar { bar, seconds } = self.series_bars[index].clone();
            let opens = self.bar_opens(bar.open_time);
            let low = candles.partition_point(|candle| ends(candle) <= opens);
            let window_end = self.bar_end(&bar);
            let chart = ChartBar::replayed(self.symbol.grid, &bar, seconds, self.history_end)
                .reading(candles, interval, grid, series_end);
            let skipped_after = self.series_bars.len() - 1 - index;
            for candle in candles
                .iter()
                .skip(low.max(counted))
                .take_while(|candle| ends(candle) <= window_end)
            {
                self.replay_globals = Some(self.variables_as_of(skipped_after));
                self.evaluate_higher_timeframe(state, candle, each, chart, true)?;
            }
        }
        Ok(())
    }

    /// The chart variables (those the expression reads through `security_globals`) as they stood on
    /// the confirmed bar `back` bars before the latest one, from their histories. A variable that did
    /// not exist yet is `na`. The values are the ones the bar ended with, so a variable assigned
    /// after the request in the script reads one bar fresher than a call that ran there would see.
    fn variables_as_of(&self, back: usize) -> FastMap<String, RuntimeValue> {
        self.working
            .variables
            .keys()
            .map(|name| {
                let value = self
                    .working
                    .histories
                    .get(name)
                    .and_then(|history| {
                        history
                            .len()
                            .checked_sub(back + 1)
                            .and_then(|at| history.get(at))
                    })
                    .cloned()
                    .unwrap_or(RuntimeValue::Na);
                (name.clone(), value)
            })
            .collect()
    }

    /// Takes `step`'s bar into the site's candle. Returns the expression's value for the bar and
    /// whether the bar carries the value under `gaps_on` (`owns_value`). A replayed bar (`skipped_after` is set)
    /// only keeps the site's state current: nothing is evaluated for the bar itself, and a candle it
    /// completes is evaluated with the chart variables of that bar.
    fn advance_site(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest,
        step: &Step<'_>,
    ) -> Result<(SiteValue, bool), Diagnostic> {
        let Step {
            bar,
            confirmed,
            chart,
            skipped_after,
        } = *step;
        let replay = skipped_after.is_some();
        let start = time::bucket::start(request.grid, bar.open_time, request.interval);
        // This chart bar is the first of its bucket (the chart's first bar counts when it opens one).
        let opens = match state.bucket {
            Some(previous) => previous != start,
            None => bar.open_time <= start,
        };
        if state.window_start.is_some_and(|window| start < window) {
            // Older than the newest `calc_bars_count` candles: nothing is evaluated.
            return Ok((SiteValue::na(), false));
        }
        let mut fresh = false;
        if state.bucket != Some(start) {
            // The chart skipped the bucket's last bar, so complete it now.
            if state.has_pending_bars
                && let Some(pending) = state.accumulated.clone()
            {
                self.replay_globals = skipped_after.map(|back| self.variables_as_of(back));
                let pending = Self::whole_candle(state, pending);
                state.last_result =
                    self.evaluate_higher_timeframe(state, &pending, request, chart, true)?;
                fresh = true;
            }
            state.bucket = Some(start);
            state.accumulated = None;
            state.has_pending_bars = false;
        }
        let mut developing = Vec::new();
        if let Some(accumulated) = &state.accumulated {
            developing.push(accumulated.clone());
        }
        developing.push(bar.clone());
        let developing = fold_one(request.grid, &developing, request.interval);
        let end = time::bucket::end(request.grid, start, request.interval);
        // The chart bar closes the bucket when its own end reaches the bucket's: a monthly bar is
        // not `open_time + 30 days` (a 31-day month would never close its quarter or year).
        let closes_bucket = chart.end >= end;

        // A historical bar whose period the run has all the bars of reads the period as it ended,
        // from its first bar on (`lookahead_on`); a live bar, or one past the known bars, reads the
        // developing candle.
        let ahead =
            if !replay && request.lookahead_on && !chart.realtime && self.is_known(bar.open_time) {
                self.ahead_value(state, request, start, chart)?
            } else {
                None
            };

        let mut result;
        if closes_bucket && confirmed {
            self.replay_globals = skipped_after.map(|back| self.variables_as_of(back));
            let completed = Self::whole_candle(state, developing.clone());
            result = self.evaluate_higher_timeframe(state, &completed, request, chart, true)?;
            state.last_result = result.clone();
            state.accumulated = None;
            state.has_pending_bars = false;
            fresh = true;
        } else {
            if confirmed {
                state.accumulated = Some(developing.clone());
                state.has_pending_bars = true;
            }
            if !replay && ahead.is_none() && (request.lookahead_on || chart.realtime) {
                result =
                    self.evaluate_higher_timeframe(state, &developing, request, chart, false)?;
            } else {
                result = state.last_result.clone();
            }
        }
        if let Some(value) = ahead {
            result = value;
        }
        Ok((
            result,
            self.owns_value(request, fresh, opens, closes_bucket),
        ))
    }

    /// Whether the chart bar carries the higher-timeframe value under `gaps_on` (every other bar is
    /// `na`): the one that closes the candle, which on the live bar is the developing candle's value;
    /// with `lookahead_on` the one that opens it (TradingView probe S6b, BTCUSDT 1h and a 120 request:
    /// `-60 / na / -60` and `na / 0 / na` over the last three bars, own symbol and another alike).
    /// `fresh` is a candle completed on the bar, including one the chart skipped the last bar of.
    fn owns_value(
        &self,
        request: &SecurityRequest,
        fresh: bool,
        opens: bool,
        closes_bucket: bool,
    ) -> bool {
        if request.lookahead_on {
            opens
        } else {
            fresh || closes_bucket
        }
    }

    /// `request.security` for a symbol the chart does not carry, from the provider's snapshot.
    fn serve_foreign(
        &mut self,
        request: &SecurityRequest,
        candles: &[Kline],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state, context| {
            session.evaluate_foreign(request, candles, state, context)
        })
    }

    fn evaluate_foreign(
        &mut self,
        request: &SecurityRequest,
        candles: &[Kline],
        state: &mut SecuritySite,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bar = context.bar.clone();
        let chart = self.chart_bar(&bar, &context.flags).reading(
            candles,
            request.interval,
            request.grid,
            self.history_end_for(request.data_delay_ms),
        );
        // `calc_bars_count`: older candles are never evaluated.
        let first = self.first_counted(candles, &bar, request.recent_bars);
        // The candles the site has taken in, and those the count leaves out. Found by time: a
        // series asked for again need not begin where the last one did.
        let mut done = state
            .completed_through
            .map_or(0, |through| {
                candles.partition_point(|candle| candle.open_time <= through)
            })
            .max(first.unwrap_or(0));
        // The candle this bar reads: the one open at its start, or the first the count leaves
        // when that one is older and the counted one opens inside the bar.
        // A stock's candle is there for the bar from the session's open. A live tick without
        // `lookahead_on` reads what there is now, so the bar the session opens inside reads the new
        // candle from that moment (TradingView); every other reading goes by the bar's open.
        let as_of = if context.flags.is_realtime && !request.lookahead_on {
            self.now_ms
                .map_or(bar.open_time, |now| now.min(self.bar_end(&bar)))
                .max(bar.open_time)
        } else {
            bar.open_time
        };
        let open_at_start = self.open_at(request, bar.open_time, as_of, candles);
        let held = match first {
            Some(first) => Some(open_at_start.unwrap_or(0).max(first)).filter(|index| {
                candles.get(*index).is_some_and(|candle| {
                    candle.open_time < self.bar_end(&bar)
                        && !self.before_first_session(request, candle, as_of)
                })
            }),
            None => open_at_start,
        };
        let mut fresh = false;
        // A candle that ended before this bar opened is final whether or not the bar is: a site
        // the call did not reach on the bars since takes it in on a live tick too.
        let closed_by = if context.flags.is_confirmed {
            self.bar_end(&bar)
        } else {
            bar.open_time
        };
        while let Some(candle) = candles.get(done) {
            if time::bucket::end(request.grid, candle.open_time, request.interval) > closed_by
                || request.may_be_half_formed(candle)
            {
                break;
            }
            state.last_result =
                self.evaluate_higher_timeframe(state, candle, request, chart, true)?;
            state.completed_through = Some(candle.open_time);
            done += 1;
            fresh = true;
        }
        let mut result = state.last_result.clone();
        if (request.lookahead_on || context.flags.is_realtime)
            && let Some(index) = held
            && index >= done
        {
            result =
                self.evaluate_higher_timeframe(state, &candles[index], request, chart, false)?;
        }
        let opens = held.is_some_and(|index| state.bucket != Some(candles[index].open_time));
        let closes = held.is_some_and(|index| {
            index >= done
                && !request.may_be_half_formed(&candles[index])
                && time::bucket::end(request.grid, candles[index].open_time, request.interval)
                    <= self.bar_end(&bar)
        });
        if request.gaps_on && !self.owns_value(request, fresh, opens, closes) {
            result = SiteValue::na();
        }
        if let Some(index) = held {
            state.bucket = Some(candles[index].open_time);
        }
        let handed = result.hand_out(&mut self.working);
        state.processed_bar = Some(bar.open_time);
        state.bar_result = result;
        Ok(handed)
    }

    /// The candle of another series that a chart bar opening at `open_time`, read at `as_of`,
    /// falls in. A stock's
    /// day, week or month is dated at a midnight (UTC's from one provider, New York's from
    /// another), which is not when it opens. A chart bar of a day or more reads it by date; an
    /// intraday one only once its first session has opened (TradingView: on a BTC 1h chart the
    /// closed 14:00 UTC bar reads the day before).
    fn open_at(
        &self,
        request: &SecurityRequest,
        open_time: i64,
        as_of: i64,
        candles: &[Kline],
    ) -> Option<usize> {
        const DAY_MS: i64 = 86_400_000;
        if Self::session_dated(request).is_none() {
            return last_index(open_time, candles);
        }
        if self.bar_seconds >= 86_400.0 {
            let end_of_date = open_time - open_time.rem_euclid(DAY_MS) + DAY_MS - 1;
            return last_index(end_of_date, candles);
        }
        let index = last_index(open_time, candles)?;
        if self.before_first_session(request, &candles[index], as_of) {
            index.checked_sub(1)
        } else {
            Some(index)
        }
    }

    /// Whether an intraday chart bar read at `as_of` comes before the first session of a stock's
    /// day, week or month `candle`, which it therefore cannot read yet.
    fn before_first_session(&self, request: &SecurityRequest, candle: &Kline, as_of: i64) -> bool {
        self.bar_seconds < 86_400.0
            && Self::session_dated(request)
                .is_some_and(|calendar| calendar.opens_at(candle.open_time) > as_of)
    }

    /// The calendar of a request for a stock's days, weeks or months, whose candles are dated at a
    /// midnight rather than stamped when they open.
    fn session_dated(request: &SecurityRequest) -> Option<Calendar> {
        time::bucket::timeframe_of(request.interval)
            .filter(|timeframe| !timeframe.is_intraday() && request.grid.is_us_session())
            .map(|timeframe| Calendar {
                grid: request.grid,
                timeframe,
            })
    }

    /// The provider's intrabar candles of the chart's own symbol at `seconds` (`realtime`: the
    /// request is on a realtime bar, see [`Session::series`]).
    fn lower_timeframe_candles(
        &mut self,
        symbol_value: Option<&RuntimeValue>,
        seconds: f64,
        recent_bars: usize,
        flags: &BarFlags,
    ) -> Option<Arc<Vec<Kline>>> {
        let symbol = match symbol_value {
            Some(RuntimeValue::String(text)) if !text.is_empty() => text.clone(),
            _ => self.symbol.ticker_id.clone(),
        };
        let key = SecurityKey {
            symbol,
            interval: seconds,
            depth: SeriesDepth::of(recent_bars),
        };
        // Asked of the provider once per run, not once per chart bar.
        self.series(key, flags.is_realtime, flags.is_confirmed)
            .filter(|candles| !candles.is_empty())
    }

    /// The expression on every intrabar that opens inside the chart bar. `calc_bars_count`
    /// (`recent_bars`, in intrabars) limits it to the newest intrabars that open before the chart's
    /// last bar ends, the one still forming included; a chart bar with none of them gets no
    /// intrabars, and the expression never runs on the older ones.
    fn serve_intrabars(
        &mut self,
        candles: &[Kline],
        request: &SecurityRequest,
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state, context| {
            session.evaluate_intrabars(candles, request, state, context)
        })
    }

    fn evaluate_intrabars(
        &mut self,
        candles: &[Kline],
        request: &SecurityRequest,
        state: &mut SecuritySite,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let bar = context.bar.clone();
        // A candle belongs to the chart bar its last instant falls in, the bar running from where it
        // opens to where it closes (`bar_end`): a stock's daily bar opens with its session, inside
        // the UTC day its 4h candles are cut on, so the candles that merely open inside it are not
        // all its own (TradingView probes R2 and R5).
        let chart = self.chart_bar(&bar, &context.flags);
        let window_end = self.bar_end(&bar);
        let (interval, grid) = (request.interval, request.grid);
        let ends = |candle: &Kline| time::bucket::end(grid, candle.open_time, interval);
        let low = candles.partition_point(|candle| ends(candle) <= context.time);
        // Every intrabar is taken in as it comes: the request's own options do not apply to one.
        let each = SecurityRequest {
            symbol: request.symbol.clone(),
            interval,
            expression: request.expression.clone(),
            lookahead_on: false,
            gaps_on: false,
            recent_bars: 0,
            foreign: None,
            asked_end: None,
            grid,
            data_delay_ms: request.data_delay_ms,
        };
        let series_end = self.history_end_for(request.data_delay_ms);
        let chart = chart.reading(candles, interval, grid, series_end);
        let mut results = Vec::new();
        let counted = (self.security_depth == 0)
            .then(|| self.first_counted(candles, &bar, request.recent_bars))
            .flatten();
        self.replay_skipped_intrabars(state, candles, &each, counted.unwrap_or(0), bar.open_time)?;
        let mut index = counted.map_or(low, |first| low.max(first));
        while index < candles.len() && ends(&candles[index]) <= window_end {
            // A candle still forming (the live chart bar's newest intrabar) is a tick: it does not
            // move the site's state on and it is not confirmed (TradingView probe S4: `9`, not `43`).
            // Once the chart bar is confirmed every candle of it is final, the ones that closed
            // since the history was loaded too.
            let closed = context.flags.is_confirmed || chart.has_closed(&candles[index], interval);
            let result =
                self.evaluate_higher_timeframe(state, &candles[index], &each, chart, closed)?;
            results.push(result.hand_out(&mut self.working));
            index += 1;
        }
        // One array per column when the expression yields a tuple: a literal `[a, b]`, a function that
        // returns one, or whatever the intrabars turned out to produce.
        let columns =
            self.tuple_arity(&request.expression, context)
                .or_else(|| match results.first() {
                    Some(RuntimeValue::Tuple(parts)) => Some(parts.len()),
                    _ => None,
                });
        let value = if let Some(columns) = columns {
            RuntimeValue::Tuple(
                (0..columns)
                    .map(|column| {
                        self.make_array(
                            results
                                .iter()
                                .map(|result| match result {
                                    RuntimeValue::Tuple(parts) if column < parts.len() => {
                                        parts[column].clone()
                                    }
                                    _ => RuntimeValue::Na,
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            )
        } else {
            self.make_array(results)
        };
        state.processed_bar = Some(bar.open_time);
        state.bar_result = SiteValue::capture(value.clone(), &self.working);
        Ok(value)
    }

    /// Every candle of the series `request` runs its expression on, for a request nested in the
    /// expression to read ahead in: another symbol's candles as the provider gave them, or the
    /// running series' known candles folded into the requested timeframe. None when the running
    /// series is not known ahead, or the request is for a finer timeframe, whose intrabars are not
    /// the candles of a series.
    fn known_series(&self, request: &SecurityRequest) -> Option<Arc<Vec<Kline>>> {
        if let Some(candles) = &request.foreign {
            return Some(candles.clone());
        }
        if request.interval < self.bar_seconds {
            return None;
        }
        Some(Arc::new(fold_all(
            request.grid,
            self.known_bars.as_ref()?,
            request.interval,
        )))
    }

    /// Whether the bar opening at `open_time` is one the run knows the bars after: a historical bar
    /// of a series whose candles were all given ahead.
    fn is_known(&self, open_time: i64) -> bool {
        self.known_bars
            .as_ref()
            .and_then(|known| known.last())
            .is_some_and(|last| open_time <= last.open_time)
    }

    /// The expression on the bucket opening at `start` as it ended, for a historical bar of it: the
    /// known bars of the bucket folded into one candle. Evaluated once, on the bucket's first call,
    /// and kept for the others; the site's state does not move on to it. The flags a historical
    /// chart bar gives a candle depend on the candle and the history alone, so they are the same on
    /// every chart bar of the bucket. None when the known bars hold nothing of the bucket.
    fn ahead_value(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest,
        start: i64,
        chart_bar: ChartBar,
    ) -> Result<Option<SiteValue>, Diagnostic> {
        if let Some((bucket, value)) = &state.ahead
            && *bucket == start
        {
            return Ok(Some(value.clone()));
        }
        let Some(known) = self.known_bars.clone() else {
            return Ok(None);
        };
        let opens_in =
            |bar: &Kline| time::bucket::start(request.grid, bar.open_time, request.interval);
        let first = known.partition_point(|bar| opens_in(bar) < start);
        let last = known.partition_point(|bar| opens_in(bar) <= start);
        if first == last {
            return Ok(None);
        }
        let mut candle = fold_one(request.grid, &known[first..last], request.interval);
        // Only a run that has the bucket's last bar may take the source's whole candle for it:
        // nothing past the bars it was given leaks in.
        let end = time::bucket::end(request.grid, start, request.interval);
        if self
            .history_end
            .is_some_and(|history_end| end <= history_end)
        {
            candle = Self::whole_candle(state, candle);
        }
        let value = self.evaluate_higher_timeframe(state, &candle, request, chart_bar, false)?;
        state.ahead = Some((start, value.clone()));
        Ok(Some(value))
    }

    /// Runs the expression on `candle` in the site's own state, for `chart_bar`. A commit keeps
    /// what it did and appends the candle to its histories; otherwise the state is rewound, so the
    /// evaluation is thrown away like a realtime tick.
    fn evaluate_higher_timeframe(
        &mut self,
        site: &mut SecuritySite,
        candle: &Kline,
        request: &SecurityRequest,
        chart_bar: ChartBar,
        commit: bool,
    ) -> Result<SiteValue, Diagnostic> {
        let chart_bar_seconds = self.bar_seconds;
        if self.keeps_known_bars && site.known.is_none() {
            site.known = self.known_series(request);
        }
        let known = site.known.clone();
        self.security_depth += 1;
        // The chart's state steps aside and the site's takes its place: moved in and back out, as
        // copying it for every call would make a run quadratic in its length.
        let mut site_state = std::mem::take(&mut *site.state);
        if !commit {
            site_state.checkpoint();
        }
        // On history a throw-away evaluation is the look ahead at a candle that is committed later:
        // one execution to TradingView, so the commit makes the same `math.random` draws. A live
        // tick's stay drawn.
        let drawn =
            (!commit && !chart_bar.realtime).then(|| (self.unseeded, site_state.random.clone()));
        // The chart's variables stay readable from the expression, without a copy of the table. A
        // replayed candle reads their values as of its bar instead, which are a copy.
        let replayed = self.replay_globals.is_some();
        let globals = self
            .replay_globals
            .take()
            .unwrap_or_else(|| std::mem::take(&mut self.working.variables));
        let chart = self.enter_series(SeriesFrame {
            working: site_state,
            // The series the expression runs on is this site's own candles, which a request inside
            // it replays.
            bars: std::mem::take(&mut site.bars),
            globals: Some(globals),
            // `varip` values are the chart's: the request keeps its own (empty: a `varip` there
            // acts like `var`, which the declaration reads from the site's variables).
            intrabar: FastMap::default(),
            bar_seconds: request.interval,
            // The outermost request remembers the chart's own bar length for
            // `timeframe.main_period`.
            chart_bar_seconds: Some(self.chart_bar_seconds.unwrap_or(chart_bar_seconds)),
            grid: Some(request.grid),
            known,
        });
        self.working.instructions = 0;
        self.working.bar_index += 1;
        let chart_claims = self.slice_claims.enter_bar(self.working.next_reference);
        // A live tick of the chart is a tick of this series too: what the last one of the same
        // candle left goes back, as on the chart (`Session::capture_intrabar_objects`).
        if chart_bar.realtime {
            self.put_back_carried(candle.open_time, commit && !chart_bar.confirmed);
        }

        let flags = chart_bar.flags_of(
            candle,
            request.interval,
            commit,
            self.working.bar_index == 0,
        );
        let mut security_context = RuntimeContext::new(candle.clone(), flags);
        let times = self.bar_times(candle.open_time);
        security_context.time = times.opens_ms;
        let requested = LogRequest {
            symbol: if request.symbol.is_empty() {
                self.symbol.ticker_id.clone()
            } else {
                request.symbol.clone()
            },
            interval_seconds: request.interval,
        };
        let debugging = self.debug_is_attached();
        if debugging {
            self.debug_enter_security(&requested.symbol, requested.interval_seconds);
        }
        self.logs.enter_request(requested, times, commit);
        // The script variables the expression reads are computed on this series, not read off the chart.
        let slice = self
            .security_slices
            .get(security_slice::key(&request.expression), &self.call_path)
            .cloned();
        let requester = self.request_scope.clone();
        let evaluated = match slice {
            Some(slice) => self.run_slice(&slice, &mut security_context),
            None => Ok(()),
        }
        .and_then(|()| {
            security_context.scope = requester;
            self.eval(&request.expression, &mut security_context)
        });
        self.logs.leave_request();
        if debugging {
            self.debug_leave();
        }
        // A returned collection or object lives in the site's state; the value keeps a copy of its own.
        let value = evaluated.map(|evaluated| SiteValue::capture(evaluated, &self.working));
        if commit && value.is_ok() {
            // Inside the request's frame: the builtins are read for the requested series' bar.
            let builtins = self.read_history_builtins(&mut security_context);
            self.commit_histories(candle.clone(), security_context.time, builtins);
        }
        self.slice_claims.leave_bar(chart_claims);
        if !commit && chart_bar.realtime && value.is_ok() {
            let end = time::bucket::end(request.grid, candle.open_time, request.interval);
            self.carry(candle.open_time, end);
        }
        let mut request_frame = self.leave_series(chart);
        if !commit {
            request_frame.working.rewind();
        }
        if let Some((unseeded, random)) = drawn {
            self.unseeded = unseeded;
            request_frame.working.random = random;
        }
        *site.state = request_frame.working;
        if commit {
            // Not inside an outer throw-away evaluation: `collect` leaves a checkpointed state be.
            self.reclaim.collect(&mut site.state);
        }
        site.bars = request_frame.bars;
        if commit && value.is_ok() {
            site.bars.push(LoggedBar {
                bar: candle.clone(),
                seconds: request.interval,
            });
        }
        if !replayed {
            self.working.variables = request_frame.globals.unwrap_or_default();
        }
        self.security_depth -= 1;
        value
    }

    /// Runs a request's slice, each part in the scope it is written in.
    fn run_slice(
        &mut self,
        slice: &security_slice::Slice,
        context: &mut RuntimeContext,
    ) -> Result<(), Diagnostic> {
        for segment in &slice.0 {
            context.scope = segment.scope.as_deref().map(str::to_owned);
            self.run(&segment.statements, context)?;
        }
        Ok(())
    }

    /// Gives the candle opening at `open_time` back what its last live tick left. A candle
    /// committed on a chart tick that is not the bar's last is rolled back with the chart and
    /// committed `again` on the next, so it is left in place for that one.
    fn put_back_carried(&mut self, open_time: i64, again: bool) {
        let Some(candles) = self.request_carried.get_mut(&self.request_path) else {
            return;
        };
        let kept = if again {
            candles.get(&open_time).cloned()
        } else {
            candles.remove(&open_time)
        };
        if let Some((_, kept)) = kept {
            self.put_back(kept);
        }
    }

    /// Drops what is left for candles that closed before the chart bar now confirmed opened: they
    /// have taken it, or never will, as a request that is not called when its candle commits.
    pub(crate) fn drop_closed_carried(&mut self, bar_open: i64) {
        self.request_carried.retain(|_, candles| {
            candles.retain(|_, (end, _)| *end > bar_open);
            !candles.is_empty()
        });
    }

    /// Keeps what a live tick of the candle opening at `open_time` left for its next one: the
    /// candle's commit takes it. A request keeps its own `varip` values nowhere, so only the
    /// detached copies. `end` is where the candle closes.
    fn carry(&mut self, open_time: i64, end: i64) {
        let kept = self.detached_copies_written(&HashSet::new());
        // Most scripts have none: they cost no entry.
        if !kept.is_empty() {
            self.request_carried
                .entry(self.request_path.clone())
                .or_default()
                .insert(open_time, (end, kept));
        }
    }

    /// Puts `inner`, a request's series, in place of the one now running and returns what it
    /// displaced, which `leave_series` puts back.
    fn enter_series(&mut self, inner: SeriesFrame) -> SeriesFrame {
        self.swap_series(inner)
    }

    /// Puts the `outer` series back and returns the request's own, for its state and candles to be
    /// kept.
    fn leave_series(&mut self, outer: SeriesFrame) -> SeriesFrame {
        self.swap_series(outer)
    }

    /// Exchanges the session's per-series state with `frame`. Entering and leaving are the same
    /// exchange, so every field travels in both directions and none is left behind on an exit.
    fn swap_series(&mut self, frame: SeriesFrame) -> SeriesFrame {
        SeriesFrame {
            working: std::mem::replace(&mut self.working, frame.working),
            bars: std::mem::replace(&mut self.series_bars, frame.bars),
            globals: std::mem::replace(&mut self.security_globals, frame.globals),
            intrabar: std::mem::replace(&mut self.intrabar, frame.intrabar),
            bar_seconds: std::mem::replace(&mut self.bar_seconds, frame.bar_seconds),
            chart_bar_seconds: std::mem::replace(
                &mut self.chart_bar_seconds,
                frame.chart_bar_seconds,
            ),
            grid: std::mem::replace(&mut self.request_grid, frame.grid),
            known: std::mem::replace(&mut self.known_bars, frame.known),
        }
    }

    /// A fresh array holding `items`.
    fn make_array(&mut self, items: Vec<RuntimeValue>) -> RuntimeValue {
        array::new_array(&mut self.working, items)
    }
}

/// A tuple of `columns` empty arrays (or one empty array) for the expression shape when a timeframe
/// cannot be served.
fn empty_shaped(columns: Option<usize>, session: &mut Session) -> RuntimeValue {
    match columns {
        Some(columns) => RuntimeValue::Tuple(
            (0..columns)
                .map(|_| array::new_array(&mut session.working, Vec::new()))
                .collect(),
        ),
        None => array::new_array(&mut session.working, Vec::new()),
    }
}

/// Why a symbol the provider could not serve got no data, with the way to fix the usual cause: a
/// bare `ETH` is read from Binance as written, where only the full pair (`ETHUSDT`) exists.
fn unserved_symbol_message(name: &str) -> String {
    if name.contains(':') {
        format!(
            "No data is available for symbol '{name}'. Check that the source before the colon is \
             one DegenView reads (such as BINANCE, COINBASE, ALPACA, NASDAQ or CRYPTOCAP) and that the \
             pair is spelled the way that source names it."
        )
    } else {
        format!(
            "No data is available for symbol '{name}'. A symbol without a source is read from \
             Binance exactly as written (but for the crypto market caps TOTAL, TOTAL2, TOTAL3, \
             BTC.D, ETH.D, USDT.D, OTHERS and OTHERS.D), so give the full pair, such as \"BINANCE:ETHUSDT\" or \
             \"COINBASE:ETH-USD\"."
        )
    }
}

/// Folds candles (which share one bucket) into a single higher-timeframe candle, closing where the
/// bucket ends.
fn fold_one(grid: Grid, candles: &[Kline], interval_seconds: f64) -> Kline {
    let start = time::bucket::start(grid, candles[0].open_time, interval_seconds);
    let mut folded = Kline {
        open_time: start,
        close_time: time::bucket::end(grid, start, interval_seconds),
        ..candles[0].clone()
    };
    for candle in &candles[1..] {
        folded.absorb(candle);
    }
    folded
}

/// What `calc_bars_count` asks for, 0 when it is absent or not positive, and never more than a
/// series may hold.
fn calc_bars_count(values: &HashMap<String, RuntimeValue>) -> usize {
    values
        .get("calc_bars_count")
        .and_then(RuntimeValue::int_value)
        .map_or(0, |count| {
            usize::try_from(count).map_or(0, |count| count.min(MAX_SERIES_CANDLES))
        })
}

/// The index of the oldest of the newest `count` candles that open at or before `last_open`: an
/// index into the candles the source gave, so a month, a weekend or a holiday between them does
/// not matter.
fn newest_first_index(candles: &[Kline], last_open: i64, count: usize) -> usize {
    last_index(last_open, candles).map_or(0, |last| (last + 1).saturating_sub(count))
}

/// `candles` folded into candles of `interval_seconds`, one per bucket they open in.
fn fold_all(grid: Grid, candles: &[Kline], interval_seconds: f64) -> Vec<Kline> {
    let mut folded: Vec<Kline> = Vec::new();
    for candle in candles {
        let start = time::bucket::start(grid, candle.open_time, interval_seconds);
        match folded.last_mut() {
            Some(last) if last.open_time == start => last.absorb(candle),
            _ => folded.push(fold_one(
                grid,
                std::slice::from_ref(candle),
                interval_seconds,
            )),
        }
    }
    folded
}

/// The last candle that opens at or before `open_time`, found by bisection; None when all open later.
fn last_index(open_time: i64, candles: &[Kline]) -> Option<usize> {
    let mut low = 0usize;
    let mut high = candles.len();
    while low < high {
        let middle = (low + high) / 2;
        if candles[middle].open_time <= open_time {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    (low > 0).then(|| low - 1)
}

#[cfg(test)]
mod tests;
