//! `calc_bars_count`: the newest candles a request is limited to.

use crate::runtime::session::Session;
use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

use super::fold::newest_first_index;

impl Session {
    /// The index of the first of `candles` that `calc_bars_count` (`recent_bars`) leaves: the
    /// newest that many which open before the chart ends. None without a count.
    pub(super) fn first_counted(
        &self,
        candles: &[Kline],
        bar: &Kline,
        recent_bars: usize,
    ) -> Option<usize> {
        (recent_bars > 0).then(|| {
            let end = self.chart_extent().end_or_at(bar.open_time);
            newest_first_index(candles, end - 1, recent_bars)
        })
    }

    /// Where the newest `count` buckets of `interval` seconds begin among the chart's bars, found by
    /// counting the buckets the bars fall in, newest first: the loop is bounded by the chart, not by
    /// the script's `calc_bars_count`. No window (`i64::MIN`) inside another request, whose
    /// candles' bar times are not kept.
    pub(super) fn window_start(&self, grid: Grid, interval: f64, count: usize) -> i64 {
        if self.series.is_requested() {
            return i64::MIN;
        }
        let mut window = i64::MIN;
        let mut buckets = 0;
        let mut newest = None;
        for open_time in self.requests.bar_opens.iter().rev() {
            let bucket = time::bucket::start(grid, *open_time, interval);
            if newest == Some(bucket) {
                continue;
            }
            if buckets == count {
                break;
            }
            buckets += 1;
            newest = Some(bucket);
            window = bucket;
        }
        window
    }

    /// Whether the chart bar now running is older than the newest `recent_bars` chart bars, which
    /// `calc_bars_count` limits a request on the chart's own timeframe to (0 is no limit).
    pub(super) fn outside_calc_window(&self, recent_bars: usize) -> bool {
        recent_bars > 0
            && self.working.bar_index
                < self.last_bar_index - i64::try_from(recent_bars).unwrap_or(i64::MAX) + 1
    }
}
