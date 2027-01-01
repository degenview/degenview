//! Running a request's expression on one candle of the requested series.

use std::collections::HashSet;
use std::sync::Arc;

use crate::logs::LogRequest;
use crate::runtime::fast_hash::FastMap;
use crate::runtime::security_slice;
use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{LoggedBar, SecuritySite};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;
use degenview_market_core::Kline;

use super::arguments::SecurityRequest;
use super::chart_bar::ChartBar;
use super::fold::fold_all;
use super::series::{Requested, RunningSeries, SeriesFrame};
use super::state::Requests;

/// How an expression is evaluated on a candle.
pub(super) struct Evaluation {
    /// The chart bar it is for.
    chart: ChartBar,
    /// Whether the candle is complete: the site keeps what the expression did and its histories take
    /// the candle in. Otherwise the state is rewound, as after a realtime tick.
    commit: bool,
    /// The chart's variables as the expression reads them, where that is not as they now stand.
    variables: Option<FastMap<String, RuntimeValue>>,
}

impl Evaluation {
    /// On a candle that is complete.
    pub(super) fn complete(chart: ChartBar) -> Self {
        Self::new(chart, true)
    }

    /// On a candle as far as it has come, or one read ahead: nothing of it stays.
    pub(super) fn passing(chart: ChartBar) -> Self {
        Self::new(chart, false)
    }

    pub(super) fn new(chart: ChartBar, commit: bool) -> Self {
        Self {
            chart,
            commit,
            variables: None,
        }
    }

    /// For a bar the call was not reached on: with the chart's variables of that bar.
    pub(super) fn with_variables(self, variables: Option<FastMap<String, RuntimeValue>>) -> Self {
        Self { variables, ..self }
    }
}

impl Session {
    /// Runs the expression on `candle` in the site's own state.
    pub(super) fn evaluate_candle(
        &mut self,
        site: &mut SecuritySite,
        candle: &Kline,
        request: &SecurityRequest<'_>,
        evaluation: Evaluation,
    ) -> Result<SiteValue, Diagnostic> {
        let Evaluation {
            chart,
            commit,
            variables,
        } = evaluation;
        // The chart's variables stay readable from the expression, without a copy of the table. A
        // replayed candle reads their values as of its bar instead, which are a copy.
        let replayed = variables.is_some();
        let variables = variables.unwrap_or_else(|| std::mem::take(&mut self.working.variables));
        let mut frame = self.site_frame(site, request, variables);
        if !commit {
            frame.working.checkpoint();
        }
        // On history a throw-away evaluation is the look ahead at a candle that is committed later:
        // one execution to TradingView, so the commit makes the same `math.random` draws. A live
        // tick's stay drawn.
        let drawn =
            (!commit && !chart.realtime).then(|| (self.unseeded, frame.working.random.clone()));

        self.exchange_series(&mut frame);
        let value = self.run_on_candle(candle, request, chart, commit);
        self.exchange_series(&mut frame);

        let SeriesFrame {
            mut working,
            series,
            ..
        } = frame;
        if !commit {
            working.rewind();
        }
        if let Some((unseeded, random)) = drawn {
            self.unseeded = unseeded;
            working.random = random;
        }
        *site.state = working;
        if commit {
            // Not inside an outer throw-away evaluation: `collect` leaves a checkpointed state be.
            self.reclaim.collect(&mut site.state);
        }
        site.bars = series.bars;
        if commit && value.is_ok() {
            site.bars.push(LoggedBar {
                bar: candle.clone(),
                seconds: request.series.interval,
            });
        }
        if !replayed {
            self.working.variables = series
                .requested
                .map(|series| series.globals)
                .unwrap_or_default();
        }
        value
    }

    /// The series `site` evaluates `request` on, for the session to enter. The site's state is moved
    /// into it and back out, as copying it for every call would make a run quadratic in its length.
    fn site_frame(
        &self,
        site: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        variables: FastMap<String, RuntimeValue>,
    ) -> SeriesFrame {
        if self.requests.plan.keeps_known && site.known.is_none() {
            site.known = self.known_series(request);
        }
        SeriesFrame {
            working: std::mem::take(&mut *site.state),
            // `varip` values are the chart's: the request keeps its own (empty: a `varip` there
            // acts like `var`, which the declaration reads from the site's variables).
            intrabar: FastMap::default(),
            series: RunningSeries {
                bar_seconds: request.series.interval,
                // The series the expression runs on is this site's own candles, which a request
                // inside it replays.
                bars: std::mem::take(&mut site.bars),
                known: site.known.clone(),
                requested: Some(Requested {
                    depth: self.series.depth() + 1,
                    grid: request.series.grid,
                    chart_bar_seconds: self.series.chart_bar_seconds(),
                    globals: variables,
                }),
            },
        }
    }

    /// Runs the bar `candle` of the requested series, which the session has entered: the script
    /// variables the expression reads, the expression, and on a `commit` its histories.
    fn run_on_candle(
        &mut self,
        candle: &Kline,
        request: &SecurityRequest<'_>,
        chart: ChartBar,
        commit: bool,
    ) -> Result<SiteValue, Diagnostic> {
        self.working.instructions = 0;
        self.working.bar_index += 1;
        let chart_claims = self.slice_claims.enter_bar(self.working.next_reference);
        // A live tick of the chart is a tick of this series too: what the last one of the same
        // candle left goes back, as on the chart (`Session::capture_intrabar_objects`).
        if chart.realtime {
            let again = commit && !chart.confirmed;
            let Requests { carried, path, .. } = &mut self.requests;
            if let Some(kept) = carried.take(path, candle.open_time, again) {
                self.put_back(kept);
            }
        }
        let is_first = self.working.bar_index == 0;
        let flags = chart.flags_of(candle, &request.series, commit, is_first);
        let mut context = RuntimeContext::new(candle.clone(), flags);
        let times = self.bar_times(candle.open_time);
        context.time = times.opens_ms;

        let logged = LogRequest {
            symbol: if request.series.symbol.is_empty() {
                self.symbol.ticker_id.clone()
            } else {
                request.series.symbol.clone()
            },
            interval_seconds: request.series.interval,
        };
        let debugging = self.debug_is_attached();
        if debugging {
            self.debug_enter_security(&logged.symbol, logged.interval_seconds);
        }
        self.logs.enter_request(logged, times, commit);
        let evaluated = self.run_expression(request, &mut context);
        self.logs.leave_request();
        if debugging {
            self.debug_leave();
        }

        // A returned collection or object lives in the site's state; the value keeps a copy of its own.
        let value = evaluated.map(|evaluated| SiteValue::capture(evaluated, &self.working));
        if commit && value.is_ok() {
            // Inside the request's frame: the builtins are read for the requested series' bar.
            let builtins = self.read_history_builtins(&mut context);
            self.commit_histories(candle.clone(), context.time, builtins);
        }
        self.slice_claims.leave_bar(chart_claims);
        if !commit && chart.realtime && value.is_ok() {
            let end = request.series.bucket_end(candle.open_time);
            // A request keeps its own `varip` values nowhere, so only the detached copies.
            let kept = self.detached_copies_written(&HashSet::new());
            let Requests { carried, path, .. } = &mut self.requests;
            carried.keep(path, candle.open_time, end, kept);
        }
        value
    }

    /// The expression's value on the bar of `context`. The script variables it reads are computed on
    /// this series first, not read off the chart.
    fn run_expression(
        &mut self,
        request: &SecurityRequest<'_>,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        let slice = self
            .requests
            .plan
            .slices
            .get(
                security_slice::key(request.expression),
                &self.requests.call_path,
            )
            .cloned();
        if let Some(slice) = slice {
            self.run_slice(&slice, context)?;
        }
        context.scope = request.scope.clone();
        self.eval(request.expression, context)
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

    /// Every candle of the series `request` runs its expression on, for a request nested in the
    /// expression to read ahead in: another symbol's candles as the provider gave them, or the
    /// running series' known candles folded into the requested timeframe. None when the running
    /// series is not known ahead, or the request is for a finer timeframe, whose intrabars are not
    /// the candles of a series.
    fn known_series(&self, request: &SecurityRequest<'_>) -> Option<Arc<Vec<Kline>>> {
        // Before the provider's candles: a finer request of another symbol holds some too.
        if request.series.interval < self.series.bar_seconds {
            return None;
        }
        if let Some(provided) = &request.provided {
            return Some(provided.candles.clone());
        }
        Some(Arc::new(fold_all(
            request.series.grid,
            self.series.known.as_ref()?,
            request.series.interval,
        )))
    }
}
