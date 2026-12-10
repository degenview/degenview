//! A formula's candles out of its legs'.
//!
//! TradingView's rule on a daily chart, measured on 299 bars of
//! `BINANCE:BTCUSDT/BINANCE:ETHUSDT` and others (2026-12-09), used here at every length: open and
//! close are the formula of the legs' opens and closes; the formula of all their highs and of all
//! their lows are two more prices; the high is the largest of the four and the low the smallest.
//! One leg's high is never put with another's low. The volume is the sum of the legs', each
//! market once. TradingView builds its intraday spreads from one-minute bars instead (paid plans,
//! not measured), so highs and lows there can differ.
//!
//! A bar exists only where every leg has one: nothing is carried forward.

use super::Formula;
use crate::market::bucket::bucket_start_ms;
use crate::{Kline, Timeframe};
use std::collections::BTreeMap;

const DAY_MS: i64 = 86_400_000;

/// How long before 00:00 UTC a venue may stamp the next day's bar: currency and futures sessions
/// open the evening before (Yahoo's week of a currency pair is stamped Sunday 21:00).
const EVENING_MS: i64 = 4 * 3_600_000;

/// The bucket `candle` belongs to. Venues stamp one day differently (Alpaca at New York's
/// midnight, a coin at 00:00 UTC, a currency pair the evening before), and a share's hour starts
/// on the half: days and longer go by their open, shorter candles by their middle.
fn bucket(timeframe: Timeframe, candle: &Kline) -> i64 {
    let length = timeframe.nominal_ms();
    let at = if length >= DAY_MS {
        candle.open_time.saturating_add(EVENING_MS)
    } else {
        candle.open_time.saturating_add(length / 2)
    };
    bucket_start_ms(timeframe, at)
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
