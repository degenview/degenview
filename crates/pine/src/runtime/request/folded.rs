//! The chart's own symbol at a longer timeframe, folded from the chart's bars.

use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::{LoggedBar, SecuritySite};
use crate::runtime::support::{SecurityKey, SeriesDepth};
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;
use crate::time;
use degenview_market_core::Kline;

use super::arguments::SecurityRequest;
use super::chart_bar::ChartBar;
use super::fold::fold_one;
use super::source::AskedOn;

/// A chart bar (or a candle of the enclosing request) a call site takes in. `skipped_after` is set
/// for a bar the site was not called on, replayed later: how many logged bars came after it.
#[derive(Clone, Copy)]
pub(super) struct Step<'a> {
    bar: &'a Kline,
    confirmed: bool,
    chart: ChartBar,
    skipped_after: Option<usize>,
}

impl Session {
    /// The expression on the higher-timeframe bar the chart bar belongs to, through the call site's
    /// own state.
    pub(super) fn serve_security(
        &mut self,
        request: &SecurityRequest,
        site: usize,
        context: &mut RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state, context| {
            session.evaluate_security(request, state, context)
        })
    }

    pub(super) fn evaluate_security(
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
                .series
                .bars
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

    /// Evaluates the candles the provider holds for the chart's own symbol that closed before the
    /// chart's first bar, so the expression starts with the history TradingView would give it.
    pub(super) fn warm_up(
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
        let Some(candles) = self.provider_candles(key, AskedOn::History) else {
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
                None,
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
    pub(super) fn whole_candle(site: &SecuritySite, folded: Kline) -> Kline {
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
    pub(super) fn replay_skipped_bars(
        &mut self,
        state: &mut SecuritySite,
        request: &SecurityRequest,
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

    /// Takes `step`'s bar into the site's candle. Returns the expression's value for the bar and
    /// whether the bar carries the value under `gaps_on` (`owns_value`). A replayed bar (`skipped_after` is set)
    /// only keeps the site's state current: nothing is evaluated for the bar itself, and a candle it
    /// completes is evaluated with the chart variables of that bar.
    pub(super) fn advance_site(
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
                let globals = skipped_after.map(|back| self.variables_as_of(back));
                let pending = Self::whole_candle(state, pending);
                state.last_result =
                    self.evaluate_higher_timeframe(state, &pending, request, chart, true, globals)?;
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
            let globals = skipped_after.map(|back| self.variables_as_of(back));
            let completed = Self::whole_candle(state, developing.clone());
            result =
                self.evaluate_higher_timeframe(state, &completed, request, chart, true, globals)?;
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
                result = self.evaluate_higher_timeframe(
                    state,
                    &developing,
                    request,
                    chart,
                    false,
                    None,
                )?;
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

    /// Whether the bar opening at `open_time` is one the run knows the bars after: a historical bar
    /// of a series whose candles were all given ahead.
    pub(super) fn is_known(&self, open_time: i64) -> bool {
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
    pub(super) fn ahead_value(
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
        let Some(known) = self.series.known.clone() else {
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
            .history_end()
            .is_some_and(|history_end| end <= history_end)
        {
            candle = Self::whole_candle(state, candle);
        }
        let value =
            self.evaluate_higher_timeframe(state, &candle, request, chart_bar, false, None)?;
        state.ahead = Some((start, value.clone()));
        Ok(Some(value))
    }
}
