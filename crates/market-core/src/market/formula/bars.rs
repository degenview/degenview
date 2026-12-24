//! A formula's candles out of its legs'.
//!
//! TradingView's rule on a daily chart, measured on 299 bars of
//! `BINANCE:BTCUSDT/BINANCE:ETHUSDT` and others (2026-12-09): open and close are the formula of
//! the legs' opens and closes; the formula of all their highs and of all their lows are two more
//! prices; the high is the largest of the four and the low the smallest. One leg's high is never
//! put with another's low. The volume is the sum of the legs', each market once.
//!
//! Its week of a spread is not that rule over the legs' weeks: it is the spread's days rolled up
//! (measured 2026-12-10), so the legs of anything longer than a day are put together in days.
//! TradingView builds its intraday spreads from one-minute bars (paid plans, not measured); here
//! they come from longer ones, so highs and lows there can differ.
//!
//! **Intraday, every leg's part of a bar is the same span of time** ([`Plan`]). The bars are those
//! of the leg that trades the least ([`DataSource::hours_market`](crate::DataSource::hours_market)),
//! cut on its grid. Legs that keep one market's hours have such bars already. Others are cut
//! elsewhere (a share's hour opens on the half, a coin's on the hour) or trade past the bar's end,
//! so they are asked for candles short enough to lie inside its hours whole:
//!
//! - Where every other leg trades all through those hours, as a coin does through a share's
//!   session, the short candles are made into the same bars and the legs put together in them.
//!   The leg that trades the least is asked for the chart's own length, which its provider may
//!   keep for longer (Yahoo keeps a share's hours for two years and its half hours for 59 days).
//! - Where one does not (New York and Frankfurt), all are put together in the short candles, which
//!   leaves out the time any of them is shut, and the result is rolled up.
//!
//! The short candles are as long as fits, and longer where a leg has none of those (`shorter`).
//!
//! A bar exists only where every leg has one, so nothing is carried forward, with one exception:
//! a leg that is a series of values of the user's own (figures, ticks, quotes:
//! [`DataSource::holds_last_value`](crate::DataSource::holds_last_value)) stands until its next
//! value, as it does compared on a chart. Such a leg makes no bars of its own beside legs that do;
//! a formula of such legs alone has a bar wherever any of them has a value. No bar reads a value
//! published after it ends, and none comes before a leg's first one.

use super::Formula;
use super::hours::Hours;
use crate::market::bucket::{FoldPlan, bucket_start_ms, gcd, next_bucket_start_ms};
use crate::market::natives::open_least;
use crate::{Kline, TimeUnit, Timeframe};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The most candles of a leg that a bar is made of where longer ones will do: a share's twelve hours
/// of half hours. A market that opens at ten to ten would take 144 of five minutes, and some venues
/// send 300 at a time.
const MOST_PER_BAR: i64 = 24;

/// How long before 00:00 UTC a venue may stamp the next day's bar: currency and futures sessions
/// open the evening before (Yahoo's week of a currency pair is stamped Sunday 21:00).
const EVENING_MS: i64 = 4 * 3_600_000;

/// How a chart of a formula is made from its legs: what each is asked for, and how the answers
/// become candles.
pub struct Plan<'a> {
    formula: &'a Formula,
    timeframe: Timeframe,
    /// The length the legs are put together at: the chart's own, or a shorter one that is then
    /// rolled up.
    joined: Timeframe,
    /// What each leg is asked for: [`Self::joined`], or a shorter one its bars are made of.
    asked: Vec<Timeframe>,
    /// The length that lies whole inside the hours and the bars of every leg that trades.
    pub(super) step_ms: i64,
    /// The hours the formula keeps.
    hours: Option<Hours>,
}

impl<'a> Plan<'a> {
    pub fn new(formula: &'a Formula, timeframe: Timeframe) -> Self {
        let legs = formula.legs();
        let whole = |joined: Timeframe, hours: Option<Hours>| Self {
            formula,
            timeframe,
            joined,
            asked: vec![joined; legs.len()],
            step_ms: joined.nominal_ms(),
            hours,
        };
        if !timeframe.is_intraday() {
            return whole(Timeframe::DAY_1, None);
        }
        let hours: Vec<Hours> = legs.iter().map(Hours::of).collect();
        let Some(least) = open_least(legs) else {
            return whole(timeframe, None);
        };
        let kept = hours[least];
        let same = |index: usize| index == least || hours[index].same(kept);
        // A value that stands is read wherever a bar is, whatever its own hours.
        let values = stands(formula);
        let all_stand = !values.contains(&false);
        let reads = |index: usize| values[index] && !all_stand;
        let through = |index: usize| {
            same(index) || values[index] || kept.are_known() && hours[index].spans(kept)
        };
        let all = || 0..legs.len();
        let as_charted = all().all(through);

        let trading: Vec<Hours> = all().filter(|i| !reads(*i)).map(|i| hours[i]).collect();
        let served = |length: Timeframe| {
            all()
                .filter(|index| !reads(*index) && !(as_charted && same(*index)))
                .all(|index| legs[index].serves(length))
        };
        let (short, step_ms) = shorter(timeframe, &trading, served);
        let joined = if as_charted { timeframe } else { short };
        let asked = all().map(|index| {
            if reads(index) {
                // Values make candles of any length: one that is filed in no bar before its time.
                let step = gcd(short.nominal_ms(), hours[index].grid().cut_step_ms());
                length_of(step).unwrap_or(short)
            } else if as_charted && same(index) {
                timeframe
            } else {
                short
            }
        });
        Self {
            asked: asked.collect(),
            step_ms,
            ..whole(joined, Some(kept))
        }
    }

    pub fn formula(&self) -> &'a Formula {
        self.formula
    }

    /// The length of the candles the plan makes.
    pub fn timeframe(&self) -> Timeframe {
        self.timeframe
    }

    /// The candle length leg `index` is asked for.
    pub fn asked(&self, index: usize) -> Timeframe {
        self.asked[index]
    }

    /// How many of leg `index`'s candles `bars` whole candles of the chart are made of at the
    /// most, and one bar's more where the oldest may be cut off.
    pub fn count(&self, index: usize, bars: usize) -> usize {
        match self.per_bar(index) {
            1 => bars,
            per_bar => bars.saturating_add(1).saturating_mul(per_bar),
        }
    }

    /// The most of leg `index`'s candles one of the chart's is made of.
    pub fn per_bar(&self, index: usize) -> usize {
        FoldPlan::new(self.timeframe, &[self.asked[index]]).map_or(1, FoldPlan::per_target)
    }

    /// Whether the chart's candles are days put together, of which the legs hold as many whichever
    /// days each trades.
    pub fn rolls_days_up(&self) -> bool {
        self.timeframe != self.joined && !self.joined.is_intraday()
    }

    /// The span leg `index` is asked for to make the candles that open in `start_ms..end_ms`: a
    /// day may be stamped the evening before it, and the last bar's shorter candles run on past
    /// the end, where that is no bar's open.
    pub fn reach(&self, index: usize, start_ms: i64, end_ms: i64) -> (i64, i64) {
        let start = start_ms.saturating_sub(self.lead_ms()).max(0);
        let made = self.asked[index] != self.timeframe;
        let end = match end_ms.checked_sub(1) {
            Some(last) if made && last < LAST_MS => match self.hours {
                Some(hours) => hours.grid().next_bucket_start_ms(self.timeframe, last),
                None => next_bucket_start_ms(self.timeframe, last),
            }
            .max(end_ms),
            _ => end_ms,
        };
        (start, end)
    }

    /// The part of the bar opening at `open_ms` that leg `index`, whose first candle is `first`,
    /// may be missing: a range to ask it for. None where it starts no later than the bar.
    pub fn missing(&self, index: usize, open_ms: i64, first: &Kline) -> Option<(i64, i64)> {
        let made = self.asked[index] != self.timeframe;
        let (start, _) = self.bar(self.asked[index], first.open_time);
        (made && start > open_ms).then_some((open_ms - self.lead_ms(), first.open_time))
    }

    /// The longest a leg's candle may be stamped before the bar it belongs to.
    fn lead_ms(&self) -> i64 {
        if self.joined.is_intraday() {
            0
        } else {
            EVENING_MS
        }
    }

    /// Where the bucket of `timeframe` a candle that opens at `open_ms` belongs to starts, and
    /// where the next one does. Venues stamp one day differently (Alpaca at New York's midnight, a
    /// coin at 00:00 UTC, a currency pair the evening before): days and longer go by their open a
    /// little later.
    fn bar(&self, timeframe: Timeframe, open_ms: i64) -> (i64, i64) {
        match self.hours {
            Some(hours) if timeframe.is_intraday() => {
                let grid = hours.grid();
                (
                    grid.bucket_start_ms(timeframe, open_ms),
                    grid.next_bucket_start_ms(timeframe, open_ms),
                )
            }
            _ => {
                let dated = open_ms.saturating_add(self.lead_ms());
                (
                    bucket_start_ms(timeframe, dated),
                    next_bucket_start_ms(timeframe, dated),
                )
            }
        }
    }

    /// The formula's candles, `series[i]` being those of leg `i` ([`Self::asked`]), oldest first.
    /// A bar whose open or close has no value (a division by zero) is left out. The first may lack
    /// its beginning ([`Self::missing`]).
    pub fn candles(&self, series: &[Vec<Kline>]) -> Vec<Kline> {
        if series.len() != self.asked.len() {
            return Vec::new();
        }
        let joined = combine(
            self.formula,
            &series
                .iter()
                .enumerate()
                .map(|(index, candles)| self.placed(index, candles))
                .collect::<Vec<_>>(),
        );
        if self.joined == self.timeframe {
            return joined;
        }
        made_of(joined.iter().map(|candle| {
            let (start, next) = self.bar(self.timeframe, candle.open_time);
            (start, next, candle)
        }))
    }

    /// Leg `index`'s candles of the length the legs are put together at, by the bucket each is in.
    fn placed<'k>(&self, index: usize, candles: &'k [Kline]) -> BTreeMap<i64, Cow<'k, Kline>> {
        if self.asked[index] == self.joined {
            return candles
                .iter()
                .map(|candle| {
                    let (start, _) = self.bar(self.joined, candle.open_time);
                    (start, Cow::Borrowed(candle))
                })
                .collect();
        }
        let values = stands(self.formula);
        let (stands, all_stand) = (values[index], !values.contains(&false));
        let length = self.asked[index].nominal_ms();
        let step = self.step_ms.max(1) as usize;
        let trades = |t_ms| self.hours.is_none_or(|hours| hours.trades_at(t_ms));
        made_of(candles.iter().filter_map(|candle| {
            let (start, next) = self.bar(self.joined, candle.open_time);
            // What comes while the formula's market is shut is part of no bar. A value that
            // stands is read by the next trading, in this bar or a later one, and with nothing
            // but such values each makes a bar whenever it comes.
            let end = if stands {
                next
            } else {
                candle.open_time + length
            };
            let read = all_stand || (candle.open_time..end).step_by(step).any(trades);
            if read {
                Some((start, next, candle))
            } else {
                stands.then_some((candle.open_time, candle.close_time + 1, candle))
            }
        }))
        .into_iter()
        .map(|candle| (candle.open_time, Cow::Owned(candle)))
        .collect()
    }
}

/// An instant long after any candle, past which no calendar is asked.
const LAST_MS: i64 = 253_402_300_800_000;

/// The candles that `timeframe` bars of markets of `hours` are made of, and the longest length that
/// lies whole inside all those hours and bars.
///
/// The two are one length, unless a leg has no such candles or a bar would be made of more than
/// [`MOST_PER_BAR`]. Then they are longer, as long as they still lie whole inside every bar: a bar in
/// which a market opens or shuts may hold a little more of another leg.
fn shorter(
    timeframe: Timeframe,
    hours: &[Hours],
    served: impl Fn(Timeframe) -> bool,
) -> (Timeframe, i64) {
    let bar = timeframe.nominal_ms();
    let common = |step: fn(Hours) -> i64| hours.iter().fold(bar, |ms, hours| gcd(ms, step(*hours)));
    let exact = common(Hours::step_ms);
    let cut = if hours.windows(2).all(|pair| pair[0].cut_like(pair[1])) {
        bar
    } else {
        common(|hours| hours.grid().cut_step_ms())
    };
    let lengths = (1..=cut / exact)
        .map(|count| count * exact)
        .filter(|length| cut % length == 0)
        .filter_map(|ms| Some((ms, length_of(ms)?)))
        .filter(|(_, length)| served(*length));
    let mut chosen = None;
    for (ms, length) in lengths {
        // Candles as long as the bar say nothing of when a market opened or shut in it: better
        // many short ones.
        if ms == bar && chosen.is_some() {
            break;
        }
        chosen = Some(length);
        if bar / ms <= MOST_PER_BAR {
            break;
        }
    }
    // Where a leg has none, it says so itself.
    let length = chosen.or_else(|| length_of(exact));
    (length.unwrap_or(timeframe), exact)
}

/// The candle length of `ms`, where there is one.
fn length_of(ms: i64) -> Option<Timeframe> {
    let seconds = ms / 1_000;
    let (count, unit) = if seconds % 60 == 0 {
        (seconds / 60, TimeUnit::Minute)
    } else {
        (seconds, TimeUnit::Second)
    };
    Timeframe::new(u16::try_from(count).ok()?, unit).ok()
}

/// Which of the legs are series of values that stand until the next one.
fn stands(formula: &Formula) -> Vec<bool> {
    let legs = formula.legs().iter();
    legs.map(|leg| leg.source.holds_last_value(&leg.symbol))
        .collect()
}

/// One candle for each run of `candles` with the same start, which is where it opens; it closes
/// before `next`. Each is `(start, next, candle)`.
fn made_of<'k>(candles: impl Iterator<Item = (i64, i64, &'k Kline)>) -> Vec<Kline> {
    let mut made: Vec<Kline> = Vec::new();
    for (start, next, candle) in candles {
        match made.last_mut() {
            Some(last) if last.open_time == start => last.absorb(candle),
            _ => made.push(Kline {
                open_time: start,
                close_time: next - 1,
                ..candle.clone()
            }),
        }
    }
    made
}

/// The candles of `formula` where every leg has one, `by_bucket[i]` being those of
/// `formula.legs()[i]` by the bucket each is in. A bar keeps its legs' own times where they agree,
/// else it takes the bucket's.
fn combine(formula: &Formula, by_bucket: &[BTreeMap<i64, Cow<'_, Kline>>]) -> Vec<Kline> {
    let stands = stands(formula);
    // Where there can be a bar: where a leg that does not stand has one, or, with every leg
    // standing, where any has a value.
    let keys: BTreeSet<i64> = match stands.iter().position(|stands| !stands) {
        Some(index) => by_bucket[index].keys().copied().collect(),
        None => by_bucket
            .iter()
            .flat_map(|candles| candles.keys().copied())
            .collect(),
    };
    // Each leg's candle for the bar, and whether it is an earlier one still standing.
    let mut row: Vec<(&Kline, bool)> = Vec::with_capacity(by_bucket.len());
    let mut values = vec![0.0; by_bucket.len()];
    keys.into_iter()
        .filter_map(|key| {
            row.clear();
            for (candles, &stands) in by_bucket.iter().zip(&stands) {
                row.push(match candles.get(&key) {
                    Some(candle) => (candle.as_ref(), false),
                    None if stands => (candles.range(..key).next_back()?.1.as_ref(), true),
                    None => return None,
                });
            }
            // A standing value is one price for the whole bar: its last.
            let mut price = |of: fn(&Kline) -> f64| {
                for (value, &(candle, standing)) in values.iter_mut().zip(&row) {
                    *value = if standing { candle.close } else { of(candle) };
                }
                formula.value(&values)
            };
            let open = price(|c| c.open);
            let close = price(|c| c.close);
            if !open.is_finite() || !close.is_finite() {
                return None;
            }
            let extremes = [price(|c| c.high), price(|c| c.low)];
            let mut high = open.max(close);
            let mut low = open.min(close);
            for extreme in extremes.into_iter().filter(|value| value.is_finite()) {
                high = high.max(extreme);
                low = low.min(extreme);
            }
            let own = || {
                row.iter()
                    .filter(|(_, standing)| !standing)
                    .map(|(c, _)| *c)
            };
            let first = own().next()?;
            let agreed = own().all(|c| c.open_time == first.open_time);
            let open_time = if agreed { first.open_time } else { key };
            let close_time = own().map(|c| c.close_time).max().unwrap_or(open_time);
            Some(Kline {
                open_time,
                close_time,
                open,
                high,
                low,
                close,
                volume: own().map(|c| c.volume).sum(),
            })
        })
        .collect()
}
