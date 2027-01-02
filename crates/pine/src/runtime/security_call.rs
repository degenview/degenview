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
    /// The trading date of a chart bar of a day or longer, whose stamp is no moment of trading.
    date: Option<i64>,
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
        date: None,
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
            date: (seconds >= 86_400.0).then(|| grid.trading_day(bar.open_time)),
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
        // By date where neither stamp says when its bar trades, as in `Session::open_at`.
        let opens_here = match self.date {
            Some(date) if time::bucket::opens_in_the_evening(self.series_grid, interval) => {
                self.series_grid.trading_day(candle.open_time) >= date
            }
            _ => time::bucket::opens(self.series_grid, candle.open_time, interval) >= self.start,
        };
        BarFlags {
            is_first,
            is_last,
            is_history: !is_realtime,
            is_realtime,
            is_new: !is_realtime || (self.new && opens_here),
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
    /// When `candle` of `foreign` opens, which for a day of the forex trading day can be hours
    /// before its stamp.
    fn opens(&self, candle: &Kline) -> i64 {
        time::bucket::opens(self.grid, candle.open_time, self.interval)
    }

    /// Whether `candle` of `foreign` may be only as far as the chart had come when the series was
    /// asked for, the chart then ending inside it: so it stays until an ask past it succeeds.
    fn may_be_half_formed(&self, candle: &Kline) -> bool {
        self.asked_end.is_some_and(|asked| {
            self.opens(candle) < asked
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
    fn first_counted(
        &self,
        candles: &[Kline],
        bar: &Kline,
        request: &SecurityRequest,
    ) -> Option<usize> {
        (request.recent_bars > 0).then(|| {
            let end = self.chart_end(self.last_bar_time.unwrap_or(bar.open_time));
            // A chart of days ends with a date, not inside the evening that opens the next one.
            let end = if self.runs_intraday() {
                time::bucket::stamps_end(request.grid, end, request.interval)
            } else {
                end
            };
            newest_first_index(candles, end - 1, request.recent_bars)
        })
    }

    /// Whether the bars of the running series are shorter than a day, so that their stamps are
    /// moments of trading and not dates.
    fn runs_intraday(&self) -> bool {
        self.bar_seconds < 86_400.0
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
        let first = self.first_counted(candles, &bar, request);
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
        // candle from that moment (TradingView), as does one a future's or currency pair's evening
        // session opens inside; every other reading goes by the bar's open. A session that opens
        // where the bar ends is the next bar's, however late the last tick is read.
        let as_of = if context.flags.is_realtime && !request.lookahead_on {
            self.now_ms
                .map_or(bar.open_time, |now| now.min(self.bar_end(&bar) - 1))
                .max(bar.open_time)
        } else {
            bar.open_time
        };
        let open_at_start = self.open_at(request, bar.open_time, as_of, candles);
        let held = match first {
            Some(first) => Some(open_at_start.unwrap_or(0).max(first)).filter(|index| {
                candles.get(*index).is_some_and(|candle| {
                    let opens = if self.runs_intraday() {
                        request.opens(candle)
                    } else {
                        candle.open_time
                    };
                    opens < self.bar_end(&bar) && !self.before_first_session(request, candle, as_of)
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
    /// closed 14:00 UTC bar reads the day before). On the forex trading day it is the same: an
    /// intraday bar reads a day from when its session opens, the evening before the midnight it may
    /// be dated at, and a bar of a day or more reads by trading date, as the stamps of both may lie
    /// on either side of that open.
    fn open_at(
        &self,
        request: &SecurityRequest,
        open_time: i64,
        as_of: i64,
        candles: &[Kline],
    ) -> Option<usize> {
        const DAY_MS: i64 = 86_400_000;
        if time::bucket::opens_in_the_evening(request.grid, request.interval) {
            let opened = if self.runs_intraday() {
                candles.partition_point(|candle| request.opens(candle) <= as_of)
            } else {
                let grid = self.request_grid.unwrap_or(self.symbol.grid);
                let date = grid.trading_day(open_time);
                candles.partition_point(|candle| request.grid.trading_day(candle.open_time) <= date)
            };
            return opened.checked_sub(1);
        }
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
            symbol: String::new(),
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
            .then(|| self.first_counted(candles, &bar, request))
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
mod tests {
    use super::*;
    use crate::runtime::support::SecurityDataProvider;

    fn bar(open_time: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 3_600_000,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    fn candle_opening(open_time: i64) -> Kline {
        bar(open_time, 1.0)
    }

    #[test]
    fn the_newest_candles_are_found_by_index_not_by_elapsed_time() {
        const DAY: i64 = 86_400_000;
        // 2024-06-01, 07-01 and 08-01: months of 30, 31 and 31 days.
        let months: Vec<Kline> = [1_717_200_000_000, 1_719_792_000_000, 1_722_470_400_000]
            .into_iter()
            .map(candle_opening)
            .collect();
        let august_31 = 1_722_470_400_000 + 30 * DAY;
        assert_eq!(
            newest_first_index(&months, august_31, 2),
            1,
            "July and August"
        );
        assert_eq!(newest_first_index(&months, august_31, 1), 2);
        assert_eq!(
            newest_first_index(&months, august_31, 9),
            0,
            "fewer than asked for"
        );
        // A weekday source: Friday, then Monday and Tuesday after the weekend.
        let friday = 1_717_718_400_000;
        let days: Vec<Kline> = [friday, friday + 3 * DAY, friday + 4 * DAY]
            .into_iter()
            .map(candle_opening)
            .collect();
        assert_eq!(
            newest_first_index(&days, friday + 4 * DAY, 2),
            1,
            "Monday and Tuesday"
        );
        assert_eq!(
            newest_first_index(&days, friday + 2 * DAY, 2),
            0,
            "Saturday sees Friday"
        );
        assert_eq!(
            newest_first_index(&days, friday - DAY, 2),
            0,
            "before every candle"
        );
        assert_eq!(newest_first_index(&[], 0, 2), 0);
    }

    #[test]
    fn calc_bars_count_is_read_once_and_bounded() {
        let count = |value: RuntimeValue| {
            calc_bars_count(&HashMap::from([("calc_bars_count".to_owned(), value)]))
        };
        assert_eq!(count(RuntimeValue::Int(5)), 5);
        assert_eq!(count(RuntimeValue::Int(-3)), 0);
        assert_eq!(count(RuntimeValue::Int(i64::MAX)), MAX_SERIES_CANDLES);
        assert_eq!(count(RuntimeValue::Na), 0);
        assert_eq!(calc_bars_count(&HashMap::new()), 0);
    }

    #[test]
    fn an_unserved_symbol_says_how_to_name_it() {
        let bare = unserved_symbol_message("ETH");
        assert!(bare.starts_with("No data is available for symbol 'ETH'."));
        assert!(bare.contains("Binance"));
        assert!(bare.contains("\"BINANCE:ETHUSDT\""));
        let prefixed = unserved_symbol_message("KRAKEN:ETHUSD");
        assert!(prefixed.contains("source before the colon"));
        assert!(!prefixed.contains("without a source"));
    }

    #[test]
    fn fold_one_takes_open_high_low_close_and_sums_volume() {
        let folded = fold_one(
            Grid::Utc,
            &[bar(3_600_000, 10.0), bar(7_200_000, 12.0)],
            14_400.0,
        );
        assert_eq!(folded.open, 10.0);
        assert_eq!(folded.close, 12.0);
        assert_eq!(folded.volume, 2.0);
        assert_eq!(folded.open_time, 0);
    }

    #[test]
    fn fold_one_of_a_quarter_spans_the_calendar_quarter() {
        let february = time::calendar::make(2024, 2, 10, 0, 0, 0, 0).unwrap();
        let folded = fold_one(Grid::Utc, &[bar(february, 10.0)], 7_776_000.0);
        assert_eq!(
            folded.open_time,
            time::calendar::make(2024, 1, 1, 0, 0, 0, 0).unwrap()
        );
        assert_eq!(
            folded.close_time,
            time::calendar::make(2024, 4, 1, 0, 0, 0, 0).unwrap()
        );
    }

    /// Three symbols of one-minute candles closing at 100.., 200.. and 300..
    fn three_symbols() -> TestProvider {
        let mut provider = TestProvider::default();
        for (symbol, base) in [("A", 100.0), ("B", 200.0), ("C", 300.0)] {
            for interval in [60.0, 30.0] {
                provider.candles.insert(
                    SecurityKey {
                        symbol: symbol.to_owned(),
                        interval,
                        depth: SeriesDepth::Chart,
                    },
                    vec![
                        bar(0, base),
                        bar(60_000, base + 1.0),
                        bar(120_000, base + 2.0),
                    ],
                );
            }
        }
        provider
    }

    fn last_values(body: &str) -> Vec<Option<f64>> {
        let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
        let source = format!("//@version=6\nindicator(\"T\")\n{body}");
        run(&source, three_symbols(), &chart)
            .plots
            .iter()
            .map(|plot| plot.values.last().copied().flatten())
            .collect()
    }

    #[test]
    fn one_request_in_a_loop_reads_each_symbol() {
        let values = last_values(
            "symbols = array.from(\"A\", \"B\", \"C\")\n\
             out = array.new_float()\n\
             for symbol in symbols\n    \
                 array.push(out, request.security(symbol, \"1\", close))\n\
             plot(array.get(out, 0))\nplot(array.get(out, 1))\nplot(array.get(out, 2))",
        );
        assert_eq!(values, [Some(102.0), Some(202.0), Some(302.0)]);
    }

    #[test]
    fn one_request_reads_each_timeframe_and_option() {
        let values = last_values(
            "one(tf, ahead) => request.security(syminfo.tickerid, tf, bar_index, lookahead = ahead)\n\
             out = array.new_float()\n\
             for tf in array.from(\"1\", \"3\")\n    \
                 array.push(out, one(tf, barmerge.lookahead_on))\n\
             plot(array.get(out, 0))\nplot(array.get(out, 1))",
        );
        assert_eq!(values, [Some(2.0), Some(0.0)]);
    }

    #[test]
    fn one_lower_timeframe_request_in_a_loop_reads_each_symbol() {
        let values = last_values(
            "out = array.new_float()\n\
             for symbol in array.from(\"A\", \"B\")\n    \
                 array.push(out, array.last(request.security_lower_tf(symbol, \"30S\", close)))\n\
             plot(array.get(out, 0))\nplot(array.get(out, 1))",
        );
        assert_eq!(values, [Some(102.0), Some(202.0)]);
    }

    /// A series the call turns to on a later bar builds its history from the start, and the one it
    /// left keeps its own.
    #[test]
    fn a_request_that_changes_symbol_between_bars_keeps_each_history() {
        let values = last_values(
            "plot(request.security(bar_index == 1 ? \"B\" : \"A\", \"1\", ta.cum(close)))",
        );
        assert_eq!(values, [Some(303.0)]);
    }

    #[test]
    fn a_simple_argument_that_changes_is_refused() {
        for (name, argument) in [
            ("security", "calc_bars_count = bar_index + 1"),
            (
                "security",
                "gaps = bar_index == 0 ? barmerge.gaps_on : barmerge.gaps_off",
            ),
            (
                "security",
                "lookahead = bar_index == 0 ? barmerge.lookahead_on : barmerge.lookahead_off",
            ),
            ("security_lower_tf", "calc_bars_count = bar_index + 1"),
        ] {
            let program = compiler::compile(
                &format!(
                    "//@version=6\nindicator(\"T\")\nx = request.{name}(syminfo.tickerid, \"1\", close, {argument})"
                ),
                Limits::default(),
                &NoLibraries,
            );
            let mut session = Session::new(
                program,
                HashMap::new(),
                Limits::default(),
                None,
                SymbolInfo::default(),
                None,
                None,
            );
            let mut run = |minute: i64| {
                session.execute(
                    BarEvent {
                        candle: bar(minute * 60_000, 1.0),
                        phase: BarPhase::Historical,
                    },
                    minute == 1,
                    None,
                )
            };
            assert!(run(0).is_ok(), "{argument}");
            let error = format!("{:?}", run(1).expect_err(argument));
            assert!(error.contains("PINE4046"), "{argument}: {error}");
        }
    }

    #[test]
    fn last_index_bisects() {
        let candles = [bar(0, 1.0), bar(3_600_000, 2.0), bar(7_200_000, 3.0)];
        assert_eq!(last_index(0, &candles), Some(0));
        assert_eq!(last_index(3_600_000, &candles), Some(1));
        assert_eq!(last_index(3_599_999, &candles), Some(0));
        assert_eq!(last_index(-1, &candles), None);
    }

    use crate::compiler::program::{BarEvent, BarPhase, SymbolInfo};
    use crate::compiler::{self, NoLibraries};
    use crate::syntax::token::Limits;

    #[derive(Default)]
    struct TestProvider {
        candles: HashMap<SecurityKey, Vec<Kline>>,
        /// Why every symbol it has nothing for got nothing.
        refused: Option<String>,
    }

    impl SecurityDataProvider for TestProvider {
        fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
            self.candles.get(key).cloned()
        }

        fn unserved_reason(&self, _key: &SecurityKey) -> Option<String> {
            self.refused.clone()
        }
    }

    /// The error of a script that reads ETHUSDT from `provider`, which has nothing for it.
    fn unserved_error(provider: TestProvider) -> String {
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\nx = request.security(\"ETHUSDT\", \"1\", close)\nplot(x)",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(provider)),
            None,
        );
        let result = session.execute(
            BarEvent {
                candle: bar(0, 1.0),
                phase: BarPhase::Historical,
            },
            true,
            None,
        );
        format!("{:?}", result.expect_err("nothing to read"))
    }

    #[test]
    fn a_symbol_its_provider_refused_says_why_and_not_how_to_name_it() {
        let refused = unserved_error(TestProvider {
            refused: Some("Binance is limiting requests from this computer".to_owned()),
            ..TestProvider::default()
        });
        assert!(
            refused.contains(
                "No data was loaded for symbol 'ETHUSDT': Binance is limiting requests from this computer"
            ),
            "{refused}"
        );
        assert!(!refused.contains("give the full pair"), "{refused}");
        let unknown = unserved_error(TestProvider::default());
        assert!(
            unknown.contains("No data is available for symbol 'ETHUSDT'"),
            "{unknown}"
        );
    }

    fn run(
        source: &str,
        provider: TestProvider,
        bars: &[Kline],
    ) -> crate::compiler::program::VisualOutput {
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(provider)),
            None,
        );
        for (index, bar) in bars.iter().enumerate() {
            let is_last = index + 1 == bars.len();
            let _ = session.execute(
                BarEvent {
                    candle: bar.clone(),
                    phase: BarPhase::Historical,
                },
                is_last,
                None,
            );
        }
        session.output()
    }

    #[test]
    fn a_foreign_symbol_is_served_from_the_provider() {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: "ETHUSDT".to_owned(),
                interval: 60.0,
                depth: SeriesDepth::Chart,
            },
            vec![bar(0, 100.0), bar(60_000, 110.0), bar(120_000, 120.0)],
        );
        let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
        let output = run(
            "//@version=6\nindicator(\"T\")\nx = request.security(\"ETHUSDT\", \"1\", close)\nplot(x)",
            provider,
            &chart,
        );
        assert_eq!(output.plots.len(), 1);
        assert_eq!(output.plots[0].values.last(), Some(&Some(120.0)));
    }

    /// The engine hands the provider the symbol as the script wrote it, and the host reads it with
    /// the market's one resolver (`market::venue::resolve`): the crypto market caps are asked for by
    /// their exchange or bare, like any market.
    #[test]
    fn a_crypto_market_cap_is_served_from_the_provider_by_its_exchange_or_bare() {
        for symbol in ["CRYPTOCAP:TOTAL2", "TOTAL2"] {
            let mut provider = TestProvider::default();
            provider.candles.insert(
                SecurityKey {
                    symbol: symbol.to_owned(),
                    interval: 86_400.0,
                    depth: SeriesDepth::Chart,
                },
                (0..3)
                    .map(|day| bar(day * 86_400_000, 900.0 + day as f64))
                    .collect(),
            );
            let chart: Vec<Kline> = (0..3).map(|day| bar(day * 86_400_000, 1.0)).collect();
            let output = run(
                &format!(
                    "//@version=6\nindicator(\"T\")\nx = request.security(\"{symbol}\", \"D\", close)\nplot(x)"
                ),
                provider,
                &chart,
            );
            assert_eq!(output.plots.len(), 1, "{symbol}");
            // The chart closes 1: what is plotted is the market cap's, a day behind or not.
            let plotted: Vec<f64> = output.plots[0].values.iter().flatten().copied().collect();
            assert!(!plotted.is_empty(), "{symbol}");
            assert!(plotted.iter().all(|value| (900.0..903.0).contains(value)));
        }
    }

    /// ETHUSDT closes 100, 110, 120 on the same bars as a chart that closes 1, 2, 3.
    fn eth_provider() -> TestProvider {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: "ETHUSDT".to_owned(),
                interval: 60.0,
                depth: SeriesDepth::Chart,
            },
            vec![bar(0, 100.0), bar(60_000, 110.0), bar(120_000, 120.0)],
        );
        provider
    }

    fn last_plotted(source: &str) -> Option<f64> {
        let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
        let body = format!("//@version=6\nindicator(\"T\")\n{source}\nplot(x)");
        run(&body, eth_provider(), &chart).plots[0]
            .values
            .last()
            .copied()
            .flatten()
    }

    /// `count` hourly chart bars from `first_hour` (hours since the epoch, so hour 12 opens a 4h
    /// candle and hour 24 a day).
    fn hourly_chart(first_hour: i64, count: i64) -> Vec<Kline> {
        (first_hour..first_hour + count)
            .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
            .collect()
    }

    /// The first plot of `source` over `chart`, bar by bar, with no provider candles.
    fn plotted(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        run(&body, TestProvider::default(), chart).plots[0]
            .values
            .clone()
    }

    #[test]
    fn bar_index_in_a_request_counts_from_zero() {
        // 4h candles complete on chart bars 3, 7 and 11.
        let values = plotted(
            "plot(request.security(syminfo.tickerid, \"240\", bar_index))",
            &hourly_chart(0, 12),
        );
        assert_eq!(values[3], Some(0.0));
        assert_eq!(values[7], Some(1.0));
        assert_eq!(values[11], Some(2.0));
    }

    #[test]
    fn barstate_isfirst_in_a_request_is_true_on_its_first_bar_only() {
        let values = plotted(
            "plot(request.security(syminfo.tickerid, \"240\", barstate.isfirst ? 1.0 : 0.0))",
            &hourly_chart(0, 12),
        );
        assert_eq!(values[3], Some(1.0));
        assert_eq!(values[7], Some(0.0));
    }

    #[test]
    fn timeframe_change_is_false_on_the_charts_first_bar() {
        let chart = hourly_chart(13, 16);
        let values = plotted("plot(timeframe.change(\"1D\") ? 1.0 : 0.0)", &chart);
        assert_eq!(values[0], Some(0.0), "hour 13 opens mid-day");
        assert_eq!(values[10], Some(0.0));
        assert_eq!(values[11], Some(1.0), "hour 24 opens a day");
    }

    #[test]
    fn timeframe_change_in_a_request_is_false_on_the_series_first_bar() {
        // 4h candles open at hours 12, 16, 20 and 24 and complete on chart bars 2, 6, 10 and 14.
        let values = plotted(
            "plot(request.security(syminfo.tickerid, \"240\", timeframe.change(\"1D\") ? 1.0 : 0.0))",
            &hourly_chart(13, 16),
        );
        assert_eq!(values[2], Some(0.0), "the requested series' first candle");
        assert_eq!(values[10], Some(0.0), "20:00 is the same day as 16:00");
        assert_eq!(values[14], Some(1.0), "24:00 opens a day");
    }

    #[test]
    fn barstate_islast_in_a_request_holds_for_the_candle_with_the_charts_last_bar() {
        let request = |bars: i64| {
            plotted(
                "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0))",
                &hourly_chart(0, bars),
            )
        };
        let values = request(12);
        assert_eq!(
            values[7],
            Some(0.0),
            "the candle at hours 4-7 is not the last"
        );
        assert_eq!(
            values[11],
            Some(1.0),
            "the candle at hours 8-11 holds the last bar"
        );
        // A last bar in the middle of a candle: the developing candle (lookahead on) is the last.
        let developing = plotted(
            "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
            &hourly_chart(0, 10),
        );
        assert_eq!(developing[5], Some(0.0));
        assert_eq!(developing[9], Some(1.0));
    }

    /// The request's bar states as one number: islast 1, isconfirmed 2, ishistory 4, isrealtime 8,
    /// islastconfirmedhistory 16, isnew 32 (the masks TradingView probes R3 and R4 read).
    const BAR_STATES: &str = "states() => (barstate.islast ? 1 : 0) + (barstate.isconfirmed ? 2 : 0) + (barstate.ishistory ? 4 : 0) + (barstate.isrealtime ? 8 : 0) + (barstate.islastconfirmedhistory ? 16 : 0) + (barstate.isnew ? 32 : 0)\n";

    fn request_states(lookahead: &str) -> String {
        format!(
            "{BAR_STATES}plot(request.security(syminfo.tickerid, \"1D\", states(), lookahead = barmerge.{lookahead}))"
        )
    }

    #[test]
    fn the_incomplete_final_candle_of_a_closed_history_is_history_and_not_confirmed() {
        // TradingView (probes R3-R5, 2026-11-23, XETR:SAP and BATS:AAPL 1D, request "1M"): the final
        // month reads islast 1, isconfirmed 0, ishistory 1, isrealtime 0 and not the last confirmed
        // one, from every chart bar inside it. Probes A and B (2026-11-21) read ishistory 0; that did
        // not reproduce.
        let flags = |name: &str| {
            plotted_as_history(
                &format!(
                    "plot(request.security(syminfo.tickerid, \"1D\", barstate.{name} ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))"
                ),
                &hourly_chart(0, 30),
            )[27]
        };
        assert_eq!(flags("islast"), Some(1.0));
        assert_eq!(flags("isconfirmed"), Some(0.0));
        assert_eq!(flags("ishistory"), Some(1.0));
        assert_eq!(flags("isrealtime"), Some(0.0));
        assert_eq!(flags("islastconfirmedhistory"), Some(0.0));
        assert_eq!(flags("isnew"), Some(1.0));
    }

    /// `source` over `history` loaded as one run with a live bar to follow, then the live bar's
    /// first tick and a second one.
    fn plotted_with_a_live_bar(source: &str, history: &[Kline], live: Kline) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        session
            .load_history(history, Some(&live), Some(3600.0))
            .expect("history");
        for is_new in [true, false] {
            session
                .execute(
                    BarEvent {
                        candle: live.clone(),
                        phase: BarPhase::RealtimeTick { is_new },
                    },
                    true,
                    None,
                )
                .expect("tick");
        }
        session.output().plots[0].values.clone()
    }

    #[test]
    fn a_request_with_a_live_bar_reads_history_inside_the_candle_and_realtime_on_the_live_bar() {
        // TradingView (probe R3, BTCUSDT 4h, request "D" lookahead_on, 2026-11-23): history bars
        // inside the candle the live bar is in read islast 1, ishistory 1, isnew 1 (37); the live bar
        // reads islast 1, isrealtime 1 (9); a completed candle reads 54.
        let values = plotted_with_a_live_bar(
            &request_states("lookahead_on"),
            &hourly_chart(0, 29),
            bar(29 * 3_600_000, 30.0),
        );
        assert_eq!(values[5], Some(54.0));
        assert_eq!(values[26], Some(37.0));
        assert_eq!(values[28], Some(37.0));
        assert_eq!(values[29], Some(9.0), "the live bar after its second tick");
    }

    #[test]
    fn a_request_on_history_is_history_even_for_a_developing_candle() {
        let states = |state: &str| {
            plotted(
                &format!(
                    "plot(request.security(syminfo.tickerid, \"240\", {state} ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))"
                ),
                &hourly_chart(0, 8),
            )
        };
        assert_eq!(states("barstate.ishistory")[5], Some(1.0));
        assert_eq!(states("barstate.isrealtime")[5], Some(0.0));
    }

    #[test]
    fn a_request_on_a_live_tick_is_realtime() {
        let request = |state: &str| {
            plotted_after_each_tick(&format!(
                "plot(request.security(\"ETHUSDT\", \"1\", {state} ? 1.0 : 0.0))"
            ))
        };
        assert_eq!(request("barstate.isrealtime"), [Some(1.0), Some(1.0)]);
        assert_eq!(request("barstate.ishistory"), [Some(0.0), Some(0.0)]);
    }

    /// The first plot of `source` after `history` ran as history and `live` closed in real time.
    fn plotted_live_close(
        source: &str,
        provider: TestProvider,
        history: &[Kline],
        live: Kline,
    ) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(provider)),
            None,
        );
        let bars = history
            .iter()
            .map(|bar| (bar.clone(), BarPhase::Historical))
            .chain([(live, BarPhase::RealtimeClose { is_new: true })]);
        let count = history.len() + 1;
        for (index, (candle, phase)) in bars.enumerate() {
            let _ = session.execute(BarEvent { candle, phase }, index + 1 == count, None);
        }
        session.output().plots[0].values.clone()
    }

    /// The first plot of `source` after each tick of the live bar `live`, which follows `history`.
    fn plotted_per_live_tick(
        source: &str,
        history: &[Kline],
        live: Kline,
        ticks: &[bool],
    ) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(TestProvider::default())),
            None,
        );
        for candle in history {
            let _ = session.execute(
                BarEvent {
                    candle: candle.clone(),
                    phase: BarPhase::Historical,
                },
                false,
                None,
            );
        }
        ticks
            .iter()
            .map(|&is_new| {
                let _ = session.execute(
                    BarEvent {
                        candle: live.clone(),
                        phase: BarPhase::RealtimeTick { is_new },
                    },
                    true,
                    None,
                );
                session.output().plots[0].values.last().copied().flatten()
            })
            .collect()
    }

    #[test]
    fn barstate_isnew_in_a_request_is_true_on_history_and_on_the_first_tick_of_a_candle_it_opens() {
        let source =
            "plot(request.security(syminfo.tickerid, \"240\", barstate.isnew ? 1.0 : 0.0))";
        let history = plotted(source, &hourly_chart(0, 12));
        assert_eq!(&history[3], &Some(1.0));
        assert_eq!(&history[7], &Some(1.0));
        assert_eq!(&history[11], &Some(1.0));
        // The live bar at hour 4 opens the 4h candle at hour 4: new on its first tick only.
        let opening = plotted_per_live_tick(
            source,
            &hourly_chart(0, 4),
            bar(4 * 3_600_000, 5.0),
            &[true, false, false],
        );
        assert_eq!(opening, [Some(1.0), Some(0.0), Some(0.0)]);
    }

    #[test]
    fn barstate_isnew_in_a_request_is_false_on_a_chart_bar_inside_a_candle_that_opened_earlier() {
        // The live bar at hour 5 sits inside the 4h candle that opened at hour 4.
        let values = plotted_per_live_tick(
            "plot(request.security(syminfo.tickerid, \"240\", barstate.isnew ? 1.0 : 0.0))",
            &hourly_chart(0, 5),
            bar(5 * 3_600_000, 6.0),
            &[true, false],
        );
        assert_eq!(values, [Some(0.0), Some(0.0)]);
    }

    #[test]
    fn a_request_first_reached_on_a_live_close_replays_older_candles_as_history() {
        // ETHUSDT's hourly candles 0-3 all end by the live chart bar's close, and the request is
        // first reached on it: only the candle that opens with the chart bar is realtime.
        let candles = hourly_chart(0, 4);
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: "ETHUSDT".to_owned(),
                interval: 3600.0,
                depth: SeriesDepth::Chart,
            },
            candles.clone(),
        );
        let values = plotted_live_close(
            "plot(barstate.isrealtime ? request.security(\"ETHUSDT\", \"60\", ta.cum(barstate.isrealtime ? 1.0 : 0.0)) : na)",
            provider,
            &candles[..3],
            candles[3].clone(),
        );
        assert_eq!(values.last(), Some(&Some(1.0)));
    }

    #[test]
    fn a_candle_completed_late_on_a_live_bar_is_history() {
        // The chart has no 03:00 bar, so the 00:00 4h candle is completed when the live 04:00 bar
        // arrives; it is history, and only the developing 04:00 candle is realtime.
        let history: Vec<Kline> = [0, 1, 2]
            .into_iter()
            .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
            .collect();
        let values = plotted_live_close(
            "plot(request.security(syminfo.tickerid, \"240\", ta.cum(barstate.isrealtime ? 1.0 : 0.0)))",
            TestProvider::default(),
            &history,
            bar(4 * 3_600_000, 5.0),
        );
        assert_eq!(values.last(), Some(&Some(1.0)));
    }

    #[test]
    fn barstate_islast_in_a_request_holds_when_the_chart_bar_length_does_not_divide_the_day() {
        // 5h bars: the one at 20:00 ends at midnight, where the 5h candle is cut.
        let chart: Vec<Kline> = [0, 5, 10, 15, 20]
            .into_iter()
            .map(|hour| bar(hour * 3_600_000, 1.0 + hour as f64))
            .collect();
        for state in ["barstate.islast", "barstate.islastconfirmedhistory"] {
            let values = plotted(
                &format!("plot(request.security(syminfo.tickerid, \"300\", {state} ? 1.0 : 0.0))"),
                &chart,
            );
            assert_eq!(values[3], Some(0.0), "{state} on the 15:00 candle");
            assert_eq!(values[4], Some(1.0), "{state} on the 20:00 candle");
        }
    }

    /// The first plot of `source` over `chart` run as one history (`Session::evaluate`), which
    /// tells the session where the history ends.
    fn plotted_as_history(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            None,
            None,
        );
        session.evaluate(chart).expect("runs");
        session.output().plots[0].values.clone()
    }

    #[test]
    fn the_last_confirmed_history_candle_of_a_request_is_the_last_one_that_closed_with_the_history()
    {
        // TradingView (probe P12, 2026-11-21): on the chart's last history bar, `"1D"` returns the
        // last completed day, and that day is the request's last confirmed history bar.
        let lch = |expression: &str, bars: i64| {
            plotted_as_history(
                &format!(
                    "plot(request.security(syminfo.tickerid, \"{expression}\", barstate.islastconfirmedhistory ? 1.0 : 0.0))"
                ),
                &hourly_chart(0, bars),
            )
        };
        // Hours 0-29: day 0 closed at hour 24, day 1 is still running when the history ends.
        let days = lch("1D", 30);
        assert_eq!(days[22], None, "no day has closed yet");
        assert_eq!(days[23], Some(1.0), "day 0 closes with the chart's hour 23");
        assert_eq!(
            days[29],
            Some(1.0),
            "and is still what the last history bar reads"
        );
        // Hours 0-11: the 4h candle 8-12 ends with the history, the one before it does not.
        let hours = lch("240", 12);
        assert_eq!(hours[7], Some(0.0));
        assert_eq!(hours[11], Some(1.0));
    }

    /// `count` monthly chart bars from `first_year`-`first_month`, each opening on the 1st and closing on
    /// the next 1st (so 28 to 31 days long, where the chart's length is the nominal 30 days).
    fn monthly_chart(first_year: i64, first_month: i64, count: i64) -> Vec<Kline> {
        let start = |index: i64| {
            let month = first_month - 1 + index;
            crate::time::calendar::make(
                first_year + month.div_euclid(12),
                month.rem_euclid(12) + 1,
                1,
                0,
                0,
                0,
                0,
            )
            .unwrap()
        };
        (0..count)
            .map(|index| Kline {
                open_time: start(index),
                close_time: start(index + 1),
                ..bar(0, 1.0 + index as f64)
            })
            .collect()
    }

    /// The first plot of `source` over `chart` as the app runs a monthly chart: one history load with
    /// the chart's length fixed at Pine's 30-day month.
    fn plotted_on_a_monthly_chart(source: &str, chart: &[Kline]) -> Vec<Option<f64>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(TestProvider::default())),
            None,
        );
        session.fixed_bar_seconds = Some(2_592_000.0);
        session.load_history(chart, None, None).expect("runs");
        session.output().plots[0].values.clone()
    }

    #[test]
    fn a_monthly_request_on_a_monthly_chart_is_its_own_timeframe_whatever_the_last_months_length() {
        // The chart's length is read off its bars when the app does not state it: October to
        // November is 31 days, but a month is Pine's 30 and "M" is no finer than the chart
        // (real window, BTCUSDT 1M: the request was served from finer candles).
        let chart = monthly_chart(2026, 9, 3);
        let closes = plotted_as_history(
            "plot(request.security(syminfo.tickerid, \"M\", close))",
            &chart,
        );
        assert_eq!(closes, [Some(1.0), Some(2.0), Some(3.0)]);
        let length = plotted_as_history("plot(timeframe.in_seconds())", &chart);
        assert_eq!(length.last(), Some(&Some(2_592_000.0)));
    }

    #[test]
    fn a_monthly_chart_completes_a_quarter_and_a_year_on_their_last_month() {
        // TradingView (probe R5, BTCUSDT 1M): the 3M and 12M candles arrive on the chart bar that
        // closes them. A 31-day month is longer than the chart's 30 days, so the bar's end, not its
        // open plus 30 days, says it closes the bucket.
        let quarter = plotted_on_a_monthly_chart(
            "plot(request.security(syminfo.tickerid, \"3M\", bar_index))",
            &monthly_chart(2023, 10, 6),
        );
        // Oct-Dec 2023 is candle 0, Jan-Mar 2024 candle 1: each is read from its last month on.
        assert_eq!(quarter[1], None, "Nov: the quarter is still open");
        assert_eq!(quarter[2], Some(0.0), "Dec closes Q4");
        assert_eq!(quarter[4], Some(0.0), "Feb still reads Q4");
        assert_eq!(quarter[5], Some(1.0), "Mar closes Q1");
        let year = plotted_on_a_monthly_chart(
            "plot(request.security(syminfo.tickerid, \"12M\", bar_index))",
            &monthly_chart(2022, 1, 24),
        );
        assert_eq!(year[10], None, "Nov 2022: the year is still open");
        assert_eq!(year[11], Some(0.0), "Dec 2022 closes 2022");
        assert_eq!(year[22], Some(0.0), "Nov 2023 still reads 2022");
        assert_eq!(year[23], Some(1.0), "Dec 2023 closes 2023");
    }

    /// The open of the month `year`-`month`.
    fn month_start(year: i64, month: i64) -> i64 {
        crate::time::calendar::make(year, month, 1, 0, 0, 0, 0).unwrap()
    }

    #[test]
    fn a_live_months_real_open_says_which_quarter_is_the_last() {
        // October 2023 to March 2024 as history, April's live bar after it. The chart's length is
        // Pine's 30 days, so "March 1 + 30 days" (how the live bar's open was once estimated) lies
        // inside March and made January-March the last quarter. April-June is.
        let live = Kline {
            open_time: month_start(2024, 4),
            close_time: month_start(2024, 5),
            ..bar(0, 10.0)
        };
        let plots = loaded(
            "plot(request.security(syminfo.tickerid, \"3M\", barstate.islast ? 1.0 : 0.0))\n\
             plot(request.security(syminfo.tickerid, \"3M\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))\n\
             plot(last_bar_time)",
            TestProvider::default(),
            &monthly_chart(2023, 10, 6),
            2_592_000.0,
            Some((live, month_start(2024, 4) + 10 * 86_400_000)),
        );
        assert_eq!(
            plots[0][5],
            Some(0.0),
            "March closes Q1, which is not the last"
        );
        assert_eq!(
            plots[1][6],
            Some(1.0),
            "on the live bar April-June is the last"
        );
        let april = month_start(2024, 4) as f64;
        assert_eq!(
            plots[2][3],
            Some(april),
            "the live bar's open, from the first bar on"
        );
    }

    #[test]
    fn a_monthly_bar_closes_when_the_next_one_opens() {
        // TradingView (BTCUSDT 1M): `time_close` of October's bar is November 1, not October 31.
        let closes = plotted_on_a_monthly_chart("plot(time_close)", &monthly_chart(2026, 9, 3));
        let at = |month: i64| Some(month_start(2026, month) as f64);
        assert_eq!(closes, [at(10), at(11), at(12)]);
    }

    #[test]
    fn a_developing_candle_on_history_is_confirmed_when_it_closes_by_the_end_of_the_history() {
        // TradingView (probe R1, 4h BTCUSDT, `"D"` with lookahead on): every historical chart bar
        // reads 1, the developing day included; the final incomplete bucket reads 0 (probes A, B).
        let states = |lookahead: &str| {
            plotted_as_history(
                &format!(
                    "plot(request.security(syminfo.tickerid, \"1D\", barstate.isconfirmed ? 1.0 : 0.0{lookahead}))"
                ),
                &hourly_chart(0, 30),
            )
        };
        // Hours 0-29: day 0 closes at hour 24, day 1 is still open when the history ends.
        let developing = states(", lookahead = barmerge.lookahead_on");
        assert_eq!(
            developing[5],
            Some(1.0),
            "day 0 develops, and closes inside the history"
        );
        assert_eq!(developing[23], Some(1.0));
        assert_eq!(
            developing[24],
            Some(0.0),
            "day 1 is still open when the history ends"
        );
        assert_eq!(developing[29], Some(0.0));
        let completed = states("");
        assert_eq!(completed[29], Some(1.0), "the last completed day");
    }

    #[test]
    fn a_candle_developing_in_real_time_is_not_confirmed() {
        // The history ends at hour 5; the live bar sits inside the 4h candle of hours 4-8.
        let source = "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"240\", barstate.isconfirmed ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))";
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(TestProvider::default())),
            None,
        );
        session
            .load_history(
                &hourly_chart(0, 5),
                hourly_chart(5, 1).first(),
                Some(3600.0),
            )
            .expect("runs");
        let _ = session.execute(
            BarEvent {
                candle: bar(5 * 3_600_000, 6.0),
                phase: BarPhase::RealtimeTick { is_new: true },
            },
            true,
            None,
        );
        let values = &session.output().plots[0].values;
        assert_eq!(values.last(), Some(&Some(0.0)));
    }

    #[test]
    fn a_script_variable_is_computed_on_the_requested_series() {
        // The chart's `doubled` is 6; ETHUSDT's is 240.
        assert_eq!(
            last_plotted("doubled = close * 2\nx = request.security(\"ETHUSDT\", \"1\", doubled)"),
            Some(240.0)
        );
    }

    #[test]
    fn a_chain_of_variables_keeps_its_indicator_state_and_history() {
        // `ta.sma` runs over ETHUSDT's closes (110, 120), and `[1]` reads that series' previous bar.
        assert_eq!(
            last_plotted("mean = ta.sma(close, 2)\nx = request.security(\"ETHUSDT\", \"1\", mean)"),
            Some(115.0)
        );
        assert_eq!(
            last_plotted(
                "doubled = close * 2\nx = request.security(\"ETHUSDT\", \"1\", doubled[1])"
            ),
            Some(220.0)
        );
    }

    #[test]
    fn a_reassigned_variable_and_a_function_that_reads_one_follow_the_series() {
        assert_eq!(
            last_plotted(
                "level = 0.0\nif close > 105\n    level := close\nx = request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
        assert_eq!(
            last_plotted(
                "factor = 2\nscaled() =>\n    close * factor\nx = request.security(\"ETHUSDT\", \"1\", scaled())"
            ),
            Some(240.0)
        );
    }

    #[test]
    fn a_helper_reads_the_requested_global_after_its_unused_branch() {
        // Only the helper reads `level`; the request still computes it on ETHUSDT.
        assert_eq!(
            last_plotted(
                "level = close\nf() =>\n    if false\n        level = 1.0\n    level\nx = request.security(\"ETHUSDT\", \"1\", f())"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_function_reads_the_requested_global_its_unused_branch_declares_again() {
        // The expression reads `level` itself, so the request computes it on ETHUSDT; the helper's
        // branch-local `level` must not hide that value after the branch.
        assert_eq!(
            last_plotted(
                "level = close\nf() =>\n    if false\n        level = 1.0\n    level\nx = request.security(\"ETHUSDT\", \"1\", level > 0 ? f() : 0.0)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_function_in_a_request_inside_a_function_reads_the_global_not_the_callers_local() {
        // A request inside a function is not sliced: `len` is the chart's global, never `f`'s own.
        assert_eq!(
            last_plotted(
                "len = 1.0\ng() =>\n    len\nf() =>\n    len = 50.0\n    request.security(\"ETHUSDT\", \"1\", g())\nx = f()"
            ),
            Some(1.0)
        );
    }

    #[test]
    fn code_after_the_request_is_not_part_of_what_it_computes() {
        // TradingView computes the variable as it stands where the request is written.
        assert_eq!(
            last_plotted(
                "value = close\nx = request.security(\"ETHUSDT\", \"1\", value)\nvalue := value * 2"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_collection_a_call_fills_is_filled_in_the_request_too() {
        let request = "x = request.security(\"ETHUSDT\", \"1\", ";
        // The array lives in the request's own state and gets one value per requested bar.
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\narray.push(samples, close)\n{request}array.size(samples))"
            )),
            Some(3.0)
        );
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\nsamples.push(close)\nn = samples.size()\n{request}n)"
            )),
            Some(3.0)
        );
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\narray.push(samples, close)\nfirst = array.get(samples, 0)\n{request}first)"
            )),
            Some(100.0),
            "no out-of-bounds read of an array nothing filled"
        );
    }

    #[test]
    fn a_map_returns_objects_from_the_requested_series() {
        let script = r#"type Sample
    float price
makeMap() =>
    m = map.new<string, Sample>()
    map.put(m, "close", Sample.new(close))
    m
requested = request.security("ETHUSDT", "1", makeMap())
Sample result = map.get(requested, "close")
x = result.price"#;
        assert_eq!(last_plotted(script), Some(120.0));
    }

    #[test]
    fn a_matrix_returns_objects_from_the_requested_series() {
        let script = r#"type Sample
    float price
makeMatrix() =>
    matrix.new<Sample>(1, 2, Sample.new(close))
requested = request.security("ETHUSDT", "1", makeMatrix())
Sample result = matrix.get(requested, 0, 1)
x = result.price"#;
        assert_eq!(last_plotted(script), Some(120.0));
    }

    #[test]
    fn overloads_run_only_the_dependencies_of_the_one_called() {
        // `bad` is only read by the string overload, and fails where the chart does not run it
        // (ETHUSDT closes above 50, the chart below).
        assert_eq!(
            last_plotted(
                "arr = array.new_float()\nbad = close > 50 ? array.get(arr, 5) : 0.0\nf(float v) =>\n    v * 2\nf(string s) =>\n    str.tostring(bad)\nx = request.security(\"ETHUSDT\", \"1\", f(close))"
            ),
            Some(240.0)
        );
    }

    #[test]
    fn a_function_that_only_reads_its_argument_is_not_replayed() {
        // `checked` fails on the requested series (ETHUSDT closes above 50) but not on the chart's.
        // It cannot change `level`, so the request has no business running it.
        assert_eq!(
            last_plotted(
                "id(a) =>\n    a\nchecked(v) =>\n    if v > 50\n        runtime.error(\"boom\")\n    v\nlevel = id(close)\nunused = checked(level)\nx = request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_collection_a_function_returned_is_still_filled() {
        assert_eq!(
            last_plotted(
                "makeArray() =>\n    array.new_float()\nvar samples = makeArray()\nsamples.push(close)\nn = samples.size()\nx = request.security(\"ETHUSDT\", \"1\", n)"
            ),
            Some(3.0)
        );
        assert_eq!(
            last_plotted(
                "makeArray() =>\n    array.new_float()\nfill(a) =>\n    a.push(close)\nvar samples = makeArray()\nfill(samples)\nn = array.size(samples)\nx = request.security(\"ETHUSDT\", \"1\", n)"
            ),
            Some(3.0),
            "a function that fills its parameter"
        );
    }

    #[test]
    fn a_local_in_a_block_is_not_resolved_to_the_global_with_its_name() {
        // The request sees the `level` of the block it is written in.
        assert_eq!(
            last_plotted(
                "level = 10.0\nvar float x = na\nif close > 0\n    level = 20.0\n    x := request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(20.0)
        );
    }

    #[test]
    fn a_read_only_overload_is_not_replayed_for_the_sake_of_a_mutating_one() {
        // `checked(float)` fails on the requested series; only `checked(array<float>)` changes
        // its parameter, and the call is the float one.
        assert_eq!(
            last_plotted(
                "checked(float v) =>\n    if v > 50\n        runtime.error(\"boom\")\n    v\nchecked(array<float> a) =>\n    array.push(a, 1.0)\n    1.0\nlevel = close\nunused = checked(level)\nx = request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_block_local_assignment_is_not_a_write_of_the_global() {
        // The block's own `level` is changed; the global is not, so the block stays out of the
        // request (it would raise the error on the requested series).
        assert_eq!(
            last_plotted(
                "level = close\nif close > 50\n    level = 5.0\n    level += 1\n    runtime.error(\"boom\")\nx = request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_collection_changed_through_an_alias_or_a_helper_is_filled() {
        let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\nalias = samples\nalias.push(close)\n{request}"
            )),
            Some(3.0),
            "through an alias"
        );
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\naddSample() =>\n    array.push(samples, close)\naddSample()\n{request}"
            )),
            Some(3.0),
            "a helper without arguments"
        );
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\naddSample() =>\n    array.push(samples, close)\nrecord() =>\n    addSample()\nrecord()\n{request}"
            )),
            Some(3.0),
            "a helper of a helper"
        );
    }

    #[test]
    fn a_block_reading_its_own_variable_does_not_pull_in_the_global() {
        // The global `bad` fails on the requested series (ETHUSDT closes above 50); the block reads
        // its own `bad`, so the request has no business running the global one.
        assert_eq!(
            last_plotted(
                "arr = array.new_float()\nbad = close > 50 ? array.get(arr, 5) : 0.0\nlevel = close\nif close > 0\n    bad = close\n    level := bad\nx = request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_collection_changed_through_a_local_alias_is_filled() {
        let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\nif close > 0\n    alias = samples\n    alias.push(close)\n{request}"
            )),
            Some(3.0),
            "an alias a block makes"
        );
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\nfill(a) =>\n    alias = a\n    alias.push(close)\nfill(samples)\n{request}"
            )),
            Some(3.0),
            "an alias a helper makes of its parameter"
        );
    }

    #[test]
    fn the_collection_of_a_builtin_is_found_by_label_or_position() {
        let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
        for call in [
            "array.push(value = close, id = samples)",
            "array.push(samples, value = close)",
            "array.push(samples, close)",
        ] {
            assert_eq!(
                last_plotted(&format!(
                    "var samples = array.new_float()\n{call}\n{request}"
                )),
                Some(3.0),
                "{call}"
            );
        }
    }

    /// A line that only runs, and fails, on the ETHUSDT series (its closes are above 50).
    const FAILS_ON_ETH: &str = "bad = close > 50 ? array.get(array.new_float(), 5) : 0.0\n";

    #[test]
    fn blocks_alias_names_do_not_merge_in_the_request() {
        assert_eq!(
            last_plotted(
                "var samples = array.new_float()\nvar other = array.new_float()\nif close > 0\n    alias = samples\n    alias.push(close)\nif close > 50\n    alias = other\n    alias.push(array.get(other, 5))\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
            ),
            Some(3.0)
        );
    }

    #[test]
    fn a_builtin_does_not_replay_the_script_function_of_its_name() {
        assert_eq!(
            last_plotted(&format!(
                "{FAILS_ON_ETH}sma(float src, int len) =>\n    src + bad\nx = request.security(\"ETHUSDT\", \"1\", ta.sma(close, 2))"
            )),
            Some(115.0)
        );
    }

    #[test]
    fn a_read_only_query_is_not_replayed_in_the_request() {
        assert_eq!(
            last_plotted(
                "var samples = array.new_float()\narray.push(samples, close)\nunused = close > 50 ? array.get(array.new_float(), 1) + array.percentrank(samples, 0) : 0.0\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
            ),
            Some(3.0)
        );
    }

    #[test]
    fn a_read_only_user_method_is_not_replayed_in_the_request() {
        assert_eq!(
            last_plotted(&format!(
                "{FAILS_ON_ETH}level = close\nmethod push(float this, float v) =>\n    v + bad\nr = level.push(1.0)\nx = request.security(\"ETHUSDT\", \"1\", level)"
            )),
            Some(120.0)
        );
    }

    #[test]
    fn a_matrix_predicate_is_not_replayed_in_the_request() {
        assert_eq!(
            last_plotted(&format!(
                "{FAILS_ON_ETH}m = matrix.new<float>(2, 2, 0.0)\nunused = matrix.is_zero(m) ? bad : 0.0\nx = request.security(\"ETHUSDT\", \"1\", matrix.rows(m))"
            )),
            Some(2.0)
        );
    }

    #[test]
    fn a_namespaced_builtin_does_not_replay_the_script_function_that_fills_a_global() {
        assert_eq!(
            last_plotted(&format!(
                "{FAILS_ON_ETH}var samples = array.new_float()\nsma(float src, int len) =>\n    array.push(samples, src)\n    src\nunused = bad + ta.sma(close, 2)\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
            )),
            Some(0.0)
        );
    }

    #[test]
    fn an_alias_reassigned_in_an_inner_block_is_filled_through_both_sources() {
        // On the chart (closes 1, 2, 3) `b` gets two values; on ETHUSDT (all above 1) three.
        assert_eq!(
            last_plotted(
                "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    alias = a\n    if close > 1\n        alias := b\n    alias.push(close)\nx = request.security(\"ETHUSDT\", \"1\", array.size(b))"
            ),
            Some(3.0)
        );
    }

    #[test]
    fn a_global_a_callee_fills_is_not_the_callers_parameter_of_that_name() {
        // `fill` runs with its own lexical scope: it fills the global `samples`, not the `samples`
        // that `f` is handed (`other`). The chart does the same, so the request must too.
        let script = "var samples = array.new_float()\nvar other = array.new_float()\nfill() =>\n    array.push(samples, close)\n    1.0\nf(samples) =>\n    fill()\nf(other)\n";
        assert_eq!(
            last_plotted(&format!("{script}x = array.size(samples)")),
            Some(3.0),
            "on the chart"
        );
        assert_eq!(
            last_plotted(&format!(
                "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
            )),
            Some(3.0)
        );
        assert_eq!(
            last_plotted(&format!(
                "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(other))"
            )),
            Some(0.0),
            "`other` is never filled"
        );
    }

    #[test]
    fn an_alias_an_expression_block_makes_is_followed() {
        // `alias := samples` sits in the block of `y = if …`; the push through `alias` fills
        // `samples`, on the chart (three bars) and in the request.
        let script = "var samples = array.new_float()\nvar alias = array.new_float()\ny = if close > 0\n    alias := samples\n    1.0\nelse\n    0.0\nalias.push(close)\n";
        assert_eq!(
            last_plotted(&format!("{script}x = array.size(samples)")),
            Some(3.0),
            "on the chart"
        );
        assert_eq!(
            last_plotted(&format!(
                "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
            )),
            Some(3.0)
        );
    }

    #[test]
    fn an_alias_made_after_the_mutation_does_not_make_the_request_replay_it() {
        // `a` and `b` are new on every bar. The chart fills and updates `a`; the request reads `b`
        // on 5m bars, where `a` is empty, so replaying `a.set(0, 7)` there would stop the script.
        // `a := b` comes after: it makes them one array only from there on.
        let head = "a = array.new_float()\nb = array.new_float()\nif close < 50\n    a.push(close)\na.set(0, 7.0)\n";
        let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(b))";
        for copy in [
            "flag = if close > 0\n    a := b\n    1.0\nelse\n    0.0\n",
            "a := b\n",
        ] {
            assert_eq!(
                last_plotted(&format!("{head}{copy}{request}")),
                Some(0.0),
                "{copy}"
            );
        }
    }

    #[test]
    fn a_var_alias_written_after_the_mutation_still_counts() {
        // `a` is persistent: the copy `a := b` at the end of one bar is what the next bar's
        // `a.push` fills, so the request must replay that push to see `b` filled: on the second and
        // third bar, as on the chart.
        let script =
            "var a = array.new_float()\nvar b = array.new_float()\na.push(close)\na := b\n";
        assert_eq!(
            last_plotted(&format!("{script}x = array.size(b)")),
            Some(2.0),
            "on the chart"
        );
        assert_eq!(
            last_plotted(&format!(
                "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(b))"
            )),
            Some(2.0)
        );
    }

    #[test]
    fn two_globals_copied_from_a_builtin_are_not_aliases() {
        // `a` and `b` both hold `close`, which is no object: filling one fills nothing, and what
        // the unreached branch does to `a` (it fails on ETHUSDT, whose closes are above 50) is not
        // a reason to replay it for the request that reads `b`.
        assert_eq!(
            last_plotted(
                "a = close\nb = close\nif close > 50\n    a.push(1.0)\nx = request.security(\"ETHUSDT\", \"1\", b)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_block_that_redeclares_a_name_keeps_what_it_assigned_before() {
        // `c0 := b` runs before the inner block's own `c0 = c0` and is the outer `c0`'s: while
        // `close > 1` the push below fills `b`, and `a` gets the other bars'. The chart's bars 2
        // and 3 qualify, and so do all of ETHUSDT's, so the request must fill `b` as well.
        let script = "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    c0 = a\n    if close > 1\n        c0 := b\n        c0 = c0\n    c0.push(close)\n";
        // The same through a sibling branch that declares a `c0` of its own.
        let sibling = "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    c0 = a\n    if close > 1\n        c0 := b\n    else\n        c0 = array.new_float()\n    c0.push(close)\n";
        for script in [script, sibling] {
            for (read, on_chart, requested) in [("a", 1.0, 0.0), ("b", 2.0, 3.0)] {
                assert_eq!(
                    last_plotted(&format!("{script}x = array.size({read})")),
                    Some(on_chart),
                    "{read} on the chart"
                );
                assert_eq!(
                    last_plotted(&format!(
                        "{script}x = request.security(\"ETHUSDT\", \"1\", array.size({read}))"
                    )),
                    Some(requested),
                    "{read} in the request"
                );
            }
        }
    }

    #[test]
    fn a_write_in_the_block_of_the_request_before_it_follows_the_series() {
        assert_eq!(
            last_plotted(
                "level = 0.0\nx = 0.0\nif close > 0\n    level := close\n    x := request.security(\"ETHUSDT\", \"1\", level)"
            ),
            Some(120.0)
        );
    }

    #[test]
    fn a_name_an_expression_statement_declares_is_read_as_declared() {
        assert_eq!(
            last_plotted(
                "level = close\nx = if close > 0\n    level = 20.0\n    request.security(\"ETHUSDT\", \"1\", level)\nelse\n    0.0"
            ),
            Some(20.0)
        );
    }

    #[test]
    fn a_variable_is_computed_as_it_stands_where_it_is_read() {
        let request = "x = request.security(\"ETHUSDT\", \"1\", snapshot)";
        // The later `level` fails on the requested series (ETHUSDT closes above 50).
        assert_eq!(
            last_plotted(&format!(
                "arr = array.new_float()\nlevel = close\nsnapshot = level\nlevel := close > 50 ? array.get(arr, 5) : close\n{request}"
            )),
            Some(120.0)
        );
        // A `var` and a history read see what the previous bar wrote after them.
        assert_eq!(
            last_plotted(&format!(
                "var level = 0.0\nsnapshot = level\nlevel := close\n{request}"
            )),
            Some(110.0)
        );
        assert_eq!(
            last_plotted(&format!(
                "level = close\nsnapshot = level[1]\nlevel := level + 1\n{request}"
            )),
            Some(111.0)
        );
    }

    /// Runs `source` on one chart bar that gets two live ticks, as the session does for a bar that
    /// has not closed, and returns what `read` makes of the session after each tick.
    fn after_each_tick<T>(source: &str, read: impl Fn(&Session) -> T) -> Vec<T> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        let program = compiler::compile(&body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(eth_provider())),
            None,
        );
        [true, false]
            .into_iter()
            .map(|is_new| {
                let _ = session.execute(
                    BarEvent {
                        candle: bar(0, 1.0),
                        phase: BarPhase::RealtimeTick { is_new },
                    },
                    true,
                    None,
                );
                read(&session)
            })
            .collect()
    }

    /// The last value of the first plot after each tick.
    fn plotted_after_each_tick(source: &str) -> Vec<Option<f64>> {
        after_each_tick(source, |session| {
            session.output().plots[0].values.last().copied().flatten()
        })
    }

    /// The messages of the alerts the session emitted for each tick.
    fn alerts_after_each_tick(source: &str) -> Vec<Vec<String>> {
        after_each_tick(source, |session| {
            session
                .emitted_alerts
                .iter()
                .map(|alert| alert.message.clone())
                .collect()
        })
    }

    #[test]
    fn a_request_does_not_touch_the_charts_varip_state() {
        let counter = "varip n = 0\nn += 1\nplot(n)\n";
        let alone = plotted_after_each_tick(counter);
        assert_eq!(alone, [Some(1.0), Some(2.0)]);
        // The same counter, read by a request whose result nothing uses.
        let requested = plotted_after_each_tick(&format!(
            "{counter}ignored = request.security(\"ETHUSDT\", \"1\", n)"
        ));
        assert_eq!(requested, alone);
    }

    #[test]
    fn an_alert_in_a_slice_does_not_fire_from_the_requested_series() {
        let request = "ignored = request.security(\"ETHUSDT\", \"1\", level)";
        // The slice replays the whole `if`, alert included; only the chart's own run fires it.
        assert_eq!(
            alerts_after_each_tick(&format!(
                "level = 0.0\nif close > 0\n    level := close\n    alert(\"hi\", alert.freq_all)\n{request}"
            )),
            [["hi"], ["hi"]]
        );
        assert_eq!(
            alerts_after_each_tick(&format!(
                "level = 0.0\nnotify() =>\n    alert(\"hi\", alert.freq_all)\n    close\nif close > 0\n    level := notify()\n{request}"
            )),
            [["hi"], ["hi"]],
            "through a function the slice calls"
        );
    }

    #[test]
    fn a_request_does_not_use_up_the_once_per_bar_alert() {
        // The request runs `notify` first: on ETHUSDT (closes above 50) the message would read `true`
        // and the chart's own call would find the bar's alert already given.
        assert_eq!(
            alerts_after_each_tick(
                "notify() =>\n    alert(str.tostring(close > 50), alert.freq_once_per_bar)\n    close\nignored = request.security(\"ETHUSDT\", \"1\", notify())\nplot(notify())"
            ),
            [vec!["false"], vec![]]
        );
    }

    #[test]
    fn security_to_a_finer_timeframe_reads_the_last_intrabar() {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: String::new(),
                interval: 15.0,
                depth: SeriesDepth::Chart,
            },
            vec![
                bar(60_000, 1.0),
                bar(75_000, 2.0),
                bar(90_000, 3.0),
                bar(105_000, 4.0),
            ],
        );
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        let source = "//@version=6\nindicator(\"T\")\nx = request.security(syminfo.tickerid, \"15S\", close)\nplot(x)";
        let output = run(source, provider, &chart);
        // The second bar's last 15s intrabar closes at 4; the first bar has none.
        assert_eq!(output.plots[0].values.last(), Some(&Some(4.0)));
        assert_eq!(output.plots[0].values.first(), Some(&None));
        // Without finer candles the run fails (the helper swallows the error): nothing is plotted.
        let missing = run(source, TestProvider::default(), &chart);
        assert!(
            missing
                .plots
                .iter()
                .all(|plot| plot.values.iter().all(Option::is_none))
        );
    }

    /// Answers only when told how far the chart reaches, as a provider that fetches intrabars does.
    struct SpanOnlyProvider {
        seen: std::sync::Arc<std::sync::Mutex<Vec<ChartSpan>>>,
    }

    impl SecurityDataProvider for SpanOnlyProvider {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(&self, _key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
            self.seen.lock().unwrap().push(chart);
            Some(vec![bar(60_000, 1.0), bar(75_000, 2.0)])
        }
    }

    #[test]
    fn the_provider_is_told_the_span_of_the_chart() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close)))",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(SpanOnlyProvider { seen: seen.clone() })),
            None,
        );
        // Minute bars that close when a minute ends: a bar's intrabars are the ones inside it.
        let minute = |open_time: i64, close: f64| Kline {
            close_time: open_time + 59_999,
            ..bar(open_time, close)
        };
        let chart = [minute(0, 10.0), minute(60_000, 11.0)];
        assert!(session.load_history(&chart, None, None).is_ok());
        let output = session.output();
        assert_eq!(output.plots[0].values, [Some(0.0), Some(3.0)]);
        // From the first bar's open to the end of the last (60 s spacing), asked once per run.
        assert_eq!(
            *seen.lock().unwrap(),
            [ChartSpan {
                start_ms: 0,
                end_ms: 120_000,
                spacing_ms: 60_000
            }]
        );
    }

    /// Serves the candles that open in `[start, end)` of the chart's span, as a provider with a time
    /// range endpoint does (`service::fetch_candles` with `Span::Between`).
    struct RangeProvider {
        candles: Vec<Kline>,
    }

    impl SecurityDataProvider for RangeProvider {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(&self, _key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
            Some(
                self.candles
                    .iter()
                    .filter(|candle| {
                        candle.open_time >= chart.start_ms && candle.open_time < chart.end_ms
                    })
                    .cloned()
                    .collect(),
            )
        }
    }

    /// One daily candle per day from `first_day` for `days` days.
    fn daily_range(first_day: i64, days: i64) -> RangeProvider {
        RangeProvider {
            candles: (0..days)
                .map(|day| bar(first_day + day * 86_400_000, day as f64))
                .collect(),
        }
    }

    /// Counts how often it is asked, and serves whatever candles it holds now.
    struct CountingProvider {
        asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        candles: std::sync::Arc<std::sync::Mutex<Vec<Kline>>>,
    }

    impl SecurityDataProvider for CountingProvider {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            None
        }

        fn candles_over(&self, _key: &SecurityKey, _chart: ChartSpan) -> Option<Vec<Kline>> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(self.candles.lock().unwrap().clone())
        }
    }

    #[test]
    fn a_reloaded_history_asks_the_provider_again() {
        // One session lives as long as the script sits on the chart: a live bar's finer candles are
        // not the ones the first load saw.
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let candles = std::sync::Arc::new(std::sync::Mutex::new(vec![
            bar(60_000, 1.0),
            bar(75_000, 2.0),
        ]));
        let provider = CountingProvider {
            asked: asked.clone(),
            candles: candles.clone(),
        };
        let program = compiler::compile(
            "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close)))",
            Limits::default(),
            &NoLibraries,
        );
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(provider)),
            None,
        );
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        session.load_history(&chart, None, None).expect("runs");
        assert_eq!(session.output().plots[0].values.last(), Some(&Some(3.0)));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        candles.lock().unwrap().push(bar(90_000, 4.0));
        session.load_history(&chart, None, None).expect("runs");
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(session.output().plots[0].values.last(), Some(&Some(7.0)));
    }

    #[test]
    fn a_monthly_chart_asks_the_provider_for_its_last_months_last_day() {
        // September and October 2026 on a monthly chart whose length is Pine's 30 days: "October 1 +
        // 30 days" ends the range on October 31 at 00:00, exclusive, and the provider never sends the
        // 31st. The bar closes on November 1 (TradingView probe R5).
        let days_per_bar =
            "plot(array.size(request.security_lower_tf(syminfo.tickerid, \"D\", close)))";
        let sep = month_start(2026, 9);
        let plots = loaded(
            days_per_bar,
            daily_range(sep, 92),
            &monthly_chart(2026, 9, 2),
            2_592_000.0,
            None,
        );
        assert_eq!(plots[0], [Some(30.0), Some(31.0)]);
    }

    #[test]
    fn a_live_monthly_bar_asks_the_provider_for_the_whole_month() {
        // The live bar's range ends where its month does (November 1 + 30 days is November 30, a day
        // short): a provider that already holds the month's days sends all of them.
        let days_per_bar =
            "plot(array.size(request.security_lower_tf(syminfo.tickerid, \"D\", close)))";
        let live = Kline {
            open_time: month_start(2026, 11),
            close_time: month_start(2026, 12),
            ..bar(0, 10.0)
        };
        let plots = loaded(
            days_per_bar,
            daily_range(month_start(2026, 9), 92 + 30),
            &monthly_chart(2026, 9, 2),
            2_592_000.0,
            Some((live, month_start(2026, 11) + 10 * 86_400_000)),
        );
        assert_eq!(plots[0], [Some(30.0), Some(31.0), Some(30.0)]);
    }

    #[test]
    fn security_lower_tf_serves_another_symbols_intrabars() {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: "ETHUSDT".to_owned(),
                interval: 15.0,
                depth: SeriesDepth::Chart,
            },
            vec![bar(60_000, 5.0), bar(75_000, 6.0), bar(90_000, 7.0)],
        );
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        let output = run(
            "//@version=6\nindicator(\"T\")\nplot(array.sum(request.security_lower_tf(\"ETHUSDT\", \"15S\", close)))",
            provider,
            &chart,
        );
        assert_eq!(output.plots[0].values, [Some(0.0), Some(18.0)]);
    }

    #[test]
    fn a_function_returning_a_tuple_gives_one_array_per_value() {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: String::new(),
                interval: 15.0,
                depth: SeriesDepth::Chart,
            },
            vec![
                bar(60_000, 1.0),
                bar(75_000, 2.0),
                bar(90_000, 3.0),
                bar(105_000, 4.0),
            ],
        );
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        let output = run(
            "//@version=6\nindicator(\"T\")\npair() =>\n    [close, close * 2]\n\
             [first, second] = request.security_lower_tf(syminfo.tickerid, \"15S\", pair())\n\
             plot(array.sum(first))\nplot(array.sum(second))",
            provider,
            &chart,
        );
        // The first bar has no intrabars: both arrays are empty. The second sums 1 + 2 + 3 + 4 and double.
        assert_eq!(output.plots[0].values, [Some(0.0), Some(10.0)]);
        assert_eq!(output.plots[1].values, [Some(0.0), Some(20.0)]);
    }

    #[test]
    fn security_lower_tf_serves_intrabars() {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: String::new(),
                interval: 15.0,
                depth: SeriesDepth::Chart,
            },
            vec![
                bar(60_000, 1.0),
                bar(75_000, 2.0),
                bar(90_000, 3.0),
                bar(105_000, 4.0),
            ],
        );
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        let output = run(
            "//@version=6\nindicator(\"T\")\nx = array.sum(request.security_lower_tf(syminfo.tickerid, \"15S\", close))\nplot(x)",
            provider,
            &chart,
        );
        // On the second bar the four 15s intrabars sum to 1 + 2 + 3 + 4.
        assert_eq!(output.plots[0].values.last(), Some(&Some(10.0)));
    }
    /// Every plot of `source` over `chart` loaded as the app loads a history: with the chart's bar
    /// length fixed at `seconds`, and when `live` is given (a bar and the wall-clock time) with that
    /// bar ticking after it.
    fn loaded(
        source: &str,
        provider: impl SecurityDataProvider + 'static,
        chart: &[Kline],
        seconds: f64,
        live: Option<(Kline, i64)>,
    ) -> Vec<Vec<Option<f64>>> {
        loaded_as(
            SymbolInfo::default(),
            source,
            provider,
            chart,
            seconds,
            live,
        )
    }

    /// [`loaded`] for a chart of `symbol`.
    fn loaded_as(
        symbol: SymbolInfo,
        source: &str,
        provider: impl SecurityDataProvider + 'static,
        chart: &[Kline],
        seconds: f64,
        live: Option<(Kline, i64)>,
    ) -> Vec<Vec<Option<f64>>> {
        let body = format!("//@version=6\nindicator(\"T\")\n{source}");
        loaded_script(symbol, &body, provider, chart, seconds, live)
    }

    /// The plots of a `strategy()` script over a stock's Range chart.
    fn strategy_plots(source: &str, chart: &[Kline]) -> Vec<Vec<Option<f64>>> {
        let stock_range = SymbolInfo {
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            chart: degenview_bars::ChartKind::Range,
            ..SymbolInfo::default()
        };
        loaded_script(
            stock_range,
            &format!("//@version=6\nstrategy(\"T\")\n{source}"),
            TestProvider::default(),
            chart,
            3_600.0,
            None,
        )
    }

    fn loaded_script(
        symbol: SymbolInfo,
        body: &str,
        provider: impl SecurityDataProvider + 'static,
        chart: &[Kline],
        seconds: f64,
        live: Option<(Kline, i64)>,
    ) -> Vec<Vec<Option<f64>>> {
        let program = compiler::compile(body, Limits::default(), &NoLibraries);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            symbol,
            Some(Box::new(provider)),
            None,
        );
        session.fixed_bar_seconds = Some(seconds);
        session.now_ms = live.as_ref().map(|(_, now)| *now);
        session
            .load_history(
                chart,
                live.as_ref().map(|(candle, _)| candle),
                Some(seconds),
            )
            .expect("runs");
        if let Some((candle, _)) = live {
            let _ = session.execute(
                BarEvent {
                    candle,
                    phase: BarPhase::RealtimeTick { is_new: true },
                },
                true,
                None,
            );
        }
        session
            .output()
            .plots
            .iter()
            .map(|plot| plot.values.clone())
            .collect()
    }

    fn finer_candles(interval: f64, from: i64, until: i64) -> TestProvider {
        let step = (interval * 1000.0) as i64;
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: String::new(),
                interval,
                depth: SeriesDepth::Chart,
            },
            (0..)
                .map(|index| from + index * step)
                .take_while(|open| *open <= until)
                .map(|open| Kline {
                    close_time: open + step - 1,
                    ..bar(open, open as f64)
                })
                .collect(),
        );
        provider
    }

    #[test]
    fn security_to_a_finer_timeframe_with_lookahead_reads_the_first_intrabar() {
        // TradingView, probe S1: an AAPL 1D chart reads a "60" request's last candle of the day
        // (15:30), and its first one (9:30) with lookahead_on.
        let provider = || finer_candles(15.0, 60_000, 105_000);
        let chart = [bar(0, 10.0), bar(60_000, 11.0)];
        let source = |lookahead: &str| {
            format!(
                "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"15S\", close{lookahead}))"
            )
        };
        let off = run(&source(""), provider(), &chart);
        assert_eq!(off.plots[0].values.last(), Some(&Some(105_000.0)));
        let on = run(
            &source(", lookahead = barmerge.lookahead_on"),
            provider(),
            &chart,
        );
        assert_eq!(on.plots[0].values.last(), Some(&Some(60_000.0)));
    }

    #[test]
    fn a_stock_bar_reads_the_candles_that_end_inside_it_not_the_next_sessions() {
        // TradingView, probes R2 and S1: a "240" request on an AAPL 1D chart reads the last candle
        // of the day, whose predecessor is on the same day. The daily bar opens at 14:30 UTC and
        // the 4h candles are cut at 12, 16 and 20 UTC, so the next day's 12:00 candle opens before
        // the bar's nominal end but ends after the session.
        let hour = 3_600_000;
        let day = 24 * hour;
        let chart: Vec<Kline> = (0..3)
            .map(|d| bar(d * day + 14 * hour + hour / 2, 1.0))
            .collect();
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: String::new(),
                interval: 14_400.0,
                depth: SeriesDepth::Chart,
            },
            (0..4)
                .flat_map(|d| {
                    [12, 16, 20].map(|h| Kline {
                        close_time: d * day + (h + 4) * hour - 1,
                        ..bar(d * day + h * hour, 1.0)
                    })
                })
                .collect(),
        );
        let plots = loaded(
            "plot(request.security(syminfo.tickerid, \"240\", time))\n\
             plot(request.security(syminfo.tickerid, \"240\", timeframe.change(\"D\") ? 1.0 : 0.0))",
            provider,
            &chart,
            86_400.0,
            None,
        );
        let last_candle: Vec<_> = (0..3).map(|d| Some((d * day + 20 * hour) as f64)).collect();
        assert_eq!(plots[0], last_candle);
        assert_eq!(
            plots[1],
            [Some(0.0); 3],
            "the last candle of a day opens no day"
        );
    }

    #[test]
    fn a_monthly_bar_reads_the_candles_of_its_own_month() {
        // TradingView, probe R5: a monthly bar is a nominal 30 days, and October's last day still
        // belongs to it.
        let chart = monthly_chart(2026, 9, 3);
        let day = 86_400_000;
        let first = chart[0].open_time;
        let provider = finer_candles(86_400.0, first, chart[2].open_time + 29 * day);
        let plots = loaded(
            "plot(request.security(syminfo.tickerid, \"1D\", time))",
            provider,
            &chart,
            2_592_000.0,
            None,
        );
        let last_day = |month: usize| Some((chart[month + 1].open_time - day) as f64);
        assert_eq!(plots[0][0], last_day(0));
        assert_eq!(plots[0][1], last_day(1), "31 days in October");
    }

    #[test]
    fn a_finer_requests_last_confirmed_history_candle_is_the_last_to_close_before_the_load() {
        // TradingView, probe S2 (BTCUSDT 4h, loaded at 13:57 inside the live bar 12:00-16:00): of
        // the 15m candles of the live bar the 13:30 one is the last confirmed history candle, the
        // 13:45 one forming at the load is the last and the only realtime one; the chart's last
        // history bar has none of them.
        let hour = 3_600_000;
        let minute = 60_000;
        let chart = hourly_chart(0, 4);
        let provider = finer_candles(900.0, 0, 4 * hour + 30 * minute);
        let plots = loaded(
            "plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islastconfirmedhistory ? 1.0 : 0.0), 1.0))\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.islast ? 1.0 : 0.0), 1.0))\n\
             plot(array.indexof(request.security_lower_tf(syminfo.tickerid, \"15\", barstate.isrealtime ? 1.0 : 0.0), 1.0))",
            provider,
            &chart,
            3_600.0,
            Some((bar(4 * hour, 1.0), 4 * hour + 40 * minute)),
        );
        let flagged = |plot: usize, at: usize| plots[plot][at];
        for plot in 0..3 {
            assert_eq!(
                flagged(plot, 3),
                Some(-1.0),
                "the last history bar, plot {plot}"
            );
        }
        assert_eq!(
            flagged(0, 4),
            Some(1.0),
            "last confirmed history: the 4:15 candle"
        );
        assert_eq!(flagged(1, 4), Some(2.0), "last: the 4:30 candle");
        assert_eq!(
            flagged(2, 4),
            Some(2.0),
            "realtime: the 4:30 candle forming at the load"
        );
    }

    #[test]
    fn a_finer_request_on_a_live_bar_reads_the_first_intrabar_with_lookahead_on_and_the_latest_without()
     {
        // TradingView, probe S3 (BTCUSDT 5m, a "1" request, 2026-11-24): on the live bar the request
        // with lookahead_on returns the chart bar's FIRST 1m candle at every tick, both for a bar
        // the script was loaded inside and for one that opened while it ran; without lookahead it
        // follows the latest candle. (The Pine docs say a realtime bar returns the latest intrabar
        // whatever the setting; the measurement does not.)
        let hour = 3_600_000;
        let minute = 60_000;
        let source = |lookahead: &str| {
            format!("plot(request.security(syminfo.tickerid, \"15\", close{lookahead}))")
        };
        let read = |lookahead: &str| {
            loaded(
                &source(lookahead),
                finer_candles(900.0, 0, 4 * hour + 30 * minute),
                &hourly_chart(0, 4),
                3_600.0,
                Some((bar(4 * hour, 1.0), 4 * hour + 40 * minute)),
            )
        };
        // The candles' close is their open time: the live bar holds the 4:00, 4:15 and 4:30 ones.
        let latest = read("");
        assert_eq!(latest[0][4], Some((4 * hour + 30 * minute) as f64));
        let first = read(", lookahead = barmerge.lookahead_on");
        assert_eq!(first[0][4], Some((4 * hour) as f64));
    }

    #[test]
    fn timeframe_change_in_a_request_cuts_periods_in_the_requested_markets_hours() {
        // TradingView, probe Q1: a request for AAPL counts the same from a crypto chart as from an
        // AAPL one. Two sessions of AAPL 30-minute bars, whose four-hour periods open at 09:30 and
        // 13:30 New York: three changes after the first run.
        struct Stock(Vec<Kline>);
        impl SecurityDataProvider for Stock {
            fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(self.0.clone())
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        const HALF_HOUR: i64 = 1_800_000;
        let open = time::calendar::make(2026, 11, 9, 14, 30, 0, 0).unwrap();
        let stock: Vec<Kline> = [0, 86_400_000]
            .into_iter()
            .flat_map(|day| (0..13).map(move |index| open + day + index * HALF_HOUR))
            .map(|open_time| bar(open_time, 1.0))
            .collect();
        // A crypto chart of the same two days, every half hour of them.
        let chart: Vec<Kline> = (0..96)
            .map(|index| bar(open + index * HALF_HOUR, 1.0))
            .collect();
        let plots = loaded(
            "plot(request.security(\"NASDAQ:AAPL\", \"30\", ta.cum(timeframe.change(\"240\") ? 1.0 : 0.0)))",
            Stock(stock),
            &chart,
            1_800.0,
            None,
        );
        assert_eq!(plots[0].last(), Some(&Some(3.0)));
    }

    #[test]
    fn a_stocks_day_and_week_are_timed_at_their_sessions() {
        // TradingView dates a US stock's daily and weekly bars at the session open, 09:30 New York,
        // and closes them with their last session; the providers date them at a midnight (#1714).
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
        let candle = |day: i64, days: i64| Kline {
            close_time: dated(day) + days * DAY - 1,
            ..bar(dated(day), 1.0)
        };
        struct Stock(Vec<Kline>, Vec<Kline>);
        impl SecurityDataProvider for Stock {
            fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(if key.interval > 86_400.0 {
                    self.1.clone()
                } else {
                    self.0.clone()
                })
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        let stock = Stock(
            vec![candle(22, 1), candle(23, 1), candle(24, 1)],
            vec![candle(14, 7), candle(21, 7)],
        );
        // A crypto chart's hourly bars, asking for a stock: the times are the stock's.
        let at = |day: i64, hour: i64| dated(day) + hour * HOUR;
        let chart: Vec<Kline> = [at(23, 20), at(24, 15)]
            .into_iter()
            .map(|open| Kline {
                close_time: open + HOUR - 1,
                ..bar(open, 1.0)
            })
            .collect();
        let plots = loaded(
            "[d, dc] = request.security(\"NASDAQ:MSFT\", \"1D\", [time, time_close], lookahead = barmerge.lookahead_on)\n\
             [w, wc] = request.security(\"NASDAQ:MSFT\", \"1W\", [time, time_close], lookahead = barmerge.lookahead_on)\n\
             plot(d)\nplot(dc)\nplot(w)\nplot(wc)",
            stock,
            &chart,
            3_600.0,
            None,
        );
        let both = |a: i64, b: i64| vec![Some(a as f64), Some(b as f64)];
        let open = |day: i64| at(day, 14) + HOUR / 2;
        assert_eq!(plots[0], both(open(23), open(24)));
        // Christmas Eve is a half day: 13:00 New York, and it ends the week.
        assert_eq!(plots[1], both(at(23, 21), at(24, 18)));
        assert_eq!(plots[2], both(open(21), open(21)));
        assert_eq!(plots[3], both(at(24, 18), at(24, 18)));

        // The stock's own daily chart reads the same times for its bars, and for a fill on one.
        let symbol = SymbolInfo {
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            ..SymbolInfo::default()
        };
        let days = [candle(22, 1), candle(23, 1)];
        let plots = loaded_as(
            symbol,
            "plot(time)\nplot(time_close)\nplot(time(\"D\"))\nplot(time(\"W\"))\nplot(time_close(\"W\"))\n\
             plot(request.security(syminfo.tickerid, \"D\", time))\n\
             plot(chart.point.now(close).time)\nplot(hour())\nplot(minute())",
            TestProvider::default(),
            &days,
            86_400.0,
            None,
        );
        assert_eq!(plots[0], both(open(22), open(23)));
        assert_eq!(plots[1], both(at(22, 21), at(23, 21)));
        assert_eq!(plots[2], plots[0]);
        assert_eq!(plots[3], both(open(21), open(21)));
        assert_eq!(plots[4], both(at(24, 18), at(24, 18)));
        assert_eq!(plots[5], plots[0]);
        assert_eq!(plots[6], plots[0]);
        assert_eq!(plots[7], vec![Some(14.0); 2]);
        assert_eq!(plots[8], vec![Some(30.0); 2]);
    }

    /// Hourly crypto candles for any symbol but the stock the chart shows.
    struct Crypto(Vec<Kline>);
    impl SecurityDataProvider for Crypto {
        fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
            Some(self.0.clone())
        }
        fn grid(&self, _symbol: &str) -> Grid {
            Grid::Utc
        }
    }

    #[test]
    fn a_stocks_daily_bar_takes_the_intrabars_of_its_session_only() {
        // TradingView, `NASDAQ:AAPL` 1D reading `BINANCE:BTCUSDT` 60 (2026-12-24): seven
        // intrabars, 14:00 to 20:00 UTC, none from before the open.
        const HOUR: i64 = 3_600_000;
        let day = time::calendar::make(2026, 12, 22, 0, 0, 0, 0).unwrap();
        let hours = (0..24)
            .map(|hour| Kline {
                close_time: day + (hour + 1) * HOUR - 1,
                ..bar(day + hour * HOUR, 1.0)
            })
            .collect();
        let symbol = SymbolInfo {
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            ..SymbolInfo::default()
        };
        let chart = [Kline {
            close_time: day + 24 * HOUR - 1,
            ..bar(day, 1.0)
        }];
        let plots = loaded_as(
            symbol,
            "t = request.security_lower_tf(\"BINANCE:BTCUSDT\", \"60\", time)\n\
             plot(array.size(t))\nplot(array.first(t))",
            Crypto(hours),
            &chart,
            86_400.0,
            None,
        );
        assert_eq!(plots[0], vec![Some(7.0)]);
        assert_eq!(plots[1], vec![Some((day + 14 * HOUR) as f64)]);
    }

    #[test]
    fn an_intraday_bar_reads_a_stocks_day_once_its_session_has_opened() {
        // TradingView, `BINANCE:BTCUSDT` reading `NASDAQ:MSFT` with lookahead_on (2026-12-24): on a
        // 1h chart the 14:00 UTC bar reads the day before and the 15:00 bar the day; a daily bar
        // reads by date.
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        struct Stock(Vec<Kline>);
        impl SecurityDataProvider for Stock {
            fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(self.0.clone())
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
        let stock = || {
            Stock(
                [18, 21]
                    .map(|day| Kline {
                        close_time: dated(day) + DAY - 1,
                        ..bar(dated(day), day as f64)
                    })
                    .to_vec(),
            )
        };
        let read = |options: &str, chart: &[i64], seconds: f64| {
            let chart: Vec<Kline> = chart
                .iter()
                .map(|&open| Kline {
                    close_time: open + (seconds as i64) * 1_000 - 1,
                    ..bar(open, 1.0)
                })
                .collect();
            loaded(
                &format!(
                    "plot(request.security(\"NASDAQ:MSFT\", \"1D\", close, \
                     lookahead = barmerge.lookahead_on{options}))"
                ),
                stock(),
                &chart,
                seconds,
                None,
            )
            .remove(0)
        };
        let hours = [dated(21), dated(21) + 14 * HOUR, dated(21) + 15 * HOUR];
        assert_eq!(
            read("", &hours, 3_600.0),
            [Some(18.0), Some(18.0), Some(21.0)]
        );
        assert_eq!(
            read("", &[dated(20), dated(21)], 86_400.0),
            [Some(18.0), Some(21.0)]
        );
        // With only the newest candle counted there is nothing to read before its session, and
        // `gaps_on` gives it on the first bar after the open.
        for gaps in ["", ", gaps = barmerge.gaps_on"] {
            let counted = read(&format!(", calc_bars_count = 1{gaps}"), &hours, 3_600.0);
            assert_eq!(counted, [None, None, Some(21.0)], "{gaps}");
        }
    }

    #[test]
    fn a_live_bar_the_session_opens_inside_reads_the_new_day_without_lookahead() {
        // TradingView, BTC 1h reading MSFT's day, the 14:00 UTC bar forming at 14:30 (2026-12-24):
        // without lookahead it turns to the new day, with it the bar keeps the day before.
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        struct Stock(Vec<Kline>);
        impl SecurityDataProvider for Stock {
            fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(self.0.clone())
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
        let read = |options: &str, minute: i64| {
            let stock = Stock(
                [23, 24]
                    .map(|day| Kline {
                        close_time: dated(day) + DAY - 1,
                        ..bar(dated(day), day as f64)
                    })
                    .to_vec(),
            );
            let hour = |hour: i64| Kline {
                close_time: dated(24) + (hour + 1) * HOUR - 1,
                ..bar(dated(24) + hour * HOUR, 1.0)
            };
            let plots = loaded(
                &format!("plot(request.security(\"NASDAQ:MSFT\", \"1D\", close{options}))"),
                stock,
                &[hour(13)],
                3_600.0,
                Some((hour(14), dated(24) + 14 * HOUR + minute * 60_000)),
            );
            plots[0].last().copied().flatten()
        };
        let ahead = ", lookahead = barmerge.lookahead_on";
        assert_eq!(read("", 10), Some(23.0));
        assert_eq!(read("", 40), Some(24.0));
        // With gaps, the day is not over: nothing yet.
        assert_eq!(read(", gaps = barmerge.gaps_on", 40), None);
        assert_eq!(read(", calc_bars_count = 1", 10), None);
        assert_eq!(read(", calc_bars_count = 1", 40), Some(24.0));
        assert_eq!(read(ahead, 40), Some(23.0));
    }

    #[test]
    fn a_fill_is_dated_at_its_bars_time_whatever_the_candles_length() {
        // A price-based chart's live bar has no close yet: it is not a day for all that.
        const HOUR: i64 = 3_600_000;
        let open = time::calendar::make(2026, 12, 22, 17, 0, 0, 0).unwrap();
        let chart = [open, open + HOUR].map(|open| Kline {
            close_time: i64::MAX,
            ..bar(open, 1.0)
        });
        let plots = strategy_plots(
            "if bar_index == 0\n    strategy.entry(\"L\", strategy.long)\n\
             plot(strategy.opentrades.entry_time(0))",
            &chart,
        );
        assert_eq!(plots[0][1], Some((open + HOUR) as f64));
    }

    #[test]
    fn the_charts_times_inside_a_stocks_request_stay_the_charts() {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        let day = time::calendar::make(2026, 12, 22, 0, 0, 0, 0).unwrap();
        let chart = [13, 14].map(|hour| Kline {
            close_time: day + (hour + 1) * HOUR - 1,
            ..bar(day + hour * HOUR, 1.0)
        });
        struct Stock(Kline);
        impl SecurityDataProvider for Stock {
            fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(vec![self.0.clone()])
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        let daily = Kline {
            close_time: day - 1,
            ..bar(day - DAY, 1.0)
        };
        let plots = loaded(
            "[l, f, r] = request.security(\"NASDAQ:MSFT\", \"1D\", [chart.left_visible_bar_time, \
             last_bar_time, chart.right_visible_bar_time], lookahead = barmerge.lookahead_on)\n\
             plot(l)\nplot(f)\nplot(r)",
            Stock(daily),
            &chart,
            3_600.0,
            None,
        );
        let last = |plot: &Vec<Option<f64>>| plot[1];
        assert_eq!(last(&plots[0]), Some((day + 13 * HOUR) as f64));
        assert_eq!(last(&plots[1]), Some((day + 14 * HOUR) as f64));
        assert_eq!(last(&plots[2]), Some((day + 14 * HOUR) as f64));
    }

    #[test]
    fn a_daily_bar_reads_a_stocks_week_dated_at_new_york_midnight() {
        // Alpaca dates its candles at New York's midnight, five hours after a UTC day begins.
        const DAY: i64 = 86_400_000;
        struct Stock(Vec<Kline>);
        impl SecurityDataProvider for Stock {
            fn candles(&self, _key: &SecurityKey) -> Option<Vec<Kline>> {
                Some(self.0.clone())
            }
            fn grid(&self, _symbol: &str) -> Grid {
                Grid::UsEquities
            }
        }
        let dated = |day: i64| time::calendar::make(2026, 12, day, 0, 0, 0, 0).unwrap();
        let weeks = [14, 21]
            .map(|day| bar(dated(day) + 5 * 3_600_000, day as f64))
            .to_vec();
        let chart = [20, 21].map(|day| Kline {
            close_time: dated(day) + DAY - 1,
            ..bar(dated(day), 1.0)
        });
        let plots = loaded(
            "plot(request.security(\"NASDAQ:MSFT\", \"1W\", close, lookahead = barmerge.lookahead_on))",
            Stock(weeks),
            &chart,
            86_400.0,
            None,
        );
        assert_eq!(plots[0], [Some(14.0), Some(21.0)]);
    }

    #[test]
    fn a_stocks_last_closed_week_is_the_requests_last_confirmed_history_candle() {
        // A stock's week stops trading at Friday's close, inside its calendar week: the candle after
        // it is next week's, not the rest of this one (TradingView, probe R3 on AAPL 1D, 2026-11-26:
        // the earlier completed week reads islastconfirmedhistory on each of its chart bars).
        const DAY_MS: i64 = 86_400_000;
        // Daily bars of Mon 9 to Fri 13 Nov 2026 and Mon 16 to Wed 18 Nov.
        let monday = time::calendar::make(2026, 11, 9, 0, 0, 0, 0).unwrap();
        let chart: Vec<Kline> = [0, 1, 2, 3, 4, 7, 8, 9]
            .into_iter()
            .map(|day| bar(monday + day * DAY_MS, 1.0))
            .collect();
        let stock = SymbolInfo {
            kind: "stock".to_owned(),
            grid: Grid::UsEquities,
            ..SymbolInfo::default()
        };
        let flags = |bars: usize| -> Vec<f64> {
            loaded_as(
                stock.clone(),
                "plot(request.security(syminfo.tickerid, \"W\", barstate.islastconfirmedhistory ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
                TestProvider::default(),
                &chart[..bars],
                86_400.0,
                None,
            )[0]
            .iter()
            .map(|value| value.unwrap())
            .collect()
        };
        assert_eq!(flags(8), [1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        // A history that ends on a Friday's close has that week last.
        assert_eq!(flags(5), [1.0; 5]);
    }

    #[test]
    fn a_years_short_last_period_closes_where_the_next_years_first_opens() {
        // TradingView, BTCUSDT 1D (probe R13, 2026-11-26): the three-week period that opens on
        // 29 December 2025 reads time_close 5 January, and the next one 26 January.
        const DAY_MS: i64 = 86_400_000;
        let first = time::calendar::make(2025, 12, 22, 0, 0, 0, 0).unwrap();
        // Daily bars from 22 December to 11 January, each closing at its day of the run.
        let chart: Vec<Kline> = (0..21)
            .map(|day| bar(first + day * DAY_MS, day as f64))
            .collect();
        let plots = loaded(
            "plot(request.security(syminfo.tickerid, \"3W\", close))\n\
             plot(request.security(syminfo.tickerid, \"3W\", time_close, lookahead = barmerge.lookahead_on))",
            TestProvider::default(),
            &chart,
            86_400.0,
            None,
        );
        // The short period (29 December to 4 January) is read from the bar that closes it.
        assert_eq!(
            plots[0][12],
            Some(6.0),
            "3 January still reads the period before"
        );
        assert_eq!(plots[0][13], Some(13.0), "4 January closes the short one");
        let close =
            |month, date| time::calendar::make(2026, month, date, 0, 0, 0, 0).unwrap() as f64;
        assert_eq!(plots[1][9], Some(close(1, 5)), "31 December");
        assert_eq!(plots[1][16], Some(close(1, 26)), "7 January");
    }

    #[test]
    fn the_last_candle_of_a_request_is_the_last_on_every_chart_bar_that_reads_it() {
        // TradingView, probes A, R3 and R4: a "D" request with lookahead_on reads the day still
        // forming with islast true on every chart bar of that day, not on the chart's last bar only.
        let chart = hourly_chart(0, 6);
        let plots = loaded(
            "plot(request.security(syminfo.tickerid, \"240\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))",
            TestProvider::default(),
            &chart,
            3_600.0,
            None,
        );
        let flags: Vec<f64> = plots[0].iter().map(|value| value.unwrap()).collect();
        assert_eq!(flags, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn timeframe_change_in_a_request_compares_with_the_request_sites_previous_bar() {
        // TradingView (probe R2, M1 and M2): the call keeps the bar it last ran on inside the
        // request too. It runs every third hour, so each run is compared with the one before:
        // 4-hour buckets open at hours 6, 9, 12, 18, 21 (day one) and 24, 30, 33, 36, 42, 45.
        let chart: Vec<Kline> = (0..48).map(|hour| bar(hour * 3_600_000, 1.0)).collect();
        let output = run(
            "//@version=6\nindicator(\"T\")\n\
             plot(ta.cum(request.security(syminfo.tickerid, \"60\", \
             hour % 3 == 0 ? (timeframe.change(\"240\") ? 1.0 : 0.0) : 0.0)))",
            TestProvider::default(),
            &chart,
        );
        assert_eq!(output.plots[0].values.last(), Some(&Some(11.0)));
    }
}
