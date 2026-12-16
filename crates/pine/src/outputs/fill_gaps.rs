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
//! Gradient fills follow the same rules (measured too, probe `probe_gradient.pine`): a bar whose
//! gradient values are `na` is out of any run, as a colour of `na` is, and the rest are one run.
//! The fill's `fillgaps` is read in the positional forms too.
//!
//! The values are bridged in whatever coordinate the caller draws in (`Fill::axis`): on a
//! logarithmic scale the edge of the fill is a straight line on the screen, not between the prices.
//!
//! What lies past the view is read from a [`GapIndex`] built when the output is, not by walking
//! the bars on every frame: the stretches where each plot has no value, and the runs of one fill
//! colour, both by the bars' age (0 is the newest).

use super::series_value;
use std::cell::OnceCell;

/// Where each plot of a fill has no value and where its colour holds, as ages: the newest bar is
/// 0, an older one has a larger age. Both are lists of stretches, so it is as small as the gaps
/// and colour changes are few, and a neighbour past the view is found by binary search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GapIndex {
    top: Gaps,
    bottom: Gaps,
    runs: Runs,
}

impl GapIndex {
    /// `keys` is the run of the segment that ends on each bar, oldest first: its fill colour, or
    /// just that it has one for a gradient. `None` where nothing is filled.
    pub fn new(top: &[Option<f64>], bottom: &[Option<f64>], keys: &[Option<u64>]) -> Self {
        Self {
            top: Gaps::new(top),
            bottom: Gaps::new(bottom),
            runs: Runs::new(keys),
        }
    }
}

/// The stretches of ages, inclusive, on which a series has no value, within its own length.
#[derive(Clone, Debug, Default, PartialEq)]
struct Gaps {
    len: usize,
    na: Vec<(usize, usize)>,
}

impl Gaps {
    fn new(series: &[Option<f64>]) -> Self {
        let mut na = Vec::new();
        let mut open = None;
        for (age, value) in series.iter().rev().enumerate() {
            match (value.is_some(), open) {
                (false, None) => open = Some(age),
                (true, Some(first)) => {
                    na.push((first, age - 1));
                    open = None;
                }
                _ => {}
            }
        }
        if let Some(first) = open {
            na.push((first, series.len() - 1));
        }
        Self {
            len: series.len(),
            na,
        }
    }

    /// The stretch without a value that `age` is in.
    fn stretch(&self, age: usize) -> Option<(usize, usize)> {
        let at = self.na.partition_point(|&(_, last)| last < age);
        self.na.get(at).copied().filter(|&(first, _)| first <= age)
    }

    /// The nearest age at or past `from` (towards older bars) that has a value.
    fn older(&self, from: isize) -> Option<isize> {
        let from = usize::try_from(from).unwrap_or(0);
        if from >= self.len {
            return None;
        }
        let age = self.stretch(from).map_or(from, |(_, last)| last + 1);
        (age < self.len).then_some(age as isize)
    }

    /// The nearest age at or before `from` (towards newer bars) that has a value.
    fn newer(&self, from: isize) -> Option<isize> {
        let from = usize::try_from(from).ok()?.min(self.len.checked_sub(1)?);
        match self.stretch(from) {
            None => Some(from as isize),
            Some((first, _)) => first.checked_sub(1).map(|age| age as isize),
        }
    }
}

/// The stretches of ages, inclusive, that have a run, with the run's key.
#[derive(Clone, Debug, Default, PartialEq)]
struct Runs {
    stretches: Vec<(usize, usize, u64)>,
}

impl Runs {
    fn new(keys: &[Option<u64>]) -> Self {
        let mut stretches: Vec<(usize, usize, u64)> = Vec::new();
        for (age, key) in keys.iter().rev().enumerate() {
            let Some(key) = *key else { continue };
            match stretches.last_mut() {
                Some((_, last, held)) if *held == key && *last + 1 == age => *last = age,
                _ => stretches.push((age, age, key)),
            }
        }
        Self { stretches }
    }

    /// The whole run that the segment on `age` is in: its first and last age, and its key.
    fn extent(&self, age: isize) -> Option<(usize, usize, u64)> {
        let age = usize::try_from(age).ok()?;
        let at = self.stretches.partition_point(|&(_, last, _)| last < age);
        self.stretches
            .get(at)
            .copied()
            .filter(|&(first, _, _)| first <= age)
    }
}

/// A fill between two plots, as the code that draws it sees it. Bars are numbered from the first
/// one in view: negative before it, `count` and up after the last one in view.
pub struct Fill<'a> {
    /// How many bars are in view.
    pub count: usize,
    /// How many bars there are from the first one in view to the newest: the view and the bars
    /// scrolled past on its right.
    pub span: usize,
    /// The plots' values per bar, the last being the newest bar.
    pub top: &'a [Option<f64>],
    pub bottom: &'a [Option<f64>],
    pub index: &'a GapIndex,
    /// The coordinate the values are bridged in, and returned in: a price is on a straight scale,
    /// the screen position of a price on any scale.
    pub axis: &'a dyn Fn(f64) -> f64,
}

/// The first and last bar whose segment is in one run.
#[derive(Clone, Copy)]
struct RunBars {
    first: isize,
    last: isize,
}

impl Fill<'_> {
    fn age(&self, bar: isize) -> isize {
        self.span as isize - 1 - bar
    }

    fn value(&self, plot: &[Option<f64>], bar: isize) -> Option<f64> {
        series_value(plot, self.span, bar)
            .map(self.axis)
            .filter(|value| value.is_finite())
    }

    /// The run the segment ending on `bar` is in: its key and the bars of its segments.
    fn run(&self, bar: isize) -> Option<(u64, RunBars)> {
        let (newest, oldest, key) = self.index.runs.extent(self.age(bar))?;
        let bars = RunBars {
            first: self.span as isize - 1 - oldest as isize,
            last: self.span as isize - 1 - newest as isize,
        };
        Some((key, bars))
    }
}

/// The values the fill is drawn between on each bar in view, `None` on a bar that no run covers or
/// that a plot has no value for and cannot be given one.
pub fn bridge(fill: &Fill) -> Vec<Option<(f64, f64)>> {
    let mut bars = vec![None; fill.count];
    let last = fill.count as isize - 1;
    let mut start = 1;
    while start <= last {
        let Some((_, run)) = fill.run(start) else {
            start += 1;
            continue;
        };
        // Only the part in view is bridged as a run: its edge closes the plots there.
        let end = run.last.min(last);
        let first = start - 1;
        let top = bridged_plot(fill, run, first, end, Side::Top);
        let bottom = bridged_plot(fill, run, first, end, Side::Bottom);
        for (offset, pair) in top.into_iter().zip(bottom).enumerate() {
            if let (Some(top), Some(bottom)) = pair {
                bars[first as usize + offset] = Some((top, bottom));
            }
        }
        start = end + 1;
    }
    bars
}

#[derive(Clone, Copy)]
enum Side {
    Top,
    Bottom,
}

/// One plot over the bars `first..=last` of a run, its gaps bridged. At the ends of the run it
/// closes on the other plot.
fn bridged_plot(
    fill: &Fill,
    run: RunBars,
    first: isize,
    last: isize,
    side: Side,
) -> Vec<Option<f64>> {
    let (plot, gaps, other) = match side {
        Side::Top => (fill.top, &fill.index.top, fill.bottom),
        Side::Bottom => (fill.bottom, &fill.index.bottom, fill.top),
    };
    let raw: Vec<Option<f64>> = (first..=last).map(|bar| fill.value(plot, bar)).collect();
    if raw.iter().all(Option::is_some) {
        return raw;
    }
    // The nearest bars with a value beyond the view that still belong to the run, looked for once
    // and only when the plot has nothing in view on that side.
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
            *before.get_or_init(|| {
                // The segment that joins a bar to the run is the one that ends on the next bar.
                let age = gaps.older(fill.age(first - 1))?;
                let bar = fill.span as isize - 1 - age;
                (bar + 1 >= run.first)
                    .then(|| fill.value(plot, bar).map(|value| (bar, value)))
                    .flatten()
            })
        });
        let right = next[offset].or_else(|| {
            *after.get_or_init(|| {
                let age = gaps.newer(fill.age(last + 1))?;
                let bar = fill.span as isize - 1 - age;
                (bar <= run.last)
                    .then(|| fill.value(plot, bar).map(|value| (bar, value)))
                    .flatten()
            })
        });
        out.push(match (left, right) {
            (Some(left), Some(right)) => Some(line(left, right, bar)),
            // Nothing before: the run starts on its first bar, opened from the other plot.
            (None, Some(right)) => fill
                .value(other, first)
                .map(|anchor| line((first, anchor), right, bar)),
            // Nothing after: closed on the other plot on its last bar.
            (Some(left), None) => fill
                .value(other, last)
                .map(|anchor| line(left, (last, anchor), bar)),
            (None, None) => None,
        });
    }
    out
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
        assert_eq!(top.len(), before + count);
        bridge(&Fill {
            count,
            span: count,
            top,
            bottom,
            index: &GapIndex::new(top, bottom, runs),
            axis: &|value| value,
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
    fn a_neighbour_far_past_the_view_is_found_through_the_index() {
        // The top has a value 139 870 bars before the view and one 10 bars after it, none between,
        // the colour holding all along: the straight line between them.
        let len = 140_000;
        let mut top = vec![NA; len];
        top[10] = Some(100.0);
        top[len - 10] = Some(200.0);
        let bottom = vec![Some(0.0); len];
        let runs = vec![Some(1); len];
        let index = GapIndex::new(&top, &bottom, &runs);
        // 100 bars in view, 20 scrolled past on their right.
        let bars = bridge(&Fill {
            count: 100,
            span: 120,
            top: &top,
            bottom: &bottom,
            index: &index,
            axis: &|value| value,
        });
        let on_line =
            |series_bar: usize| 100.0 + 100.0 * (series_bar as f64 - 10.0) / (len as f64 - 20.0);
        assert_pair(bars[0], (on_line(len - 120), 0.0));
        assert_pair(bars[99], (on_line(len - 21), 0.0));
        // A colour change on the way is the end of the run: the top then closes on the bottom.
        let mut changed = runs.clone();
        changed[len - 50..].fill(Some(2));
        let index = GapIndex::new(&top, &bottom, &changed);
        let bars = bridge(&Fill {
            count: 100,
            span: 120,
            top: &top,
            bottom: &bottom,
            index: &index,
            axis: &|value| value,
        });
        // The colour of the last 50 bars differs, so the first part of the view is a run that has
        // no value after it (the one 10 bars from the newest is of the other): it closes on the
        // bottom at its last bar, 69. The second opens from the bottom on bar 69.
        assert_pair(bars[0], (100.0 * 69.0 / 139_939.0, 0.0));
        assert_pair(bars[99], (200.0 * 30.0 / 41.0, 0.0));
    }

    #[test]
    fn values_are_bridged_in_the_coordinate_of_the_axis() {
        // 100 then 10 000: halfway, on a logarithmic axis, is 1 000.
        let top = [Some(100.0), NA, Some(10_000.0)];
        let bottom = [Some(1.0); 3];
        let index = GapIndex::new(&top, &bottom, &one_colour(3));
        let bars = bridge(&Fill {
            count: 3,
            span: 3,
            top: &top,
            bottom: &bottom,
            index: &index,
            axis: &|value: f64| value.log10(),
        });
        assert_pair(bars[1], (3.0, 0.0));
        assert_eq!(bars[2].map(|pair| pair.0), Some(4.0));
    }

    #[test]
    fn the_index_tells_stretches_without_a_value_and_runs_of_one_colour() {
        let series = [Some(1.0), NA, NA, Some(2.0), NA];
        let gaps = Gaps::new(&series);
        // Ages count back from the newest bar: 0 is the last element. Newest first the series is
        // `na`, 2, `na`, `na`, 1.
        assert_eq!(gaps.na, [(0, 0), (2, 3)]);
        assert_eq!(gaps.older(0), Some(1));
        assert_eq!(gaps.older(1), Some(1));
        assert_eq!(gaps.older(2), Some(4));
        assert_eq!(gaps.older(3), Some(4));
        assert_eq!(gaps.older(5), None, "from past the oldest bar");
        assert_eq!(gaps.older(-3), Some(1), "from past the newest bar");
        assert_eq!(gaps.newer(0), None);
        assert_eq!(gaps.newer(1), Some(1));
        assert_eq!(gaps.newer(3), Some(1));
        assert_eq!(gaps.newer(4), Some(4));
        assert_eq!(gaps.newer(9), Some(4), "from past the oldest bar");
        assert_eq!(gaps.newer(-1), None, "from past the newest bar");
        // Oldest first: 1, 1, 2, nothing, 2.
        let runs = Runs::new(&[Some(1), Some(1), Some(2), None, Some(2)]);
        assert_eq!(runs.extent(0), Some((0, 0, 2)));
        assert_eq!(runs.extent(1), None);
        assert_eq!(runs.extent(2), Some((2, 2, 2)));
        assert_eq!(runs.extent(3), Some((3, 4, 1)));
        assert_eq!(runs.extent(4), Some((3, 4, 1)));
        assert_eq!(runs.extent(5), None);
        assert_eq!(runs.extent(-1), None);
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
