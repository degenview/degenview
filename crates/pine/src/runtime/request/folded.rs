//! The chart's own symbol at a longer timeframe, folded from the chart's bars.

use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{LoggedBar, SecuritySite};
use crate::runtime::support::{SecurityKey, SeriesDepth};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;
use degenview_market_core::Kline;

use super::arguments::SecurityRequest;
use super::chart_bar::ChartBar;
use super::evaluate::Evaluation;
use super::fold::fold_one;
use super::sites::Answer;
use super::source::AskedOn;

/// A chart bar (or a candle of the enclosing request) a call site takes in.
#[derive(Clone, Copy)]
struct Step<'a> {
    bar: &'a Kline,
    confirmed: bool,
    chart: ChartBar,
    /// For a bar the site was not called on, replayed later: how many logged bars came after it.
    skipped_after: Option<usize>,
}

impl Session {
    /// The expression on the higher-timeframe bar the chart bar belongs to, through the call site's
    /// own state.
    pub(super) fn serve_folded(
        &mut self,
        request: &SecurityRequest<'_>,
        site: usize,
        context: &RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state| {
            session.evaluate_folded(request, state, context)
        })
    }

    fn evaluate_folded(
        &mut self,
        request: &SecurityRequest<'_>,
        state: &mut SecuritySite,
        context: &RuntimeContext,
    ) -> Result<Answer, Diagnostic> {
        let bar = &context.bar;
        let counted = request.options.recent_bars;
        if counted > 0 && state.window_start.is_none() {
            state.window_start = Some(self.window_start(&request.series, counted));
        }
        if !state.is_warmed_up {
            // History from before the chart's first bar; the chart's own bars, the ones this site
            // was not called on included, are replayed below.
            let before = self
                .series
                .bars
                .first()
                .map_or(bar.open_time, |first| first.bar.open_time);
            self.warm_up(state, request, before)?;
        }
        self.replay_skipped_bars(state, request, bar.open_time)?;
        let step = Step {
            bar,
            confirmed: context.flags.is_confirmed,
            chart: self.chart_bar(bar, &context.flags),
            skipped_after: None,
        };
        let value = self.advance_site(state, request, &step)?;
        Ok(self.answer(value))
    }

    /// Evaluates the candles the provider holds for the chart's own symbol that closed before the
    /// chart's first bar, so the expression starts with the history TradingView would give it.
    fn warm_up(
        &mut self,
        site: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        before: i64,
    ) -> Result<(), Diagnostic> {
        site.is_warmed_up = true;
        let key = SecurityKey {
            symbol: self.symbol.ticker_id.clone(),
            interval: request.series.interval,
            depth: SeriesDepth::Chart,
        };
        // The candles before the chart's first bar are history: never refreshed.
        let Some(candles) = self.provider_candles(key, AskedOn::History) else {
            return Ok(());
        };
        for candle in candles.iter() {
            if request.series.bucket_end(candle.open_time) > before {
                break;
            }
            if site
                .window_start
                .is_some_and(|window| candle.open_time < window)
            {
                continue;
            }
            site.last_result = self.evaluate_candle(
                site,
                candle,
                request,
                Evaluation::complete(ChartBar::BEFORE_CHART),
            )?;
        }
        // A chart that opens inside a candle holds only the rest of it. The source's candle is the
        // one of that bucket, however it stamps it (Alpaca opens a day at New York midnight, a
        // bucket at UTC's), and is kept under the bucket's own times, as the folded one carries.
        let chart_candle = request.series.bucket_start(before);
        if chart_candle < before {
            site.first_candle = candles
                .iter()
                .find(|candle| request.series.bucket_start(candle.open_time) == chart_candle)
                .map(|candle| Kline {
                    open_time: chart_candle,
                    close_time: request.series.bucket_end(chart_candle),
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

    /// Takes the confirmed bars of the running series (the chart's, or the candles of the request
    /// this one sits in) before `before` that this site was not called on into its
    /// higher-timeframe candle, as TradingView evaluates the expression on every bar whether or not
    /// the call runs: a call under a condition sees the same candles and builds the same history as
    /// one that always runs.
    fn replay_skipped_bars(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        before: i64,
    ) -> Result<(), Diagnostic> {
        for index in self.skipped_bars(state, before) {
            let LoggedBar { bar, seconds } = self.series.bars[index].clone();
            let skipped_after = self.series.bars.len() - 1 - index;
            self.advance_site(
                state,
                request,
                &Step {
                    bar: &bar,
                    confirmed: true,
                    chart: ChartBar::replayed(self.symbol.grid, &bar, seconds, self.history_end()),
                    skipped_after: Some(skipped_after),
                },
            )?;
            state.processed_bar = Some(bar.open_time);
        }
        Ok(())
    }

    /// Takes `step`'s bar into the site's candle and returns what the bar reads: `na` under
    /// `gaps_on` where it does not carry the value. A replayed bar (`skipped_after` is set) only
    /// keeps the site's state current: nothing is evaluated for the bar itself, and a candle it
    /// completes is evaluated with the chart variables of that bar.
    fn advance_site(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        step: &Step<'_>,
    ) -> Result<SiteValue, Diagnostic> {
        let Step { bar, chart, .. } = *step;
        let start = request.series.bucket_start(bar.open_time);
        // This chart bar is the first of its bucket (the chart's first bar counts when it opens one).
        let opens = match state.bucket {
            Some(previous) => previous != start,
            None => bar.open_time <= start,
        };
        if state.window_start.is_some_and(|window| start < window) {
            // Older than the newest `calc_bars_count` candles: nothing is evaluated.
            return Ok(SiteValue::na());
        }
        let completed_late =
            state.bucket != Some(start) && self.leave_bucket(state, request, step, start)?;
        let developing = Self::developing_candle(state, request, bar);
        // The chart bar closes the bucket when its own end reaches the bucket's: a monthly bar is
        // not `open_time + 30 days` (a 31-day month would never close its quarter or year).
        let closes = chart.end >= request.series.bucket_end(start);

        let reads = step.skipped_after.is_none();
        let looks_ahead = reads && request.options.lookahead_on;
        // A historical bar whose period the run has all the bars of reads the period as it ended,
        // from its first bar on (`lookahead_on`); a live bar, or one past the known bars, reads the
        // developing candle.
        let ahead = if looks_ahead && !chart.realtime && self.is_known(bar.open_time) {
            self.ahead_value(state, request, start, chart)?
        } else {
            None
        };

        let completes = closes && step.confirmed;
        let result = if completes {
            let completed = Self::whole_candle(state, developing);
            self.complete_candle(state, request, step, &completed)?;
            state.accumulated = None;
            state.has_pending_bars = false;
            state.last_result.clone()
        } else {
            if step.confirmed {
                state.accumulated = Some(developing.clone());
                state.has_pending_bars = true;
            }
            if ahead.is_none() && (looks_ahead || reads && chart.realtime) {
                let evaluation = Evaluation::passing(chart);
                self.evaluate_candle(state, &developing, request, evaluation)?
            } else {
                state.last_result.clone()
            }
        };
        let fresh = completed_late || completes;
        Ok(if request.options.carries_value(fresh, opens, closes) {
            ahead.unwrap_or(result)
        } else {
            SiteValue::na()
        })
    }

    /// Moves the site on to the bucket opening at `start`, first completing the last one where the
    /// chart skipped its last bar. Whether it did.
    fn leave_bucket(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        step: &Step<'_>,
        start: i64,
    ) -> Result<bool, Diagnostic> {
        let pending = state
            .accumulated
            .clone()
            .filter(|_| state.has_pending_bars)
            .map(|pending| Self::whole_candle(state, pending));
        if let Some(pending) = &pending {
            self.complete_candle(state, request, step, pending)?;
        }
        state.bucket = Some(start);
        state.accumulated = None;
        state.has_pending_bars = false;
        Ok(pending.is_some())
    }

    /// Evaluates the expression on `candle`, which `step`'s bar completes.
    fn complete_candle(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest<'_>,
        step: &Step<'_>,
        candle: &Kline,
    ) -> Result<(), Diagnostic> {
        let variables = step.skipped_after.map(|back| self.variables_as_of(back));
        let evaluation = Evaluation::complete(step.chart).with_variables(variables);
        state.last_result = self.evaluate_candle(state, candle, request, evaluation)?;
        Ok(())
    }

    /// The site's candle with `bar` taken in.
    fn developing_candle(
        state: &SecuritySite,
        request: &SecurityRequest<'_>,
        bar: &Kline,
    ) -> Kline {
        let fold = |candle| {
            let (grid, interval) = (request.series.grid, request.series.interval);
            fold_one(grid, std::slice::from_ref(candle), interval)
        };
        match &state.accumulated {
            Some(accumulated) => {
                let mut developing = fold(accumulated);
                developing.absorb(bar);
                developing
            }
            None => fold(bar),
        }
    }

    /// Whether the bar opening at `open_time` is one the run knows the bars after: a historical bar
    /// of a series whose candles were all given ahead.
    fn is_known(&self, open_time: i64) -> bool {
        self.series
            .known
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
        request: &SecurityRequest<'_>,
        start: i64,
        chart_bar: ChartBar,
    ) -> Result<Option<SiteValue>, Diagnostic> {
        if let Some((bucket, value)) = &state.ahead
            && *bucket == start
        {
            return Ok(Some(value.clone()));
        }
        let Some(known) = self.series.known.clone() else {
            return Ok(None);
        };
        let opens_in = |bar: &Kline| request.series.bucket_start(bar.open_time);
        let first = known.partition_point(|bar| opens_in(bar) < start);
        let last = known.partition_point(|bar| opens_in(bar) <= start);
        if first == last {
            return Ok(None);
        }
        let mut candle = fold_one(
            request.series.grid,
            &known[first..last],
            request.series.interval,
        );
        // Only a run that has the bucket's last bar may take the source's whole candle for it:
        // nothing past the bars it was given leaks in.
        let end = request.series.bucket_end(start);
        if self
            .history_end()
            .is_some_and(|history_end| end <= history_end)
        {
            candle = Self::whole_candle(state, candle);
        }
        let evaluation = Evaluation::passing(chart_bar);
        let value = self.evaluate_candle(state, &candle, request, evaluation)?;
        state.ahead = Some((start, value.clone()));
        Ok(Some(value))
    }
}
