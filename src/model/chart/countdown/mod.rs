//! The countdown to the close of the forming bar, written under the last price on the axis.
//!
//! Pure: it is given the time, never reads it, so a frame, a snapshot and a test agree on one
//! answer. The close is read off the bucket grid every source cuts its candles on, from the clock
//! and not from the newest candle, so the count rolls over to the next bar on its own while the
//! next candle is still on its way and no candle is made up for it. What the countdown is for and
//! what it shows was checked on TradingView; what was not is listed in `docs/chart-canvas.md`.

use crate::i18n::tr;
use crate::model::chart::kind::ChartType;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::time::Duration;

#[cfg(test)]
mod tests;

const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60 * SECOND_MS;
const HOUR_MS: i64 = 60 * MINUTE_MS;
const DAY_MS: i64 = 24 * HOUR_MS;

/// How many refresh intervals may pass without an answer before the chart's data is too old to
/// say a bar is still forming. The refresh interval is the source's own, so a quiet market that
/// trades once an hour is not mistaken for a dead feed: what counts is when data last arrived,
/// not when the market last traded.
const STALE_AFTER_REFRESHES: i64 = 3;

/// The most the provider's own close and the bucket grid may differ before the grid is not
/// trusted for this market (a stamp the provider rounds to a second is not a disagreement).
const CLOSE_TOLERANCE_MS: i64 = SECOND_MS;

/// Whether a chart of `chart_type` on `source` has bars that close on a clock. A price-based type
/// (Renko, Kagi, Line Break, Point & Figure, Range) closes a bar when the price has moved, which
/// no countdown can promise. Heikin Ashi has one bar per source candle and counts down with it.
/// A source whose candles are not cut on a clock known here (the UTC day, the forex day, the hours
/// of a future, of a US or Toronto stock or of an Indian share), or are not real-time bars, has no countdown either
/// (see [`DataSource::counts_down_bars_of`]). A source that publishes no hours counts down only
/// while it answers that the market is trading ([`DataSource::counts_down_only_while_said_open`]).
pub fn eligible(chart_type: ChartType, source: DataSource, symbol: &str) -> bool {
    chart_type.is_time_based() && source.counts_down_bars_of(symbol)
}

/// What is known of one chart at one instant.
#[derive(Clone, Copy, Debug)]
pub struct CountdownInput<'a> {
    /// The type the chart draws (`ChartStyle::effective_type`).
    pub chart_type: ChartType,
    pub source: DataSource,
    pub symbol: &'a str,
    pub timeframe: Timeframe,
    /// The hours of its day the chart shows (`Chart::shown_session`): a stock's bars close within
    /// them, and the market is shut outside them. Nothing else has hours to choose.
    pub session: SessionMode,
    /// The newest candle of the market, which is the forming bar while the market is live.
    pub newest: Option<&'a Kline>,
    pub now_ms: i64,
    /// Milliseconds since data last arrived (a refresh or the live feed); `None` while none has,
    /// as on a first load.
    pub data_age_ms: Option<i64>,
    /// How often the source is asked for candles while it answers.
    pub refresh_ms: i64,
    /// A replay cuts the chart at a past bar: the wall clock says nothing about it.
    pub replay: bool,
    /// Whether a recent answer of the provider said the market is trading. Read only for a
    /// source that [`DataSource::counts_down_only_while_said_open`].
    pub said_open: bool,
}

/// The close of the forming bar and how far off it is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Countdown {
    pub close_ms: i64,
    pub remaining_ms: i64,
}

impl Countdown {
    /// The countdown to show, or `None` when it would mislead: a chart type or source without
    /// clock-cut bars, a replay, nothing loaded, data that stopped arriving, a provider whose
    /// candles are not on the grid, a market that may be shut.
    pub fn resolve(input: &CountdownInput) -> Option<Self> {
        if !eligible(input.chart_type, input.source, input.symbol) || input.replay {
            return None;
        }
        if input.source.counts_down_only_while_said_open() && !input.said_open {
            return None;
        }
        // A late market is still filling the bar it traded that long ago, so its hours and the
        // close of its bar are read at the time its data has reached.
        let market_ms = input
            .source
            .market_time_ms(input.symbol, input.session, input.now_ms);
        // A market that is shut has no bar forming, whatever its last answer says.
        if !input
            .source
            .trades_at(input.symbol, input.session, market_ms)
        {
            return None;
        }
        let grid = input.source.session_grid(input.symbol, input.session);
        let newest = input.newest?;
        if input.timeframe.nominal_ms() <= DAY_MS
            && input.source.counts_down_from_todays_candle(input.symbol)
            && grid.trading_day(newest.open_time) != grid.trading_day(market_ms)
        {
            return None;
        }
        // A clock set back makes the last answer look as if it came from the future: as far from
        // now as it is out, it is not to be trusted either way.
        if input.data_age_ms?.abs() > input.refresh_ms * STALE_AFTER_REFRESHES {
            return None;
        }
        let next_ms = grid.next_bucket_start_ms(input.timeframe, market_ms);
        // While the newest candle is the forming bar its own close must be where the grid puts
        // it; once the bar has rolled over, the candle is behind and only the clock speaks.
        let opened = grid.bucket_start_ms(input.timeframe, market_ms);
        let forming = opened == newest.open_time;
        if forming && (newest.close_time + 1 - next_ms).abs() > CLOSE_TOLERANCE_MS {
            return None;
        }
        // A bar stops trading where its market shuts, which is not always where the next bucket
        // opens: a week ends on Friday, a grain's hour that begins at 14:00 at 14:20, and a
        // stock's day at the close.
        let close_ms = input.source.bar_end_ms(
            input.symbol,
            input.timeframe,
            input.session,
            opened,
            next_ms,
        );
        // A bar that has just opened has just under its length left, so the text of a bar of an
        // hour never reads `01:00:00` for the instant it opens in: the form a bar passes through
        // depends on its length alone.
        Some(Self {
            close_ms,
            remaining_ms: (close_ms - market_ms).min(close_ms - opened - 1),
        })
    }

    /// What the axis tag says.
    pub fn text(&self) -> String {
        format(self.remaining_ms)
    }

    /// How long until the text changes, for `request_repaint_after`.
    pub fn next_repaint(&self) -> Duration {
        next_repaint(self.remaining_ms)
    }
}

/// Whole hours left, rounded up. `remaining_ms` is not negative.
fn hours_left(remaining_ms: i64) -> i64 {
    remaining_ms / HOUR_MS + i64::from(remaining_ms % HOUR_MS != 0)
}

/// `MM:SS` under an hour, `HH:MM:SS` under a day and `2d 14h` from a day on, as TradingView
/// writes them. Seconds count down to `00:00`; the hours of the long form round up, so a week
/// bar with 4 days and 2.6 hours left reads `4d 3h`. Never negative.
pub fn format(remaining_ms: i64) -> String {
    let remaining = remaining_ms.max(0);
    if remaining >= DAY_MS {
        let hours = hours_left(remaining);
        return tr!("{days}d {hours}h", days = hours / 24, hours = hours % 24);
    }
    let seconds = remaining / SECOND_MS;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// How long until [`format`] gives another text: the next second, or the next hour once only
/// days and hours show. Never zero, so a repaint is not requested in a loop.
pub fn next_repaint(remaining_ms: i64) -> Duration {
    let remaining = remaining_ms.max(0);
    let until = if remaining >= DAY_MS {
        // The text changes when the hours left, rounded up, drop by one, or sooner, when the
        // bar has less than a day left and the form changes.
        (remaining - (hours_left(remaining) - 1) * HOUR_MS).min(remaining - (DAY_MS - 1))
    } else {
        remaining % SECOND_MS + 1
    };
    Duration::from_millis(until.max(1) as u64)
}
