//! Folding candles into longer ones, and finding them by time.

use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// Folds candles (which share one bucket) into a single higher-timeframe candle, closing where the
/// bucket ends.
pub(super) fn fold_one(grid: Grid, candles: &[Kline], interval_seconds: f64) -> Kline {
    let start = time::bucket::start(grid, candles[0].open_time, interval_seconds);
    let mut folded = Kline {
        open_time: start,
        close_time: time::bucket::end(grid, start, interval_seconds),
        ..candles[0].clone()
    };
    for candle in &candles[1..] {
        folded.absorb(candle);
    }
    folded
}

/// `candles` folded into candles of `interval_seconds`, one per bucket they open in.
pub(super) fn fold_all(grid: Grid, candles: &[Kline], interval_seconds: f64) -> Vec<Kline> {
    let mut folded: Vec<Kline> = Vec::new();
    for candle in candles {
        let start = time::bucket::start(grid, candle.open_time, interval_seconds);
        match folded.last_mut() {
            Some(last) if last.open_time == start => last.absorb(candle),
            _ => folded.push(fold_one(
                grid,
                std::slice::from_ref(candle),
                interval_seconds,
            )),
        }
    }
    folded
}

/// The last candle that opens at or before `open_time`, found by bisection; None when all open later.
pub(super) fn last_index(open_time: i64, candles: &[Kline]) -> Option<usize> {
    let mut low = 0usize;
    let mut high = candles.len();
    while low < high {
        let middle = (low + high) / 2;
        if candles[middle].open_time <= open_time {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    (low > 0).then(|| low - 1)
}

/// The index of the oldest of the newest `count` candles that open at or before `last_open`: an
/// index into the candles the source gave, so a month, a weekend or a holiday between them does
/// not matter.
pub(super) fn newest_first_index(candles: &[Kline], last_open: i64, count: usize) -> usize {
    last_index(last_open, candles).map_or(0, |last| (last + 1).saturating_sub(count))
}
