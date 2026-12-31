//! What Yahoo's daily rows need before they are days: the rows of a future or currency pair told
//! apart, filled and repaired from half hours ([`Yahoo::repair_days`]), which a fetch asks for
//! once, and a day dropped whose session has not opened.

use super::Yahoo;
use super::klines::{DAY_MS, close_ms, earliest_start_ms, lead_ms};
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::session::{self, forex};
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::cell::OnceCell;

/// From where the forex trading day opens, 17:00 New York, to midnight there.
const EVENING_MS: i64 = 7 * 3_600_000;

/// How many half hours after its trading day opened a pair's row can still start over.
const RESTART_HALF_HOURS: i64 = 6;

/// How far past a range's end an evening's daily row may be dated: over a weekend and a holiday.
pub(super) const EVENING_DATE_AHEAD_MS: i64 = 4 * DAY_MS;

impl Yahoo {
    /// The days of `rows`, Yahoo's daily rows oldest first, that open before `until`.
    pub(super) fn repair_days(
        &self,
        symbol: &str,
        grid: Grid,
        rows: Vec<Kline>,
        until: i64,
        now: i64,
    ) -> Vec<Kline> {
        // Rows with a price alone wait while Yahoo's own days are told apart: they hold none.
        let (priceless, mut days): (Vec<Kline>, Vec<Kline>) =
            rows.into_iter().partition(is_priceless);
        let half_hours = HalfHours::new(self, symbol, grid, &days, now);
        let told = part_the_evening_session(symbol, grid, &mut days, &half_hours, now);
        // A row that may hold either of two days names none to make another beside. Rows with a
        // price alone that are all dated after it are other days', made either way.
        let newest = days.last().map(|day| day.open_time);
        if told || priceless.iter().all(|row| Some(row.open_time) > newest) {
            price_the_latest_days(symbol, grid, &mut days, priceless, &half_hours, now);
        } else {
            days.extend(priceless);
            days.sort_by_key(|day| day.open_time);
        }
        // A day made here may open past what was asked: the new one, at tomorrow's midnight.
        days.retain(|day| day.open_time < until);
        flatten_priceless(symbol, &mut days);
        replace_copied_volume(symbol, &mut days, &half_hours, now);
        drop_unopened_days(symbol, &mut days, now);
        days
    }
}

/// A future's or pair's row with a price and nothing else that no half hour could make a day of
/// is a flat candle at that price, rather than one from 0.
pub(super) fn flatten_priceless(symbol: &str, bars: &mut Vec<Kline>) {
    if DataSource::Yahoo.contract(symbol).is_none() {
        return;
    }
    bars.retain(|bar| !(is_priceless(bar) && bar.close == 0.0));
    for bar in bars.iter_mut().filter(|bar| is_priceless(bar)) {
        (bar.open, bar.high, bar.low) = (bar.close, bar.close, bar.close);
    }
}

/// The half hours a daily fetch repairs its days from: one request, made at the first need, that
/// reaches back a week, or to the oldest day in Yahoo's reach whose volume is a copy. A failed or
/// empty answer is not asked for again.
struct HalfHours<'a> {
    yahoo: &'a Yahoo,
    symbol: &'a str,
    grid: Grid,
    from: i64,
    now: i64,
    answer: OnceCell<Option<Vec<Kline>>>,
}

impl<'a> HalfHours<'a> {
    fn new(yahoo: &'a Yahoo, symbol: &'a str, grid: Grid, rows: &[Kline], now: i64) -> Self {
        let half_hour = Timeframe::MINUTE_30;
        let lead = lead_ms(half_hour);
        let week_ago = grid.trading_day(now) - 7;
        let oldest_copy = DataSource::Yahoo.contract(symbol).and_then(|_| {
            copied_volumes(rows)
                .map(|i| rows[i].open_time.div_euclid(DAY_MS))
                .find(|date| forex::day_open_ms(*date) - lead >= earliest_start_ms(half_hour, now))
        });
        let since = oldest_copy.map_or(week_ago, |date| date.min(week_ago));
        Self {
            yahoo,
            symbol,
            grid,
            from: forex::day_open_ms(since) - lead,
            now,
            answer: OnceCell::new(),
        }
    }

    fn get(&self) -> Option<&[Kline]> {
        let ask = || {
            let half_hour = Timeframe::MINUTE_30;
            self.yahoo
                .ask(
                    self.symbol,
                    half_hour,
                    self.grid,
                    self.from..self.now,
                    self.now,
                )
                .ok()
                .filter(|halves| !halves.is_empty())
        };
        self.answer.get_or_init(ask).as_deref()
    }
}

/// The days, oldest first, whose volume is that of the day before.
fn copied_volumes(days: &[Kline]) -> impl Iterator<Item = usize> + use<'_> {
    (1..days.len()).filter(|&i| days[i].volume > 0.0 && days[i].volume == days[i - 1].volume)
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
    symbol: &str,
    grid: Grid,
    days: &mut Vec<Kline>,
    half_hours: &HalfHours,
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
    let Some(halves) = half_hours.get() else {
        return false;
    };
    let made = |date| calendar.made(halves, date);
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

/// Yahoo's daily row for a future can carry a price and no open, high or low, each 0
/// (measured 2026-12-30 on all 22 futures, from 16:30 New York to past the evening's open,
/// and on a few during the session). The day of such a row in `priceless`, and one that went
/// missing beside it, is made from its half hours as in [`part_the_evening_session`]
/// and joins `days`, Yahoo's own, none of which is made again. A row whose day is still
/// missing joins them as it came.
fn price_the_latest_days(
    symbol: &str,
    grid: Grid,
    days: &mut Vec<Kline>,
    mut priceless: Vec<Kline>,
    half_hours: &HalfHours,
    now: i64,
) {
    if priceless.is_empty() {
        return;
    }
    if let Some(calendar) = ForexDays::of(symbol, grid) {
        let today = calendar.date_of(now);
        let date = |day: &Kline| calendar.date_of(day.open_time);
        // Yahoo has a row of a holiday's own now and then: it holds none of the next day.
        let held_date = |day: &Kline| {
            let own = day.open_time.div_euclid(DAY_MS);
            if calendar.is_future && session::is_holiday(own) {
                own
            } else {
                date(day)
            }
        };
        let recent = priceless.iter().map(date).find(|day| *day >= today - 7);
        if let Some(dated) = recent {
            // From the day after the last one with prices: the row may be stamped a day
            // late, with the time of a trade of the evening.
            let start = days
                .iter()
                .map(held_date)
                .rfind(|day| *day < dated)
                .map_or(dated, |before| before + 1)
                .max(today - 7);
            if let Some(halves) = half_hours.get() {
                // As far as Yahoo's days reach, or to today where its newest row has no price.
                let newest = days.last().map(held_date);
                let end = match newest {
                    Some(newest) if priceless.last().map(date) < Some(newest) => newest,
                    _ => today,
                };
                let made: Vec<Kline> = (start..=end)
                    .filter(|day| calendar.has_day(*day))
                    .filter(|day| !days.iter().any(|held| held_date(held) == *day))
                    .filter_map(|day| calendar.made(halves, day))
                    .collect();
                days.extend(made);
            }
        }
        priceless.retain(|row| !days.iter().any(|day| held_date(day) == date(row)));
    }
    days.append(&mut priceless);
    days.sort_by_key(|day| day.open_time);
}

/// Yahoo gives a future's last finished day the volume of the day before it once the next
/// session has opened, and corrects it later (seen 2026-12-07 on `ES=F`, `NQ=F`, `GC=F` and
/// `CL=F`; a holiday's can stay). Two days do not trade the same number of contracts, so such
/// a day's volume is added up from its half hours, which fall a few per cent short of a day's.
/// Where Yahoo no longer serves them, or the request fails, the day stays as it came.
fn replace_copied_volume(symbol: &str, days: &mut [Kline], half_hours: &HalfHours, now: i64) {
    if DataSource::Yahoo.contract(symbol).is_none() {
        return;
    }
    let half_hour = Timeframe::MINUTE_30;
    for i in copied_volumes(days).collect::<Vec<_>>() {
        // The trading day opens at 17:00 New York the evening before its date.
        let date = days[i].open_time.div_euclid(DAY_MS);
        let (open, close) = (forex::day_open_ms(date), forex::day_open_ms(date + 1));
        if open - lead_ms(half_hour) < earliest_start_ms(half_hour, now) {
            continue;
        }
        let Some(halves) = half_hours.get() else {
            return;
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

/// Whether `bar` came with a price and no open, high or low.
fn is_priceless(bar: &Kline) -> bool {
    bar.open == 0.0 && bar.high == 0.0 && bar.low == 0.0
}
