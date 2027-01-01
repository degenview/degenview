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
use crate::time;
use degenview_market_core::Kline;

use super::arguments::SecurityRequest;
use super::chart_bar::ChartBar;
use super::fold::fold_all;
use super::series::{Requested, RunningSeries, SeriesFrame};
use super::state::Requests;

impl Session {
    /// Runs the expression on `candle` in the site's own state, for `chart_bar`. A commit keeps
    /// what it did and appends the candle to its histories; otherwise the state is rewound, so the
    /// evaluation is thrown away like a realtime tick.
    pub(super) fn evaluate_higher_timeframe(
        &mut self,
        site: &mut SecuritySite,
        candle: &Kline,
        request: &SecurityRequest,
        chart_bar: ChartBar,
        commit: bool,
        as_of: Option<FastMap<String, RuntimeValue>>,
    ) -> Result<SiteValue, Diagnostic> {
        if self.requests.plan.keeps_known && site.known.is_none() {
            site.known = self.known_series(request);
        }
        let known = site.known.clone();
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
        let replayed = as_of.is_some();
        let globals = as_of.unwrap_or_else(|| std::mem::take(&mut self.working.variables));
        let requested = Requested {
            depth: self.series.depth() + 1,
            grid: request.grid,
            chart_bar_seconds: self.series.chart_bar_seconds(),
            globals,
        };
        // Holds what is set aside: the request's series until it is entered, the outer one while
        // it runs, and the request's again after.
        let mut frame = SeriesFrame {
            working: site_state,
            // `varip` values are the chart's: the request keeps its own (empty: a `varip` there
            // acts like `var`, which the declaration reads from the site's variables).
            intrabar: FastMap::default(),
            series: RunningSeries {
                bar_seconds: request.interval,
                // The series the expression runs on is this site's own candles, which a request
                // inside it replays.
                bars: std::mem::take(&mut site.bars),
                known,
                requested: Some(requested),
            },
        };
        self.exchange_series(&mut frame);
        self.working.instructions = 0;
        self.working.bar_index += 1;
        let chart_claims = self.slice_claims.enter_bar(self.working.next_reference);
        // A live tick of the chart is a tick of this series too: what the last one of the same
        // candle left goes back, as on the chart (`Session::capture_intrabar_objects`).
        if chart_bar.realtime {
            let again = commit && !chart_bar.confirmed;
            let Requests { carried, path, .. } = &mut self.requests;
            if let Some(kept) = carried.take(path, candle.open_time, again) {
                self.put_back(kept);
            }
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
            .requests
            .plan
            .slices
            .get(
                security_slice::key(&request.expression),
                &self.requests.call_path,
            )
            .cloned();
        let requester = request.scope.clone();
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
            // A request keeps its own `varip` values nowhere, so only the detached copies.
            let kept = self.detached_copies_written(&HashSet::new());
            let Requests { carried, path, .. } = &mut self.requests;
            carried.keep(path, candle.open_time, end, kept);
        }
        self.exchange_series(&mut frame);
        if !commit {
            frame.working.rewind();
        }
        if let Some((unseeded, random)) = drawn {
            self.unseeded = unseeded;
            frame.working.random = random;
        }
        *site.state = frame.working;
        if commit {
            // Not inside an outer throw-away evaluation: `collect` leaves a checkpointed state be.
            self.reclaim.collect(&mut site.state);
        }
        site.bars = frame.series.bars;
        if commit && value.is_ok() {
            site.bars.push(LoggedBar {
                bar: candle.clone(),
                seconds: request.interval,
            });
        }
        if !replayed {
            self.working.variables = frame
                .series
                .requested
                .map(|series| series.globals)
                .unwrap_or_default();
        }
        value
    }

    /// Runs a request's slice, each part in the scope it is written in.
    pub(super) fn run_slice(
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
    pub(super) fn known_series(&self, request: &SecurityRequest) -> Option<Arc<Vec<Kline>>> {
        if let Some(candles) = &request.foreign {
            return Some(candles.clone());
        }
        if request.interval < self.series.bar_seconds {
            return None;
        }
        Some(Arc::new(fold_all(
            request.grid,
            self.series.known.as_ref()?,
            request.interval,
        )))
    }
}
