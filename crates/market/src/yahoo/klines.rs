//! Yahoo candles: `chart/{symbol}?interval=&period1=&period2=` answers parallel arrays, `timestamp`
//! and `indicators.quote[0].{open,high,low,close,volume}`, oldest first, with `null` where a row
//! has no trade. Adapted from yfinance-rs (MIT), see `NOTICE.md`.
//!
//! Yahoo serves a window, not a count, and bounds it by how fine the bars are: 1 minute reaches back
//! 30 days and is answered 8 days at a time, 5 to 30 minutes reach back 60 days and the hour about
//! two years (asked for a future, a currency pair and a share on its regular session; a share's
//! extended hours, the grains and the other listings fold from half hours,
//! `DataSource::own_natives`). Always asked with a
//! `period1` and `period2`: `range=max` is silently coarsened by Yahoo. Prices are split-adjusted
//! only (the `quote` arrays, never `adjclose`), as TradingView shows a stock and as Alpaca's bars are
//! asked for.
//!
//! The first bar of an intraday answer is not to be trusted (measured 2026-12-05). With `period1`
//! at or shortly before it, it has no volume or only part of it: `AAPL` needs a minute of lead,
//! `SPY` more than a quarter hour before an open, a thinly traded share more than two hours; one
//! `period1` falls inside is cut off there, prices included. Any bar with another before it in the
//! answer is whole. So a request starts days before the first bar wanted and what opens before
//! that bar is dropped ([`lead_ms`]). A share that did not trade in those days has its first bar
//! asked for again from further back ([`long_lead_ms`]): days of lead do not make an answer's first
//! bar whole. Where Yahoo's reach leaves no room, the answer's first bar is dropped. `period2` cuts the bar it falls in too, so where a fetch is split into
//! windows they are cut between bars. Days are answered whole.
//!
//! A range that ends before a share's next trade can end in a flat bar with no volume that a longer
//! range does not hold (measured 2026-12-05 on `NEN`, `SEB` and `CKX`, 1 and 5 minute bars).
//! Nothing in the answer tells it from a quiet bar that is real, so such a bar is asked about again
//! with a later `period2` and dropped only if that answer holds a later trade and not the bar
//! (`Yahoo::confirm_end`).
//!
//! An intraday range that ends before a split is answered with the prices from before it, one that
//! ends after it with adjusted ones (measured 2026-12-05 on `SENEB`, 5:1 on 11-17; days are
//! adjusted whatever the range). So the source states no `CandleSource::request_reach`: the answers
//! of two requests are not put together.
//!
//! A `period1` is never in a weekend: Yahoo answers `^VIX`'s days with a 500 ("Server caught an
//! exception") for one on the Sunday US daylight saving time begins.

use super::Yahoo;
use super::auth::Auth;
use super::wire::{
    CHART_STATUSES, CHART_URL, api_error, is_charted, is_empty_range, is_symbol, json, listed_name,
    path_segment, price,
};
use crate::candles::market_plan;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, CandleSource, Span};
use degenview_market_core::market::bucket::{FoldPlan, Grid};
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::index::{self, IndexHours};
use degenview_market_core::market::schedule::Schedule;
use degenview_market_core::market::session::{self, forex};
use degenview_market_core::market::yahoo_listing::{self, ClosingPrint};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::ops::Range;

const DAY_MS: i64 = 86_400_000;
/// From where the forex trading day opens, 17:00 New York, to midnight there.
const EVENING_MS: i64 = 7 * 3_600_000;
/// The shortest stretch a future is asked for. Yahoo answers a shorter one, of days or of any
/// intraday length, with no bar (measured 2026-12-31 on `ES=F`, `GC=F`, `CL=F`, `NQ=F` and
/// `ZC=F`: up to 6 days none, 7 days bars or none, 7 days and an hour and more bars, stretches
/// that ended weeks ago like current ones; a pair, a share and `BTC-USD` answer any). It refuses
/// 1 minute bars over more than 8 days, to the second, so this sits half way between.
const FUTURE_SPAN_MS: i64 = 15 * DAY_MS / 2;
/// How many half hours after its trading day opened a pair's row can still start over.
const RESTART_HALF_HOURS: i64 = 6;

/// How far past a range's end an evening's daily row may be dated: over a weekend and a holiday.
const EVENING_DATE_AHEAD_MS: i64 = 4 * DAY_MS;
/// The most bars one fetch keeps.
const MAX_BARS: usize = 20_000;

/// The `interval` Yahoo takes for a length it serves natively.
fn token(timeframe: Timeframe) -> String {
    match timeframe.unit() {
        TimeUnit::Minute => format!("{}m", timeframe.count()),
        TimeUnit::Hour => format!("{}h", timeframe.count()),
        TimeUnit::Day => format!("{}d", timeframe.count()),
        unit => unreachable!("Yahoo's natives hold no {unit:?} bars"),
    }
}

/// How far back from now Yahoo serves bars of this length (it answers an error for a `period1`
/// older). A little under its documented 30, 60 and 730 days, which are counted from a moment of
/// its own. Days go back to the start of trading.
fn reach_ms(timeframe: Timeframe) -> Option<i64> {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => Some(29 * DAY_MS),
        (TimeUnit::Minute, _) => Some(59 * DAY_MS),
        (TimeUnit::Hour, _) => Some(720 * DAY_MS),
        _ => None,
    }
}

/// The longest stretch of wanted bars one request is asked for: Yahoo refuses a 1 minute request
/// over 8 days, [`lead_ms`] included.
fn window_ms(timeframe: Timeframe) -> i64 {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => 3 * DAY_MS,
        _ => i64::MAX / 4,
    }
}

/// How far before the first bar wanted a request for bars of this length starts, so that the
/// answer holds a bar before it: four days reach past a weekend with a holiday to a day that
/// traded, also when the `period1` they give falls in a weekend and moves to the Monday. 0 for
/// days, which come whole from anywhere.
fn lead_ms(timeframe: Timeframe) -> i64 {
    if timeframe.is_intraday() {
        4 * DAY_MS
    } else {
        0
    }
}

/// How far before a bar a request for it starts when nothing preceded it after [`lead_ms`]: as far
/// as Yahoo answers in one request for 1 minute bars, a month for the others.
fn long_lead_ms(timeframe: Timeframe) -> i64 {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => 7 * DAY_MS,
        _ => 30 * DAY_MS,
    }
}

/// How much wall-clock time a bar's worth of data spans on average: a stock's session is 6.5 of 24
/// hours, and a future or currency pair trades the share of the week its grid says, which a window
/// is sized by (with a margin for holidays: a pair's comes to 1.5).
fn gap_factor(timeframe: Timeframe, grid: Grid) -> f64 {
    const WEEK_MS: f64 = 7.0 * DAY_MS as f64;
    const HOLIDAY_MARGIN: f64 = 1.07;
    match (timeframe.is_intraday(), grid.is_forex_day()) {
        (false, _) => 2.0,
        (true, true) => WEEK_MS / grid.open_week_ms() as f64 * HOLIDAY_MARGIN,
        (true, false) => 6.0,
    }
}

/// The shortest window worth asking for: a long weekend or a holiday holds no bar, a day's
/// included (the newest daily bar, asked for after a Monday holiday, is a Friday's).
fn min_lookback_ms(_: Timeframe) -> i64 {
    7 * DAY_MS
}

/// 1900-01-01: before any history Yahoo serves (an index's days begin in 1927, `^GSPC`), and an
/// earlier `period1` costs it nothing. A `period1` before 1970 is negative seconds, which it takes.
const EARLIEST_MS: i64 = -2_208_988_800_000;

fn lookback_start_ms(timeframe: Timeframe, grid: Grid, requested: i64, now_ms: i64) -> i64 {
    let span = (timeframe.nominal_ms() as f64
        * requested.max(1) as f64
        * gap_factor(timeframe, grid)) as i64;
    (now_ms - span.max(min_lookback_ms(timeframe))).max(EARLIEST_MS)
}

/// `start_ms`, or the Monday after it when it falls in a weekend (UTC). No stock or index charted
/// here trades at one, so a window that opens on the Monday holds the same bars. A future and a
/// currency pair do, from Sunday evening: its window is asked for as it is, and an answer that
/// holds no bar is an empty range.
fn skip_weekend(grid: Grid, start_ms: i64) -> i64 {
    // A forex week opens on Sunday evening, and a Saudi one on Sunday: such a window is asked for
    // as it is, and an answer that holds no bar is an empty range.
    if grid.is_forex_day() || matches!(grid, Grid::Zoned(zone) if zone.week_starts_sunday) {
        return start_ms;
    }
    let mut day = start_ms.div_euclid(DAY_MS);
    if session::is_weekday(day) {
        return start_ms;
    }
    while !session::is_weekday(day) {
        day += 1;
    }
    day * DAY_MS
}

/// The earliest time a request for bars of `timeframe` may start at.
fn earliest_start_ms(timeframe: Timeframe, now_ms: i64) -> i64 {
    reach_ms(timeframe).map_or(EARLIEST_MS, |reach| now_ms - reach)
}

impl CandleSource for Yahoo {
    fn fetch_candles(&self, request: &CandleRequest<'_>) -> Result<Vec<Kline>, ProviderError> {
        let CandleRequest {
            symbol,
            timeframe,
            span,
        } = *request;
        let plan = market_plan(symbol, timeframe)?;
        let requested = plan.base_count(span.count()).min(MAX_BARS);
        let now = self.clock.now_ms();
        let base = plan.base();
        let earliest = earliest_start_ms(base, now);
        match span {
            Span::Latest(_) => {
                let since =
                    lookback_start_ms(base, plan.grid(), requested as i64, now).max(earliest);
                let fetched =
                    self.fetch_bars(symbol.as_str(), plan, since..now, i64::MAX, requested, now)?;
                // A market with no bar in the newest window has nothing to chart.
                if fetched.bars.is_empty() {
                    return Err(ProviderError::new(DataSource::Yahoo, ErrorKind::NoData));
                }
                Ok(plan.shape_since(fetched.bars, requested, fetched.whole_from, span.count()))
            }
            Span::Between {
                start_ms,
                end_ms,
                max,
            } => {
                // Callers ask older pages "from 0", the start of history, which for an index is
                // before 1970.
                let start = if start_ms <= 0 {
                    earliest
                } else {
                    start_ms.max(earliest)
                };
                if start >= end_ms {
                    return Ok(Vec::new());
                }
                let fetched =
                    self.fetch_bars(symbol.as_str(), plan, start..end_ms, end_ms, requested, now)?;
                Ok(plan.shape_since(fetched.bars, requested, fetched.whole_from, max))
            }
        }
    }
}

impl Yahoo {
    /// The newest `limit` of `plan`'s base bars that open from `asked.start` and before `until`,
    /// oldest first, asked for in windows Yahoo serves over `asked`, newest window first. Only
    /// bars its grid takes are counted: Yahoo sends rows no candle is made of (`^VIX`'s on a
    /// holiday), which would otherwise leave the chart short of what it asked for.
    fn fetch_bars(
        &self,
        symbol: &str,
        plan: FoldPlan,
        asked: Range<i64>,
        until: i64,
        limit: usize,
        now: i64,
    ) -> Result<Bars, ProviderError> {
        if !is_symbol(symbol) {
            return Err(ProviderError::new(
                DataSource::Yahoo,
                ErrorKind::UnknownSymbol,
            ));
        }
        let bar = plan.base();
        let window = window_ms(bar);
        let lead = lead_ms(bar);
        let earliest = earliest_start_ms(bar, now);
        let mut bars: Vec<Kline> = Vec::new();
        let mut dropped_to = None;
        let mut hi = asked.end;
        while hi > asked.start && bars.len() < limit {
            // Between two bars: `period2` cuts off the bar it falls in.
            let cut = hi - window;
            let mut lo = (cut - cut.rem_euclid(bar.nominal_ms())).max(asked.start);
            // A window whose lead passes the end of Yahoo's reach takes all that is left, so one
            // window at most drops its first bar, the oldest of the fetch. It spans less than the
            // window and the lead together.
            if lo - lead < earliest {
                lo = asked.start;
            }
            // An older window ends where the newer one starts.
            let mut before = if hi == asked.end { until } else { hi };
            // An evening's row is dated the next trading day until it is told apart, so a range
            // that ends before that date still holds it here. The cut to `until` comes after.
            if hi == asked.end && bar == Timeframe::DAY_1 {
                before = before.saturating_add(EVENING_DATE_AHEAD_MS);
            }
            let (page, dropped) =
                self.fetch_window(symbol, bar, plan.grid(), lo..hi, before, now)?;
            bars.extend(plan.grid().retain_traded(page, bar));
            dropped_to = dropped_to.max(dropped);
            hi = lo;
        }
        bars.sort_by_key(|candle| candle.open_time);
        bars.dedup_by_key(|candle| candle.open_time);
        // Before the cut, which may take the day a copy was made of.
        if bar == Timeframe::DAY_1 {
            // Rows with a price alone wait while Yahoo's own days are told apart: they hold none.
            let (priceless, priced) = bars.into_iter().partition(is_priceless);
            bars = priced;
            let told = self.part_the_evening_session(symbol, plan.grid(), &mut bars, now);
            // A row that may hold either of two days names none to make another beside. Rows
            // with a price alone that are all dated after it are other days', made either way.
            let newest = bars.last().map(|day| day.open_time);
            if told || priceless.iter().all(|row| Some(row.open_time) > newest) {
                self.price_the_latest_days(symbol, plan.grid(), &mut bars, priceless, now);
            } else {
                bars.extend(priceless);
                bars.sort_by_key(|candle| candle.open_time);
            }
            // A day made here may open past what was asked: the new one, at tomorrow's midnight.
            bars.retain(|candle| candle.open_time < until);
        }
        // A future's or pair's row with a price and nothing else that no half hour could make a
        // day of is a flat candle at that price, rather than one from 0.
        if DataSource::Yahoo.contract(symbol).is_some() {
            bars.retain(|candle| !(is_priceless(candle) && candle.close == 0.0));
            for candle in bars.iter_mut().filter(|candle| is_priceless(candle)) {
                (candle.open, candle.high, candle.low) = (candle.close, candle.close, candle.close);
            }
        }
        if bar == Timeframe::DAY_1 {
            self.replace_copied_volume(symbol, &mut bars, now);
            drop_unopened_days(symbol, &mut bars, now);
        }
        let excess = bars.len().saturating_sub(limit);
        bars.drain(..excess);
        if bar == Timeframe::HOUR_1 {
            self.rebuild_early_close_hours(symbol, plan.grid(), &mut bars, now);
            self.replace_missing_volume(symbol, plan.grid(), &mut bars, now);
        }
        // Whole from where it was asked, not from where a window of it was.
        let whole_from = dropped_to.map_or(asked.start, |end: i64| end.max(asked.start));
        Ok(Bars { bars, whole_from })
    }

    /// Yahoo's daily row for a future can carry a price and no open, high or low, each 0
    /// (measured 2026-12-30 on all 22 futures, from 16:30 New York to past the evening's open,
    /// and on a few during the session). The day of such a row in `priceless`, and one that went
    /// missing beside it, is made from its half hours as in [`Self::part_the_evening_session`]
    /// and joins `days`, Yahoo's own, none of which is made again. A row whose day is still
    /// missing joins them as it came.
    fn price_the_latest_days(
        &self,
        symbol: &str,
        grid: Grid,
        days: &mut Vec<Kline>,
        mut priceless: Vec<Kline>,
        now: i64,
    ) {
        if priceless.is_empty() {
            return;
        }
        if let Some(calendar) = ForexDays::of(symbol, grid) {
            let today = calendar.date_of(now);
            let date = |day: &Kline| calendar.date_of(day.open_time);
            let recent = priceless.iter().map(date).find(|day| *day >= today - 7);
            if let Some(dated) = recent {
                // From the day after the last one with prices: the row may be stamped a day
                // late, with the time of a trade of the evening.
                let start = days
                    .iter()
                    .map(date)
                    .rfind(|day| *day < dated)
                    .map_or(dated, |before| before + 1)
                    .max(today - 7);
                if let Some(halves) = self.half_hours_from(symbol, grid, start, now) {
                    // As far as Yahoo's days reach, or to today where its newest row has no price.
                    let newest = days.last().map(date);
                    let end = match newest {
                        Some(newest) if priceless.last().map(date) < Some(newest) => newest,
                        _ => today,
                    };
                    let made: Vec<Kline> = (start..=end)
                        .filter(|day| calendar.has_day(*day))
                        .filter(|day| !days.iter().any(|held| date(held) == *day))
                        .filter_map(|day| calendar.made(&halves, day))
                        .collect();
                    days.extend(made);
                }
            }
            priceless.retain(|row| !days.iter().any(|day| date(day) == date(row)));
        }
        days.append(&mut priceless);
        days.sort_by_key(|day| day.open_time);
    }

    /// The half hours from before the trading day `date` opens up to `now`.
    fn half_hours_from(&self, symbol: &str, grid: Grid, date: i64, now: i64) -> Option<Vec<Kline>> {
        let half_hour = Timeframe::MINUTE_30;
        let from = forex::day_open_ms(date) - lead_ms(half_hour);
        self.ask(symbol, half_hour, grid, from..now, now)
            .ok()
            .filter(|halves| !halves.is_empty())
    }

    /// A future's or currency pair's next trading day opens in the evening, but for the first
    /// hours Yahoo's days can have one row for the two. A future's starts over with the new
    /// session's prices and volume (measured 2026-12-23 on `ES=F`, `GC=F` and `CL=F`: 22:50 UTC
    /// the whole day, 23:40 the new session, 01:30 both). That row is stamped with the finished
    /// day's midnight or with the time of its last trade, which is the new day's, and so is a
    /// row still holding the finished day (a pair's is London's day, which ends two hours later).
    /// The stamp therefore does not say which day the row holds; its prices, held against the
    /// half hours of both, do ([`day_held`]). The row gets that day's date and the other day is
    /// made from its half hours, which equal Yahoo's day but for a volume a few per cent short
    /// and a close that is the last trade, not the settlement. Where the request fails, or the row
    /// cannot be told, the days stay as they came and this is false.
    fn part_the_evening_session(
        &self,
        symbol: &str,
        grid: Grid,
        days: &mut Vec<Kline>,
        now: i64,
    ) -> bool {
        let Some(calendar) = ForexDays::of(symbol, grid) else {
            return true;
        };
        // Only in the evening: later, a day Yahoo has no row for is one it skips.
        if !grid.trades_at(now) || now >= forex::day_open_ms(grid.trading_day(now)) + EVENING_MS {
            return true;
        }
        let today = calendar.date_of(now);
        let Some(finished) = (today - 7..today).rfind(|day| calendar.has_day(*day)) else {
            return true;
        };
        let mut last = days.iter().rev().map(|day| day.open_time);
        let dated = last.next().map(|day| calendar.date_of(day));
        // Both are there, or the last row is older than either.
        if !(dated == Some(finished) || dated == Some(today))
            || last
                .next()
                .is_some_and(|day| grid.trading_day(day) >= finished)
        {
            return true;
        }
        let Some(halves) = self.half_hours_from(symbol, grid, finished, now) else {
            return false;
        };
        let made = |date| calendar.made(&halves, date);
        let (Some(done), current) = (made(finished), made(today)) else {
            return false;
        };
        // The day before says whether a future's days and half hours are one contract's. A pair has
        // no contracts, and its day differs from the half hours' by being London's.
        let apart = days
            .iter()
            .rev()
            .nth(1)
            .filter(|_| calendar.is_future)
            .and_then(|row| {
                Some(contracts_apart(
                    row,
                    &made(calendar.date_of(row.open_time))?,
                ))
            })
            .unwrap_or(0.0);
        // A pair's row can start over after its day opened, with only what traded from there.
        let parts: Option<Vec<Kline>> = (!calendar.is_future).then(|| {
            let opened = forex::day_open_ms(today);
            (1..=RESTART_HALF_HOURS)
                .filter_map(|n| {
                    let from = opened + n * Timeframe::MINUTE_30.nominal_ms();
                    let at = halves.partition_point(|half| half.open_time < from);
                    calendar.made(&halves[at..], today)
                })
                .collect()
        });
        let Some(held) = days
            .last()
            .and_then(|row| day_held(row, &done, current.as_ref(), parts.as_deref(), apart))
        else {
            return false;
        };
        // There is one: `held` is of it.
        let Some(row) = days.pop() else {
            return false;
        };
        match held {
            Held::Finished => {
                days.push(calendar.dated(row, finished));
                days.extend(current);
            }
            Held::Opened => days.extend([done, calendar.dated(row, today)]),
            Held::Begun => {
                days.push(done);
                days.extend(current);
            }
        }
        true
    }

    /// Yahoo gives a future's last finished day the volume of the day before it once the next
    /// session has opened, and corrects it later (seen 2026-12-07 on `ES=F`, `NQ=F`, `GC=F` and
    /// `CL=F`; a holiday's can stay). Two days do not trade the same number of contracts, so such
    /// a day's volume is added up from its half hours, which fall a few per cent short of a day's.
    /// Where Yahoo no longer serves them, or the request fails, the day stays as it came.
    fn replace_copied_volume(&self, symbol: &str, days: &mut [Kline], now: i64) {
        if DataSource::Yahoo.contract(symbol).is_none() {
            return;
        }
        let half_hour = Timeframe::MINUTE_30;
        let copies: Vec<usize> = (1..days.len())
            .filter(|&i| days[i].volume > 0.0 && days[i].volume == days[i - 1].volume)
            .collect();
        for i in copies {
            // The trading day opens at 17:00 New York the evening before its date.
            let date = days[i].open_time.div_euclid(DAY_MS);
            let (open, close) = (forex::day_open_ms(date), forex::day_open_ms(date + 1));
            let from = open - lead_ms(half_hour);
            if from < earliest_start_ms(half_hour, now) {
                continue;
            }
            let grid = DataSource::Yahoo.market_grid(symbol);
            let Ok(halves) = self.ask(symbol, half_hour, grid, from..close, close - 1) else {
                continue;
            };
            let traded: f64 = halves
                .iter()
                .filter(|bar| bar.open_time >= open && bar.open_time < close)
                .map(|bar| bar.volume)
                .sum();
            if traded > 0.0 {
                days[i].volume = traded;
            }
        }
    }

    /// A half day's last hour is Yahoo's hour from 12:30 to 13:30 stamped at the close, and holds
    /// the trading after it: `SPY` of 2026-11-27 has a high of 728.66 and a close of 728.255 where
    /// the half hour from 12:30 has 727.19 and 725.92, `AAPL` and `MSFT` likewise (measured
    /// 2026-12-14; a regular day's last hour is trimmed at 16:00 and whole). It is no hour of the
    /// session, so each one in Yahoo's half hours' reach is made from the half hours the grid
    /// keeps, as a fold would: open, high, low, close and volume. Older ones stay as Yahoo gave
    /// them, as does one whose request fails: the open is right and the rest carries what traded
    /// after the close (`SPY` close +2.3, high +1.5; `MSFT` +1.1), so a 2h, 3h or 4h candle that
    /// holds it does too. Nothing in Yahoo's answers separates the two, and an hour left out
    /// would leave a longer candle short of its last half hour with nothing to say so.
    fn rebuild_early_close_hours(&self, symbol: &str, grid: Grid, hours: &mut [Kline], now: i64) {
        if !is_session_share(symbol, grid) {
            return;
        }
        let half_hour = Timeframe::MINUTE_30;
        let reach = earliest_start_ms(half_hour, now) + lead_ms(half_hour);
        let cut_at_close = |hour: &Kline| {
            hour.open_time >= reach
                && hour.close_time + 1 < hour.open_time + Timeframe::HOUR_1.nominal_ms()
                && session::is_early_close(session::local_day(hour.open_time))
        };
        let (Some(first), Some(last)) = (
            hours.iter().position(cut_at_close),
            hours.iter().rposition(cut_at_close),
        ) else {
            return;
        };
        let (from, to) = (
            hours[first].open_time - lead_ms(half_hour),
            hours[last].close_time + 1,
        );
        let Ok(halves) = self.ask(symbol, half_hour, grid, from..to, to) else {
            return;
        };
        for hour in hours.iter_mut().filter(|hour| cut_at_close(hour)) {
            let parts: Vec<&Kline> = halves
                .iter()
                .filter(|half| {
                    half.open_time >= hour.open_time
                        && half.open_time <= hour.close_time
                        && grid.is_traded(half_hour, half.open_time)
                })
                .collect();
            let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
                continue;
            };
            hour.open = first.open;
            hour.close = last.close;
            hour.high = parts.iter().map(|half| half.high).fold(f64::MIN, f64::max);
            hour.low = parts.iter().map(|half| half.low).fold(f64::MAX, f64::min);
            hour.volume = parts.iter().map(|half| half.volume).sum();
        }
    }

    /// Yahoo's hour can say less volume than its half hours hold, or none. A future's hour after
    /// the daily break, 18:00 New York from Monday to Thursday, has none (measured 2026-12-14 on
    /// `NQ=F`, `ES=F`, `GC=F` and `CL=F`: 22 of 27 such hours in a month, `NQ=F` 3,105 and 4,754
    /// contracts in the half hours of one that says 0; its prices equal the half hours', the
    /// Sunday reopening and every other hour are whole). A thinly traded share's hour is short of
    /// them now and then, at 0 in most of those: `NEN` (a few hundred shares a day) in 11 of 59
    /// hours, `ESP` in 9 of 182, `RMCF` in 5 of 165, where the half hours add up closer to the
    /// day's own volume; a half day's last hour, which Yahoo stamps at the close, has none. A
    /// share that trades in thousands has none of this (`AAPL`, `SPY`, `BRK-B`, `GLDM`, `TSLA`,
    /// `PLUG`: equal to the unit, bar a few per cent on two hours of `SPY`).
    ///
    /// An hour that says 0 starts the repair: the hours from the first of them to the last are
    /// given the volume of their half hours where it is greater, which Yahoo serves for 59 days.
    /// An older hour stays as it came, so a longer candle there is short of volume; a share whose
    /// hours all have volume costs no second request. Where the request fails they all stay. A
    /// pair has no volume to put back.
    fn replace_missing_volume(&self, symbol: &str, grid: Grid, hours: &mut [Kline], now: i64) {
        let is_future = DataSource::Yahoo
            .contract(symbol)
            .is_some_and(|contract| contract.kind == ContractKind::Future);
        if !is_future && !is_session_share(symbol, grid) {
            return;
        }
        let half_hour = Timeframe::MINUTE_30;
        // The answer's first half hour is not to be trusted, so the request starts a lead before.
        let reach = earliest_start_ms(half_hour, now) + lead_ms(half_hour);
        let missing = |hour: &Kline| hour.volume == 0.0 && hour.open_time >= reach;
        let (Some(first), Some(last)) = (
            hours.iter().position(missing),
            hours.iter().rposition(missing),
        ) else {
            return;
        };
        let (from, to) = (
            hours[first].open_time - lead_ms(half_hour),
            hours[last].close_time + 1,
        );
        let Ok(halves) = self.ask(symbol, half_hour, grid, from..to, to) else {
            return;
        };
        for hour in &mut hours[first..=last] {
            // What the grid keeps of them: the close's own print (a half day's 13:00) is none.
            let traded: f64 = halves
                .iter()
                .filter(|half| {
                    half.open_time >= hour.open_time
                        && half.open_time <= hour.close_time
                        && grid.is_traded(half_hour, half.open_time)
                })
                .map(|half| half.volume)
                .sum();
            if traded > hour.volume {
                hour.volume = traded;
            }
        }
    }

    /// The bars of `bar` that open from `asked.start` and before `before`, as one request over
    /// `asked` answers them (what an answer holds beyond that is not counted by whoever pages),
    /// and where the bar ends that was left out for coming first, if one was.
    fn fetch_window(
        &self,
        symbol: &str,
        bar: Timeframe,
        grid: Grid,
        asked: Range<i64>,
        before: i64,
        now: i64,
    ) -> Result<(Vec<Kline>, Option<i64>), ProviderError> {
        let Range {
            start: start_ms,
            end: end_ms,
        } = asked;
        // Nothing but a weekend: no bar to ask for.
        if skip_weekend(grid, start_ms) >= end_ms {
            return Ok((Vec::new(), None));
        }
        let lead = lead_ms(bar);
        let wanted_from = start_ms - lead;
        let from = wanted_from.max(earliest_start_ms(bar, self.clock.now_ms()));
        let mut bars = self.ask(symbol, bar, grid, from..end_ms, before)?;
        let mut dropped_to = None;
        // A day opens here at its date's midnight, before the moment Yahoo stamps and picks it by,
        // so a day's answer is kept as it is.
        if lead > 0 {
            // Too near the end of Yahoo's reach for the lead: the first bar may be a wanted one,
            // and a longer candle that holds it is then not whole either.
            if from > wanted_from && !bars.is_empty() {
                let dropped = bars.remove(0);
                dropped_to = Some(dropped.open_time + bar.nominal_ms());
            } else if let Some(first) = bars.first_mut().filter(|bar| bar.open_time >= start_ms) {
                // No bar traded in the lead, so a wanted one came first.
                self.ask_again(symbol, bar, grid, first);
            }
            bars.retain(|candle| candle.open_time >= start_ms);
        }
        // Yahoo ends an answer with the price now, past `period2` too.
        bars.retain(|candle| candle.open_time < before);
        if lead > 0 {
            self.confirm_end(symbol, bar, grid, &mut bars, end_ms, now);
        }
        Ok((bars, dropped_to))
    }

    /// Drops the bars Yahoo made up at the end of an answer to a request up to `asked_to`: flat,
    /// with no volume, and missing from a longer answer that holds a later trade. A real one is in
    /// both. `now` is when the fetch began: a range that reaches it has nothing later to ask for.
    /// Without a longer answer to judge by, a refused or failed request included, they stay.
    fn confirm_end(
        &self,
        symbol: &str,
        bar: Timeframe,
        grid: Grid,
        bars: &mut Vec<Kline>,
        asked_to: i64,
        now: i64,
    ) {
        let quiet = bars.iter().rev().take_while(|bar| is_quiet(bar)).count();
        let Some(newest) = bars.last().filter(|_| quiet > 0).map(|bar| bar.open_time) else {
            return;
        };
        // One request reaches `long_lead_ms`, of which `lead_ms` is kept for what follows the
        // newest of them. A quiet bar further back than the rest of it stays.
        let oldest = newest - (long_lead_ms(bar) - lead_ms(bar));
        let sure = bars.len() - quiet;
        let first = sure + bars[sure..].partition_point(|bar| bar.open_time < oldest);
        let open = bars[first].open_time;
        let to = (open + long_lead_ms(bar)).min(now);
        // Less than a bar further holds nothing the first answer did not.
        if to < asked_to + bar.nominal_ms() {
            return;
        }
        let from = (open - bar.nominal_ms()).max(earliest_start_ms(bar, now));
        let Ok(longer) = self.ask(symbol, bar, grid, from..to, to) else {
            return;
        };
        // Only a trade shows what Yahoo made up: the price it appends is quiet too.
        let Some(traded) = longer.iter().rfind(|bar| !is_quiet(bar)) else {
            return;
        };
        let mut at = 0;
        bars.retain(|bar| {
            at += 1;
            at <= first
                || traded.open_time < bar.open_time
                || longer
                    .binary_search_by_key(&bar.open_time, |held| held.open_time)
                    .is_ok()
        });
    }

    /// Replaces `first` by the same bar from a request that starts long before it, if that answer
    /// holds a bar before it. With none (a market that did not trade, or was not yet listed) the
    /// bar stays as it came, and so it does when the request is refused or fails.
    fn ask_again(&self, symbol: &str, bar: Timeframe, grid: Grid, first: &mut Kline) {
        let open = first.open_time;
        let from = (open - long_lead_ms(bar)).max(earliest_start_ms(bar, self.clock.now_ms()));
        let Ok(answer) = self.ask(symbol, bar, grid, from..open + bar.nominal_ms(), open) else {
            return;
        };
        let at = answer.iter().position(|candle| candle.open_time == open);
        if let Some(at) = at.filter(|&at| at > 0) {
            *first = answer[at].clone();
        }
    }

    /// One request: Yahoo's bars from `asked.start` (a weekend's moved to its Monday) to
    /// `asked.end`, none of them stamped after `until`. A future is asked for at least
    /// [`FUTURE_SPAN_MS`], and what was not asked for is left out again.
    fn ask(
        &self,
        symbol: &str,
        bar: Timeframe,
        grid: Grid,
        asked: Range<i64>,
        until: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let start = skip_weekend(grid, asked.start);
        let end = period_end_ms(grid, asked.end);
        // Yahoo's suffix for a future, also one the list does not name.
        let from = if symbol.ends_with("=F") {
            let now = self.clock.now_ms();
            start.min((end.min(now) - FUTURE_SPAN_MS).max(earliest_start_ms(bar, now)))
        } else {
            start
        };
        let url = format!(
            "{CHART_URL}/{}?interval={}&period1={}&period2={}&includePrePost={}",
            path_segment(symbol),
            token(bar),
            from.div_euclid(1000),
            (end + 999).div_euclid(1000),
            grid == Grid::UsExtended,
        );
        let answer = self.send_answer(&url, Auth::Cookie)?;
        // A window with no bar (older than the listing) is an empty range, not a failure.
        if is_empty_range(answer.status, &answer.body) {
            return Ok(Vec::new());
        }
        if !(200..=299).contains(&answer.status) {
            return Err(ProviderError::http_with(
                DataSource::Yahoo,
                CHART_STATUSES,
                crate::ports::http::Error::Status(answer.status),
            ));
        }
        let mut bars = parse_bars(&answer.body, bar, until)?;
        if from < start {
            bars.retain(|candle| candle.open_time + bar.nominal_ms() > start);
        }
        Ok(bars)
    }
}

/// Drops the days at the end whose session has not opened. Yahoo sends a day from the pre-open
/// auction on, with the volume of the day before (seen 2026-12-28 on `RELIANCE.NS`, from 09:10
/// for a 09:15 open).
fn drop_unopened_days(symbol: &str, days: &mut Vec<Kline>, now: i64) {
    let Some(schedule) = DataSource::Yahoo.schedule(symbol) else {
        return;
    };
    while days
        .last()
        .is_some_and(|day| schedule.is_before_open(day.open_time, now))
    {
        days.pop();
    }
}

/// The trading days of a future or currency pair, and how one is made from half hours.
///
/// A future's exchange holiday has no day of its own: what trades then is the next day's
/// (Yahoo's row of 2026-11-27 opens where Wednesday evening did). The New York stock exchanges'
/// holidays stand for them.
struct ForexDays<'a> {
    symbol: &'a str,
    grid: Grid,
    is_future: bool,
}

impl<'a> ForexDays<'a> {
    /// `None` for any other market.
    fn of(symbol: &'a str, grid: Grid) -> Option<Self> {
        let contract = DataSource::Yahoo.contract(symbol)?;
        grid.is_forex_day().then(|| Self {
            symbol,
            grid,
            is_future: contract.kind == ContractKind::Future,
        })
    }

    fn has_day(&self, day: i64) -> bool {
        forex::is_trading_day(day) && !(self.is_future && session::is_holiday(day))
    }

    /// The date of the day that takes what trades at `t_ms`.
    fn date_of(&self, t_ms: i64) -> i64 {
        let mut day = self.grid.trading_day(t_ms);
        while !self.has_day(day) {
            day += 1;
        }
        day
    }

    fn dated(&self, mut day: Kline, date: i64) -> Kline {
        day.open_time = date * DAY_MS;
        day.close_time = close_ms(Timeframe::DAY_1, self.grid, day.open_time);
        day
    }

    /// The day `date` out of `halves`; `None` where none of them is its.
    fn made(&self, halves: &[Kline], date: i64) -> Option<Kline> {
        // A future is shut from 17:00 to 18:00, but Yahoo has a half hour of a few late
        // contracts there on some days (`ES=F` on 2026-12-15: 6 at 6963.75).
        let mut parts = halves.iter().filter(|half| {
            self.grid.trades_at(half.open_time) && self.date_of(half.open_time) == date
        });
        let mut day = parts.next()?.clone();
        parts.for_each(|half| day.absorb(half));
        if !DataSource::Yahoo.provides_volume(self.symbol, Timeframe::DAY_1) {
            day.volume = 0.0;
        }
        Some(self.dated(day, date))
    }
}

/// The day the last row of Yahoo's evening answer holds.
enum Held {
    /// The one that finished.
    Finished,
    /// The one that opened this evening.
    Opened,
    /// A part of the one that opened: the row started over after it did.
    Begun,
}

/// How far Yahoo's day `row` lies from the same day made of half hours, `made`. Around a roll its
/// days stay on the expiring contract while its half hours are the next one's, and then both ends
/// are off the same way: the smaller difference counts, and none where they disagree.
fn contracts_apart(row: &Kline, made: &Kline) -> f64 {
    let (high, low) = (row.high - made.high, row.low - made.low);
    if high * low <= 0.0 {
        0.0
    } else if high.abs() < low.abs() {
        high
    } else {
        low
    }
}

/// Which day `row` holds, held against the day that finished, `done`, and the one that opened
/// this evening, `current` (absent before its first half hour); `None` when it cannot be told.
/// Each is tried as it is and moved by how far `apart` the contracts were the day before, since
/// Yahoo's days may have rolled since. It is the new day's row where its high and low are that
/// session's, to within an eighth of the finished day's range.
///
/// A pair's row can also hold only a part of the new day: it starts again at 23:00 UTC, an hour
/// or two after its day opened (measured 2026-12-30). `parts` are the new session from each half
/// hour a row can start over at, `None` for a future. Such a row lies inside the new session's
/// prices and not at the finished day's, and is smaller than half the finished day's range or has
/// the high and low of one of them.
///
/// Else it is the finished day's if its high and low are that day's, or it spans at least half
/// that day's range.
fn day_held(
    row: &Kline,
    done: &Kline,
    current: Option<&Kline>,
    parts: Option<&[Kline]>,
    apart: f64,
) -> Option<Held> {
    let range = done.high - done.low;
    let off_by =
        |day: &Kline, by: f64| (row.high - day.high - by).abs() + (row.low - day.low - by).abs();
    let off = |day: &Kline| off_by(day, 0.0).min(off_by(day, apart));
    let near = |day: &Kline| off(day) <= range / 8.0;
    let spans_half = row.high - row.low >= range / 2.0;
    let begun = |current: &Kline| {
        parts.is_some_and(|parts| {
            !near(done)
                && row.high <= current.high + range / 8.0
                && row.low >= current.low - range / 8.0
                && (!spans_half || parts.iter().any(near))
        })
    };
    if current.is_some_and(|current| near(current) && off(current) < off(done)) {
        Some(Held::Opened)
    } else if current.is_some_and(begun) {
        Some(Held::Begun)
    } else {
        (near(done) || spans_half).then_some(Held::Finished)
    }
}

/// Whether `symbol` is a share or ETF shown on its regular session, whose hours are Yahoo's own
/// (`DataSource::own_natives`).
fn is_session_share(symbol: &str, grid: Grid) -> bool {
    grid == Grid::UsEquities && DataSource::Yahoo.has_extended_hours(symbol)
}

/// The `period2` of a request up to `end_ms`. On a half day, a US share's request that ends at the
/// 13:00 close or just after it, extended hours or not, has the prints after the close folded into
/// its last bar (measured 2026-12-25, `BRK-B` of 12-24: the half hour from 12:30 says 576,350
/// shares and a high of 588.50 for 118,316 and 587.83, at 1m, 5m, 30m and 1h alike; 12 of 40 large
/// shares did, all listed on the NYSE). Fifteen minutes later they are bars of their own; half an
/// hour is asked, which a regular-session grid drops and `until` keeps out of the rest.
fn period_end_ms(grid: Grid, end_ms: i64) -> i64 {
    const CLEAR_MS: i64 = 30 * 60_000;
    let day = session::local_day(end_ms);
    if matches!(grid, Grid::UsEquities | Grid::UsExtended) && session::is_early_close(day) {
        let close = session::Exchanges::UnitedStates.close_ms(day);
        if (close..close + CLEAR_MS).contains(&end_ms) {
            return close + CLEAR_MS;
        }
    }
    end_ms
}

/// Whether `bar` came with a price and no open, high or low.
fn is_priceless(bar: &Kline) -> bool {
    bar.open == 0.0 && bar.high == 0.0 && bar.low == 0.0
}

/// Whether nothing traded in `bar` and its price did not move: a quiet minute, or one Yahoo made up.
fn is_quiet(bar: &Kline) -> bool {
    bar.volume == 0.0 && bar.open == bar.high && bar.high == bar.low && bar.low == bar.close
}

/// Bars Yahoo answered, oldest first.
struct Bars {
    bars: Vec<Kline>,
    /// From when on none is missing or partial: where they were asked from, or the end of a bar
    /// left out for coming first. A longer candle that opens before it is a fragment.
    whole_from: i64,
}

/// Where a bar of `timeframe` that opens at `open_ms` ends: a millisecond before the next opens. On
/// a share's session the last hour is cut at the close (16:00, or 13:00 on a half day), as the grid
/// cuts the buckets of the folds.
fn close_ms(timeframe: Timeframe, grid: Grid, open_ms: i64) -> i64 {
    let nominal = open_ms + timeframe.nominal_ms() - 1;
    if timeframe.is_intraday() && grid == Grid::UsEquities {
        // A moment outside the session (the price Yahoo appends after the close) has no cut.
        let cut = grid.next_bucket_start_ms(timeframe, open_ms) - 1;
        if cut >= open_ms {
            cut.min(nominal)
        } else {
            nominal
        }
    } else {
        nominal
    }
}

/// Where Yahoo's bar stamped `stamp_ms` opens here: an intraday bar where it is stamped, a day's at
/// the UTC midnight of its trading date. Yahoo stamps a US stock's day at the session's open, 09:30
/// New York; a Saudi share's at its open, 10:00 in Riyadh, which is its zone's day; a European
/// listing's at its local midnight; a future's at midnight New York of the
/// date, 09:30 on a short day; and a currency pair's at midnight UTC, which is its trading date.
///
/// While a session trades, Yahoo ends an intraday answer with the price now, stamped at the moment
/// it was read (not on a bar's boundary) with no volume. It is the forming bar's only figure, so it
/// is put in the bar it falls in, and the next answer's finished bar takes its place.
fn open_ms(timeframe: Timeframe, grid: Grid, symbol: &str, stamp_ms: i64) -> i64 {
    if timeframe.is_intraday() && grid == Grid::UsEquities {
        // A share's hour runs from 09:30 and its last is a half hour, so Yahoo's stamps are put
        // in the bucket the session grid says (flooring 10:30 to the hour would be 10:00). On a
        // half day Yahoo stamps the last hour at the close, 13:00, though it holds the half hour
        // from 12:30: that is the bucket the close's own moment falls in (measured 2026-12-14,
        // five half days in two years of `AAPL` and `SPY`).
        grid.bucket_start_ms(timeframe, stamp_ms)
    } else if let Grid::Zoned(zone) = grid
        && zone.intraday_from_ms != 0
        && timeframe.is_intraday()
    {
        // Cut from the session's open, not the clock hour.
        grid.bucket_start_ms(timeframe, stamp_ms)
    } else if timeframe.is_intraday() {
        stamp_ms - stamp_ms.rem_euclid(timeframe.nominal_ms())
    } else if grid == Grid::WeekdayUtc {
        degenview_market_core::market::yahoo_listing::day_open_ms(symbol, stamp_ms)
            .unwrap_or(stamp_ms)
    } else if matches!(grid, Grid::Zoned(_)) {
        // Stamped at the session's open (10:00 in Riyadh); the bucket is the zone's own day.
        grid.bucket_start_ms(timeframe, stamp_ms)
    } else if grid.is_forex_day() {
        grid.dated_ms(stamp_ms)
    } else {
        session::local_day(stamp_ms) * DAY_MS
    }
}

/// Yahoo stamps `^VIX`'s closing value at the very moment its day shuts (seen on a half day:
/// 13:15, one price, which its daily candle closes at). No candle opens there, so it closes the
/// day's last one, as TradingView's does from 30 minutes up, and where the answer does not hold
/// that candle (it appends the value to a range that ends mid session) it is left out. Below 30
/// minutes TradingView draws a candle of its own for it; Yahoo's past full days carry no such
/// value, so none is drawn here.
fn take_closing_print(bars: &mut Vec<Kline>, length: Timeframe, grid: Grid) {
    if grid != Grid::CboeFull {
        return;
    }
    let mut kept: Vec<Kline> = Vec::with_capacity(bars.len());
    for bar in bars.drain(..) {
        let close = grid.day_close_ms(session::local_day(bar.open_time));
        if bar.open_time != close {
            kept.push(bar);
        } else if let Some(last) = kept
            .last_mut()
            .filter(|last| last.open_time == close - length.nominal_ms())
        {
            last.high = last.high.max(bar.high);
            last.low = last.low.min(bar.low);
            last.close = bar.close;
        }
    }
    *bars = kept;
}

/// What becomes of the price Yahoo stamps where a session of `symbol` shuts: its listing's rule,
/// and an Indian index's is its shares'.
fn closing_print(symbol: &str) -> ClosingPrint {
    if let Some(listing) = yahoo_listing::find(symbol) {
        return listing.closing_print;
    }
    match index::find(symbol).map(|index| index.hours) {
        Some(IndexHours::Nse) => ClosingPrint::LeftOut,
        _ => ClosingPrint::Absent,
    }
}

/// Yahoo stamps one more price at the moment a session of `schedule` shuts
/// ([`ClosingPrint::Closes`]: a Saudi one, 15:00 in Riyadh), with no
/// volume (measured 2026-12-15, `2222.SR`: 1m, 5m and 30m answers all end with one, a flat bar
/// holding the closing price its daily bar closes at). No candle opens there, so it closes the
/// session's last one, as for `^VIX`; where the answer holds no such candle it is left out.
fn take_session_close_print(bars: &mut Vec<Kline>, length: Timeframe, schedule: &Schedule) {
    let mut kept: Vec<Kline> = Vec::with_capacity(bars.len());
    for bar in bars.drain(..) {
        if !schedule.is_close(bar.open_time) {
            kept.push(bar);
        } else if let Some(last) = kept
            .last_mut()
            .filter(|last| last.open_time == bar.open_time - length.nominal_ms())
        {
            last.high = last.high.max(bar.high);
            last.low = last.low.min(bar.low);
            last.close = bar.close;
        }
    }
    *bars = kept;
}

/// `{"chart":{"result":[{"timestamp":[…],"indicators":{"quote":[{"open":[…],…}]}}],"error":null}}`.
/// A row with a missing price is left out, its neighbours kept, as is one stamped after `until`
/// (one at `until` may be the closing value of the candle before it).
fn parse_bars(body: &str, length: Timeframe, until: i64) -> Result<Vec<Kline>, ProviderError> {
    let value = json(body)?;
    let chart = value
        .get("chart")
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no chart"))?;
    if let Some(error) = chart.get("error").filter(|error| !error.is_null()) {
        return Err(api_error(error));
    }
    let Some(result) = chart.pointer("/result/0") else {
        return Ok(Vec::new());
    };
    // Which market this is, before its prices are taken for dollars on the New York session.
    let meta = |name: &str| {
        result
            .pointer(&format!("/meta/{name}"))
            .and_then(Value::as_str)
    };
    let symbol = listed_name(meta("symbol").unwrap_or_default());
    if !is_charted(
        symbol,
        meta("exchangeName"),
        meta("instrumentType"),
        meta("currency"),
    ) {
        return Err(ProviderError::new(
            DataSource::Yahoo,
            ErrorKind::UnknownSymbol,
        ));
    }
    let stamps = result
        .get("timestamp")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let column = |name: &str| {
        result
            .pointer(&format!("/indicators/quote/0/{name}"))
            .and_then(Value::as_array)
    };
    let (open, high, low, close, volume) = (
        column("open"),
        column("high"),
        column("low"),
        column("close"),
        column("volume"),
    );
    let at = |column: Option<&Vec<Value>>, row: usize| column?.get(row)?.as_f64();
    // Some indices carry another market's turnover, or part of it, and a currency pair has none:
    // none is drawn for them.
    let has_volume = DataSource::Yahoo.provides_volume(symbol, length);
    let grid = DataSource::Yahoo.market_grid(symbol);
    // The exchange whose closing price Yahoo stamps as a row of its own, and what becomes of it.
    let print = closing_print(symbol);
    let prints_close = DataSource::Yahoo
        .schedule(symbol)
        .filter(|_| length.is_intraday() && print != ClosingPrint::Absent);
    let mut out = Vec::with_capacity(stamps.len());
    for (row, stamp) in stamps.iter().enumerate() {
        let (Some(stamp), Some(o), Some(h), Some(l), Some(c)) = (
            stamp.as_i64(),
            at(open, row),
            at(high, row),
            at(low, row),
            at(close, row),
        ) else {
            continue;
        };
        let stamped = stamp * 1000;
        // Left where it is stamped, to be told apart below: a session that ends inside a bucket
        // (India's 15:30, in the hour from 15:15) would otherwise take it for a trade.
        let opened = if prints_close.is_some_and(|schedule| schedule.is_close(stamped)) {
            stamped
        } else {
            open_ms(length, grid, symbol, stamped)
        };
        if opened > until {
            continue;
        }
        out.push(Kline {
            open_time: opened,
            close_time: close_ms(length, grid, opened),
            open: price(symbol, o),
            high: price(symbol, h),
            low: price(symbol, l),
            close: price(symbol, c),
            volume: at(volume, row).filter(|_| has_volume).unwrap_or(0.0),
        });
    }
    if length.is_intraday() {
        take_closing_print(&mut out, length, grid);
        match (print, prints_close) {
            (ClosingPrint::Closes, Some(schedule)) => {
                take_session_close_print(&mut out, length, schedule);
            }
            (ClosingPrint::LeftOut, Some(schedule)) => {
                out.retain(|bar| !schedule.is_close(bar.open_time));
            }
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::clock::Clock;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::CandleRequest;
    use crate::yahoo::tests::{DAYS, MINUTES, venue};
    use degenview_market_core::VenueSymbol;
    use std::time::Duration;

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Yahoo, text)
    }

    /// As Yahoo answered `^NSEI` on 24 December 2026: hours stamped from 09:15 in Mumbai, and a
    /// flat row at the 15:30 close that no candle takes: TradingView's hour from 15:15 closes at
    /// the last trade, 25,263.65 that day where the row says 25,280.40.
    #[test]
    fn an_indian_hour_runs_from_the_open_and_leaves_the_closing_print_out() {
        // 14:15, 15:15 and 15:30 in Mumbai.
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"^NSEI","exchangeName":"NSI",
            "instrumentType":"INDEX","currency":"INR"},"timestamp":[1798101900,1798105500,1798106400],
            "indicators":{"quote":[{"open":[10,11,13],"high":[12,12,13],"low":[9,10,13],
            "close":[11,12,13],"volume":[0,0,0]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::HOUR_1, i64::MAX).expect("bars");
        let opens: Vec<i64> = bars.iter().map(|bar| bar.open_time).collect();
        assert_eq!(opens, [1_798_101_900_000, 1_798_105_500_000]);
        assert_eq!((bars[1].high, bars[1].close), (12.0, 12.0));
    }

    #[test]
    fn the_price_now_of_an_indian_market_opens_no_candle_off_the_grid() {
        // 11:15, then the price at 11:47:13 in Mumbai, which no row of Yahoo's has a candle for.
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"^NSEI","exchangeName":"NSI",
            "instrumentType":"INDEX","currency":"INR"},"timestamp":[1798091100,1798093033],
            "indicators":{"quote":[{"open":[10,14],"high":[12,14],"low":[9,14],
            "close":[11,14],"volume":[0,0]}]}}],"error":null}}"#;
        for (length, forming) in [
            (Timeframe::MINUTE_5, 1_798_092_900_000_i64),
            (Timeframe::MINUTE_30, 1_798_092_900_000),
            // The same hour as 11:15's row, which the fetch keeps one of.
            (Timeframe::HOUR_1, 1_798_091_100_000),
        ] {
            let bars = parse_bars(body, length, i64::MAX).expect("bars");
            assert_eq!(bars[1].open_time, forming, "{length}");
        }
    }

    #[test]
    fn a_day_is_no_candle_before_its_session_opens() {
        // Monday's and Tuesday's rows of an Indian share, each stamped at 09:15 in Mumbai. Yahoo
        // sends Tuesday's from 09:00 on, with Monday's volume.
        let monday = Rig::NOON - 12 * 3_600_000 + 225 * 60_000;
        let tuesday = monday + DAY_MS;
        let rows = [(monday, 1.0, 500), (tuesday, 1.0, 500)];
        let body = answered("RELIANCE.NS", "NSI", "EQUITY", &rows).replace("USD", "INR");
        for (before_open_min, days) in [(5, 1), (0, 2)] {
            let rig = Rig::new();
            let now = tuesday - before_open_min * 60_000;
            rig.clock
                .advance(std::time::Duration::from_millis((now - Rig::NOON) as u64));
            rig.http.on("/v8/finance/chart/RELIANCE.NS?", &body);
            let bars = venue(&rig).fetch_candles(&CandleRequest::between(
                &symbol("RELIANCE.NS"),
                Timeframe::DAY_1,
                monday - DAY_MS,
                tuesday + DAY_MS,
                10,
            ));
            eprintln!("{:?}", rig.http.urls());
            let bars = bars.expect("bars");
            assert_eq!(
                bars.len(),
                days,
                "{before_open_min} minutes before the open"
            );
        }
    }

    #[test]
    fn a_row_with_no_price_is_left_out_and_its_neighbours_kept() {
        let bars = parse_bars(MINUTES, Timeframe::MINUTE_5, i64::MAX).expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].open_time, 1_794_580_200_000);
        assert_eq!(bars[0].close_time, 1_794_580_200_000 + 300_000 - 1);
        assert_eq!(
            (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
            (100.0, 101.0, 99.0, 100.5)
        );
        assert_eq!(bars[0].volume, 1000.0);
        // A null volume is none traded.
        assert_eq!(bars[1].volume, 0.0);
    }

    #[test]
    fn the_price_now_that_ends_an_intraday_answer_is_the_forming_bar_not_a_bar_of_its_own() {
        // 1796222829 is nine seconds into the minute that opens at 1796222820.
        let body = r#"{"chart":{"result":[{"meta":{"currency":"USD","exchangeName":"NMS",
        "instrumentType":"EQUITY"},"timestamp":[1796222760,1796222829],
        "indicators":{"quote":[{"open":[350.12,350.99],"high":[350.87,350.99],"low":[350.12,350.99],
        "close":[350.795,350.99],"volume":[151098,0]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::MINUTE_1, i64::MAX).expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[1].open_time, 1_796_222_820_000);
        assert_eq!(bars[1].close_time, 1_796_222_820_000 + 60_000 - 1);
        assert_eq!(bars[1].close, 350.99);
        assert_eq!(bars[0].open_time % 60_000, 0);
    }

    #[test]
    fn a_days_bar_opens_at_the_utc_midnight_of_its_trading_date() {
        let bars = parse_bars(DAYS, Timeframe::DAY_1, i64::MAX).expect("bars");
        // Stamped 09:30 New York on 2026-11-13, 14:30 UTC.
        assert_eq!(bars[2].open_time, 1_794_528_000_000);
        assert_eq!(bars[0].open_time % DAY_MS, 0);
        assert_eq!(bars[0].close_time, bars[0].open_time + DAY_MS - 1);
    }

    #[test]
    fn a_paris_etf_daily_bar_uses_its_local_trading_date() {
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"DCAM.PA","currency":"EUR",
        "exchangeName":"PAR","instrumentType":"ETF","dataGranularity":"1d"},
        "timestamp":[1767567600],"indicators":{"quote":[{"open":[10.0],"high":[11.0],
        "low":[9.0],"close":[10.5],"volume":[1000]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::DAY_1, i64::MAX).expect("bars");
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].open_time, 1_767_571_200_000);
    }

    /// `2222.SR` as Yahoo answered on 2026-12-15 (prices of its 12-14 and 12-15 sessions): days are
    /// stamped at the session's open, 10:00 in Riyadh, and belong to the zone's own day.
    #[test]
    fn a_saudi_days_bar_opens_at_midnight_in_riyadh() {
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"2222.SR","currency":"SAR",
        "exchangeName":"SAU","instrumentType":"EQUITY","dataGranularity":"1d"},
        "timestamp":[1797231600,1797318000],"indicators":{"quote":[{"open":[26.54,26.32],
        "high":[26.62,26.4],"low":[26.32,26.0],"close":[26.44,26.1],
        "volume":[3930861,8952668]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::DAY_1, i64::MAX).expect("bars");
        // Monday 14 and Tuesday 15 December at 00:00 in Riyadh, 21:00 UTC the evening before.
        assert_eq!(bars[0].open_time, 1_797_206_400_000 - 3 * 3_600_000);
        assert_eq!(bars[1].open_time, bars[0].open_time + DAY_MS);
        assert_eq!(bars[0].close_time, bars[1].open_time - 1);
        assert_eq!(bars[1].close, 26.1);
        assert_eq!(bars[1].volume, 8_952_668.0);
    }

    /// `ECOPETROL.CL` as Yahoo answers its days: stamped 09:30 New York (14:30 UTC in December),
    /// the same instant as 09:30 in Bogotá; the day is the Bogotá date's midnight.
    #[test]
    fn a_colombian_days_bar_opens_at_midnight_in_bogota() {
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"ECOPETROL.CL","currency":"COP",
        "exchangeName":"BVC","instrumentType":"EQUITY","dataGranularity":"1d"},
        "timestamp":[1797258600,1797345000],"indicators":{"quote":[{"open":[2245,2240],
        "high":[2250,2255],"low":[2230,2235],"close":[2240,2250],
        "volume":[9830567,20015813]}]}}],"error":null}}"#;
        let bars = parse_bars(body, Timeframe::DAY_1, i64::MAX).expect("bars");
        // Monday 14 and Tuesday 15 December at 00:00 in Bogotá, 05:00 UTC (14:30 UTC is 09:30).
        let monday = degenview_market_core::calendar::days_from_civil(2026, 12, 14) * DAY_MS;
        assert_eq!(bars[0].open_time, monday + 5 * 3_600_000);
        assert_eq!(bars[1].open_time, bars[0].open_time + DAY_MS);
        assert_eq!(bars[0].close_time, bars[1].open_time - 1);
        assert_eq!(bars[1].close, 2250.0);
        assert_eq!(bars[1].volume, 20_015_813.0);
    }

    /// The last rows of `2222.SR`'s 30 minute answer: the session's last half hour from 11:30 UTC,
    /// and a flat row with no volume stamped at 12:00 UTC, 15:00 in Riyadh, where the session shuts.
    fn saudi_half_hours(print: f64) -> String {
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"2222.SR","currency":"SAR",
            "exchangeName":"SAU","instrumentType":"EQUITY","dataGranularity":"30m"}},
            "timestamp":[1797332400,1797334200,1797336000],"indicators":{{"quote":[{{
            "open":[26.08,26.04,{print}],"high":[26.1,26.1,{print}],"low":[26.0,26.02,{print}],
            "close":[26.1,26.1,{print}],"volume":[1040329,549570,0]}}]}}}}],"error":null}}}}"#
        )
    }

    #[test]
    fn the_price_stamped_at_a_saudi_close_ends_the_last_candle_of_the_session() {
        let bars =
            parse_bars(&saudi_half_hours(26.12), Timeframe::MINUTE_30, i64::MAX).expect("bars");
        assert_eq!(bars.len(), 2, "no candle opens at the close");
        let last = &bars[1];
        assert_eq!(last.open_time, 1_797_334_200_000);
        assert_eq!(
            (last.open, last.high, last.low, last.close),
            (26.04, 26.12, 26.02, 26.12)
        );
        assert_eq!(last.volume, 549_570.0);
        // As measured, the print equals the last price: nothing moves.
        let bars =
            parse_bars(&saudi_half_hours(26.1), Timeframe::MINUTE_30, i64::MAX).expect("bars");
        assert_eq!((bars[1].high, bars[1].close), (26.1, 26.1));
    }

    #[test]
    fn a_saudi_closing_print_with_no_candle_before_it_is_left_out() {
        let mut bars = vec![Kline {
            open_time: 1_797_336_000_000,
            close_time: 1_797_336_000_000 + 1_800_000 - 1,
            open: 26.1,
            high: 26.1,
            low: 26.1,
            close: 26.1,
            volume: 0.0,
        }];
        take_session_close_print(
            &mut bars,
            Timeframe::MINUTE_30,
            &degenview_market_core::market::schedule::TADAWUL,
        );
        assert!(bars.is_empty());
    }

    #[test]
    fn a_listed_index_is_charted_and_one_with_no_volume_of_its_own_reports_none() {
        let body = |symbol: &str, kind: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
                "exchangeName":"SNP","instrumentType":"{kind}"}},"timestamp":[1794580200],
                "indicators":{{"quote":[{{"open":[1],"high":[2],"low":[1],"close":[2],
                "volume":[500]}}]}}}}],"error":null}}}}"#
            )
        };
        let volume = |symbol: &str| {
            parse_bars(&body(symbol, "INDEX"), Timeframe::DAY_1, i64::MAX).expect("bars")[0].volume
        };
        assert_eq!(volume("^GSPC"), 500.0);
        assert_eq!(volume("^RUT"), 0.0);
        // The Nasdaq 100's daily figure is the Composite's: only its intraday bars keep theirs.
        assert_eq!(volume("^NDX"), 0.0);
        assert_eq!(
            parse_bars(&body("^NDX", "INDEX"), Timeframe::MINUTE_30, i64::MAX).expect("bars")[0]
                .volume,
            500.0
        );
        // Other hours, so not listed; and a listed symbol that is not what the list says.
        for (symbol, kind) in [("^TNX", "INDEX"), ("^GSPC", "EQUITY")] {
            assert_eq!(
                parse_bars(&body(symbol, kind), Timeframe::DAY_1, i64::MAX)
                    .unwrap_err()
                    .kind,
                ErrorKind::UnknownSymbol,
                "{symbol} {kind}"
            );
        }
    }

    /// A chart answer for `symbol`, a market of `kind` priced in `currency`, one bar to a stamp.
    fn market_body(symbol: &str, kind: &str, currency: &str, stamps: &[i64]) -> String {
        let column = |value: &str| vec![value; stamps.len()].join(",");
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"{currency}",
            "exchangeName":"CMX","instrumentType":"{kind}"}},"timestamp":[{}],
            "indicators":{{"quote":[{{"open":[{}],"high":[{}],"low":[{}],"close":[{}],
            "volume":[{}]}}]}}}}],"error":null}}}}"#,
            stamps
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(","),
            column("10"),
            column("12"),
            column("9"),
            column("11"),
            column("500"),
        )
    }

    /// Bars of `symbol` with these stamps (seconds) and volumes.
    fn volume_body(symbol: &str, bars: &[(i64, u32)]) -> String {
        let list = |item: &dyn Fn(&(i64, u32)) -> String| {
            bars.iter().map(item).collect::<Vec<_>>().join(",")
        };
        let price = list(&|_| "10".into());
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
            "exchangeName":"CME","instrumentType":"FUTURE"}},"timestamp":[{}],
            "indicators":{{"quote":[{{"open":[{price}],"high":[{price}],"low":[{price}],
            "close":[{price}],"volume":[{}]}}]}}}}],"error":null}}}}"#,
            list(&|bar| bar.0.to_string()),
            list(&|bar| bar.1.to_string()),
        )
    }

    /// Yahoo hands a future's Friday the volume of its Thursday once Sunday's session has opened:
    /// the day's own half hours are added up in its place, those of its trading day only, which
    /// opens at 17:00 New York the evening before.
    #[test]
    fn a_day_with_the_volume_of_the_day_before_takes_its_half_hours() {
        // 11, 12 and 13 November 2026, stamped at midnight New York.
        let days = volume_body(
            "ES=F",
            &[
                (1_794_373_200, 100),
                (1_794_459_600, 700),
                (1_794_546_000, 700),
            ],
        );
        // 16:30 and 17:00 New York on the 12th, and 10:00 on the 13th.
        let halves = volume_body(
            "ES=F",
            &[
                (1_794_519_000, 9),
                (1_794_520_800, 300),
                (1_794_582_000, 450),
            ],
        );
        for (answered, volume) in [(true, 750.0), (false, 700.0)] {
            let rig = Rig::new();
            rig.http.on("interval=1d&", &days);
            if answered {
                rig.http.on("interval=30m&", &halves);
            }
            let got = venue(&rig)
                .fetch_candles(&CandleRequest::latest(&symbol("ES=F"), Timeframe::DAY_1, 1))
                .expect("days");
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].volume, volume);
        }
    }

    /// A day as the evening tests tell them apart: its date, prices and volume.
    type Day = (i64, [f64; 4], f64);

    /// The days of `market` (symbol, exchange, currency) at `now_s`, where Yahoo answers `rows`
    /// for them and `halves` for their half hours (`None`: the request fails), and how many
    /// requests were made.
    fn evening_days(
        market: (&str, &str, &str),
        now_s: i64,
        rows: &[PricedRow],
        halves: Option<&[PricedRow]>,
    ) -> (Vec<Day>, usize) {
        let (text, exchange, currency) = market;
        let rig = Rig::new();
        let wait = now_s * 1_000 - rig.clock.now_ms();
        rig.clock
            .advance(Duration::from_millis(wait.unsigned_abs()));
        let kind = if text.ends_with("=X") {
            "CURRENCY"
        } else {
            "FUTURE"
        };
        let answer =
            |rows: &[PricedRow]| priced_as(text, exchange, kind, rows).replace("USD", currency);
        rig.http.on("interval=1d&", &answer(rows));
        // Twice: a fetch can ask for them for a price-only row and again for the evening.
        for halves in halves.into_iter().cycle().take(2) {
            rig.http.on("interval=30m&", &answer(halves));
        }
        let days = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol(text), Timeframe::DAY_1, 9))
            .expect("days");
        let urls = rig.http.urls();
        for url in urls.iter().filter(|url| url.contains("interval=30m")) {
            let stamp = |name: &str| -> i64 {
                let value = url
                    .split(name)
                    .nth(1)
                    .and_then(|rest| rest.split('&').next());
                value.and_then(|value| value.parse().ok()).expect("stamp")
            };
            let span_ms = (stamp("period2=") - stamp("period1=")) * 1_000;
            assert!(
                !text.ends_with("=F") || span_ms >= FUTURE_SPAN_MS,
                "Yahoo answers no bar: {url}"
            );
        }
        let days = days
            .iter()
            .map(|day| {
                let prices = [day.open, day.high, day.low, day.close];
                (day.open_time / DAY_MS, prices, day.volume)
            })
            .collect();
        (days, rig.http.urls().len())
    }

    const GOLD: (&str, &str, &str) = ("GC=F", "CMX", "USD");

    /// `GC=F` on the evening of Wednesday 23 December 2026, 18:40 New York: Yahoo's row of the
    /// 23rd holds the session that opened at 18:00, which is Thursday's (its half hours here are
    /// a few of the day's).
    #[test]
    fn the_session_that_opens_in_the_evening_is_the_next_day_and_the_finished_one_stays() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        let tuesdays = (tuesday, [3635.6, 3646.4, 3583.9, 3607.3], 90_000);
        let evening = 1_798_066_800;
        let halves = [
            // 16:30 on Tuesday, then Wednesday's from 18:00 the evening before to 16:30.
            (evening - 95_400, [3608.0, 3609.0, 3606.0, 3607.3], 900),
            (evening - 86_400, [3616.1, 3620.0, 3612.0, 3615.0], 2_000),
            (evening - 40_000, [3615.0, 3628.6, 3581.6, 3626.0], 70_000),
            (evening - 5_400, [3638.2, 3642.2, 3637.0, 3641.4], 958),
        ];
        // A few late contracts in the hour the market is shut, and the new session.
        let late = (evening - 3_600, [3650.0, 3650.0, 3650.0, 3650.0], 6);
        let opened = [
            late,
            (evening, [3641.6, 3644.3, 3635.8, 3640.7], 1_198),
            (evening + 1_800, [3640.7, 3641.7, 3640.7, 3641.0], 100),
        ];
        let all = [&halves[..], &opened[..]].concat();
        let days = |now, last, halves| evening_days(GOLD, now, &[tuesdays, last], halves);
        let date = |stamp: i64| stamp / 86_400;
        let first = (date(tuesday), tuesdays.1, 90_000.0);
        let thursday = date(wednesday) + 1;
        let now = evening + 2_400;
        let finished = [3616.1, 3642.2, 3581.6, 3641.4];
        let made = (date(wednesday), finished, 72_958.0);

        // Yahoo's row holds the new session, stamped as Wednesday's or with its last trade's time.
        let new_session = [3641.6, 3644.3, 3635.8, 3641.0];
        for stamp in [wednesday, evening + 2_300] {
            let (got, _) = days(now, (stamp, new_session, 1_375), Some(&all[..]));
            assert_eq!(got, [first, made, (thursday, new_session, 1_375.0)]);
        }
        // Its row still holds Wednesday, though the new session has traded: the day keeps Yahoo's
        // own figures, its settlement and volume included.
        let settled = [3616.1, 3642.2, 3581.6, 3618.6];
        for stamp in [wednesday, evening + 2_300] {
            let (got, _) = days(now, (stamp, settled, 80_442), Some(&all[..]));
            let new_day = (thursday, [3641.6, 3644.3, 3635.8, 3641.0], 1_298.0);
            assert_eq!(got, [first, (date(wednesday), settled, 80_442.0), new_day]);
        }
        // The row is already the new session's, but no half hour of it is there to tell by.
        let (got, _) = days(now, (wednesday, new_session, 1_375), Some(&halves[..]));
        assert_eq!(got, [first, (date(wednesday), new_session, 1_375.0)]);

        // Nothing has traded since the day ended, so its row is still the day's.
        let whole = (wednesday, finished, 80_442);
        let as_it_came = [first, (date(wednesday), finished, 80_442.0)];
        let with_late = [&halves[..], &[late]].concat();
        for halves in [&halves[..], &with_late[..]] {
            let (got, _) = days(evening + 600, whole, Some(halves));
            assert_eq!(got, as_it_came);
        }
        // Still in the day itself, shut after it, and the next morning, when a day without a row
        // is one Yahoo skips: nothing more is asked.
        for now in [evening - 7_200, evening - 1_800, evening + 12 * 3_600] {
            assert_eq!(days(now, whole, None), (as_it_came.to_vec(), 1));
        }
        // The half hours cannot be had: the days are as they came.
        let (got, _) = days(now, (wednesday, new_session, 1_375), None);
        assert_eq!(got, [first, (date(wednesday), new_session, 1_375.0)]);
    }

    /// A price-only row days back and an evening row that holds one of two days: the first is
    /// made from its half hours and the second is still told apart, however it is stamped.
    #[test]
    fn an_old_priceless_row_leaves_the_evening_row_to_be_parted() {
        let (monday, tuesday, wednesday) = (1_797_829_200, 1_797_915_600, 1_798_002_000);
        let mondays = (monday, [3600.0, 3610.0, 3590.0, 3605.0], 80_000);
        let priceless = (tuesday, [0.0, 0.0, 0.0, 3607.3], 0);
        // 18:00 New York on Wednesday, when Thursday's session opens.
        let evening = 1_798_066_800;
        let opened = [3641.6, 3644.3, 3635.8, 3640.7];
        let finished = [3616.1, 3642.2, 3581.6, 3641.4];
        let halves = [
            (evening - 108_000, [3606.0, 3612.0, 3601.0, 3607.3], 900),
            (evening - 86_400, [3616.1, 3620.0, 3612.0, 3615.0], 2_000),
            (evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000),
            (evening, opened, 1_198),
        ];
        let date = |stamp: i64| stamp / 86_400;
        let first = (date(monday), mondays.1, 80_000.0);
        let second = (date(tuesday), halves[0].1, 900.0);
        let thursday = (date(wednesday) + 1, opened, 1_198.0);
        let days = |last| {
            let rows = [mondays, priceless, last];
            evening_days(GOLD, evening + 2_400, &rows, Some(&halves[..]))
        };

        // Yahoo's row holds the new session, stamped as Wednesday's.
        let (got, requests) = days((wednesday, opened, 1_198));
        assert_eq!(requests, 3, "the days, and the half hours for each");
        let made = (date(wednesday), finished, 72_000.0);
        assert_eq!(got, [first, second, made, thursday]);
        // It still holds Wednesday, stamped with the time of the new session's last trade.
        let settled = [3616.1, 3642.2, 3581.6, 3618.6];
        let (got, _) = days((evening + 2_300, settled, 80_442));
        let kept = (date(wednesday), settled, 80_442.0);
        assert_eq!(got, [first, second, kept, thursday]);
    }

    /// Where the evening row cannot be told apart for want of half hours, nothing is made
    /// beside it, though a later request would bring them: it would show one day twice.
    #[test]
    fn no_day_is_made_beside_an_evening_row_that_could_not_be_told() {
        let tuesday = 1_797_915_600;
        let priceless = (tuesday, [0.0, 0.0, 0.0, 3607.3], 0);
        let evening = 1_798_066_800;
        // Wednesday's settled row, stamped with the time of the new session's last trade.
        let settled = (evening + 2_300, [3616.1, 3642.2, 3581.6, 3618.6], 80_442);
        let halves = [(evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000)];
        let rig = Rig::new();
        let wait = (evening + 2_400) * 1_000 - rig.clock.now_ms();
        rig.clock
            .advance(Duration::from_millis(wait.unsigned_abs()));
        let answer = |rows: &[PricedRow]| priced_as("GC=F", "CMX", "FUTURE", rows);
        rig.http.on("interval=1d&", &answer(&[priceless, settled]));
        rig.http.on_raw("interval=30m&", 500, "", &[]);
        rig.http.on("interval=30m&", &answer(&halves));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("GC=F"), Timeframe::DAY_1, 9))
            .expect("days");
        let got: Vec<_> = bars.iter().map(|day| (day.low, day.high)).collect();
        assert_eq!(got, [(3607.3, 3607.3), (3581.6, 3642.2)]);
    }

    /// A thin future's finished row can be a flat price that is neither day's. A price-only row
    /// for the day after it is still made from its half hours.
    #[test]
    fn a_priceless_day_after_a_row_that_cannot_be_told_is_still_made() {
        let tuesday = (1_797_915_600, [3601.0, 3620.0, 3590.0, 3607.3], 90_000);
        let flat = (1_798_002_000, [3700.0; 4], 8);
        let evening = 1_798_066_800;
        let priceless = (evening + 2_300, [0.0, 0.0, 0.0, 3640.7], 0);
        let halves = [
            (evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000),
            (evening, [3641.6, 3644.3, 3635.8, 3640.7], 1_198),
        ];
        let rows = [tuesday, flat, priceless];
        let (got, _) = evening_days(GOLD, evening + 2_400, &rows, Some(&halves[..]));
        let prices: Vec<_> = got.iter().map(|day| day.1).collect();
        assert_eq!(prices, [tuesday.1, flat.1, halves[1].1]);
    }

    /// Yahoo stamps the finished day's row with the new session's last trade, which dates it past
    /// a range that ends at that day's midnight. The day is still in the range.
    #[test]
    fn a_range_keeps_the_finished_day_of_a_row_stamped_in_the_evening() {
        let tuesday = (1_797_915_600, [3601.0, 3620.0, 3590.0, 3607.3], 90_000);
        let evening = 1_798_066_800;
        let settled = (evening + 2_300, [3616.1, 3642.2, 3581.6, 3618.6], 80_442);
        let halves = [
            (evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000),
            (evening, [3641.6, 3644.3, 3635.8, 3640.7], 1_198),
        ];
        let rig = Rig::new();
        let wait = (evening + 2_400) * 1_000 - rig.clock.now_ms();
        rig.clock
            .advance(Duration::from_millis(wait.unsigned_abs()));
        let answer = |rows: &[PricedRow]| priced_as("GC=F", "CMX", "FUTURE", rows);
        rig.http.on("interval=1d&", &answer(&[tuesday, settled]));
        rig.http.on("interval=30m&", &answer(&halves));
        let thursday = (evening + 3_600) * 1_000;
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("GC=F"),
                Timeframe::DAY_1,
                thursday - 9 * DAY_MS,
                thursday,
                9,
            ))
            .expect("days");
        let got: Vec<_> = bars.iter().map(|day| (day.low, day.high)).collect();
        assert_eq!(got, [(3590.0, 3620.0), (3581.6, 3642.2)]);
    }

    /// A range that ends before now, as an older page does, has its price-only day made too.
    #[test]
    fn a_priceless_day_of_a_range_that_ended_is_made_from_half_hours() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        let tuesdays = (tuesday, [3635.6, 3646.4, 3583.9, 3607.3], 90_000);
        let priceless = (wednesday, [0.0, 0.0, 0.0, 3640.7], 0);
        let evening = 1_798_066_800;
        // The finished day's, and one of the session that opened at 18:00.
        let halves = [
            (evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000),
            (evening, [3641.6, 3644.3, 3635.8, 3640.7], 1_198),
        ];
        let rig = Rig::new();
        // 06:00 New York on Thursday.
        let wait = (evening + 43_200) * 1_000 - rig.clock.now_ms();
        rig.clock
            .advance(Duration::from_millis(wait.unsigned_abs()));
        let answer = |rows: &[PricedRow]| priced_as("GC=F", "CMX", "FUTURE", rows);
        rig.http.on("interval=1d&", &answer(&[tuesdays, priceless]));
        rig.http.on("interval=30m&", &answer(&halves));
        let date = |stamp: i64| stamp / 86_400;
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("GC=F"),
                Timeframe::DAY_1,
                (tuesday - 3 * 86_400) * 1_000,
                (date(wednesday) + 1) * DAY_MS,
                9,
            ))
            .expect("days");
        let got: Vec<_> = bars.iter().map(|day| (day.low, day.high)).collect();
        assert_eq!(got, [(3583.9, 3646.4), (3581.6, 3642.2)]);
    }

    /// Around a roll Yahoo's days are still the expiring contract's and its half hours the next
    /// one's, here 100 points higher. The day before shows it, so a row is still told apart.
    #[test]
    fn around_a_roll_the_evening_row_is_told_apart_by_the_day_before() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        let tuesdays = (tuesday, [3636.0, 3646.0, 3584.0, 3607.0], 9_000);
        let evening = 1_798_066_800;
        let halves = [
            // Tuesday's, then Wednesday's, then the new session.
            (evening - 100_000, [3736.0, 3746.0, 3684.0, 3707.0], 900),
            (evening - 40_000, [3716.0, 3742.0, 3682.0, 3741.0], 700),
            (evening, [3741.0, 3744.0, 3736.0, 3740.0], 10),
        ];
        let date = |stamp: i64| stamp / 86_400;
        let first = (date(tuesday), tuesdays.1, 9_000.0);
        let thursday = date(wednesday) + 1;
        let now = evening + 2_400;
        let days = |row| evening_days(GOLD, now, &[tuesdays, row], Some(&halves[..])).0;

        let opened = [3641.0, 3644.0, 3636.0, 3640.0];
        let finished = (date(wednesday), halves[1].1, 700.0);
        assert_eq!(
            days((wednesday, opened, 10)),
            [first, finished, (thursday, opened, 10.0)]
        );
        // Yahoo's days have rolled since the day before: a row that fits a day as it is needs no
        // offset.
        let rolled = halves[2].1;
        assert_eq!(
            days((wednesday, rolled, 10)),
            [first, finished, (thursday, rolled, 10.0)]
        );
        let settled = [3616.0, 3642.0, 3582.0, 3618.0];
        assert_eq!(
            days((wednesday, settled, 800)),
            [
                first,
                (date(wednesday), settled, 800.0),
                (thursday, halves[2].1, 10.0)
            ]
        );
    }

    /// Thanksgiving, 26 November 2026, has no day of a future: Yahoo's row of the 27th holds it.
    #[test]
    fn a_holiday_is_part_of_the_next_days_candle_on_the_evenings_around_it() {
        let (tuesday, wednesday) = (1_795_496_400, 1_795_582_800);
        let tuesdays = (tuesday, [98.0, 101.0, 97.0, 100.0], 900);
        // 18:00 New York on Wednesday, when the holiday's session opens.
        let evening = 1_795_647_600;
        let halves = [
            (evening - 86_400, [100.0, 104.0, 99.0, 101.0], 500),
            (evening - 5_400, [101.0, 103.0, 100.0, 102.0], 300),
            (evening, [102.0, 102.5, 101.5, 102.2], 50),
        ];
        let date = |stamp: i64| stamp / 86_400;
        let first = (date(tuesday), tuesdays.1, 900.0);
        let friday = date(wednesday) + 2;
        let holidays = [102.0, 102.5, 101.5, 102.2];

        let row = (wednesday, holidays, 50);
        let now = evening + 2_400;
        let (got, _) = evening_days(GOLD, now, &[tuesdays, row], Some(&halves[..]));
        let finished = (date(wednesday), [100.0, 104.0, 99.0, 102.0], 800.0);
        assert_eq!(got, [first, finished, (friday, holidays, 50.0)]);

        // On the holiday's own evening both days have their rows, and no Thursday is made.
        let wednesdays = (wednesday, finished.1, 800);
        let merged = (evening + 88_000, holidays, 60);
        let (got, requests) = evening_days(GOLD, now + 86_400, &[wednesdays, merged], None);
        let expected = [
            (date(wednesday), finished.1, 800.0),
            (friday, holidays, 60.0),
        ];
        assert_eq!((got, requests), (expected.to_vec(), 1));
    }

    /// Yahoo's daily volume is no day's for a grain, so a day made from half hours has none
    /// either.
    #[test]
    fn a_grains_finished_day_made_from_half_hours_has_no_volume() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        // 20:00 New York on Wednesday.
        let evening = 1_798_074_000;
        let halves = [
            (evening - 86_400, [440.0, 448.0, 438.0, 447.0], 5_000),
            (evening, [447.0, 447.5, 446.5, 447.25], 40),
        ];
        let rows = [
            (tuesday, [449.0, 450.0, 440.0, 442.0], 188),
            (wednesday, [447.0, 447.5, 446.5, 447.25], 40),
        ];
        let corn = ("ZC=F", "CBT", "USX");
        let (got, _) = evening_days(corn, evening + 2_400, &rows, Some(&halves[..]));
        let date = |stamp: i64| stamp / 86_400;
        let expected = [
            (date(tuesday), rows[0].1, 0.0),
            (date(wednesday), halves[0].1, 0.0),
            (date(wednesday) + 1, rows[1].1, 0.0),
        ];
        assert_eq!(got, expected);
    }

    /// `GC=F` as Yahoo answered on 30 December 2026: from 16:30 New York to past the evening's
    /// open its row for the day had the last price and nothing else.
    #[test]
    fn a_row_with_a_price_alone_is_made_from_half_hours() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        let tuesdays = (tuesday, [3635.6, 3646.4, 3583.9, 3607.3], 90_000);
        let evening = 1_798_066_800;
        let session = [
            (evening - 86_400, [3616.1, 3620.0, 3612.0, 3615.0], 2_000),
            (evening - 5_400, [3615.0, 3642.2, 3581.6, 3641.4], 70_000),
        ];
        let opened = (evening, [3641.6, 3644.3, 3635.8, 3640.7], 1_198);
        let all = [&session[..], &[opened][..]].concat();
        let date = |stamp: i64| stamp / 86_400;
        let first = (date(tuesday), tuesdays.1, 90_000.0);
        let made = (date(wednesday), [3616.1, 3642.2, 3581.6, 3641.4], 72_000.0);
        let new_day = (date(wednesday) + 1, opened.1, 1_198.0);
        let priceless = |stamp| (stamp, [0.0, 0.0, 0.0, 3640.7], 0);
        let days =
            |now, stamp, halves| evening_days(GOLD, now, &[tuesdays, priceless(stamp)], halves).0;

        // 16:40 on Wednesday: the day is made of what has traded.
        let got = days(evening - 4_800, wednesday, Some(&session[..]));
        assert_eq!(got, [first, made]);
        // After the evening's open: both days, however Yahoo stamps the row.
        for stamp in [wednesday, evening + 2_300] {
            let got = days(evening + 2_400, stamp, Some(&all[..]));
            assert_eq!(got, [first, made, new_day]);
        }
        // Without half hours the day is flat at its price, rather than a candle from 0.
        let flat = (date(wednesday), [3640.7; 4], 0.0);
        for halves in [None, Some(&[][..])] {
            assert_eq!(days(evening + 2_400, wednesday, halves), [first, flat]);
        }
    }

    /// One row with a price alone, days back, leaves the days Yahoo has prices for as they came:
    /// half hours know neither the settlement nor the whole volume.
    #[test]
    fn a_day_with_prices_after_a_priceless_one_stays_as_it_came() {
        let (monday, tuesday, wednesday) = (1_797_829_200, 1_797_915_600, 1_798_002_000);
        let mondays = (monday, [3600.0, 3610.0, 3590.0, 3605.0], 80_000);
        let priceless = (tuesday, [0.0, 0.0, 0.0, 3607.0], 0);
        let wednesdays = (wednesday, [3610.0, 3700.0, 3500.0, 3650.0], 90_000);
        // 06:00 New York on Wednesday.
        let now = 1_798_023_600;
        let halves = [
            (now - 80_000, [3606.0, 3612.0, 3601.0, 3607.0], 500),
            (now - 1_800, [3640.0, 3641.0, 3639.0, 3640.0], 10),
        ];
        let rows = [mondays, priceless, wednesdays];
        let (got, _) = evening_days(GOLD, now, &rows, Some(&halves[..]));
        let date = |stamp: i64| stamp / 86_400;
        let expected = [
            (date(monday), mondays.1, 80_000.0),
            (date(tuesday), halves[0].1, 500.0),
            (date(wednesday), wednesdays.1, 90_000.0),
        ];
        assert_eq!(got, expected);
    }

    /// A pair's row starts over at 23:00 UTC, two hours after its trading day opened here, so it
    /// holds neither day whole (`GBPJPY=X` on 30 December 2026). Both are made from half hours.
    #[test]
    fn a_pairs_row_that_started_over_after_the_day_opened_is_neither_day() {
        let (tuesday, wednesday) = (1_797_915_600, 1_798_002_000);
        let tuesdays = (tuesday, [206.0, 207.0, 205.0, 206.5], 0);
        // 17:00 New York on Wednesday, when the pair's next day opens.
        let evening = 1_798_063_200;
        let pair = ("GBPJPY=X", "CCY", "JPY");
        let date = |stamp: i64| stamp / 86_400;
        // A quiet hour, one that spans more than half of the finished day's range, and that one
        // after a first hour that moved further than the finished day did.
        for ([high, low], [top, bottom]) in [
            ([206.32, 206.13], [206.9, 205.88]),
            ([206.75, 206.13], [206.9, 205.88]),
            ([206.75, 206.13], [207.6, 205.2]),
        ] {
            let halves = [
                (evening - 43_200, [207.0, 207.25, 206.11, 206.3], 0),
                (evening, [206.31, top, bottom, 206.25], 0),
                (evening + 3_600, [206.19, high, low, 206.23], 0),
            ];
            let expected = [
                (date(tuesday), tuesdays.1, 0.0),
                (date(wednesday), halves[0].1, 0.0),
                (date(wednesday) + 1, [206.31, top, bottom, 206.23], 0.0),
            ];
            let started_over = (wednesday, [206.21, high, low, 206.23], 0);
            let rows = [tuesdays, started_over];
            let (got, _) = evening_days(pair, evening + 4_800, &rows, Some(&halves[..]));
            assert_eq!(got, expected, "{high} {low} after {top} {bottom}");
        }
    }

    /// Yahoo answers a future's short stretch with nothing, so 7.5 days are asked for and what
    /// was asked comes back. A pair is asked as it is.
    #[test]
    fn a_future_is_asked_for_over_a_week_at_least() {
        let now = 1_798_074_000;
        let stamps = [now - 3 * 86_400, now - 7_200, now - 3_600];
        for (symbol_text, body, asked_from) in [
            (
                "ES=F",
                market_body("ES=F", "FUTURE", "USD", &stamps),
                now - 648_000,
            ),
            (
                "EURUSD=X",
                market_body("EURUSD=X", "CURRENCY", "USD", &stamps),
                now - 10_800,
            ),
        ] {
            let rig = Rig::new();
            let wait = now * 1000 - rig.clock.now_ms();
            rig.clock
                .advance(Duration::from_millis(u64::try_from(wait).expect("later")));
            rig.http.on("interval=30m&", &body);
            let grid = DataSource::Yahoo.market_grid(symbol_text);
            let range = (now - 10_800) * 1000..now * 1000;
            let got = venue(&rig)
                .ask(symbol_text, Timeframe::MINUTE_30, grid, range, now * 1000)
                .expect("bars");
            let url = &rig.http.urls()[0];
            assert!(url.contains(&format!("period1={asked_from}&")), "{url}");
            // The bar of three days ago is outside what was asked: left out of the widened
            // answer, while a pair's answer is kept as Yahoo gave it.
            let first = usize::from(symbol_text == "ES=F");
            let opened: Vec<i64> = got.iter().map(|bar| bar.open_time / 1000).collect();
            assert_eq!(opened, stamps[first..], "{symbol_text}");
        }
    }

    /// Days that differ are as they came, with nothing more asked.
    #[test]
    fn days_of_different_volume_ask_for_no_half_hours() {
        let rig = Rig::new();
        rig.http.on(
            "interval=1d&",
            &volume_body("ES=F", &[(1_794_459_600, 700), (1_794_546_000, 701)]),
        );
        let got = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("ES=F"), Timeframe::DAY_1, 2))
            .expect("days");
        assert_eq!(got[1].volume, 701.0);
        assert_eq!(rig.http.urls().len(), 1);
    }

    /// A window that asks for 300 bars reaches back over at least 300 of the hours the market
    /// trades, whatever its hours (the grains trade 88 hours of a week, a pair 120).
    #[test]
    fn a_window_reaches_back_over_as_many_hours_as_the_market_trades() {
        use degenview_market_core::market::contract::CONTRACTS;
        let now = 1_797_000_000_000;
        for contract in &CONTRACTS {
            for timeframe in [Timeframe::HOUR_1, Timeframe::MINUTE_30] {
                let since = lookback_start_ms(timeframe, contract.grid, 300, now);
                let trading = (now - since) as f64 * contract.grid.open_week_ms() as f64
                    / (7 * DAY_MS) as f64;
                assert!(
                    trading >= (300 * timeframe.nominal_ms()) as f64,
                    "{} {timeframe:?}: {trading}",
                    contract.symbol
                );
            }
        }
    }

    #[test]
    fn a_future_and_a_currency_pair_are_charted_as_what_the_list_says() {
        let bars = |symbol, kind, currency| {
            parse_bars(
                &market_body(symbol, kind, currency, &[1_794_891_600]),
                Timeframe::DAY_1,
                i64::MAX,
            )
        };
        // Gold's turnover is drawn, a currency pair has none.
        assert_eq!(
            bars("GC=F", "FUTURE", "USD").expect("gold")[0].volume,
            500.0
        );
        assert_eq!(
            bars("CL=F", "ALTSYMBOL", "USD").expect("oil")[0].volume,
            500.0
        );
        assert_eq!(
            bars("EURUSD=X", "CURRENCY", "USD").expect("euro")[0].volume,
            0.0
        );
        // A grain is priced in cents, but meal in dollars.
        assert!(bars("ZC=F", "FUTURE", "USX").is_ok());
        assert!(bars("ZM=F", "FUTURE", "USD").is_ok());
        // Not listed, or not what the list says it is.
        for (symbol, kind, currency) in [
            ("LE=F", "FUTURE", "USD"),
            ("GC=F", "EQUITY", "USD"),
            // A grain is priced in cents: dollars are another market's.
            ("ZC=F", "FUTURE", "USD"),
            ("GC=F", "FUTURE", "JPY"),
            ("EURUSD=X", "CURRENCY", "JPY"),
            ("USDJPY=X", "CURRENCY", "USD"),
        ] {
            assert_eq!(
                bars(symbol, kind, currency).unwrap_err().kind,
                ErrorKind::UnknownSymbol,
                "{symbol} {kind} {currency}"
            );
        }
    }

    #[test]
    fn a_pair_answered_by_its_short_name_is_charted_as_the_pair_asked_for() {
        for (short, currency) in [("JPY=X", "JPY"), ("CHF=X", "CHF"), ("CAD=X", "CAD")] {
            let body = market_body(short, "CURRENCY", currency, &[1_794_891_600]);
            assert!(
                parse_bars(&body, Timeframe::DAY_1, i64::MAX).is_ok(),
                "{short}"
            );
        }
        // Yahoo's `EUR=X` is dollars in euros, which is not listed.
        let body = market_body("EUR=X", "CURRENCY", "EUR", &[1_794_891_600]);
        assert!(parse_bars(&body, Timeframe::DAY_1, i64::MAX).is_err());
    }

    /// 2026-11-17 is a Tuesday; Yahoo stamps a future's day at midnight New York (05:00 UTC), on a
    /// short day (Friday 27 November) at 09:30, and a currency pair's at midnight UTC, the evening
    /// the trading day opens in New York.
    #[test]
    fn a_future_and_a_currency_pair_open_their_day_on_the_trading_date_they_are_dated_by() {
        let day = |symbol: &str, kind: &str, currency: &str, stamp: i64| {
            parse_bars(
                &market_body(symbol, kind, currency, &[stamp]),
                Timeframe::DAY_1,
                i64::MAX,
            )
            .expect("bars")[0]
                .open_time
        };
        assert_eq!(day("GC=F", "FUTURE", "USD", 1_794_891_600), 20_774 * DAY_MS);
        assert_eq!(day("GC=F", "FUTURE", "USD", 1_795_789_800), 20_784 * DAY_MS);
        assert_eq!(
            day("EURUSD=X", "CURRENCY", "USD", 1_794_787_200),
            20_773 * DAY_MS
        );
    }

    /// The week of a future or a currency pair opens on Sunday evening, which is Monday's trading
    /// day: a window that starts on the Sunday is asked for from there. A stock's is moved to the
    /// Monday, as Yahoo answers a 500 to some Sundays of a stock's days.
    #[test]
    fn a_window_that_opens_on_a_sunday_is_asked_for_there_only_where_the_market_trades() {
        // Sunday 2026-11-08, 23:00 UTC, four days (the lead) before the start.
        let sunday = 1_794_178_800_000;
        // Longer than a future is asked for at least, so its start is the one asked.
        let (start, end) = (sunday + 4 * DAY_MS, sunday + 9 * DAY_MS);
        for (ticker, from) in [
            ("GC=F", sunday),
            ("EURUSD=X", sunday),
            ("AAPL", sunday + 3_600_000),
        ] {
            let rig = Rig::new();
            // Once the window is over, or a future would be asked for up to now only.
            rig.clock.advance(Duration::from_secs(10 * 86_400));
            let body = if ticker == "AAPL" {
                MINUTES.to_owned()
            } else {
                market_body(ticker, "FUTURE", "USD", &[start / 1000])
            };
            rig.http.on("/v8/finance/chart/", &body);
            let _ = venue(&rig).fetch_candles(&CandleRequest::between(
                &symbol(ticker),
                Timeframe::MINUTE_30,
                start,
                end,
                10,
            ));
            let urls = rig.http.urls();
            assert!(
                urls[0].contains(&format!("period1={}&", from / 1000)),
                "{ticker}: {urls:?}"
            );
        }
    }

    /// A future's, a currency pair's and a share's hours are Yahoo's own, which reach back two
    /// years where its half hours reach 59 days; a grain's (shut at quarter hours) and an index's
    /// fold from half hours. Days and weeks come from Yahoo's days, which no fold of shorter bars could make for
    /// more than two months.
    #[test]
    fn hours_are_asked_for_as_hours_where_they_nest_and_days_and_weeks_as_days() {
        for (timeframe, interval) in [
            (Timeframe::HOUR_1, "interval=1h&"),
            (Timeframe::HOUR_4, "interval=1h&"),
            (Timeframe::DAY_1, "interval=1d&"),
            (Timeframe::WEEK_1, "interval=1d&"),
            (Timeframe::MONTH_1, "interval=1d&"),
        ] {
            for (ticker, kind, currency, path) in [
                ("GC=F", "FUTURE", "USD", "GC%3DF"),
                ("NQ=F", "FUTURE", "USD", "NQ%3DF"),
                ("EURUSD=X", "CURRENCY", "USD", "EURUSD%3DX"),
            ] {
                let rig = Rig::new();
                rig.http.on(
                    "/v8/finance/chart/",
                    &market_body(ticker, kind, currency, &[1_794_891_600]),
                );
                let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
                    &symbol(ticker),
                    timeframe,
                    3,
                ));
                let urls = rig.http.urls();
                assert!(
                    urls[0].contains(&format!("/chart/{path}?{interval}")),
                    "{ticker} {timeframe:?}: {urls:?}"
                );
            }
        }
        for (ticker, kind, currency, path) in [
            ("ZC=F", "FUTURE", "USX", "ZC%3DF"),
            ("^GSPC", "INDEX", "USD", "%5EGSPC"),
        ] {
            for timeframe in [Timeframe::HOUR_1, Timeframe::HOUR_4] {
                let rig = Rig::new();
                rig.http.on(
                    "/v8/finance/chart/",
                    &market_body(ticker, kind, currency, &[1_794_891_600]),
                );
                let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
                    &symbol(ticker),
                    timeframe,
                    3,
                ));
                let urls = rig.http.urls();
                assert!(
                    urls[0].contains(&format!("/chart/{path}?interval=30m&")),
                    "{ticker} {timeframe:?}: {urls:?}"
                );
            }
        }
    }

    /// An hour of Yahoo's as a chart answer's row: stamp, and a volume.
    fn hour_row(stamp_s: i64, volume: u32) -> (i64, u32) {
        (stamp_s, volume)
    }

    fn rows_body(symbol: &str, rows: &[(i64, u32)]) -> String {
        let column =
            |f: &dyn Fn(&(i64, u32)) -> String| rows.iter().map(f).collect::<Vec<_>>().join(",");
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
            "exchangeName":"CME","instrumentType":"FUTURE"}},"timestamp":[{}],
            "indicators":{{"quote":[{{"open":[{}],"high":[{}],"low":[{}],"close":[{}],
            "volume":[{}]}}]}}}}],"error":null}}}}"#,
            column(&|row| row.0.to_string()),
            column(&|_| "10".into()),
            column(&|_| "12".into()),
            column(&|_| "9".into()),
            column(&|_| "11".into()),
            column(&|row| row.1.to_string()),
        )
    }

    /// The hour after a future's daily break says 0 where its half hours hold volume: Yahoo's
    /// volume of an hour that opens at 18:00 New York on a Monday to Thursday (measured on `NQ=F`).
    #[test]
    fn an_hour_with_no_volume_is_given_that_of_its_half_hours() {
        let rig = Rig::new();
        let now = rig.clock.now_ms();
        let hour = |ago: i64| (now - now.rem_euclid(3_600_000) - ago * 3_600_000) / 1000;
        // Over a week back (the lead, dropped), then the three hours asked for.
        let hours = rows_body(
            "NQ=F",
            &[
                hour_row(hour(200), 50),
                hour_row(hour(3), 0),
                hour_row(hour(2), 60),
                hour_row(hour(1), 70),
            ],
        );
        let halves = rows_body("NQ=F", &[hour_row(hour(3), 7), hour_row(hour(3) + 1800, 9)]);
        rig.http
            .on("interval=1h", &hours)
            .on("interval=30m", &halves);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("NQ=F"),
                Timeframe::HOUR_1,
                3,
            ))
            .expect("hours");
        let volumes: Vec<f64> = bars.iter().map(|bar| bar.volume).collect();
        assert_eq!(volumes, [16.0, 60.0, 70.0]);
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        // From the half hours' own reach, never before it.
        let from: i64 = urls[1]
            .split("period1=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(from >= (now - 59 * DAY_MS) / 1000, "{urls:?}");
    }

    /// Nothing to put back: no second request where every hour has its volume, for a pair (it has
    /// none), for an hour older than the half hours reach, and where that request fails.
    #[test]
    fn hours_whose_volume_cannot_be_put_back_are_left_as_they_came() {
        let hour = |now: i64, ago: i64| (now - now.rem_euclid(3_600_000) - ago * 3_600_000) / 1000;
        let rig = Rig::new();
        let now = rig.clock.now_ms();
        let whole = rows_body(
            "NQ=F",
            &[
                hour_row(hour(now, 200), 50),
                hour_row(hour(now, 2), 60),
                hour_row(hour(now, 1), 70),
            ],
        );
        rig.http.on("interval=1h", &whole);
        let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
            &symbol("NQ=F"),
            Timeframe::HOUR_1,
            2,
        ));
        assert_eq!(rig.http.urls().len(), 1);

        let rig = Rig::new();
        let none = rows_body(
            "EURUSD=X",
            &[
                hour_row(hour(now, 200), 0),
                hour_row(hour(now, 2), 0),
                hour_row(hour(now, 1), 0),
            ],
        )
        .replace("\"FUTURE\"", "\"CURRENCY\"");
        rig.http.on("interval=1h", &none);
        let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
            &symbol("EURUSD=X"),
            Timeframe::HOUR_1,
            2,
        ));
        assert_eq!(rig.http.urls().len(), 1);

        // Older than the half hours reach: the volume stays 0 and no request is made for it.
        let rig = Rig::new();
        let mut hours = vec![Kline {
            open_time: now - 100 * DAY_MS,
            close_time: now - 100 * DAY_MS + 3_599_999,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        }];
        venue(&rig).replace_missing_volume("NQ=F", Grid::Globex, &mut hours, now);
        assert!(rig.http.urls().is_empty());
        assert_eq!(hours[0].volume, 0.0);

        // A failed request leaves the hour as it came.
        let rig = Rig::new();
        let mut hours = vec![Kline {
            open_time: now - 2 * DAY_MS,
            close_time: now - 2 * DAY_MS + 3_599_999,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close: 1.5,
            volume: 0.0,
        }];
        rig.http
            .fail("interval=30m", crate::ports::http::Error::Status(500));
        venue(&rig).replace_missing_volume("NQ=F", Grid::Globex, &mut hours, now);
        assert_eq!(hours[0].volume, 0.0);
    }

    /// A 4h chart of a future reaches as far as Yahoo's hours do, not as far as its half hours: a
    /// request for more than they hold starts at the end of that reach, so it is not refused, and
    /// none starts before it.
    #[test]
    fn hourly_history_reaches_back_two_years_and_no_further() {
        for ticker in ["NQ=F", "EURUSD=X"] {
            let rig = Rig::new();
            rig.http.on(
                "/v8/finance/chart/",
                &market_body(ticker, "FUTURE", "USD", &[1_794_891_600]),
            );
            let now = rig.clock.now_ms();
            let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
                &symbol(ticker),
                Timeframe::HOUR_4,
                5_000,
            ));
            let reach = (now - 720 * DAY_MS).div_euclid(1000);
            let urls = rig.http.urls();
            let starts: Vec<i64> = urls
                .iter()
                .filter_map(|url| {
                    url.split("period1=")
                        .nth(1)?
                        .split('&')
                        .next()?
                        .parse()
                        .ok()
                })
                .collect();
            assert!(!starts.is_empty(), "{ticker}: {urls:?}");
            assert!(
                starts.iter().all(|start| *start >= reach),
                "{ticker}: {urls:?}"
            );
            // Far beyond 59 days: the reach is the hours', not the half hours'.
            assert!(
                starts
                    .iter()
                    .any(|start| *start < (now - 100 * DAY_MS).div_euclid(1000)),
                "{ticker}: {urls:?}"
            );
        }
    }

    /// 27 November 2026, a half day: the 13:00 quarter hour and the closing value Yahoo stamps at
    /// 13:15 (18:15 UTC).
    #[test]
    fn vix_closing_print_closes_the_days_last_candle() {
        let body = |symbol: &str| {
            format!(
                r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
                "exchangeName":"CXI","instrumentType":"INDEX"}},"timestamp":[1795802400,1795803300],
                "indicators":{{"quote":[{{"open":[23.99,23.81],"high":[24.12,23.81],
                "low":[23.86,23.81],"close":[23.86,23.81],"volume":[0,0]}}]}}}}],"error":null}}}}"#
            )
        };
        let bars = parse_bars(&body("^VIX"), Timeframe::MINUTE_15, i64::MAX).expect("bars");
        assert_eq!(bars.len(), 1);
        assert_eq!(
            (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
            (23.99, 24.12, 23.81, 23.81)
        );
        // Another index's answer is left as it came.
        let other = parse_bars(&body("^GSPC"), Timeframe::MINUTE_15, i64::MAX).expect("bars");
        assert_eq!(other.len(), 2);
    }

    /// Yahoo cuts half hours on the clock, which `^VIX`'s day (from 03:15) does not: its lengths
    /// fold from quarter hours, where a share's hours are Yahoo's own.
    #[test]
    fn vix_hours_are_asked_for_as_quarter_hours() {
        for (ticker, interval) in [("^VIX", "interval=15m&"), ("AAPL", "interval=1h&")] {
            let rig = Rig::new();
            rig.http.on("/v8/finance/chart/", MINUTES);
            let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
                &symbol(ticker),
                Timeframe::HOUR_1,
                3,
            ));
            let urls = rig.http.urls();
            assert!(urls[0].contains(interval), "{ticker}: {urls:?}");
        }
    }

    #[test]
    fn a_chart_error_is_an_unknown_symbol_or_a_refusal_in_yahoos_words() {
        let missing = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found"}}}"#;
        assert_eq!(
            parse_bars(missing, Timeframe::DAY_1, i64::MAX)
                .unwrap_err()
                .kind,
            ErrorKind::UnknownSymbol
        );
        let other = r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"interval not served"}}}"#;
        assert_eq!(
            parse_bars(other, Timeframe::DAY_1, i64::MAX)
                .unwrap_err()
                .kind,
            ErrorKind::Refused(Some("interval not served".to_owned()))
        );
        assert!(parse_bars("[", Timeframe::DAY_1, i64::MAX).is_err());
    }

    #[test]
    fn the_newest_bars_are_one_window_with_both_ends_named() {
        let rig = Rig::new();
        rig.http.on("/v8/finance/chart/AAPL?", DAYS);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(&symbol("aapl"), Timeframe::DAY_1, 3))
            .expect("bars");
        let sent = rig.http.sent();
        assert_eq!(sent.len(), 1);
        let now_s = Rig::NOON / 1000;
        // Three bars, looked for at least a week back (the weekends and holidays between sessions).
        assert_eq!(
            sent[0].url,
            format!(
                "https://query1.finance.yahoo.com/v8/finance/chart/AAPL?interval=1d&period1={}&period2={}&includePrePost=false",
                now_s - 7 * 86_400,
                now_s
            )
        );
        assert!(!bars.is_empty());
    }

    /// Yahoo fails `^VIX`'s days from 2024-03-10, the Sunday US daylight saving time began, which
    /// is where 500 of them asked for on 2026-12-05 start.
    #[test]
    fn a_window_that_opens_in_a_weekend_is_asked_for_from_the_monday() {
        // 2024-03-09, 10 and 11 (Saturday to Monday), and 2024-03-20.
        let (saturday, sunday, monday) = (19_791 * DAY_MS, 19_792 * DAY_MS, 19_793 * DAY_MS);
        let end = 19_802 * DAY_MS;
        let ten = 10 * 3_600_000;
        for (start, asked) in [
            (saturday + ten, monday),
            (sunday + ten, monday),
            (monday + ten, monday + ten),
        ] {
            let rig = Rig::new();
            rig.http.on("/v8/finance/chart/", DAYS);
            let _ = venue(&rig).fetch_candles(&CandleRequest::between(
                &symbol("^VIX"),
                Timeframe::DAY_1,
                start,
                end,
                500,
            ));
            let urls = rig.http.urls();
            let from = format!("period1={}&", asked / 1000);
            assert!(urls[0].contains(&from), "{from}: {urls:?}");
        }
        let rig = Rig::new();
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("^VIX"),
                Timeframe::DAY_1,
                saturday,
                sunday + ten,
                500,
            ))
            .expect("bars");
        assert!(bars.is_empty());
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn a_minute_request_is_asked_a_week_at_a_time_newest_first_and_stops_at_its_reach() {
        let rig = Rig::new();
        for _ in 0..12 {
            rig.http.on("/v8/finance/chart/AAPL?", &shares(&[]));
        }
        let start = Rig::NOON - 40 * DAY_MS;
        let end = Rig::NOON;
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                start,
                end,
                100_000,
            ))
            .expect("bars");
        let urls = rig.http.urls();
        // 29 days of reach in 3-day windows, the last taking the 5 days left: only it starts
        // where the reach ends, so only its first bar can be one to drop.
        assert_eq!(urls.len(), 9, "{urls:?}");
        // That end is a Sunday here.
        let edge = format!(
            "period1={}&",
            skip_weekend(Grid::UsEquities, end - 29 * DAY_MS) / 1000
        );
        let at_the_edge: Vec<bool> = urls.iter().map(|url| url.contains(&edge)).collect();
        assert_eq!(at_the_edge.iter().filter(|&&at| at).count(), 1, "{urls:?}");
        assert!(urls[0].contains(&format!("period2={}", end / 1000)));
    }

    /// An answer of `symbol`'s rows, each (stamp in milliseconds, price, volume).
    fn answered(symbol: &str, exchange: &str, kind: &str, rows: &[(i64, f64, u32)]) -> String {
        let column = |value: &dyn Fn(&(i64, f64, u32)) -> String| {
            rows.iter().map(value).collect::<Vec<_>>().join(",")
        };
        let stamps = column(&|row| (row.0 / 1000).to_string());
        let prices = column(&|row| row.1.to_string());
        let volumes = column(&|row| row.2.to_string());
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
            "exchangeName":"{exchange}","instrumentType":"{kind}"}},"timestamp":[{stamps}],
            "indicators":{{"quote":[{{"open":[{prices}],"high":[{prices}],"low":[{prices}],
            "close":[{prices}],"volume":[{volumes}]}}]}}}}],"error":null}}}}"#
        )
    }

    /// `AAPL`'s rows, each (stamp, volume).
    fn shares(rows: &[(i64, u32)]) -> String {
        let rows: Vec<(i64, f64, u32)> = rows.iter().map(|&(at, v)| (at, 1.0, v)).collect();
        answered("AAPL", "NMS", "EQUITY", &rows)
    }

    /// Five minute bars as Yahoo answers them from `first_ms` on.
    fn five_minutes(first_ms: i64, volumes: &[u32]) -> String {
        let rows: Vec<(i64, u32)> = (0..)
            .zip(volumes)
            .map(|(row, &volume)| (first_ms + row * FIVE, volume))
            .collect();
        shares(&rows)
    }

    /// The five minute bars from `start_ms` to `end_ms` of an answer whose rows are `volumes`,
    /// from `first_ms` on, as (open time, volume) with the address asked.
    fn ranged(
        start_ms: i64,
        end_ms: i64,
        first_ms: i64,
        volumes: &[u32],
        max: usize,
    ) -> (Vec<(i64, f64)>, String) {
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
        rig.http
            .on("/v8/finance/chart/AAPL?", &five_minutes(first_ms, volumes));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                start_ms,
                end_ms,
                max,
            ))
            .expect("bars");
        let read = bars.iter().map(|c| (c.open_time, c.volume)).collect();
        (read, rig.http.urls().remove(0))
    }

    /// 15:00 UTC on Monday 2026-11-16, half an hour into the US session.
    const IN_SESSION: i64 = Rig::NOON + 3 * 3_600_000;
    const FIVE: i64 = 300_000;

    /// A range is asked for from days before it, so that its first bar is not the answer's first.
    #[test]
    fn the_first_bar_of_a_range_is_not_the_first_bar_asked_for() {
        let (start, end) = (IN_SESSION, IN_SESSION + 3_600_000);
        let (bars, url) = ranged(start, end, start - FIVE, &[0, 585, 833], 500);
        // Four days before is the Thursday.
        let from = format!("period1={}&", (start - 4 * DAY_MS) / 1000);
        assert!(url.contains(&from), "{from}: {url}");
        assert_eq!(bars, [(start, 585.0), (start + FIVE, 833.0)]);
    }

    /// As near the end of Yahoo's reach as a request may start, nothing precedes the range: the
    /// answer's first bar is left out.
    #[test]
    fn at_the_end_of_the_reach_the_answers_first_bar_is_dropped() {
        // 59 days before the rig's 16:00.
        let earliest = Rig::NOON + 4 * 3_600_000 - 59 * DAY_MS;
        let (bars, url) = ranged(0, earliest + 3_600_000, earliest, &[0, 585, 833], 500);
        let from = format!("period1={}&", earliest / 1000);
        assert!(url.contains(&from), "{from}: {url}");
        assert_eq!(
            bars,
            [(earliest + FIVE, 585.0), (earliest + 2 * FIVE, 833.0)]
        );
    }

    /// An index's history begins in 1927 (`^GSPC`): an older page asked "from 0", the start of
    /// history, reaches before 1970, and the days it holds are kept on their own dates.
    #[test]
    fn an_older_page_of_an_index_reaches_before_1970() {
        const FRIDAY_1927_12_30: i64 = -1_325_635_200_000;
        // 14:30 UTC, the open in New York: Friday the 30th, Saturday the 31st and Tuesday 3 Jan.
        let stamps = [-1_325_583_000_000, -1_325_496_600_000, -1_325_237_400_000];
        let rows: Vec<(i64, f64, u32)> = stamps.iter().map(|&at| (at, 17.66, 0)).collect();
        let rig = Rig::new();
        rig.http.on(
            "/v8/finance/chart/%5EGSPC?",
            &answered("^GSPC", "SNP", "INDEX", &rows),
        );
        let end = FRIDAY_1927_12_30 + 7 * DAY_MS;
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("^GSPC"),
                Timeframe::DAY_1,
                0,
                end,
                1_000,
            ))
            .expect("bars");
        let from = format!("period1={}&", EARLIEST_MS / 1000);
        let urls = rig.http.urls();
        assert!(urls[0].contains(&from), "{from}: {urls:?}");
        assert_eq!(
            bars.iter().map(|bar| bar.open_time).collect::<Vec<_>>(),
            [
                FRIDAY_1927_12_30,
                FRIDAY_1927_12_30 + DAY_MS,
                FRIDAY_1927_12_30 + 4 * DAY_MS
            ]
        );
    }

    /// Yahoo appends the price now to an answer that ends long before it.
    #[test]
    fn a_row_past_the_range_takes_no_bars_place() {
        let start = IN_SESSION;
        let (bars, _) = ranged(start, start + 2 * FIVE, start - FIVE, &[1, 585, 833, 7], 2);
        assert_eq!(bars, [(start, 585.0), (start + FIVE, 833.0)]);
    }

    /// Two windows meet between bars, and the newer one starts its lead before that: each bar is
    /// whole in the window it is taken from.
    #[test]
    fn windows_meet_between_bars() {
        let rig = Rig::new();
        for _ in 0..2 {
            rig.http.on("/v8/finance/chart/AAPL?", &shares(&[]));
        }
        let end = Rig::NOON + 12_000;
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                end - 5 * DAY_MS,
                end,
                100_000,
            ))
            .expect("bars");
        let seam = Rig::NOON - 3 * DAY_MS;
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        // Four days before the Friday seam is the Monday.
        let from = format!("period1={}&", (seam - 4 * DAY_MS) / 1000);
        assert!(urls[0].contains(&from), "{from}: {urls:?}");
        assert!(
            urls[1].contains(&format!("period2={}&", seam / 1000)),
            "{urls:?}"
        );
    }

    /// Yahoo appends the price now to a range that ends mid session: after the close it is
    /// `^VIX`'s closing value, which belongs to the day's last candle and no other.
    #[test]
    fn a_closing_value_past_the_range_closes_no_earlier_candle() {
        // Friday 2026-11-13, 17:00 and 21:15 UTC (16:15 New York, the close).
        let at = Rig::NOON - 3 * DAY_MS + 5 * 3_600_000;
        let close = at + 4 * 3_600_000 + 900_000;
        let body = answered(
            "^VIX",
            "CXI",
            "INDEX",
            &[(at - FIVE, 19.9, 0), (at, 19.97, 0), (close, 21.67, 0)],
        );
        // A range that ends mid session, and one that reaches past the close without the day's
        // last candle.
        for end in [at + FIVE, close + 3_600_000] {
            let rig = Rig::new();
            // Once for the range, once to see that the flat bar it ends in is real.
            rig.http.on("/v8/finance/chart/%5EVIX?", &body);
            rig.http.on("/v8/finance/chart/%5EVIX?", &body);
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol("^VIX"),
                    Timeframe::MINUTE_5,
                    at,
                    end,
                    10,
                ))
                .expect("bars");
            assert_eq!(bars.len(), 1, "{end}: {bars:?}");
            assert_eq!((bars[0].open_time, bars[0].close), (at, 19.97), "{end}");
        }
    }

    /// Cboe calculates `^VIX` on some holidays and Yahoo sends those rows, which no candle takes:
    /// they are none of the bars counted. Thanksgiving, 2026-11-26.
    #[test]
    fn a_holidays_rows_are_not_among_the_bars_counted() {
        // 12:00 UTC on that Thursday.
        let holiday = Rig::NOON + 10 * DAY_MS;
        let (wednesday, friday) = (holiday - DAY_MS, holiday + DAY_MS);
        // 15:00 UTC, 10:00 New York: two rows a day, after one from the week before.
        let at = |day: i64| day + 3 * 3_600_000;
        let mut rows = vec![(at(holiday - 6 * DAY_MS), 20.0, 0)];
        for day in [wednesday, holiday, friday] {
            rows.extend([(at(day), 20.0, 0), (at(day) + FIVE, 20.0, 0)]);
        }
        let both = |day: i64| [at(day), at(day) + FIVE];
        for (name, count, opens) in [
            ("5m", 4, [both(wednesday), both(friday)].concat()),
            // Folded from the five minute rows, a candle a day.
            ("10m", 2, vec![at(wednesday), at(friday)]),
        ] {
            let rig = Rig::new();
            rig.clock
                .advance(std::time::Duration::from_secs(15 * 86_400));
            rig.http.on(
                "/v8/finance/chart/%5EVIX?",
                &answered("^VIX", "CXI", "INDEX", &rows),
            );
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::latest(
                    &symbol("^VIX"),
                    Timeframe::parse(name).unwrap(),
                    count,
                ))
                .expect("bars");
            let read: Vec<i64> = bars.iter().map(|c| c.open_time).collect();
            assert_eq!(read, opens, "{name}");
        }
    }

    /// The half hour dropped at the end of Yahoo's reach takes its hour with it, where hours are
    /// folded from half hours (the extended hours: a share's regular ones are Yahoo's own).
    #[test]
    fn an_hour_that_lost_its_first_half_at_the_end_of_the_reach_is_not_shown() {
        use degenview_market_core::market::session::SessionMode;
        let half = Timeframe::MINUTE_30.nominal_ms();
        // 15:00 UTC, where an hour of the extended hours opens, is 59 days after another.
        let now = Rig::NOON + 3 * 3_600_000;
        let earliest = now - 59 * DAY_MS;
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(3 * 3_600));
        let rows: Vec<(i64, u32)> = (0..4).map(|row| (earliest + row * half, 100)).collect();
        rig.http.on("/v8/finance/chart/AAPL?", &shares(&rows));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL").in_session(SessionMode::Extended),
                Timeframe::HOUR_1,
                0,
                earliest + 4 * half,
                10,
            ))
            .expect("bars");
        let read: Vec<(i64, f64)> = bars.iter().map(|c| (c.open_time, c.volume)).collect();
        assert_eq!(read, [(earliest + 2 * half, 200.0)]);
    }

    /// The row Yahoo appends past a window is not one of the bars asked for, so the next window
    /// is still asked.
    #[test]
    fn an_appended_row_does_not_end_the_paging() {
        let minute = Timeframe::MINUTE_1.nominal_ms();
        let end = IN_SESSION;
        let seam = end - 3 * DAY_MS;
        // One bar fewer than a request for two asks for, and the appended row.
        let asked = market_plan(&symbol("AAPL"), Timeframe::MINUTE_1)
            .expect("plan")
            .base_count(2) as i64;
        // A bar before the window, as its lead brings.
        let mut first = vec![(seam - minute, 1)];
        first.extend((1..asked).rev().map(|n| (end - n * minute, 1)));
        first.push((end + 60 * minute, 2));
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
        rig.http.on("/v8/finance/chart/AAPL?", &shares(&first));
        let older = shares(&[(end - 5 * DAY_MS - minute, 1), (seam - minute, 3)]);
        rig.http.on("/v8/finance/chart/AAPL?", &older);
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                end - 5 * DAY_MS,
                end,
                2,
            ))
            .expect("bars");
        assert_eq!(rig.http.urls().len(), 2, "{:?}", rig.http.urls());
    }

    /// A fetch of two windows is whole from where it was asked, not from where its newest
    /// window opens: the older window's bars are neither fragments nor left out.
    #[test]
    fn bars_of_an_older_window_are_not_taken_for_fragments() {
        let minute = Timeframe::MINUTE_1.nominal_ms();
        // Wednesday 2026-11-11 15:00 and Monday 15:00 UTC: two windows.
        let (start, end) = (IN_SESSION - 5 * DAY_MS, IN_SESSION);
        // A minute chart whose only bar is its first, and two minute candles whose oldest holds
        // one traded minute.
        for (name, rows, shown) in [
            ("1m", vec![(start, 7)], vec![(start, 7.0)]),
            (
                "2m",
                vec![(start + minute, 7), (start + 2 * minute, 8)],
                vec![(start, 7.0), (start + 2 * minute, 8.0)],
            ),
        ] {
            let rig = Rig::new();
            rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
            rig.http.on("/v8/finance/chart/AAPL?", &shares(&[]));
            let led = [&[(start - minute, 1)][..], &rows[..]].concat();
            rig.http.on("/v8/finance/chart/AAPL?", &shares(&led));
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol("AAPL"),
                    Timeframe::parse(name).unwrap(),
                    start,
                    end,
                    500,
                ))
                .expect("bars");
            let read: Vec<(i64, f64)> = bars.iter().map(|c| (c.open_time, c.volume)).collect();
            assert_eq!(read, shown, "{name}: {:?}", rig.http.urls());
        }
    }

    /// The request from further back only corrects the first bar: refused, it costs no bars.
    #[test]
    fn a_range_is_kept_when_the_request_from_further_back_is_refused() {
        let start = IN_SESSION;
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
        rig.http
            .on("/v8/finance/chart/AAPL?", &five_minutes(start, &[0, 833]));
        rig.http
            .on_raw("/v8/finance/chart/AAPL?", 429, "Too Many Requests", &[]);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                start,
                start + 3_600_000,
                500,
            ))
            .expect("bars");
        let read: Vec<(i64, f64)> = bars.iter().map(|c| (c.open_time, c.volume)).collect();
        assert_eq!(read, [(start, 0.0), (start + FIVE, 833.0)]);
        assert_eq!(rig.http.sent().len(), 2);
    }

    /// A thinly traded share may have no bar in the lead (Thanksgiving and a half day), which
    /// leaves a wanted bar first in the answer: it is asked for again from further back.
    #[test]
    fn a_bar_that_nothing_preceded_is_asked_for_again_from_further_back() {
        let (start, end) = (IN_SESSION, IN_SESSION + 3_600_000);
        let before = start - 5 * DAY_MS;
        // What the longer request holds, and the volume the first bar is then given.
        for (again, volume) in [
            (shares(&[(before, 9), (start, 414)]), 414.0),
            // Nothing traded before it there either: it stays as it came.
            (shares(&[(start, 0)]), 0.0),
        ] {
            let rig = Rig::new();
            rig.clock.advance(std::time::Duration::from_secs(4 * 3_600));
            rig.http
                .on("/v8/finance/chart/AAPL?", &five_minutes(start, &[0, 833]));
            rig.http.on("/v8/finance/chart/AAPL?", &again);
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol("AAPL"),
                    Timeframe::MINUTE_5,
                    start,
                    end,
                    500,
                ))
                .expect("bars");
            let read: Vec<(i64, f64)> = bars.iter().map(|c| (c.open_time, c.volume)).collect();
            assert_eq!(read, [(start, volume), (start + FIVE, 833.0)]);
            let urls = rig.http.urls();
            let asked = format!(
                "period1={}&period2={}&",
                skip_weekend(Grid::UsEquities, start - 30 * DAY_MS) / 1000,
                (start + FIVE) / 1000
            );
            assert!(urls[1].contains(&asked), "{asked}: {urls:?}");
        }
    }

    /// `NEN` on 3 December 2026: a range that ended before the next trade held a flat 09:46 bar
    /// with no volume that a longer range did not.
    #[test]
    fn a_quiet_bar_that_a_longer_range_does_not_hold_is_dropped() {
        let minute = Timeframe::MINUTE_1.nominal_ms();
        let (start, made_up, end) = (
            IN_SESSION,
            IN_SESSION + 16 * minute,
            IN_SESSION + 60 * minute,
        );
        let next = IN_SESSION + 65 * minute;
        let short = shares(&[(start - minute, 5), (start, 129), (made_up, 0)]);
        // What the longer request holds, and the bars then shown.
        for (longer, shown) in [
            (shares(&[(start, 129), (next, 702)]), &[(start, 129.0)][..]),
            // A quiet minute that is real is in both.
            (
                shares(&[(start, 129), (made_up, 0), (next, 702)]),
                &[(start, 129.0), (made_up, 0.0)][..],
            ),
            // Nothing later there either, so nothing to judge by.
            (
                shares(&[(start, 129)]),
                &[(start, 129.0), (made_up, 0.0)][..],
            ),
            // The price Yahoo appends is no trade, within the longer range or past it.
            (
                shares(&[(start, 129), (next, 0), (Rig::NOON + 30 * DAY_MS, 0)]),
                &[(start, 129.0), (made_up, 0.0)][..],
            ),
        ] {
            let rig = Rig::new();
            rig.clock.advance(std::time::Duration::from_secs(8 * 3_600));
            rig.http.on("/v8/finance/chart/AAPL?", &short);
            rig.http.on("/v8/finance/chart/AAPL?", &longer);
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol("AAPL"),
                    Timeframe::MINUTE_1,
                    start,
                    end,
                    500,
                ))
                .expect("bars");
            let read: Vec<(i64, f64)> = bars.iter().map(|c| (c.open_time, c.volume)).collect();
            assert_eq!(read, shown);
            let urls = rig.http.urls();
            let asked = format!(
                "period1={}&period2={}&",
                (made_up - minute) / 1000,
                (Rig::NOON + 8 * 3_600_000) / 1000
            );
            assert!(urls[1].contains(&asked), "{asked}: {urls:?}");
        }
    }

    #[test]
    fn a_range_is_kept_when_the_request_to_confirm_it_is_refused() {
        let minute = Timeframe::MINUTE_1.nominal_ms();
        let start = IN_SESSION;
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_secs(8 * 3_600));
        rig.http.on(
            "/v8/finance/chart/AAPL?",
            &shares(&[(start - minute, 5), (start, 129), (start + minute, 0)]),
        );
        rig.http
            .on_raw("/v8/finance/chart/AAPL?", 429, "Too Many Requests", &[]);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_1,
                start,
                start + 60 * minute,
                500,
            ))
            .expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(rig.http.sent().len(), 2);
    }

    /// An older quiet bar is out of one request's reach of a newer one, which is still asked about.
    #[test]
    fn a_long_quiet_stretch_leaves_the_newest_bar_to_be_confirmed() {
        let (old, recent) = (IN_SESSION - 35 * DAY_MS, IN_SESSION);
        let rig = Rig::new();
        rig.clock
            .advance(std::time::Duration::from_secs(48 * 3_600));
        rig.http.on(
            "/v8/finance/chart/AAPL?",
            &shares(&[(old - FIVE, 5), (old, 0), (recent, 0)]),
        );
        rig.http.on(
            "/v8/finance/chart/AAPL?",
            &shares(&[(recent + 20 * FIVE, 9)]),
        );
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                old,
                recent + FIVE,
                500,
            ))
            .expect("bars");
        let read: Vec<i64> = bars.iter().map(|c| c.open_time).collect();
        assert_eq!(read, [old]);
        let urls = rig.http.urls();
        let asked = format!("period1={}&", (recent - FIVE) / 1000);
        assert!(urls[1].contains(&asked), "{asked}: {urls:?}");
    }

    /// The bar forming now has no later range to be judged by, and may have no trade yet.
    #[test]
    fn a_quiet_bar_at_the_end_of_a_range_that_ends_now_is_kept_without_asking_again() {
        let start = IN_SESSION;
        let end = start + 2 * FIVE;
        let now = end + 5;
        let rig = Rig::new();
        rig.clock
            .advance(std::time::Duration::from_millis((now - Rig::NOON) as u64));
        rig.http.on(
            "/v8/finance/chart/AAPL?",
            &shares(&[(start - FIVE, 5), (start, 129), (start + FIVE, 0)]),
        );
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                start,
                end,
                500,
            ))
            .expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(rig.http.sent().len(), 1);
    }

    #[test]
    fn a_range_that_ends_before_the_reach_is_empty_without_a_request() {
        let rig = Rig::new();
        let now = Rig::NOON;
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::MINUTE_5,
                now - 200 * DAY_MS,
                now - 100 * DAY_MS,
                500,
            ))
            .expect("bars");
        assert!(bars.is_empty());
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn text_that_is_not_a_ticker_is_never_sent() {
        let rig = Rig::new();
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("A/../B"),
                Timeframe::DAY_1,
                3,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol);
        assert!(rig.http.sent().is_empty());
    }

    #[test]
    fn only_a_chart_of_the_extended_hours_asks_for_the_pre_and_post_market() {
        use degenview_market_core::market::session::SessionMode;
        for (session, asked) in [
            (SessionMode::Regular, "includePrePost=false"),
            (SessionMode::Extended, "includePrePost=true"),
            // Yahoo has no night: a chart that shows one still gets the hours around the day.
            (SessionMode::Hours24, "includePrePost=true"),
        ] {
            let rig = Rig::new();
            rig.http.on("/AAPL?", MINUTES);
            let market = symbol("AAPL").in_session(session);
            let _ =
                venue(&rig).fetch_candles(&CandleRequest::latest(&market, Timeframe::MINUTE_5, 2));
            assert!(rig.http.urls()[0].ends_with(asked), "{session:?}");
        }
    }

    /// 12 and 13 November 2026, New York (EST) from 09:30 on the hour and half hour, as Yahoo
    /// stamps a share's bars, then 27 November, a half day.
    const HOURS_12: [i64; 7] = [
        1_794_493_800,
        1_794_497_400,
        1_794_501_000,
        1_794_504_600,
        1_794_508_200,
        1_794_511_800,
        1_794_515_400,
    ];

    /// A share's answer (`AAPL`) with a volume per row.
    fn share_body(rows: &[(i64, u32)]) -> String {
        rows_body("AAPL", rows)
            .replace("\"exchangeName\":\"CME\"", "\"exchangeName\":\"NMS\"")
            .replace("\"FUTURE\"", "\"EQUITY\"")
    }

    /// A share's hour is Yahoo's own on the regular session: asked as `1h`, kept where it opens
    /// (10:30, not 10:00), folded to 2h and 4h from the 09:30 open as the grid cuts them, and its
    /// reach is two years. The extended hours (which Yahoo's hour does not follow) and the other
    /// listings still ask for half hours.
    #[test]
    fn a_shares_hours_are_asked_for_as_hours_and_kept_where_they_open() {
        // A bar before the window, as its lead brings, then the session.
        let rows: Vec<(i64, u32)> = std::iter::once(HOURS_12[0] - 20 * 86_400)
            .chain(HOURS_12)
            .map(|stamp| (stamp, 100))
            .collect();
        let rig = Rig::new();
        rig.http.on("interval=1h", &share_body(&rows));
        let hours = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("AAPL"),
                Timeframe::HOUR_1,
                7,
            ))
            .expect("hours");
        let urls = rig.http.urls();
        assert!(
            urls[0].contains("/chart/AAPL?interval=1h&")
                && urls[0].ends_with("includePrePost=false"),
            "{urls:?}"
        );
        assert_eq!(urls.len(), 1, "{urls:?}");
        let opens: Vec<i64> = hours.iter().map(|bar| bar.open_time / 1000).collect();
        assert_eq!(opens, HOURS_12);
        // The last is the session's last half hour, cut at the close.
        assert_eq!(hours[6].close_time + 1, 1_794_517_200_000);

        let rig = Rig::new();
        rig.http.on("interval=1h", &share_body(&rows));
        let fours = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("AAPL"),
                Timeframe::HOUR_4,
                2,
            ))
            .expect("4h");
        let opens: Vec<i64> = fours.iter().map(|bar| bar.open_time / 1000).collect();
        // 09:30 and 13:30; the second is 2.5 hours long, to the close at 16:00.
        assert_eq!(opens, [HOURS_12[0], HOURS_12[4]]);
        assert_eq!(fours[1].close_time + 1, 1_794_517_200_000);
        assert_eq!(fours[0].volume, 400.0);

        // Two years of them, no further.
        let rig = Rig::new();
        rig.http.on("interval=1h", &share_body(&rows));
        let now = rig.clock.now_ms();
        let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
            &symbol("AAPL"),
            Timeframe::HOUR_4,
            5_000,
        ));
        let urls = rig.http.urls();
        let start: i64 = urls[0]
            .split("period1=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(start >= (now - 720 * DAY_MS) / 1000, "{urls:?}");
        assert!(start < (now - 600 * DAY_MS) / 1000, "{urls:?}");
    }

    /// Yahoo's hour is not the extended grid's (the clock hour before the open and after the
    /// close, the 09:30 one between), nor a Toronto, European or index market's: half hours.
    #[test]
    fn hours_outside_the_regular_session_of_a_share_are_asked_for_as_half_hours() {
        use degenview_market_core::market::session::SessionMode;
        for (text, kind, session, asked) in [
            (
                "AAPL",
                "EQUITY",
                SessionMode::Extended,
                "includePrePost=true",
            ),
            (
                "AAPL",
                "EQUITY",
                SessionMode::Hours24,
                "includePrePost=true",
            ),
            (
                "RY.TO",
                "EQUITY",
                SessionMode::Regular,
                "includePrePost=false",
            ),
            (
                "^GSPC",
                "INDEX",
                SessionMode::Regular,
                "includePrePost=false",
            ),
        ] {
            for timeframe in [Timeframe::HOUR_1, Timeframe::HOUR_4] {
                let rig = Rig::new();
                rig.http.on(
                    "/v8/finance/chart/",
                    &market_body(text, kind, "USD", &[1_794_891_600]),
                );
                let market = symbol(text).in_session(session);
                let _ = venue(&rig).fetch_candles(&CandleRequest::latest(&market, timeframe, 3));
                let urls = rig.http.urls();
                assert!(
                    urls[0].contains("interval=30m&") && urls[0].ends_with(asked),
                    "{text} {session:?} {timeframe:?}: {urls:?}"
                );
            }
        }
    }

    /// On a half day (27 November 2026, closing at 13:00) Yahoo stamps the last hour at the close,
    /// 13:00, though it holds the half hour from 12:30 (volume 0: the same prices as the half hours
    /// 12:30 and 13:00 make). It is the bar that opens at 12:30; the bar of another day's 16:00
    /// print, and the answer's appended price, fall in the bucket they belong to.
    #[test]
    fn a_half_days_last_hour_is_stamped_at_the_close_and_opens_at_12_30() {
        let day = |h: i64, m: i64| 1_795_789_800 + (h * 60 + m - 570) * 60;
        let body = share_body(&[
            (day(9, 30), 10),
            (day(10, 30), 20),
            (day(11, 30), 30),
            (day(13, 0), 0),
        ]);
        let bars = parse_bars(&body, Timeframe::HOUR_1, i64::MAX).expect("bars");
        let opens: Vec<i64> = bars.iter().map(|bar| bar.open_time / 1000).collect();
        assert_eq!(opens, [day(9, 30), day(10, 30), day(11, 30), day(12, 30)]);
        // It closes at the close, not at 13:30.
        assert_eq!(bars[3].close_time + 1, day(13, 0) * 1000);
        // A regular day's 16:00 print too: it is not a bar of its own.
        let body = share_body(&[(HOURS_12[6], 5), (1_794_517_200, 0)]);
        let bars = parse_bars(&body, Timeframe::HOUR_1, i64::MAX).expect("bars");
        assert_eq!(
            bars.iter()
                .map(|bar| bar.open_time / 1000)
                .collect::<Vec<_>>(),
            [HOURS_12[6], HOURS_12[6]]
        );
        // Other lengths are where Yahoo stamps them, and the extended grid's too: on the clock.
        let half_hour = parse_bars(&body, Timeframe::MINUTE_30, i64::MAX).expect("bars");
        assert_eq!(half_hour[1].open_time / 1000, 1_794_517_200);
    }

    /// A row of `AAPL`: stamp, open, high, low and close, volume.
    type PricedRow = (i64, [f64; 4], u32);

    fn priced(rows: &[PricedRow]) -> String {
        priced_as("AAPL", "NMS", "EQUITY", rows)
    }

    fn priced_as(symbol: &str, exchange: &str, kind: &str, rows: &[PricedRow]) -> String {
        let column = |value: &dyn Fn(&PricedRow) -> String| {
            rows.iter().map(value).collect::<Vec<_>>().join(",")
        };
        format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"{symbol}","currency":"USD",
            "exchangeName":"{exchange}","instrumentType":"{kind}"}},"timestamp":[{}],
            "indicators":{{"quote":[{{"open":[{}],"high":[{}],"low":[{}],"close":[{}],
            "volume":[{}]}}]}}}}],"error":null}}}}"#,
            column(&|row| row.0.to_string()),
            column(&|row| row.1[0].to_string()),
            column(&|row| row.1[1].to_string()),
            column(&|row| row.1[2].to_string()),
            column(&|row| row.1[3].to_string()),
            column(&|row| row.2.to_string()),
        )
    }

    /// A half day's last hour (measured on `AAPL`, 2026-11-27) is stamped at the close with no
    /// volume and holds the trading after it: its high and close are those of the half hour at
    /// 13:00, a print after the close. Within the half hours' reach it is made from the half hours
    /// the session keeps, as a fold does (here 12:30 alone), prices and volume.
    #[test]
    fn a_half_days_last_hour_is_made_from_the_half_hours_the_session_keeps() {
        let rig = Rig::new();
        let day = |h: i64, m: i64| 1_795_789_800 + (h * 60 + m - 570) * 60;
        let flat = [10.0; 4];
        let hours = priced(&[
            (day(9, 30) - 20 * 86_400, flat, 1),
            (day(9, 30), flat, 10),
            (day(10, 30), flat, 20),
            (day(11, 30), flat, 30),
            (day(13, 0), [358.02, 359.07, 357.46, 358.75], 0),
            (day(13, 41), flat, 0),
        ]);
        let halves = priced(&[
            (day(12, 30), [358.02, 359.0, 357.46, 358.70], 300),
            (day(13, 0), [358.77, 359.07, 358.30, 358.75], 0),
        ]);
        rig.http
            .on("interval=1h", &hours)
            .on("interval=30m", &halves);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("AAPL"),
                Timeframe::HOUR_1,
                4,
            ))
            .expect("hours");
        let opens: Vec<i64> = bars.iter().map(|bar| bar.open_time / 1000).collect();
        assert_eq!(opens, [day(9, 30), day(10, 30), day(11, 30), day(12, 30)]);
        let last = &bars[3];
        assert_eq!(
            (last.open, last.high, last.low, last.close, last.volume),
            (358.02, 359.0, 357.46, 358.70, 300.0)
        );
        // The half hours are asked past the close: a request that ends at it has the prints
        // after it folded into the 12:30 half.
        let urls = rig.http.urls();
        let halves_url = urls.iter().find(|url| url.contains("interval=30m"));
        assert!(
            halves_url.is_some_and(|url| url.contains(&format!("period2={}&", day(13, 30)))),
            "{urls:?}"
        );
        // Its close is the session's, 13:00; the hours before it are as they came.
        assert_eq!(last.close_time + 1, day(13, 0) * 1000);
        assert_eq!(bars[0].volume, 10.0);
        // The same hour a fold of the half hours makes.
        let folded = Grid::UsEquities.fold(
            &parse_bars(&halves, Timeframe::MINUTE_30, i64::MAX).expect("halves"),
            Timeframe::HOUR_1,
            false,
        );
        assert_eq!(&folded[0], last);
    }

    /// A request that ends at a half day's close, or soon after, asks half an hour past it, with
    /// extended hours too; every other request ends where it was asked to.
    #[test]
    fn a_request_ending_at_a_half_days_close_reaches_past_it() {
        // 2026-11-27, New York: 09:30, then 13:00.
        let close = (1_795_789_800 + 210 * 60) * 1000;
        let half_hour = 30 * 60_000;
        for grid in [Grid::UsEquities, Grid::UsExtended] {
            for end in [close, close + half_hour - 1] {
                assert_eq!(period_end_ms(grid, end), close + half_hour);
            }
            for end in [close - 1, close + half_hour, close - 7 * DAY_MS] {
                assert_eq!(period_end_ms(grid, end), end);
            }
        }
        assert_eq!(period_end_ms(Grid::Globex, close), close);
    }

    /// The 2h and 4h of a half day end at the close with the price of the last half hour, not
    /// with the prints after 13:00 that Yahoo's last hour (stamped 13:00) holds: `SPY` on
    /// 2026-11-27 closed its 4h at 728.255 against its last half hour's 725.92.
    #[test]
    fn a_half_days_longer_candles_close_at_the_last_half_hours_price() {
        let day = |h: i64, m: i64| 1_795_789_800 + (h * 60 + m - 570) * 60;
        let flat = [10.0; 4];
        let hours = priced(&[
            (day(9, 30) - 20 * 86_400, flat, 1),
            (day(9, 30), flat, 10),
            (day(10, 30), flat, 20),
            (day(11, 30), flat, 30),
            // After the close: 13:00 prints at 360, far from the 12:30 half's 358.70.
            (day(13, 0), [358.02, 360.50, 357.46, 360.0], 0),
        ]);
        let halves = priced(&[
            (day(12, 30), [358.02, 359.0, 357.46, 358.70], 300),
            (day(13, 0), [358.77, 360.50, 358.30, 360.0], 0),
        ]);
        for (length, hours_in_bar) in [(Timeframe::parse("2h").unwrap(), 2), (Timeframe::HOUR_4, 4)]
        {
            let rig = Rig::new();
            rig.http
                .on("interval=1h", &hours)
                .on("interval=30m", &halves);
            let bars = venue(&rig)
                .fetch_candles(&CandleRequest::latest(&symbol("AAPL"), length, 1))
                .expect("longer candles");
            let last = bars.last().expect("a candle");
            assert_eq!(last.close, 358.70, "{length}: {last:?}");
            assert_eq!(last.high, 359.0, "{length}: {last:?}");
            assert_eq!(last.close_time + 1, day(13, 0) * 1000, "{length}");
            assert_eq!(hours_in_bar > 2, last.open_time == day(9, 30) * 1000);
        }
    }

    /// A regular day's last hour, trimmed at 16:00 by Yahoo, is whole: none is made from half hours
    /// and nothing more is asked. Nor is a half day's older than the half hours reach: they stay as
    /// Yahoo gave them, opening at 12:30, with no request for what is not served.
    #[test]
    fn only_a_half_day_within_the_half_hours_reach_is_made_from_them() {
        // Friday 2026-11-13, a regular day: the hours 09:30 to 15:30.
        let rig = Rig::new();
        let rows: Vec<PricedRow> = std::iter::once(HOURS_12[0] - 20 * 86_400)
            .chain(HOURS_12)
            .map(|stamp| (stamp, [10.0, 12.0, 9.0, 11.0], 100))
            .collect();
        rig.http.on("interval=1h", &priced(&rows));
        let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
            &symbol("AAPL"),
            Timeframe::HOUR_1,
            7,
        ));
        assert_eq!(rig.http.urls().len(), 1);

        // Friday 2025-11-28, a half day 353 days before the clock: 09:30, 10:30, 11:30 and 13:00.
        let rig = Rig::new();
        let now = rig.clock.now_ms();
        let stamps = [1_764_340_200, 1_764_343_800, 1_764_347_400, 1_764_352_800];
        let rows: Vec<PricedRow> = std::iter::once(stamps[0] - 20 * 86_400)
            .chain(stamps)
            .map(|stamp| (stamp, [10.0, 12.0, 9.0, 11.0], 100))
            .collect();
        rig.http.on("interval=1h", &priced(&rows));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
                Timeframe::HOUR_1,
                stamps[0] * 1000,
                now,
                10,
            ))
            .expect("hours");
        let opens: Vec<i64> = bars.iter().map(|bar| bar.open_time / 1000).collect();
        assert_eq!(opens, [stamps[0], stamps[1], stamps[2], stamps[2] + 3_600]);
        assert_eq!(bars[3].close_time + 1, stamps[3] * 1000);
        let urls = rig.http.urls();
        assert!(
            urls.iter().all(|url| url.contains("interval=1h")),
            "{urls:?}"
        );
    }

    /// A thinly traded share's hour says less volume than its half hours, or none: the hours from
    /// the first that says 0 to the last are given the half hours' where that is greater. A share
    /// whose hours all have volume costs no second request.
    #[test]
    fn a_shares_hour_short_of_its_half_hours_takes_their_volume() {
        let hours: Vec<(i64, u32)> = vec![
            (HOURS_12[0] - 20 * 86_400, 100),
            (HOURS_12[0], 100),
            (HOURS_12[1], 0),
            (HOURS_12[2], 117),
            (HOURS_12[3], 0),
            (HOURS_12[4], 90),
        ];
        let halves = share_body(&[
            (HOURS_12[0], 60),
            (HOURS_12[0] + 1800, 60),
            (HOURS_12[1], 40),
            (HOURS_12[1] + 1800, 30),
            (HOURS_12[2], 500),
            (HOURS_12[2] + 1800, 508),
            (HOURS_12[3], 0),
            (HOURS_12[3] + 1800, 0),
            (HOURS_12[4], 45),
            (HOURS_12[4] + 1800, 45),
        ]);
        let rig = Rig::new();
        rig.http
            .on("interval=1h", &share_body(&hours))
            .on("interval=30m", &halves);
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::latest(
                &symbol("AAPL"),
                Timeframe::HOUR_1,
                5,
            ))
            .expect("hours");
        let volumes: Vec<f64> = bars.iter().map(|bar| bar.volume).collect();
        // The first is before the first that says 0, so as it came; the last is as it came.
        assert_eq!(volumes, [100.0, 70.0, 1008.0, 0.0, 90.0]);
        let urls = rig.http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[1].contains("/chart/AAPL?interval=30m&") && urls[1].ends_with("false"));

        let rig = Rig::new();
        let whole: Vec<(i64, u32)> = std::iter::once(HOURS_12[0] - 20 * 86_400)
            .chain(HOURS_12)
            .map(|stamp| (stamp, 100))
            .collect();
        rig.http.on("interval=1h", &share_body(&whole));
        let _ = venue(&rig).fetch_candles(&CandleRequest::latest(
            &symbol("AAPL"),
            Timeframe::HOUR_1,
            7,
        ));
        assert_eq!(rig.http.urls().len(), 1);
    }
}
