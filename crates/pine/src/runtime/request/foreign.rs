//! Another symbol's candles (or ones the chart's bars cannot be folded into), as the provider gave
//! them.

use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::SecuritySite;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;
use degenview_market_core::Kline;

use super::arguments::{ProvidedCandles, SecurityRequest, SeriesAsked};
use super::evaluate::Evaluation;
use super::fold::last_index;
use super::sites::Answer;

impl Session {
    /// The expression on the candle of `provided` the chart bar reads, through the call site's own
    /// state.
    pub(super) fn serve_provided(
        &mut self,
        request: &SecurityRequest<'_>,
        provided: &ProvidedCandles,
        site: usize,
        context: &RuntimeContext,
    ) -> Result<RuntimeValue, Diagnostic> {
        self.through_site(site, request, context, |session, state| {
            session.evaluate_provided(request, provided, state, context)
        })
    }

    fn evaluate_provided(
        &mut self,
        request: &SecurityRequest<'_>,
        provided: &ProvidedCandles,
        state: &mut SecuritySite,
        context: &RuntimeContext,
    ) -> Result<Answer, Diagnostic> {
        let (series, candles) = (&request.series, provided.candles.as_slice());
        let bar = &context.bar;
        let bar_end = self.bar_end(bar);
        let chart = self.chart_bar(bar, &context.flags).reading(
            candles,
            series,
            self.history_end_for(series.data_delay_ms),
        );
        let is_final = |candle: &Kline, by: i64| {
            series.bucket_end(candle.open_time) <= by
                && !provided.may_be_half_formed(series, candle)
        };
        // `calc_bars_count`: older candles are never evaluated.
        let first = self.first_counted(candles, bar, request.options.recent_bars);
        let held = self.held_candle(request, candles, first, context);

        // The candles the site has taken in, and those the count leaves out. Found by time: a
        // series asked for again need not begin where the last one did.
        let taken = state.completed_through.map_or(0, |through| {
            candles.partition_point(|candle| candle.open_time <= through)
        });
        let mut done = taken.max(first.unwrap_or(0));
        // A candle that ended before this bar opened is final whether or not the bar is: a site
        // the call did not reach on the bars since takes it in on a live tick too.
        let closed_by = if context.flags.is_confirmed {
            bar_end
        } else {
            bar.open_time
        };
        let mut fresh = false;
        while let Some(candle) = candles
            .get(done)
            .filter(|candle| is_final(candle, closed_by))
        {
            state.last_result =
                self.evaluate_candle(state, candle, request, Evaluation::complete(chart))?;
            state.completed_through = Some(candle.open_time);
            done += 1;
            fresh = true;
        }

        // The candle the bar reads, unless the site has taken it in already.
        let developing = held
            .filter(|index| *index >= done)
            .map(|index| &candles[index]);
        let result = match developing {
            Some(candle) if request.options.lookahead_on || context.flags.is_realtime => {
                self.evaluate_candle(state, candle, request, Evaluation::passing(chart))?
            }
            _ => state.last_result.clone(),
        };
        let held = held.map(|index| candles[index].open_time);
        let opens = held.is_some() && state.bucket != held;
        let closes = developing.is_some_and(|candle| is_final(candle, bar_end));
        state.bucket = held.or(state.bucket);
        let carried = request.options.carries_value(fresh, opens, closes);
        Ok(self.answer(if carried { result } else { SiteValue::na() }))
    }

    /// The index of the candle the chart bar of `context` reads: the one open at its start, or the
    /// `first` that `calc_bars_count` leaves when that one is older and the counted one opens inside
    /// the bar.
    fn held_candle(
        &self,
        request: &SecurityRequest<'_>,
        candles: &[Kline],
        first: Option<usize>,
        context: &RuntimeContext,
    ) -> Option<usize> {
        let (series, bar) = (&request.series, &context.bar);
        let bar_end = self.bar_end(bar);
        // A stock's candle is there for the bar from the session's open. A live tick without
        // `lookahead_on` reads what there is now, so the bar the session opens inside reads the new
        // candle from that moment (TradingView); every other reading goes by the bar's open.
        let as_of = if context.flags.is_realtime && !request.options.lookahead_on {
            self.now_ms
                .map_or(bar.open_time, |now| now.min(bar_end))
                .max(bar.open_time)
        } else {
            bar.open_time
        };
        let open_at_start = self.open_at(series, bar.open_time, as_of, candles);
        let Some(first) = first else {
            return open_at_start;
        };
        let counted = open_at_start.unwrap_or(0).max(first);
        candles
            .get(counted)
            .is_some_and(|candle| {
                candle.open_time < bar_end && !self.before_first_session(series, candle, as_of)
            })
            .then_some(counted)
    }

    /// The candle of another series that a chart bar opening at `open_time`, read at `as_of`, falls
    /// in. A stock's day, week or month is dated at a midnight (UTC's from one provider, New York's
    /// from another), which is not when it opens. A chart bar of a day or more reads it by date; an
    /// intraday one only once its first session has opened (TradingView: on a BTC 1h chart the
    /// closed 14:00 UTC bar reads the day before).
    fn open_at(
        &self,
        series: &SeriesAsked,
        open_time: i64,
        as_of: i64,
        candles: &[Kline],
    ) -> Option<usize> {
        const DAY_MS: i64 = 86_400_000;
        if series.session_dated().is_none() {
            return last_index(open_time, candles);
        }
        if self.series.bar_seconds >= 86_400.0 {
            let end_of_date = open_time - open_time.rem_euclid(DAY_MS) + DAY_MS - 1;
            return last_index(end_of_date, candles);
        }
        let index = last_index(open_time, candles)?;
        if self.before_first_session(series, &candles[index], as_of) {
            index.checked_sub(1)
        } else {
            Some(index)
        }
    }

    /// Whether an intraday chart bar read at `as_of` comes before the first session of a stock's
    /// day, week or month `candle`, which it therefore cannot read yet.
    fn before_first_session(&self, series: &SeriesAsked, candle: &Kline, as_of: i64) -> bool {
        self.series.bar_seconds < 86_400.0
            && series
                .session_dated()
                .is_some_and(|calendar| calendar.opens_at(candle.open_time) > as_of)
    }
}
