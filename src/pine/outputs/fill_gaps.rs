//! `fill(plot1, plot2, ..., fillgaps = true)`: where the fill goes over a bar on which a plot is `na`.
//!
//! Measured on TradingView (2026-12-07, a daily and an hourly chart, probes in
//! `report-dont-commit/verify/fillgaps/`). Without `fillgaps` a segment between two bars is filled
//! only when both plots have a value on both bars. With it:
//!
//! - **Each plot is bridged on its own.** A bar on which a plot is `na` takes the value on the
//!   straight line, by bar, between the nearest bars on either side where that plot has one. The
//!   other plot's gaps do not matter, and they need not be the same bars.
//! - **A run is a stretch of segments of one fill colour.** A segment is the piece between a bar
//!   and the one before it and has the colour of the later bar (`na` leaves it out). A plot is
//!   bridged only with bars of its own run: where the colour changes in the middle of a gap, the
//!   two halves are two runs.
//! - **An edge with nothing to bridge to closes on the other plot.** In a run, a plot that has no
//!   value before the gap (a leading gap) or after it (a trailing one) runs straight from the
//!   other plot's value on the run's first (last) bar to its first (last) value of its own, so
//!   the fill narrows to a point on that bar. A plot that has none in the whole run draws nothing.
//! - **The edge of the view is the edge of the run**, for that closing only: a run that goes on
//!   past the first bar in view closes on its first bar in view, however far back its plot's last
//!   value is, but a value past the edge still counts as a neighbour to bridge to.
//!
//! The same is assumed, unmeasured, of gradient fills (their runs are the bars that have a
//! gradient).

use std::cell::OnceCell;

/// A fill between two plots, as the code that draws it sees it. Bars are numbered from the first
/// one in view: negative before it, `count` and up after the last one in view. A series answers
/// `None` for a bar it does not have.
pub struct Fill<'a> {
    /// How many bars are in view.
    pub count: usize,
    pub top: &'a dyn Fn(isize) -> Option<f64>,
    pub bottom: &'a dyn Fn(isize) -> Option<f64>,
    /// The run of the segment that ends on a bar: its fill colour, or just that it has one for a
    /// gradient. `None` where nothing is filled.
    pub run: &'a dyn Fn(isize) -> Option<u64>,
}

/// The values the fill is drawn between on each bar in view, `None` on a bar that no run covers or
/// that a plot has no value for and cannot be given one.
pub fn bridge(fill: &Fill) -> Vec<Option<(f64, f64)>> {
    let mut bars = vec![None; fill.count];
    let last = fill.count as isize - 1;
    let mut start = 1;
    while start <= last {
        let Some(key) = (fill.run)(start) else {
            start += 1;
            continue;
        };
        let mut end = start;
        while end < last && (fill.run)(end + 1) == Some(key) {
            end += 1;
        }
        let (first, last_bar) = (start - 1, end);
        let top = bridged_plot(fill, key, first, last_bar, fill.top, fill.bottom);
        let bottom = bridged_plot(fill, key, first, last_bar, fill.bottom, fill.top);
        for (offset, pair) in top.into_iter().zip(bottom).enumerate() {
            if let (Some(top), Some(bottom)) = pair {
                bars[first as usize + offset] = Some((top, bottom));
            }
        }
        start = end + 1;
    }
    bars
}

/// One plot over the bars `first..=last` of a run, its gaps bridged. `other` is the plot it closes
/// on at the ends of the run.
fn bridged_plot(
    fill: &Fill,
    key: u64,
    first: isize,
    last: isize,
    plot: &dyn Fn(isize) -> Option<f64>,
    other: &dyn Fn(isize) -> Option<f64>,
) -> Vec<Option<f64>> {
    let raw: Vec<Option<f64>> = (first..=last).map(plot).collect();
    if raw.iter().all(Option::is_some) {
        return raw;
    }
    // The nearest bars with a value beyond the view that still belong to the run. They are looked
    // for once, and only when the run reaches the edge of the view and the plot has nothing in
    // view on that side.
    let before = OnceCell::new();
    let after = OnceCell::new();
    let mut next: Vec<Option<(isize, f64)>> = vec![None; raw.len()];
    let mut upcoming = None;
    for (offset, value) in raw.iter().enumerate().rev() {
        if let Some(value) = value {
            upcoming = Some((first + offset as isize, *value));
        }
        next[offset] = upcoming;
    }
    let mut previous = None;
    let mut out = Vec::with_capacity(raw.len());
    for (offset, value) in raw.iter().enumerate() {
        let bar = first + offset as isize;
        if let Some(value) = value {
            previous = Some((bar, *value));
            out.push(Some(*value));
            continue;
        }
        let left = previous.or_else(|| {
            *before.get_or_init(|| nearest(fill, key, plot, first - 1, -1, |bar| bar + 1))
        });
        let right = next[offset]
            .or_else(|| *after.get_or_init(|| nearest(fill, key, plot, last + 1, 1, |bar| bar)));
        out.push(match (left, right) {
            (Some(left), Some(right)) => Some(line(left, right, bar)),
            // Nothing before: the run starts on its first bar, opened from the other plot.
            (None, Some(right)) => other(first).map(|anchor| line((first, anchor), right, bar)),
            // Nothing after: closed on the other plot on its last bar.
            (Some(left), None) => other(last).map(|anchor| line(left, (last, anchor), bar)),
            (None, None) => None,
        });
    }
    out
}

/// The first bar from `from` going `step` bars at a time where `plot` has a value, while the bars
/// are still in the run. `segment` is the bar whose segment joins `bar` to the run.
fn nearest(
    fill: &Fill,
    key: u64,
    plot: &dyn Fn(isize) -> Option<f64>,
    from: isize,
    step: isize,
    segment: impl Fn(isize) -> isize,
) -> Option<(isize, f64)> {
    let mut bar = from;
    while (fill.run)(segment(bar)) == Some(key) {
        if let Some(value) = plot(bar) {
            return Some((bar, value));
        }
        bar += step;
    }
    None
}

/// The value on the straight line through two points at `bar`.
fn line(from: (isize, f64), to: (isize, f64), bar: isize) -> f64 {
    if from.0 == to.0 {
        return from.1;
    }
    let along = (bar - from.0) as f64 / (to.0 - from.0) as f64;
    from.1 + (to.1 - from.1) * along
}

#[cfg(test)]
mod tests {
    use super::*;

    const NA: Option<f64> = None;

    fn some(values: &[f64]) -> Vec<Option<f64>> {
        values.iter().copied().map(Some).collect()
    }

    /// A fill of `count` bars in view, over series that start `before` bars ahead of the view.
    fn bridged(
        before: usize,
        top: &[Option<f64>],
        bottom: &[Option<f64>],
        runs: &[Option<u64>],
        count: usize,
    ) -> Vec<Option<(f64, f64)>> {
        let at = |series: &[Option<f64>], bar: isize| {
            usize::try_from(bar + before as isize)
                .ok()
                .and_then(|index| series.get(index).copied().flatten())
        };
        bridge(&Fill {
            count,
            top: &|bar| at(top, bar),
            bottom: &|bar| at(bottom, bar),
            run: &|bar| {
                usize::try_from(bar + before as isize)
                    .ok()
                    .and_then(|index| runs.get(index).copied().flatten())
            },
        })
    }

    fn one_colour(len: usize) -> Vec<Option<u64>> {
        vec![Some(1); len]
    }

    fn assert_pair(actual: Option<(f64, f64)>, expected: (f64, f64)) {
        let (top, bottom) = actual.unwrap_or_else(|| panic!("no fill, wanted {expected:?}"));
        assert!(
            (top - expected.0).abs() < 1e-9 && (bottom - expected.1).abs() < 1e-9,
            "{:?} is not {expected:?}",
            (top, bottom)
        );
    }

    #[test]
    fn a_gap_in_the_middle_is_the_straight_line_between_its_neighbours() {
        // TradingView, probe 2: a top of 10, then `na` for ten bars, then 40.
        let mut top = vec![Some(10.0); 3];
        top.extend([NA; 10]);
        top.extend([Some(40.0); 3]);
        let bottom = vec![Some(0.0); 16];
        let bars = bridged(0, &top, &bottom, &one_colour(16), 16);
        assert_pair(bars[2], (10.0, 0.0));
        assert_pair(bars[3], (10.0 + 30.0 / 11.0, 0.0));
        assert_pair(bars[12], (10.0 + 30.0 * 10.0 / 11.0, 0.0));
        assert_pair(bars[13], (40.0, 0.0));
    }

    #[test]
    fn each_plot_is_bridged_on_its_own() {
        // TradingView, probe 2 case 4: the top is missing on bars 1-2 and the bottom on bars 2-3.
        let top = [Some(30.0), NA, NA, Some(36.0), Some(36.0)];
        let bottom = [Some(0.0), Some(0.0), NA, NA, Some(9.0)];
        let bars = bridged(0, &top, &bottom, &one_colour(5), 5);
        for (bar, expected) in bars.iter().zip([
            (30.0, 0.0),
            (32.0, 0.0),
            (34.0, 3.0),
            (36.0, 6.0),
            (36.0, 9.0),
        ]) {
            assert_pair(*bar, expected);
        }
    }

    #[test]
    fn after_the_last_value_the_plot_closes_on_the_other_one_at_the_last_bar() {
        // TradingView, probe 3: a top of 30 that ends six bars before the last, over a bottom of 0.
        let mut top = some(&[30.0; 4]);
        top.extend([NA; 6]);
        let bars = bridged(0, &top, &[Some(0.0); 10], &one_colour(10), 10);
        assert_pair(bars[3], (30.0, 0.0));
        assert_pair(bars[4], (25.0, 0.0));
        assert_pair(bars[8], (5.0, 0.0));
        assert_pair(bars[9], (0.0, 0.0));
        // A bottom that moves: the top closes on where it is on the last bar, not on where it was.
        let bottom = some(&[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
        let bars = bridged(0, &top, &bottom, &one_colour(10), 10);
        assert_pair(bars[9], (9.0, 9.0));
        assert_pair(bars[3], (30.0, 3.0));
    }

    #[test]
    fn before_the_first_value_the_plot_opens_from_the_other_one_at_the_first_bar() {
        let mut top = vec![NA; 4];
        top.extend(some(&[30.0; 4]));
        let bars = bridged(0, &top, &[Some(0.0); 8], &one_colour(8), 8);
        assert_pair(bars[0], (0.0, 0.0));
        assert_pair(bars[2], (15.0, 0.0));
        assert_pair(bars[4], (30.0, 0.0));
    }

    #[test]
    fn a_value_before_the_view_is_a_neighbour_but_the_closing_is_at_the_edge_of_the_view() {
        // TradingView, probe 4: the top had a value 90 bars before the view, none since: the fill
        // is bridged from there, not opened from the bottom.
        let mut top = vec![Some(30.0)];
        top.extend([NA; 6]);
        let bars = bridged(1, &top, &[Some(0.0); 7], &one_colour(7), 6);
        assert_pair(bars[0], (25.0, 0.0));
        assert_pair(bars[5], (0.0, 0.0));
        // Nothing before the view at all: opened from the bottom on the first bar in view, even
        // though the run began long before it.
        let mut top = vec![NA; 50];
        top.extend([Some(30.0), Some(30.0)]);
        let bars = bridged(48, &top, &[Some(0.0); 52], &one_colour(52), 4);
        assert_pair(bars[0], (0.0, 0.0));
        assert_pair(bars[1], (15.0, 0.0));
        assert_pair(bars[2], (30.0, 0.0));
    }

    #[test]
    fn a_colour_change_in_a_gap_splits_it_in_two_runs_that_each_close_on_the_other_plot() {
        // TradingView, probe 6: the top is missing on bars 2-6 and the colour changes after bar 4.
        let top = [
            Some(10.0),
            Some(10.0),
            NA,
            NA,
            NA,
            NA,
            NA,
            Some(20.0),
            Some(20.0),
        ];
        let bottom: Vec<Option<f64>> = (0..9).map(|bar| Some(f64::from(bar))).collect();
        let runs: Vec<Option<u64>> = (0..9).map(|bar| Some(u64::from(bar > 4))).collect();
        let bars = bridged(0, &top, &bottom, &runs, 9);
        // The first run (bars 0-4) closes on the bottom on bar 4.
        assert_pair(bars[1], (10.0, 1.0));
        assert_pair(bars[2], (8.0, 2.0));
        assert_pair(bars[3], (6.0, 3.0));
        assert_pair(bars[4], (4.0, 4.0));
        // The second run (bars 4-8) opens from the bottom on bar 4.
        assert_pair(bars[5], (4.0 + 16.0 / 3.0, 5.0));
        assert_pair(bars[6], (4.0 + 32.0 / 3.0, 6.0));
        assert_pair(bars[7], (20.0, 7.0));
    }

    #[test]
    fn a_plot_with_no_value_in_a_run_draws_nothing_there() {
        let bars = bridged(0, &[NA; 4], &some(&[1.0; 4]), &one_colour(4), 4);
        assert_eq!(bars, [None; 4]);
    }

    #[test]
    fn bars_no_run_covers_stay_empty() {
        // A segment ends on a bar of its colour and starts on the bar before it.
        let runs = [Some(1), Some(1), None, None, Some(1), Some(1)];
        let bars = bridged(0, &some(&[2.0; 6]), &some(&[1.0; 6]), &runs, 6);
        assert_pair(bars[0], (2.0, 1.0));
        assert_pair(bars[1], (2.0, 1.0));
        assert_eq!(bars[2], None);
        assert_pair(bars[3], (2.0, 1.0));
        assert_pair(bars[5], (2.0, 1.0));
    }
}
