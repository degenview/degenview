//! Yahoo candles: `chart/{symbol}?interval=&period1=&period2=` answers parallel arrays, `timestamp`
//! and `indicators.quote[0].{open,high,low,close,volume}`, oldest first, with `null` where a row
//! has no trade. Adapted from yfinance-rs (MIT), see `NOTICE.md`.
//!
//! Yahoo serves a window, not a count, and bounds it by how fine the bars are: 1 minute reaches back
//! 30 days and is answered 8 days at a time, 5 to 30 minutes reach back 60 days. Always asked with a
//! `period1` and `period2`: `range=max` is silently coarsened by Yahoo. Prices are split-adjusted
//! only (the `quote` arrays, never `adjclose`), as TradingView shows a stock and as Alpaca's bars are
//! asked for. Yahoo adjusts intraday bars only in part, by where the request ends: see `splits`.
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
//! A `period1` is never in a weekend: Yahoo answers `^VIX`'s days with a 500 ("Server caught an
//! exception") for one on the Sunday US daylight saving time begins.

use super::Yahoo;
use super::auth::Auth;
use super::splits::{self, Split};
use super::wire::{
    CHART_STATUSES, CHART_URL, api_error, is_charted, is_empty_range, is_symbol, json,
    path_segment, price,
};
use crate::candles::market_plan;
use crate::error::{ErrorKind, ProviderError};
use crate::venue::candles::{CandleRequest, CandleSource, Span};
use degenview_market_core::market::bucket::{FoldPlan, Grid};
use degenview_market_core::market::index;
use degenview_market_core::market::session::{self, forex};
use degenview_market_core::{DataSource, Kline, TimeUnit, Timeframe};
use serde_json::Value;
use std::ops::Range;

const DAY_MS: i64 = 86_400_000;
/// The most bars one fetch keeps.
const MAX_BARS: usize = 20_000;

/// The `interval` Yahoo takes for a length it serves natively.
fn token(timeframe: Timeframe) -> String {
    match timeframe.unit() {
        TimeUnit::Minute => format!("{}m", timeframe.count()),
        TimeUnit::Day => format!("{}d", timeframe.count()),
        unit => unreachable!("Yahoo's natives hold no {unit:?} bars"),
    }
}

/// How far back from now Yahoo serves bars of this length (it answers an error for a `period1`
/// older). A little under its documented 30 and 60 days, which are counted from a moment of its
/// own. Days go back to the start of trading.
fn reach_ms(timeframe: Timeframe) -> Option<i64> {
    match (timeframe.unit(), timeframe.count()) {
        (TimeUnit::Minute, 1) => Some(29 * DAY_MS),
        (TimeUnit::Minute, _) => Some(59 * DAY_MS),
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

/// 1970-01-01: Yahoo's days begin well after it, and an earlier `period1` costs it nothing.
const EARLIEST_MS: i64 = 0;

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
    if grid.is_forex_day() {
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
    fn request_reach(&self) -> Option<usize> {
        Some(MAX_BARS)
    }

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
                let start = start_ms.max(earliest);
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
        let mut fetch = Fetch::new(symbol, bar, asked.start, now);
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
            let before = if hi == asked.end { until } else { hi };
            let (page, dropped) = self.fetch_window(&mut fetch, lo..hi, before)?;
            bars.extend(plan.grid().retain_traded(page, bar));
            dropped_to = dropped_to.max(dropped);
            hi = lo;
        }
        bars.sort_by_key(|candle| candle.open_time);
        bars.dedup_by_key(|candle| candle.open_time);
        // Before the cut, which may take the day a copy was made of.
        if bar == Timeframe::DAY_1 {
            self.replace_copied_volume(symbol, &mut bars, now);
        }
        let excess = bars.len().saturating_sub(limit);
        bars.drain(..excess);
        // Whole from where it was asked, not from where a window of it was.
        let whole_from = dropped_to.map_or(asked.start, |end: i64| end.max(asked.start));
        Ok(Bars { bars, whole_from })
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
            let mut fetch = Fetch::new(symbol, half_hour, open, now);
            let Ok(halves) = self.ask(&mut fetch, from..close, close - 1) else {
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

    /// The bars of the fetch's length that open from `asked.start` and before `before`, as one
    /// request over `asked` answers them (what an answer holds beyond that is not counted by
    /// whoever pages), and where the bar ends that was left out for coming first, if one was.
    fn fetch_window(
        &self,
        fetch: &mut Fetch<'_>,
        asked: Range<i64>,
        before: i64,
    ) -> Result<(Vec<Kline>, Option<i64>), ProviderError> {
        let bar = fetch.bar;
        let Range {
            start: start_ms,
            end: end_ms,
        } = asked;

        let grid = DataSource::Yahoo.market_grid(fetch.symbol);
        // Nothing but a weekend: no bar to ask for.
        if skip_weekend(grid, start_ms) >= end_ms {
            return Ok((Vec::new(), None));
        }
        let lead = lead_ms(bar);
        let wanted_from = start_ms - lead;
        let from = wanted_from.max(earliest_start_ms(bar, self.clock.now_ms()));
        let mut bars = self.ask(fetch, from..end_ms, before)?;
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
                self.ask_again(fetch, first);
            }
            bars.retain(|candle| candle.open_time >= start_ms);
        }
        // Yahoo ends an answer with the price now, past `period2` too.
        bars.retain(|candle| candle.open_time < before);
        if lead > 0 {
            self.confirm_end(fetch, &mut bars, end_ms);
        }
        Ok((bars, dropped_to))
    }

    /// Drops the bars Yahoo made up at the end of an answer to a request up to `asked_to`: flat,
    /// with no volume, and missing from a longer answer that holds a later trade. A real one is in
    /// both. A range that reaches the time the fetch began has nothing later to ask for.
    /// Without a longer answer to judge by, a refused or failed request included, they stay.
    fn confirm_end(&self, fetch: &mut Fetch<'_>, bars: &mut Vec<Kline>, asked_to: i64) {
        let (bar, now) = (fetch.bar, fetch.now);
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
        let Ok(longer) = self.ask(fetch, from..to, to) else {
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
    fn ask_again(&self, fetch: &mut Fetch<'_>, first: &mut Kline) {
        let bar = fetch.bar;
        let open = first.open_time;
        let from = (open - long_lead_ms(bar)).max(earliest_start_ms(bar, self.clock.now_ms()));
        let Ok(answer) = self.ask(fetch, from..open + bar.nominal_ms(), open) else {
            return;
        };
        let at = answer.iter().position(|candle| candle.open_time == open);
        if let Some(at) = at.filter(|&at| at > 0) {
            *first = answer[at].clone();
        }
    }

    /// One request: Yahoo's bars from `asked.start` (a weekend's moved to its Monday) to
    /// `asked.end`, none of them stamped after `until`, on today's share count.
    fn ask(
        &self,
        fetch: &mut Fetch<'_>,
        asked: Range<i64>,
        until: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let Fetch { symbol, bar, .. } = *fetch;
        let period2 = (asked.end + 999).div_euclid(1000);
        // Days come adjusted, and only a share splits.
        let splits_apply = bar.is_intraday() && is_share(symbol);
        let events = if splits_apply { "&events=split" } else { "" };
        let url = format!(
            "{CHART_URL}/{}?interval={}&period1={}&period2={period2}&includePrePost=false{events}",
            path_segment(symbol),
            token(bar),
            skip_weekend(DataSource::Yahoo.market_grid(symbol), asked.start).div_euclid(1000),
        );
        let Some(body) = self.chart(&url)? else {
            return Ok(Vec::new());
        };
        // A split takes effect for an answer on its date, so one that ends today misses none.
        let ends_earlier = session::local_day(period2 * 1000) < session::local_day(fetch.now);
        let later = if splits_apply && ends_earlier {
            self.later_splits(fetch)?
        } else {
            &[]
        };
        parse_bars(&body, bar, until, later)
    }

    /// The splits from the fetch's first bar to now, asked for once a fetch: those an answer that
    /// ends in the past knows nothing of. Without them its prices cannot be told apart from
    /// adjusted ones, so a refusal is the request's.
    fn later_splits<'a>(&self, fetch: &'a mut Fetch<'_>) -> Result<&'a [Split], ProviderError> {
        if fetch.splits.is_none() {
            // A week of days before it, so that the answer has bars to list a split with.
            let url = format!(
                "{CHART_URL}/{}?interval=1d&period1={}&period2={}&events=split",
                path_segment(fetch.symbol),
                skip_weekend(
                    Grid::UsEquities,
                    (fetch.since - 7 * DAY_MS).max(EARLIEST_MS)
                )
                .div_euclid(1000),
                fetch.now.div_euclid(1000),
            );
            let splits = match self.chart(&url)? {
                Some(body) => parse_splits(&body)?,
                None => Vec::new(),
            };
            fetch.splits = Some(splits);
        }
        Ok(fetch.splits.as_deref().unwrap_or_default())
    }

    /// The body of a chart request, `None` for a window with no bar (older than the listing),
    /// which is an empty range and not a failure.
    fn chart(&self, url: &str) -> Result<Option<String>, ProviderError> {
        let answer = self.send_answer(url, Auth::Cookie)?;
        if is_empty_range(answer.status, &answer.body) {
            return Ok(None);
        }
        if !(200..=299).contains(&answer.status) {
            return Err(ProviderError::http_with(
                DataSource::Yahoo,
                CHART_STATUSES,
                crate::ports::http::Error::Status(answer.status),
            ));
        }
        Ok(Some(answer.body))
    }
}

/// What the requests of one fetch share.
struct Fetch<'a> {
    symbol: &'a str,
    /// The length asked of Yahoo.
    bar: Timeframe,
    /// Where the bars wanted begin: no request of the fetch ends before it.
    since: i64,
    /// When the fetch began.
    now: i64,
    /// The splits from `since` to `now`, once an answer needed them.
    splits: Option<Vec<Split>>,
}

impl<'a> Fetch<'a> {
    fn new(symbol: &'a str, bar: Timeframe, since: i64, now: i64) -> Self {
        Self {
            symbol,
            bar,
            since,
            now,
            splits: None,
        }
    }
}

/// Whether `symbol` is a share or a fund: not one of the venue's indices, futures or currency
/// pairs.
fn is_share(symbol: &str) -> bool {
    index::find(symbol).is_none() && DataSource::Yahoo.contract(symbol).is_none()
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

/// Where a bar of `timeframe` that opens at `open_ms` ends: a millisecond before the next opens.
fn close_ms(timeframe: Timeframe, open_ms: i64) -> i64 {
    open_ms + timeframe.nominal_ms() - 1
}

/// Where Yahoo's bar stamped `stamp_ms` opens here: an intraday bar where it is stamped, a day's at
/// the UTC midnight of its trading date. Yahoo stamps a stock's day at the session's open, 09:30 New
/// York; a future's at midnight New York of the date, 09:30 on a short day; and a currency pair's at
/// midnight UTC, which is its trading day's (it opens at 17:00 New York the evening before).
///
/// While a session trades, Yahoo ends an intraday answer with the price now, stamped at the moment
/// it was read (not on a bar's boundary) with no volume. It is the forming bar's only figure, so it
/// is put in the bar it falls in, and the next answer's finished bar takes its place.
fn open_ms(timeframe: Timeframe, grid: Grid, stamp_ms: i64) -> i64 {
    if timeframe.is_intraday() {
        stamp_ms - stamp_ms.rem_euclid(timeframe.nominal_ms())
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

/// `{"chart":{"result":[…],"error":null}}`: the one result of a chart answer, if it has one.
fn parse_result(body: &str) -> Result<Option<Value>, ProviderError> {
    let mut value = json(body)?;
    let chart = value
        .get_mut("chart")
        .ok_or_else(|| ProviderError::malformed(DataSource::Yahoo, "no chart"))?;
    if let Some(error) = chart.get("error").filter(|error| !error.is_null()) {
        return Err(api_error(error));
    }
    Ok(chart.pointer_mut("/result/0").map(Value::take))
}

fn parse_splits(body: &str) -> Result<Vec<Split>, ProviderError> {
    Ok(parse_result(body)?
        .as_ref()
        .map(splits::listed)
        .unwrap_or_default())
}

/// A result's `{"timestamp":[…],"indicators":{"quote":[{"open":[…],…}]}}`. A row with a missing
/// price is left out, its neighbours kept, as is one stamped after `until` (one at `until` may be
/// the closing value of the candle before it). `later` are the splits an intraday answer may not
/// reach (see `splits`); a day's answer is adjusted as it is.
fn parse_bars(
    body: &str,
    length: Timeframe,
    until: i64,
    later: &[Split],
) -> Result<Vec<Kline>, ProviderError> {
    let Some(result) = parse_result(body)? else {
        return Ok(Vec::new());
    };
    let answered = if length.is_intraday() {
        splits::listed(&result)
    } else {
        Vec::new()
    };
    // Which market this is, before its prices are taken for dollars on the New York session.
    let meta = |name: &str| {
        result
            .pointer(&format!("/meta/{name}"))
            .and_then(Value::as_str)
    };
    let symbol = meta("symbol").unwrap_or_default();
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
        let opened = open_ms(length, grid, stamp * 1000);
        if opened > until {
            continue;
        }
        let adjusted = splits::adjustment(stamp * 1000, &answered, later);
        let price = |value: f64| price(symbol, value / adjusted.price_divisor);
        out.push(Kline {
            open_time: opened,
            close_time: close_ms(length, opened),
            open: price(o),
            high: price(h),
            low: price(l),
            close: price(c),
            volume: at(volume, row).filter(|_| has_volume).unwrap_or(0.0) * adjusted.volume_factor,
        });
    }
    if length.is_intraday() {
        take_closing_print(&mut out, length, grid);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::CandleRequest;
    use crate::yahoo::tests::{
        DAYS, INVZ_AFTER, INVZ_BEFORE, INVZ_SPLITS, MINUTES, SENEA_AFTER, SENEA_BEFORE,
        SENEA_SPLITS, venue,
    };
    use degenview_market_core::VenueSymbol;

    fn symbol(text: &str) -> VenueSymbol {
        VenueSymbol::new(DataSource::Yahoo, text)
    }

    #[test]
    fn a_row_with_no_price_is_left_out_and_its_neighbours_kept() {
        let bars = parse_bars(MINUTES, Timeframe::MINUTE_5, i64::MAX, &[]).expect("bars");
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
        let bars = parse_bars(body, Timeframe::MINUTE_1, i64::MAX, &[]).expect("bars");
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[1].open_time, 1_796_222_820_000);
        assert_eq!(bars[1].close_time, 1_796_222_820_000 + 60_000 - 1);
        assert_eq!(bars[1].close, 350.99);
        assert_eq!(bars[0].open_time % 60_000, 0);
    }

    #[test]
    fn a_days_bar_opens_at_the_utc_midnight_of_its_trading_date() {
        let bars = parse_bars(DAYS, Timeframe::DAY_1, i64::MAX, &[]).expect("bars");
        // Stamped 09:30 New York on 2026-11-13, 14:30 UTC.
        assert_eq!(bars[2].open_time, 1_794_528_000_000);
        assert_eq!(bars[0].open_time % DAY_MS, 0);
        assert_eq!(bars[0].close_time, bars[0].open_time + DAY_MS - 1);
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
            parse_bars(&body(symbol, "INDEX"), Timeframe::DAY_1, i64::MAX, &[]).expect("bars")[0]
                .volume
        };
        assert_eq!(volume("^GSPC"), 500.0);
        assert_eq!(volume("^RUT"), 0.0);
        // The Nasdaq 100's daily figure is the Composite's: only its intraday bars keep theirs.
        assert_eq!(volume("^NDX"), 0.0);
        assert_eq!(
            parse_bars(&body("^NDX", "INDEX"), Timeframe::MINUTE_30, i64::MAX, &[]).expect("bars")
                [0]
            .volume,
            500.0
        );
        // Other hours, so not listed; and a listed symbol that is not what the list says.
        for (symbol, kind) in [("^TNX", "INDEX"), ("^GSPC", "EQUITY")] {
            assert_eq!(
                parse_bars(&body(symbol, kind), Timeframe::DAY_1, i64::MAX, &[])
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
                &[],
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
                &[],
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
        let (start, end) = (sunday + 4 * DAY_MS, sunday + 4 * DAY_MS + 3_600_000);
        for (ticker, from) in [
            ("GC=F", sunday),
            ("EURUSD=X", sunday),
            ("AAPL", sunday + 3_600_000),
        ] {
            let rig = Rig::new();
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

    /// A future's or a currency pair's hours fold from half hours on the forex day, its days from
    /// Yahoo's days, which no fold of shorter bars could make for more than two months.
    #[test]
    fn hours_are_asked_for_as_half_hours_and_days_and_weeks_as_days() {
        for (timeframe, interval) in [
            (Timeframe::HOUR_1, "interval=30m&"),
            (Timeframe::HOUR_4, "interval=30m&"),
            (Timeframe::DAY_1, "interval=1d&"),
            (Timeframe::WEEK_1, "interval=1d&"),
            (Timeframe::MONTH_1, "interval=1d&"),
        ] {
            for (ticker, kind, currency, path) in [
                ("GC=F", "FUTURE", "USD", "GC%3DF"),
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
        let bars = parse_bars(&body("^VIX"), Timeframe::MINUTE_15, i64::MAX, &[]).expect("bars");
        assert_eq!(bars.len(), 1);
        assert_eq!(
            (bars[0].open, bars[0].high, bars[0].low, bars[0].close),
            (23.99, 24.12, 23.81, 23.81)
        );
        // Another index's answer is left as it came.
        let other = parse_bars(&body("^GSPC"), Timeframe::MINUTE_15, i64::MAX, &[]).expect("bars");
        assert_eq!(other.len(), 2);
    }

    /// Yahoo cuts half hours on the clock, which `^VIX`'s day (from 03:15) does not: its lengths
    /// fold from quarter hours, where a share's hours fold from half hours.
    #[test]
    fn vix_hours_are_asked_for_as_quarter_hours() {
        for (ticker, interval) in [("^VIX", "interval=15m&"), ("AAPL", "interval=30m&")] {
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
            parse_bars(missing, Timeframe::DAY_1, i64::MAX, &[])
                .unwrap_err()
                .kind,
            ErrorKind::UnknownSymbol
        );
        let other = r#"{"chart":{"result":null,"error":{"code":"Bad Request","description":"interval not served"}}}"#;
        assert_eq!(
            parse_bars(other, Timeframe::DAY_1, i64::MAX, &[])
                .unwrap_err()
                .kind,
            ErrorKind::Refused(Some("interval not served".to_owned()))
        );
        assert!(parse_bars("[", Timeframe::DAY_1, i64::MAX, &[]).is_err());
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
        let rig = unsplit_rig();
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
        let urls = bar_urls(&rig);
        // The windows that end before today share one request for the splits since.
        assert_eq!(rig.http.sent().len(), urls.len() + 1);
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

    /// A rig where a fetch that asks for the splits past its range is told of none.
    fn unsplit_rig() -> Rig {
        let rig = Rig::new();
        rig.http.on("?interval=1d&", &shares(&[]));
        rig
    }

    /// The addresses of the requests for bars, the one for the splits left out.
    fn bar_urls(rig: &Rig) -> Vec<String> {
        let mut urls = rig.http.urls();
        urls.retain(|url| !url.contains("?interval=1d&"));
        urls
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
        let rig = unsplit_rig();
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
        (read, bar_urls(&rig).remove(0))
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
        let rig = unsplit_rig();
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
        let urls = bar_urls(&rig);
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

    /// The half hour dropped at the end of Yahoo's reach takes its hour with it.
    #[test]
    fn an_hour_that_lost_its_first_half_at_the_end_of_the_reach_is_not_shown() {
        let half = Timeframe::MINUTE_30.nominal_ms();
        // 15:30 UTC, where an hour of the US session opens, is 59 days after another.
        let now = Rig::NOON + 3 * 3_600_000 + half;
        let earliest = now - 59 * DAY_MS;
        let rig = unsplit_rig();
        rig.clock
            .advance(std::time::Duration::from_secs(3 * 3_600 + 1_800));
        let rows: Vec<(i64, u32)> = (0..4).map(|row| (earliest + row * half, 100)).collect();
        rig.http.on("/v8/finance/chart/AAPL?", &shares(&rows));
        let bars = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("AAPL"),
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
        let rig = unsplit_rig();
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
        assert_eq!(bar_urls(&rig).len(), 2, "{:?}", bar_urls(&rig));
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
            let rig = unsplit_rig();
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
            assert_eq!(read, shown, "{name}: {:?}", bar_urls(&rig));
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
        let rig = unsplit_rig();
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
        let urls = bar_urls(&rig);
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

    /// 23:45 UTC on 2026-12-05, when the split answers were recorded.
    const RECORDED: u64 = 1_796_514_316_000;

    /// A rig whose clock reads [`RECORDED`].
    fn recorded_rig() -> Rig {
        let rig = Rig::new();
        rig.clock.advance(std::time::Duration::from_millis(
            RECORDED - Rig::NOON.unsigned_abs(),
        ));
        rig
    }

    /// The five minute bars of `ticker` that open from `start` to `before`, from a fetch up to
    /// `end`, as (open time, open, close, volume).
    fn split_bars(
        rig: &Rig,
        ticker: &str,
        start: i64,
        end: i64,
        before: i64,
    ) -> Vec<(i64, f64, f64, f64)> {
        venue(rig)
            .fetch_candles(&CandleRequest::between(
                &symbol(ticker),
                Timeframe::MINUTE_5,
                start,
                end,
                500,
            ))
            .expect("bars")
            .iter()
            .filter(|c| c.open_time < before)
            .map(|c| (c.open_time, c.open, c.close, c.volume))
            .collect()
    }

    /// Yahoo gave `SENEA`'s bar of 11-12 as 168.13 to a range that ended that day and 33.626 to
    /// one that reached the split, with 370 shares both times. `INVZ`'s reverse split is the same.
    #[test]
    fn a_range_that_ends_before_a_split_agrees_with_one_that_reaches_past_it() {
        let senea = (1_794_507_600_000, 1_794_508_200_000);
        let invz = (1_796_148_300_000, 1_796_149_800_000);
        for (ticker, (start, end), answers, expected) in [
            (
                "SENEA",
                senea,
                (SENEA_BEFORE, SENEA_AFTER, SENEA_SPLITS),
                // Five new shares for an old one.
                (1, (33.626, 33.626, 370.0 * 5.0)),
            ),
            (
                "INVZ",
                invz,
                (INVZ_BEFORE, INVZ_AFTER, INVZ_SPLITS),
                // One new share for twenty.
                (5, (2.716, 2.708, 14_482.0 * 0.05)),
            ),
        ] {
            let (before, after, splits) = answers;
            let address = format!("/v8/finance/chart/{ticker}?");

            let rig = recorded_rig();
            rig.http.on(&format!("{address}interval=1d&"), splits);
            rig.http.on(&format!("{address}interval=5m&"), before);
            let past = split_bars(&rig, ticker, start, end, end);

            let (count, first) = expected;
            assert_eq!(past.len(), count, "{ticker}: {past:?}");
            let (open_time, open, close, volume) = past[0];
            assert_eq!(open_time, start, "{ticker}");
            assert_eq!((open, close), (first.0, first.1), "{ticker}");
            assert!((volume - first.2).abs() < 1e-9, "{ticker}: {volume}");
            let urls = rig.http.urls();
            assert_eq!(urls.len(), 2, "{ticker}: {urls:?}");
            assert!(urls[0].ends_with("&events=split"), "{urls:?}");
            let listing = format!(
                "interval=1d&period1={}&period2={}&events=split",
                skip_weekend(Grid::UsEquities, start - 7 * DAY_MS) / 1000,
                RECORDED / 1000
            );
            assert!(urls[1].ends_with(&listing), "{listing}: {urls:?}");

            // A range up to now lists the split itself and asks nothing more.
            let rig = recorded_rig();
            rig.http.on(&format!("{address}interval=5m&"), after);
            let whole = split_bars(&rig, ticker, start, RECORDED as i64, end);
            assert_eq!(whole, past, "{ticker}");
            assert_eq!(rig.http.sent().len(), 1, "{ticker}");
        }
    }

    /// A range that ends before today but after a split lists it: only the volume is left to do.
    #[test]
    fn a_split_the_answer_lists_is_not_applied_to_its_prices_again() {
        let rig = recorded_rig();
        rig.http.on("AAPL?interval=1d&", SENEA_SPLITS);
        let after = SENEA_AFTER.replace("SENEA", "AAPL");
        rig.http.on("AAPL?interval=5m&", &after);
        let (start, end) = (1_794_507_600_000, 1_796_000_000_000);
        let bars = split_bars(&rig, "AAPL", start, end, end);
        assert_eq!(bars, [(start, 33.626, 33.626, 1_850.0)]);
    }

    /// Prices that cannot be told apart from adjusted ones are not shown.
    #[test]
    fn a_range_in_the_past_fails_when_its_splits_cannot_be_asked() {
        let rig = recorded_rig();
        rig.http
            .on_raw("SENEA?interval=1d&", 429, "Too Many Requests", &[]);
        rig.http.on("SENEA?interval=5m&", SENEA_BEFORE);
        let error = venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("SENEA"),
                Timeframe::MINUTE_5,
                1_794_507_600_000,
                1_794_508_200_000,
                500,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::RateLimited);
    }

    /// Nor has a future or a currency pair.
    #[test]
    fn a_future_and_a_currency_pair_are_asked_for_no_splits() {
        for (ticker, kind) in [("GC=F", "FUTURE"), ("EURUSD=X", "CURRENCY")] {
            let rig = recorded_rig();
            let at = 1_794_507_600_000;
            rig.http.on(
                "/v8/finance/chart/",
                &market_body(ticker, kind, "USD", &[(at - FIVE) / 1000, at / 1000]),
            );
            venue(&rig)
                .fetch_candles(&CandleRequest::between(
                    &symbol(ticker),
                    Timeframe::MINUTE_5,
                    at,
                    at + FIVE,
                    10,
                ))
                .expect("bars");
            let urls = rig.http.urls();
            assert!(!urls.is_empty());
            assert!(
                urls.iter()
                    .all(|url| !url.contains("events=split") && !url.contains("interval=1d")),
                "{ticker}: {urls:?}"
            );
        }
    }

    /// An index has no splits to ask for.
    #[test]
    fn an_index_is_asked_for_no_splits() {
        let rig = recorded_rig();
        let at = 1_794_507_600_000;
        rig.http.on(
            "%5EGSPC?",
            &answered(
                "^GSPC",
                "SNP",
                "INDEX",
                &[(at - FIVE, 19.9, 1), (at, 19.97, 1)],
            ),
        );
        venue(&rig)
            .fetch_candles(&CandleRequest::between(
                &symbol("^GSPC"),
                Timeframe::MINUTE_5,
                at,
                at + FIVE,
                10,
            ))
            .expect("bars");
        assert_eq!(rig.http.sent().len(), 1);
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
}
