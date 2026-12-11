//! A formula's candles out of its legs'.
//!
//! TradingView's rule on a daily chart, measured on 299 bars of
//! `BINANCE:BTCUSDT/BINANCE:ETHUSDT` and others (2026-12-09): open and close are the formula of
//! the legs' opens and closes; the formula of all their highs and of all their lows are two more
//! prices; the high is the largest of the four and the low the smallest. One leg's high is never
//! put with another's low. The volume is the sum of the legs', each market once.
//!
//! Its week of a spread is not that rule over the legs' weeks: it is the spread's days rolled up
//! (measured 2026-12-10), so [`combine`] is given days for anything longer ([`leg_timeframe`],
//! [`roll_up`]). TradingView builds its intraday spreads from one-minute bars (paid plans, not
//! measured); here they come from the legs' candles of the same length, so highs and lows there
//! can differ.
//!
//! A bar exists only where every leg has one: nothing is carried forward.

use super::Formula;
use crate::market::bucket::{bucket_start_ms, next_bucket_start_ms};
use crate::{Kline, Timeframe};
use std::collections::BTreeMap;

const DAY_MS: i64 = 86_400_000;

/// How long before 00:00 UTC a venue may stamp the next day's bar: currency and futures sessions
/// open the evening before (Yahoo's week of a currency pair is stamped Sunday 21:00).
const EVENING_MS: i64 = 4 * 3_600_000;

/// The candle length the legs of a chart of `timeframe` are asked in: anything longer than a day
/// is made from days.
pub fn leg_timeframe(timeframe: Timeframe) -> Timeframe {
    if timeframe.nominal_ms() > DAY_MS {
        Timeframe::DAY_1
    } else {
        timeframe
    }
}

/// A formula's candles as candles of `timeframe`, which is longer than a day, each opening where
/// its bucket does.
pub fn roll_up(candles: &[Kline], timeframe: Timeframe) -> Vec<Kline> {
    let mut rolled: Vec<Kline> = Vec::new();
    for candle in candles {
        let start = bucket(timeframe, candle);
        match rolled.last_mut() {
            Some(last) if last.open_time == start => last.absorb(candle),
            _ => rolled.push(Kline {
                open_time: start,
                close_time: next_bucket_start_ms(timeframe, start) - 1,
                ..candle.clone()
            }),
        }
    }
    rolled
}

/// The longest a leg's candle of `timeframe` may open before its bucket: a currency pair's day
/// opens the evening before, and a share's hour on the half.
pub fn lead_ms(timeframe: Timeframe) -> i64 {
    let length = timeframe.nominal_ms();
    if length >= DAY_MS {
        EVENING_MS
    } else {
        length / 2
    }
}

/// Whether the day `candle` is the first of its bucket of `timeframe`: a rolled-up bar that
/// starts on a later one may be missing its beginning.
pub fn opens_its_bucket(candle: &Kline, timeframe: Timeframe) -> bool {
    bucket(Timeframe::DAY_1, candle) == bucket(timeframe, candle)
}

/// The bucket `candle` belongs to. Venues stamp one day differently (Alpaca at New York's
/// midnight, a coin at 00:00 UTC, a currency pair the evening before): days and longer go by
/// their open a little later. A shorter candle goes to the bucket start nearest its open, which
/// need not be a whole length away: the last `7h` of a day is three hours long.
fn bucket(timeframe: Timeframe, candle: &Kline) -> i64 {
    let open = candle.open_time;
    if timeframe.nominal_ms() >= DAY_MS {
        return bucket_start_ms(timeframe, open.saturating_add(EVENING_MS));
    }
    let start = bucket_start_ms(timeframe, open);
    let next = next_bucket_start_ms(timeframe, open);
    if open - start < next - open {
        start
    } else {
        next
    }
}

/// The candles of `formula`, `series[i]` being those of `formula.legs()[i]`, oldest first. A bar
/// whose open or close has no value (a division by zero) is left out. A bar keeps its legs' own
/// times where they agree, else it takes the bucket's.
pub fn combine(formula: &Formula, series: &[Vec<Kline>], timeframe: Timeframe) -> Vec<Kline> {
    if series.len() != formula.legs().len() || series.is_empty() {
        return Vec::new();
    }
    let by_bucket: Vec<BTreeMap<i64, &Kline>> = series
        .iter()
        .map(|candles| {
            candles
                .iter()
                .map(|candle| (bucket(timeframe, candle), candle))
                .collect()
        })
        .collect();
    let Some((first, others)) = by_bucket.split_first() else {
        return Vec::new();
    };
    let mut row: Vec<&Kline> = Vec::with_capacity(series.len());
    let mut values = vec![0.0; series.len()];
    first
        .iter()
        .filter_map(|(&key, &candle)| {
            row.clear();
            row.push(candle);
            for other in others {
                row.push(other.get(&key).copied()?);
            }
            let mut price = |of: fn(&Kline) -> f64| {
                for (value, candle) in values.iter_mut().zip(&row) {
                    *value = of(candle);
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
            let agreed = row.iter().all(|c| c.open_time == candle.open_time);
            let open_time = if agreed { candle.open_time } else { key };
            let close_time = row.iter().map(|c| c.close_time).max().unwrap_or(open_time);
            Some(Kline {
                open_time,
                close_time,
                open,
                high,
                low,
                close,
                volume: row.iter().map(|c| c.volume).sum(),
            })
        })
        .collect()
}
