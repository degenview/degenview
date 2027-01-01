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
use crate::syntax::token::{Diagnostic, SourceRange};
use crate::time;
use degenview_market_core::Kline;

use super::arguments::{SecurityRequest, SeriesAsked};
use super::chart_bar::ChartBar;
use super::errors::refusal;
use super::evaluate::Evaluation;
use super::sites::Answer;
use super::source::AskedOn;
use super::state::RequestOptions;

impl Session {
    /// `request.security_lower_tf(symbol, timeframe, expression, ...)`.
    pub(crate) fn security_lower_tf_call(
        &mut self,
        arguments: &[Argument],
        site: usize,
        range: SourceRange,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        const NAME: &str = "request.security_lower_tf";
        const PARAMETERS: [&str; 7] = [
            "symbol",
            "timeframe",
            "expression",
            "ignore_invalid_symbol",
            "currency",
            "ignore_invalid_timeframe",
            "calc_bars_count",
        ];
        self.check_nesting(NAME, range)?;
        let (passed, expression) =
            self.request_arguments(NAME, arguments, &PARAMETERS, context, range)?;
        // Every intrabar is given as it is: there are no gaps to leave and nothing ahead to read.
        let options = RequestOptions {
            gaps_on: false,
            lookahead_on: false,
            ..self.hold_options(NAME, site, &passed, context, range)?
        };
        let named = passed.text("symbol");
        if let Some(name) = named
            && !(name.is_empty() || name == self.symbol.ticker_id)
            && !self.requests.source.is_connected()
            && !passed.is_true("ignore_invalid_symbol")
        {
            return Err(self.unserved_symbol(name, range));
        }
        let symbol = named
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.symbol.ticker_id)
            .to_owned();
        let interval = passed
            .text("timeframe")
            .and_then(time::seconds_of_timeframe);
        let chart_interval = self.series.bar_seconds;
        if interval.is_none_or(|interval| interval > chart_interval)
            && chart_interval > 0.0
            && !passed.is_true("ignore_invalid_timeframe")
        {
            return Err(refusal(
                "PINE4021",
                "request.security_lower_tf needs a timeframe no longer than the chart's.",
                range,
            ));
        }
        let scope = context.scope.clone();
        let requesting = |interval, grid, data_delay_ms| SecurityRequest {
            series: SeriesAsked {
                symbol: symbol.clone(),
                interval,
                grid,
                data_delay_ms,
            },
            expression,
            scope,
            options,
            provided: None,
        };
        if let Some(interval) = interval
            && interval < chart_interval
            && let Some(candles) =
                self.finer_candles(&symbol, interval, options.recent_bars, &context.flags)
        {
            let source = &self.requests.source;
            let (grid, delay_ms) = match named {
                Some(name) => (
                    source.grid(&self.symbol, name),
                    source.delay_ms(&self.symbol, name),
                ),
                None => (self.symbol.grid, self.symbol.data_delay_ms),
            };
            let request = requesting(interval, grid, delay_ms);
            return self.serve_intrabars(&request, &candles, site, context);
        }
        let columns = self.tuple_arity(expression, context);
        // The chart's own timeframe: its bars are the candles the count is of.
        if self.outside_calc_window(options.recent_bars) || interval != Some(chart_interval) {
            return Ok(self.arrays(columns, Vec::new()));
        }
        // The chart's own timeframe: each chart bar is its own single intrabar.
        let request = requesting(chart_interval, self.symbol.grid, self.symbol.data_delay_ms);
        let value = self.serve_folded(&request, site, context)?;
        Ok(match &value {
            RuntimeValue::Tuple(parts) => self.arrays(Some(parts.len()), vec![value]),
            // A tuple that has no value yet has no intrabar.
            _ if columns.is_some() => self.arrays(columns, Vec::new()),
            _ => self.arrays(None, vec![value]),
        })
    }

    /// `request.security` to a timeframe finer than the chart's, whichever symbol it is of: the
    /// expression runs on the chart bar's intrabars and the value of the last one stands for the bar,
    /// or of the first with `lookahead_on`, as in Pine (TradingView probe S1: an AAPL 1D chart reads
    /// a `"60"` request's 15:30 candle, and its 9:30 one with `lookahead_on`; probe S5: ETHUSDT
    /// `"5"` on a live BTCUSDT 1h bar reads its 13:15 candle, and 13:00 with `lookahead_on`).
    pub(super) fn serve_finer(
        &mut self,
        request: &SecurityRequest<'_>,
        site: usize,
        range: SourceRange,
        context: &RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let candles = match &request.provided {
            Some(provided) => provided.candles.clone(),
            None => {
                let symbol = self.symbol.ticker_id.clone();
                let counted = request.options.recent_bars;
                self.finer_candles(&symbol, request.series.interval, counted, &context.flags)
                    .ok_or_else(|| {
                        refusal(
                            "PINE4021",
                            "request.security to a finer timeframe needs that timeframe's candles for this symbol, and none are available.",
                            range,
                        )
                    })?
            }
        };
        let intrabars = self.serve_intrabars(request, &candles, site, context)?;
        Ok(self.pick_intrabar(intrabars, request.options.lookahead_on))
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

    /// The provider's candles of `symbol` at `interval` seconds, finer than the chart's. None when
    /// it has none.
    fn finer_candles(
        &mut self,
        symbol: &str,
        interval: f64,
        recent_bars: usize,
        flags: &BarFlags,
    ) -> Option<Arc<Vec<Kline>>> {
        let key = SecurityKey {
            symbol: symbol.to_owned(),
            interval,
            depth: SeriesDepth::of(recent_bars),
        };
        // Asked of the provider once per run, not once per chart bar.
        self.provider_candles(key, AskedOn::bar(flags))
            .filter(|candles| !candles.is_empty())
    }

    /// The expression on every intrabar that opens inside the chart bar, as an array.
    /// `calc_bars_count` (in intrabars) limits it to the newest intrabars that open before the
    /// chart's last bar ends, the one still forming included; a chart bar with none of them gets no
    /// intrabars, and the expression never runs on the older ones.
    fn serve_intrabars(
        &mut self,
        request: &SecurityRequest<'_>,
        candles: &[Kline],
        site: usize,
        context: &RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state| {
            session.evaluate_intrabars(request, candles, state, context)
        })
    }

    fn evaluate_intrabars(
        &mut self,
        request: &SecurityRequest<'_>,
        candles: &[Kline],
        state: &mut SecuritySite,
        context: &RuntimeContext,
    ) -> Result<Answer, Diagnostic> {
        let (series, bar) = (&request.series, &context.bar);
        let chart = self.chart_bar(bar, &context.flags).reading(
            candles,
            series,
            self.history_end_for(series.data_delay_ms),
        );
        let counted = (!self.series.is_requested())
            .then(|| self.first_counted(candles, bar, request.options.recent_bars))
            .flatten()
            .unwrap_or(0);
        self.replay_skipped_intrabars(state, request, candles, counted, bar.open_time)?;
        let mut results = Vec::new();
        // Every intrabar is taken in as it comes: gaps and lookahead choose among the results
        // (`serve_finer`), not how one is evaluated.
        for candle in intrabars_of(series, candles, counted, context.time, self.bar_end(bar)) {
            // A candle still forming (the live chart bar's newest intrabar) is a tick: it does not
            // move the site's state on and it is not confirmed (TradingView probe S4: `9`, not `43`).
            // Once the chart bar is confirmed every candle of it is final, the ones that closed
            // since the history was loaded too.
            let closed = context.flags.is_confirmed || chart.has_closed(candle, series);
            let evaluation = Evaluation::new(chart, closed);
            let result = self.evaluate_candle(state, candle, request, evaluation)?;
            results.push(result.hand_out(&mut self.working));
        }
        // One array per column when the expression yields a tuple: a literal `[a, b]`, a function that
        // returns one, or whatever the intrabars turned out to produce.
        let columns =
            self.tuple_arity(request.expression, context)
                .or_else(|| match results.first() {
                    Some(RuntimeValue::Tuple(parts)) => Some(parts.len()),
                    _ => None,
                });
        let handed = self.arrays(columns, results);
        let kept = SiteValue::capture(handed.clone(), &self.working);
        Ok(Answer { handed, kept })
    }

    /// The intrabars of the bars the call was not reached on, taken into the site's history as
    /// `replay_skipped_bars` does for a higher timeframe: TradingView evaluates the expression on
    /// every one. `counted` is the first candle `calc_bars_count` leaves.
    fn replay_skipped_intrabars(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        candles: &[Kline],
        counted: usize,
        before: i64,
    ) -> Result<(), Diagnostic> {
        let series = &request.series;
        let series_end = self.history_end_for(series.data_delay_ms);
        for index in self.skipped_bars(state, before) {
            let LoggedBar { bar, seconds } = self.series.bars[index].clone();
            let (opens, ends) = (self.bar_opens(bar.open_time), self.bar_end(&bar));
            let chart = ChartBar::replayed(self.symbol.grid, &bar, seconds, self.history_end())
                .reading(candles, series, series_end);
            let skipped_after = self.series.bars.len() - 1 - index;
            for candle in intrabars_of(series, candles, counted, opens, ends) {
                let variables = Some(self.variables_as_of(skipped_after));
                let evaluation = Evaluation::complete(chart).with_variables(variables);
                self.evaluate_candle(state, candle, request, evaluation)?;
            }
        }
        Ok(())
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

    /// `results`, one per intrabar, as the array the script gets: for a tuple of `columns` values, a
    /// tuple of one array each, with `na` where a result has no such value.
    fn arrays(&mut self, columns: Option<usize>, results: Vec<RuntimeValue>) -> RuntimeValue {
        let Some(columns) = columns else {
            return array::new_array(&mut self.working, results);
        };
        let column = |index: usize| {
            let values = results.iter().map(|result| match result {
                RuntimeValue::Tuple(parts) => parts.get(index).cloned().unwrap_or(RuntimeValue::Na),
                _ => RuntimeValue::Na,
            });
            array::new_array(&mut self.working, values.collect())
        };
        RuntimeValue::Tuple((0..columns).map(column).collect())
    }
}

/// The candles of `series` that belong to a chart bar running from `opens` to `ends`, from the
/// `counted` one on. A candle belongs to the chart bar its last instant falls in: a stock's daily bar
/// opens with its session, inside the UTC day its 4h candles are cut on, so the candles that merely
/// open inside it are not all its own (TradingView probes R2 and R5).
fn intrabars_of<'a>(
    series: &SeriesAsked,
    candles: &'a [Kline],
    counted: usize,
    opens: i64,
    ends: i64,
) -> impl Iterator<Item = &'a Kline> {
    let first = candles.partition_point(|candle| series.bucket_end(candle.open_time) <= opens);
    candles
        .iter()
        .skip(first.max(counted))
        .take_while(move |candle| series.bucket_end(candle.open_time) <= ends)
}
