//! Candles finer than the chart's: `request.security_lower_tf`, and `request.security` below the
//! chart's timeframe.

use std::sync::Arc;

use crate::builtins::array;
use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{LoggedBar, SecuritySite};
use crate::runtime::support::{SecurityKey, SeriesDepth};
use crate::runtime::types::{BarFlags, RuntimeContext};
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::ast::{Argument, Expression, Statement};
use crate::syntax::token::{Diagnostic, DiagnosticCategory, SourceRange};
use crate::time;
use degenview_market_core::Kline;

use super::arguments::{SecurityRequest, calc_bars_count};
use super::chart_bar::ChartBar;
use super::source::AskedOn;

impl Session {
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
                && !self.requests.source.is_connected()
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
        let usable = seconds.is_some_and(|seconds| seconds <= self.series.bar_seconds);
        if !usable
            && self.series.bar_seconds > 0.0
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
            && seconds < self.series.bar_seconds
            && let Some(candles) = self.lower_timeframe_candles(
                values.get("symbol"),
                seconds,
                recent_bars,
                &context.flags,
            )
        {
            let (grid, data_delay_ms) = match values.get("symbol") {
                Some(RuntimeValue::String(text)) => (
                    self.requests.source.grid(&self.symbol, text),
                    self.requests.source.delay_ms(&self.symbol, text),
                ),
                _ => (self.symbol.grid, self.symbol.data_delay_ms),
            };
            let request = SecurityRequest {
                symbol,
                interval: seconds,
                expression,
                scope: context.scope.clone(),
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
            && seconds == self.series.bar_seconds
        {
            intrabars = Some(self.serve_security(
                &SecurityRequest {
                    symbol,
                    interval: seconds,
                    expression: expression.clone(),
                    scope: context.scope.clone(),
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

    /// `request.security` to a timeframe finer than the chart's: the expression runs on the chart
    /// bar's intrabars and the value of the last one stands for the bar, or of the first with
    /// `lookahead_on`, as in Pine (TradingView probe S1: an AAPL 1D chart reads a `"60"` request's
    /// 15:30 candle, and its 9:30 one with `lookahead_on`).
    pub(super) fn serve_finer_security(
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
    pub(super) fn serve_finer_series(
        &mut self,
        request: &SecurityRequest,
        candles: &[Kline],
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let intrabars = self.serve_intrabars(candles, request, site, context)?;
        Ok(self.pick_intrabar(intrabars, request.lookahead_on))
    }

    /// The first or the last element of the array (or of each array of a tuple) `serve_intrabars`
    /// returned.
    pub(super) fn pick_intrabar(&self, intrabars: RuntimeValue, first: bool) -> RuntimeValue {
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

    /// The provider's intrabar candles of the chart's own symbol at `seconds` (`realtime`: the
    /// request is on a realtime bar, see [`Session::series`]).
    pub(super) fn lower_timeframe_candles(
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
        self.provider_candles(key, AskedOn::bar(flags))
            .filter(|candles| !candles.is_empty())
    }

    /// The expression on every intrabar that opens inside the chart bar. `calc_bars_count`
    /// (`recent_bars`, in intrabars) limits it to the newest intrabars that open before the chart's
    /// last bar ends, the one still forming included; a chart bar with none of them gets no
    /// intrabars, and the expression never runs on the older ones.
    pub(super) fn serve_intrabars(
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

    pub(super) fn evaluate_intrabars(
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
            scope: request.scope.clone(),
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
        let counted = (!self.series.is_requested())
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
                self.evaluate_higher_timeframe(state, &candles[index], &each, chart, closed, None)?;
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

    /// The intrabars of the bars the call was not reached on, taken into the site's history as
    /// `replay_skipped_bars` does for a higher timeframe: TradingView evaluates the expression on
    /// every one. `counted` is the first candle `calc_bars_count` leaves.
    pub(super) fn replay_skipped_intrabars(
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
            let LoggedBar { bar, seconds } = self.series.bars[index].clone();
            let opens = self.bar_opens(bar.open_time);
            let low = candles.partition_point(|candle| ends(candle) <= opens);
            let window_end = self.bar_end(&bar);
            let chart = ChartBar::replayed(self.symbol.grid, &bar, seconds, self.history_end())
                .reading(candles, interval, grid, series_end);
            let skipped_after = self.series.bars.len() - 1 - index;
            for candle in candles
                .iter()
                .skip(low.max(counted))
                .take_while(|candle| ends(candle) <= window_end)
            {
                let globals = Some(self.variables_as_of(skipped_after));
                self.evaluate_higher_timeframe(state, candle, each, chart, true, globals)?;
            }
        }
        Ok(())
    }

    /// How many values `expression` yields when it is a tuple: a literal `[a, b]`, or a call of a
    /// script function whose last statement is one. None for a single value or when unknown.
    pub(super) fn tuple_arity(
        &self,
        expression: &Expression,
        context: &RuntimeContext,
    ) -> Option<usize> {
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

    /// A fresh array holding `items`.
    pub(super) fn make_array(&mut self, items: Vec<RuntimeValue>) -> RuntimeValue {
        array::new_array(&mut self.working, items)
    }
}

/// A tuple of `columns` empty arrays (or one empty array) for the expression shape when a timeframe
/// cannot be served.
pub(super) fn empty_shaped(columns: Option<usize>, session: &mut Session) -> RuntimeValue {
    match columns {
        Some(columns) => RuntimeValue::Tuple(
            (0..columns)
                .map(|_| array::new_array(&mut session.working, Vec::new()))
                .collect(),
        ),
        None => array::new_array(&mut session.working, Vec::new()),
    }
}
