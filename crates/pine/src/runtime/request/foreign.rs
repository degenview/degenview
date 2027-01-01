//! Another symbol's candles (or ones the chart's bars cannot be folded into), as the provider gave
//! them.

use crate::runtime::session::Session;
use crate::runtime::site_value::SiteValue;
use crate::runtime::state::SecuritySite;
use crate::runtime::types::RuntimeContext;
use crate::runtime::value::RuntimeValue;
use crate::syntax::token::Diagnostic;
use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Calendar;

use super::arguments::SecurityRequest;
use super::fold::last_index;

impl Session {
    /// `request.security` for a symbol the chart does not carry, from the provider's snapshot.
    pub(super) fn serve_foreign(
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

    pub(super) fn evaluate_foreign(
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
                self.evaluate_higher_timeframe(state, candle, request, chart, true, None)?;
            state.completed_through = Some(candle.open_time);
            done += 1;
            fresh = true;
        }
        let mut result = state.last_result.clone();
        if (request.lookahead_on || context.flags.is_realtime)
            && let Some(index) = held
            && index >= done
        {
            result = self.evaluate_higher_timeframe(
                state,
                &candles[index],
                request,
                chart,
                false,
                None,
            )?;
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
    pub(super) fn open_at(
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
        if self.series.bar_seconds >= 86_400.0 {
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
    pub(super) fn before_first_session(
        &self,
        request: &SecurityRequest,
        candle: &Kline,
        as_of: i64,
    ) -> bool {
        self.series.bar_seconds < 86_400.0
            && Self::session_dated(request)
                .is_some_and(|calendar| calendar.opens_at(candle.open_time) > as_of)
    }

    /// The calendar of a request for a stock's days, weeks or months, whose candles are dated at a
    /// midnight rather than stamped when they open.
    pub(super) fn session_dated(request: &SecurityRequest) -> Option<Calendar> {
        time::bucket::timeframe_of(request.interval)
            .filter(|timeframe| !timeframe.is_intraday() && request.grid.is_us_session())
            .map(|timeframe| Calendar {
                grid: request.grid,
                timeframe,
            })
    }
}
