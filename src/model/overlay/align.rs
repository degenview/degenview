//! Putting a comparison market's candles on the chart's bars. Pure.
//!
//! The chart's bars are the time axis. An overlay candle belongs to the bar whose span holds the
//! candle's *midpoint*, never to the bar at the same index and not to the bar with the same open
//! time: providers stamp the same day differently (Alpaca's daily bar opens at New York midnight,
//! a crypto day at 00:00 UTC), and matching open times would put one a day off. A bar's span runs
//! from its open to the earlier of the next bar's open and one nominal bar length later, so a
//! market with weekend gaps does not take a neighbouring market's weekend.
//!
//! A bar no candle lands on is `None`: nothing is carried forward and nothing is invented.
//!
//! Only the bars in view are aligned (`range`), so the cost follows the screen, not the history
//! the chart holds.

use crate::model::chart::kind::PriceSource;
use degenview_market_core::Kline;
use std::ops::Range;

/// The values of one overlay on a run of the chart's bars, `None` where it has no candle.
pub type Aligned = Vec<Option<f64>>;

/// The bar of `bars` (ascending) whose span holds `at`, if any.
fn bar_of(bars: &[Kline], bar_ms: i64, at: i64) -> Option<usize> {
    let index = bars
        .partition_point(|bar| bar.open_time <= at)
        .checked_sub(1)?;
    let open = bars[index].open_time;
    let end = match bars.get(index + 1) {
        Some(next) => next.open_time.min(open.saturating_add(bar_ms)),
        None => open.saturating_add(bar_ms),
    };
    (at < end).then_some(index)
}

/// The value a candle contributes: finite and positive (a ratio and a logarithm need that), else
/// nothing.
fn value_of(source: PriceSource, candle: &Kline, below_zero: bool) -> Option<f64> {
    let value = source.value(candle);
    (value.is_finite() && (value > 0.0 || below_zero)).then_some(value)
}

/// The overlay's value on each of `bars[range]`. `bar_ms` is the chart's nominal bar length and
/// `candle_ms` the overlay's (the same timeframe, so equal). `candles` ascend by open time. A bar
/// two candles land on takes the later one. A bar of `range` that does not exist is ignored.
/// `below_zero` is whether the overlaid market's values may be zero or less, as a spread's are.
pub fn align(
    bars: &[Kline],
    range: Range<usize>,
    bar_ms: i64,
    candles: &[Kline],
    candle_ms: i64,
    source: PriceSource,
    below_zero: bool,
) -> Aligned {
    let range = range.start.min(bars.len())..range.end.min(bars.len());
    let mut out = vec![None; range.len()];
    if range.is_empty() || candles.is_empty() {
        return out;
    }
    let first = bars[range.start].open_time;
    let after = bars[range.end - 1].open_time.saturating_add(bar_ms);
    let from = candles.partition_point(|c| c.open_time.saturating_add(candle_ms / 2) < first);
    for candle in &candles[from..] {
        let midpoint = candle.open_time.saturating_add(candle_ms / 2);
        if midpoint >= after {
            break;
        }
        let Some(index) = bar_of(bars, bar_ms, midpoint) else {
            continue;
        };
        if range.contains(&index)
            && let Some(value) = value_of(source, candle, below_zero)
        {
            out[index - range.start] = Some(value);
        }
    }
    out
}

/// [`align`] for a series whose value stands until the next one (the user's own figures and
/// ticks): a bar without one of its own takes the last one before it, also one that fell between
/// two bars.
pub fn align_standing(
    bars: &[Kline],
    range: Range<usize>,
    bar_ms: i64,
    candles: &[Kline],
    candle_ms: i64,
    source: PriceSource,
    below_zero: bool,
) -> Aligned {
    let range = range.start.min(bars.len())..range.end.min(bars.len());
    if range.is_empty() {
        return Vec::new();
    }
    let midpoint = |candle: &Kline| candle.open_time.saturating_add(candle_ms / 2);
    let first = bars[range.start].open_time;
    let mut next = candles.partition_point(|candle| midpoint(candle) < first);
    let mut standing = candles[..next]
        .iter()
        .rev()
        .find_map(|candle| value_of(source, candle, below_zero));
    range
        .map(|index| {
            let open = bars[index].open_time;
            let mut end = open.saturating_add(bar_ms);
            if let Some(after) = bars.get(index + 1) {
                end = end.min(after.open_time);
            }
            while let Some(candle) = candles.get(next).filter(|candle| midpoint(candle) < end) {
                standing = value_of(source, candle, below_zero).or(standing);
                next += 1;
            }
            standing
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;

    fn candle(open_time: i64, close: f64) -> Kline {
        Kline {
            open_time,
            close_time: open_time,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn a_standing_value_fills_the_bars_until_the_next_one() {
        // Hourly bars with the third hour missing from the chart.
        let chart: Vec<Kline> = [1, 2, 4, 5]
            .iter()
            .map(|hour| candle(hour * HOUR, 1.0))
            .collect();
        // One value before the first bar, one in the missing hour and a negative one.
        let series = [
            candle(0, 5.0),
            candle(3 * HOUR, 0.0),
            candle(5 * HOUR, -2.0),
        ];
        let standing =
            |range| align_standing(&chart, range, HOUR, &series, HOUR, PriceSource::Close, true);
        assert_eq!(
            standing(0..4),
            [Some(5.0), Some(5.0), Some(0.0), Some(-2.0)]
        );
        assert_eq!(standing(2..4), [Some(0.0), Some(-2.0)]);
        // Nothing stands before the first value.
        let later = [candle(4 * HOUR, 7.0)];
        let values = align_standing(&chart, 0..3, HOUR, &later, HOUR, PriceSource::Close, true);
        assert_eq!(values, [None, None, Some(7.0)]);
    }

    fn bars(count: usize, start: i64, step: i64) -> Vec<Kline> {
        (0..count as i64)
            .map(|n| candle(start + n * step, 1.0))
            .collect()
    }

    fn all(bars: &[Kline], ms: i64, candles: &[Kline]) -> Aligned {
        align(
            bars,
            0..bars.len(),
            ms,
            candles,
            ms,
            PriceSource::Close,
            false,
        )
    }

    #[test]
    fn candles_land_on_their_own_bar_by_time_not_by_index() {
        // The overlay starts three bars later than the chart: its first value is bar 3.
        let chart = bars(6, 0, HOUR);
        let overlay = vec![candle(3 * HOUR, 10.0), candle(4 * HOUR, 11.0)];
        assert_eq!(
            all(&chart, HOUR, &overlay),
            [None, None, None, Some(10.0), Some(11.0), None]
        );
    }

    #[test]
    fn a_session_market_does_not_fill_the_weekend_of_a_continuous_one() {
        // Chart: 7 daily crypto bars Mon..Sun. Overlay: stock bars Mon..Fri only.
        let chart = bars(7, 0, DAY);
        let stock: Vec<_> = (0..5).map(|n| candle(n * DAY, 100.0 + n as f64)).collect();
        let aligned = all(&chart, DAY, &stock);
        assert_eq!(aligned[4], Some(104.0));
        assert_eq!(aligned[5], None);
        assert_eq!(aligned[6], None);
    }

    #[test]
    fn crypto_weekend_candles_do_not_land_on_a_stock_chart_bar() {
        // Chart: stock days Mon..Fri (the Friday bar must not stretch over the weekend).
        let chart = bars(5, 0, DAY);
        let crypto: Vec<_> = (0..7).map(|n| candle(n * DAY, 1.0 + n as f64)).collect();
        assert_eq!(
            all(&chart, DAY, &crypto),
            [Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)]
        );
    }

    #[test]
    fn another_providers_day_stamp_still_lands_on_the_same_day() {
        // Chart: crypto days at 00:00 UTC. Overlay: US stock days opening 05:00 UTC.
        let chart = bars(4, 0, DAY);
        let stock: Vec<_> = (0..4)
            .map(|n| candle(n * DAY + 5 * HOUR, 50.0 + n as f64))
            .collect();
        assert_eq!(
            all(&chart, DAY, &stock),
            [Some(50.0), Some(51.0), Some(52.0), Some(53.0)]
        );
        // And the other way round: a stock chart, crypto overlay.
        let stock_chart = bars(4, 5 * HOUR, DAY);
        let crypto: Vec<_> = (0..4).map(|n| candle(n * DAY, 1.0 + n as f64)).collect();
        assert_eq!(
            all(&stock_chart, DAY, &crypto),
            [Some(1.0), Some(2.0), Some(3.0), Some(4.0)]
        );
    }

    #[test]
    fn candles_outside_the_chart_are_dropped() {
        let chart = bars(3, 10 * DAY, DAY);
        let overlay = vec![candle(0, 1.0), candle(10 * DAY, 2.0), candle(99 * DAY, 3.0)];
        assert_eq!(all(&chart, DAY, &overlay), [Some(2.0), None, None]);
    }

    #[test]
    fn missing_candles_stay_missing() {
        let chart = bars(5, 0, HOUR);
        let overlay = vec![candle(0, 1.0), candle(2 * HOUR, 3.0), candle(4 * HOUR, 5.0)];
        assert_eq!(
            all(&chart, HOUR, &overlay),
            [Some(1.0), None, Some(3.0), None, Some(5.0)]
        );
    }

    #[test]
    fn what_is_not_a_number_is_left_out_not_clamped() {
        let chart = bars(5, 0, HOUR);
        let overlay = vec![
            candle(0, 0.0),
            candle(HOUR, -4.0),
            candle(2 * HOUR, f64::NAN),
            candle(3 * HOUR, f64::INFINITY),
            candle(4 * HOUR, 2.5),
        ];
        let aligned = |below_zero| {
            align(
                &chart,
                0..5,
                HOUR,
                &overlay,
                HOUR,
                PriceSource::Close,
                below_zero,
            )
        };
        // A price of zero or less is a bad one; where such values are real, they are drawn.
        assert_eq!(aligned(false), [None, None, None, None, Some(2.5)]);
        assert_eq!(
            aligned(true),
            [Some(0.0), Some(-4.0), None, None, Some(2.5)]
        );
    }

    #[test]
    fn two_candles_in_one_bar_take_the_later() {
        let chart = bars(2, 0, DAY);
        let overlay = vec![candle(0, 1.0), candle(HOUR, 2.0)];
        // 1h candles into a daily bar: both midpoints are inside bar 0.
        let aligned = align(&chart, 0..2, DAY, &overlay, HOUR, PriceSource::Close, false);
        assert_eq!(aligned, [Some(2.0), None]);
    }

    #[test]
    fn the_source_picks_the_value() {
        let chart = bars(1, 0, HOUR);
        let mut bar = candle(0, 10.0);
        bar.open = 8.0;
        bar.high = 12.0;
        bar.low = 6.0;
        let aligned = |source| {
            align(
                &chart,
                0..1,
                HOUR,
                std::slice::from_ref(&bar),
                HOUR,
                source,
                false,
            )[0]
        };
        assert_eq!(aligned(PriceSource::Open), Some(8.0));
        assert_eq!(aligned(PriceSource::High), Some(12.0));
        assert_eq!(aligned(PriceSource::Hl2), Some(9.0));
    }

    #[test]
    fn calendar_bars_cap_at_the_next_open() {
        // Months of 28/31 days against a 30-day nominal length.
        let starts = [0, 31 * DAY, 59 * DAY, 90 * DAY];
        let chart: Vec<_> = starts.iter().map(|s| candle(*s, 1.0)).collect();
        let month = 30 * DAY;
        let overlay: Vec<_> = starts
            .iter()
            .map(|s| candle(*s, 1.0 + (*s / DAY) as f64))
            .collect();
        let aligned = all(&chart, month, &overlay);
        assert!(aligned.iter().all(Option::is_some), "{aligned:?}");
    }

    #[test]
    fn a_window_is_exactly_that_slice_of_the_whole() {
        let chart = bars(50, 0, HOUR);
        let overlay: Vec<_> = (0..50)
            .filter(|n| n % 3 != 0)
            .map(|n| candle(n * HOUR, 100.0 + n as f64))
            .collect();
        let whole = all(&chart, HOUR, &overlay);
        for range in [0..50, 10..20, 0..1, 49..50, 25..50, 0..25] {
            let part = align(
                &chart,
                range.clone(),
                HOUR,
                &overlay,
                HOUR,
                PriceSource::Close,
                false,
            );
            assert_eq!(part, whole[range.clone()], "{range:?}");
        }
    }

    #[test]
    fn a_spread_below_zero_is_drawn_and_a_price_below_zero_is_not() {
        let chart = bars(1, 0, HOUR);
        let spread = [candle(0, -3.0)];
        let value = |below_zero| {
            align(
                &chart,
                0..1,
                HOUR,
                &spread,
                HOUR,
                PriceSource::Close,
                below_zero,
            )[0]
        };
        assert_eq!(value(true), Some(-3.0));
        assert_eq!(value(false), None);
    }

    #[test]
    fn a_window_past_the_end_or_nothing_aligns_to_nothing() {
        let chart = bars(3, 0, DAY);
        assert!(
            align(
                &chart,
                5..9,
                DAY,
                &[candle(0, 1.0)],
                DAY,
                PriceSource::Close,
                false
            )
            .is_empty()
        );
        assert!(
            align(
                &[],
                0..3,
                DAY,
                &[candle(0, 1.0)],
                DAY,
                PriceSource::Close,
                false
            )
            .is_empty()
        );
        assert_eq!(all(&chart, DAY, &[]), [None, None, None]);
        assert_eq!(
            align(
                &chart,
                0..9,
                DAY,
                &[candle(DAY, 4.0)],
                DAY,
                PriceSource::Close,
                false
            ),
            [None, Some(4.0), None]
        );
    }
}
