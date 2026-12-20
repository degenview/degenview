//! How an overlay's values become heights. One engine for every overlay, so no painter repeats
//! the arithmetic. Pure.
//!
//! * **Main** scale: the overlay is *rebased* onto the main series. Its first visible value is
//!   the baseline and is drawn at the main series' reference price (the close of the first shown
//!   bar), then scaled by the ratio, `reference * value / baseline`. On the chart's Percent or
//!   Indexed axis that reads as the overlay's own percent change from its first visible value,
//!   which is what TradingView's "Same % scale" shows (both series start at 0% on the first
//!   visible bar). A ratio is multiplicative, so the logarithmic axis works unchanged.
//! * **Own** scale: the group's visible values are fitted to the plot height with a margin. No
//!   axis is drawn; the value is in the tag and the legend.
//!
//! The baseline follows the first *visible* value of the overlay, so it moves with a pan. When an
//! overlay has no value at the first visible bar, its own first visible value is the baseline
//! (a DegenView decision; TradingView's behaviour there was not verified).

use crate::model::chart::price_scale::{PriceScaleMode, display};
use crate::model::overlay::{OverlayId, OverlayScale};
use std::collections::HashMap;

/// The first value in `visible` that a ratio can use. `None` when there is none: the overlay has
/// no baseline and is not drawn on the main scale.
pub fn baseline(visible: &[Option<f64>]) -> Option<f64> {
    visible
        .iter()
        .flatten()
        .copied()
        .find(|value| value.is_finite() && *value != 0.0)
}

/// `value` rebased so `baseline` sits at `reference` (the main series' reference price).
pub fn rebase(value: f64, baseline: f64, reference: f64) -> f64 {
    // The change is measured against the size of each starting value, so up stays up when
    // either series is below zero.
    reference + reference.abs() * ((value - baseline) / baseline.abs())
}

/// What the legend and crosshair read for a main-scale overlay: its change in the chart's mode
/// (percent, or indexed), else the real price.
pub fn legend_value(mode: PriceScaleMode, baseline: Option<f64>, value: f64) -> f64 {
    match mode {
        PriceScaleMode::Percent | PriceScaleMode::IndexedTo100 => {
            display(mode, baseline, value).unwrap_or(value)
        }
        PriceScaleMode::Regular | PriceScaleMode::Logarithmic => value,
    }
}

/// The fit of an own-scale group: a price range mapped to the plot's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnFit {
    pub low: f64,
    pub high: f64,
}

/// Share of the plot height left empty above and below an own-scale group.
pub const OWN_MARGIN: f64 = 0.08;

impl OwnFit {
    /// The range of every value of `groups` (each a visible slice), or `None` when there is
    /// none. A flat group (one value, or all equal) gets a small range around it so it draws as a
    /// level line in the middle instead of dividing by zero.
    pub fn of(groups: &[&[Option<f64>]]) -> Option<Self> {
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for value in groups.iter().flat_map(|slice| slice.iter().flatten()) {
            if value.is_finite() {
                low = low.min(*value);
                high = high.max(*value);
            }
        }
        if !(low.is_finite() && high.is_finite()) {
            return None;
        }
        if high - low <= f64::EPSILON * high.abs().max(low.abs()) {
            let pad = (high.abs() * 0.01).max(f64::MIN_POSITIVE);
            return Some(Self {
                low: low - pad,
                high: high + pad,
            });
        }
        Some(Self { low, high })
    }

    /// Where `value` sits in the plot: `0.0` at the bottom edge, `1.0` at the top, after the
    /// margin. Not clamped, so a value outside the fit leaves the plot and is clipped.
    pub fn fraction(self, value: f64) -> f64 {
        let t = (value - self.low) / (self.high - self.low);
        OWN_MARGIN + t * (1.0 - 2.0 * OWN_MARGIN)
    }
}

/// How one overlay's values become heights this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mapping {
    /// It has nothing to draw (no usable value in view, or no reference price on the chart).
    Unmapped,
    /// Rebased onto the main series: see [`rebase`].
    Main { baseline: f64, reference: f64 },
    /// Fitted to the plot with the rest of its group.
    Own(OwnFit),
}

impl Mapping {
    /// The price on the chart's axis a main-scale value is drawn at.
    pub fn rebased(self, value: f64) -> Option<f64> {
        match self {
            Self::Main {
                baseline,
                reference,
            } => Some(rebase(value, baseline, reference)),
            _ => None,
        }
    }
}

/// The mappings of a frame's overlays, in order. Each item is an overlay's scale and its values on
/// the bars in view. `reference` is the main series' reference price (the close of the first bar
/// shown); without one a main-scale overlay is unmapped.
pub fn mappings(items: &[(OverlayScale, &[Option<f64>])], reference: Option<f64>) -> Vec<Mapping> {
    let mut groups: HashMap<OverlayId, Vec<&[Option<f64>]>> = HashMap::new();
    for (scale, values) in items {
        if let OverlayScale::Own(group) = scale {
            groups.entry(*group).or_default().push(values);
        }
    }
    let fits: HashMap<OverlayId, Option<OwnFit>> = groups
        .into_iter()
        .map(|(group, slices)| (group, OwnFit::of(&slices)))
        .collect();
    items
        .iter()
        .map(|(scale, values)| match scale {
            OverlayScale::Main => match (reference, baseline(values)) {
                (Some(reference), Some(baseline)) if reference.is_finite() && reference != 0.0 => {
                    Mapping::Main {
                        baseline,
                        reference,
                    }
                }
                _ => Mapping::Unmapped,
            },
            OverlayScale::Own(group) => fits
                .get(group)
                .copied()
                .flatten()
                .map_or(Mapping::Unmapped, Mapping::Own),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_stays_up_when_either_series_is_below_zero() {
        // A tenth up from the baseline is a tenth above the reference, whatever the signs.
        for (value, baseline) in [(110.0, 100.0), (-90.0, -100.0)] {
            for (reference, expected) in [(50.0, 55.0), (-50.0, -45.0)] {
                let drawn = rebase(value, baseline, reference);
                assert!(
                    (drawn - expected).abs() < 1e-9,
                    "{value} {reference}: {drawn}"
                );
            }
        }
    }

    #[test]
    fn the_baseline_is_the_first_usable_visible_value() {
        assert_eq!(baseline(&[None, Some(4.0), Some(5.0)]), Some(4.0));
        // Nothing divides by zero; a spread's value below it is a start like any other.
        assert_eq!(
            baseline(&[None, Some(f64::NAN), Some(0.0), Some(-1.0)]),
            Some(-1.0)
        );
        assert_eq!(baseline(&[]), None);
    }

    #[test]
    fn the_baseline_moves_with_the_window() {
        let values = [Some(10.0), Some(20.0), Some(40.0)];
        assert_eq!(baseline(&values[0..]), Some(10.0));
        assert_eq!(baseline(&values[1..]), Some(20.0));
    }

    #[test]
    fn rebasing_puts_the_baseline_at_the_reference_and_keeps_ratios() {
        // BTC at 100_000 against DOGE at 0.2: both start at the main reference, a doubling reads
        // as a doubling.
        let reference = 100_000.0;
        assert_eq!(rebase(0.2, 0.2, reference), reference);
        assert_eq!(rebase(0.4, 0.2, reference), 200_000.0);
        assert_eq!(rebase(0.1, 0.2, reference), 50_000.0);
    }

    #[test]
    fn a_rebased_overlay_reads_as_percent_on_the_percent_axis() {
        let reference = 4_000.0;
        let baseline = 0.2;
        let rebased = rebase(0.25, baseline, reference);
        // The axis computes change from the reference; it must equal the overlay's own change.
        let axis = display(PriceScaleMode::Percent, Some(reference), rebased).unwrap();
        assert!((axis - 25.0).abs() < 1e-9, "{axis}");
        let indexed = display(PriceScaleMode::IndexedTo100, Some(reference), rebased).unwrap();
        assert!((indexed - 125.0).abs() < 1e-9);
    }

    #[test]
    fn the_legend_reads_the_overlays_own_change_in_relative_modes() {
        let value = legend_value(PriceScaleMode::Percent, Some(50.0), 60.0);
        assert!((value - 20.0).abs() < 1e-9);
        assert!(
            (legend_value(PriceScaleMode::IndexedTo100, Some(50.0), 60.0) - 120.0).abs() < 1e-9
        );
        assert_eq!(
            legend_value(PriceScaleMode::Regular, Some(50.0), 60.0),
            60.0
        );
        assert_eq!(
            legend_value(PriceScaleMode::Logarithmic, Some(50.0), 60.0),
            60.0
        );
        // No baseline: the real price rather than nothing.
        assert_eq!(legend_value(PriceScaleMode::Percent, None, 60.0), 60.0);
    }

    #[test]
    fn an_own_fit_spans_the_group_and_leaves_a_margin() {
        let a = [Some(10.0), None, Some(30.0)];
        let b = [Some(20.0), Some(50.0)];
        let fit = OwnFit::of(&[&a, &b]).unwrap();
        assert_eq!((fit.low, fit.high), (10.0, 50.0));
        assert!((fit.fraction(10.0) - OWN_MARGIN).abs() < 1e-12);
        assert!((fit.fraction(50.0) - (1.0 - OWN_MARGIN)).abs() < 1e-12);
        assert!((fit.fraction(30.0) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn a_flat_or_empty_group_does_not_divide_by_zero() {
        let flat = [Some(7.0), Some(7.0)];
        let fit = OwnFit::of(&[&flat]).unwrap();
        assert!(fit.high > fit.low);
        assert!((fit.fraction(7.0) - 0.5).abs() < 1e-9);
        assert_eq!(OwnFit::of(&[&[None, None]]), None);
        assert_eq!(OwnFit::of(&[]), None);
        assert_eq!(OwnFit::of(&[&[Some(f64::NAN)]]), None);
    }

    #[test]
    fn magnitudes_far_apart_fit_the_same_height() {
        let btc = [Some(90_000.0), Some(110_000.0)];
        let doge = [Some(0.18), Some(0.22)];
        let (a, b) = (OwnFit::of(&[&btc]).unwrap(), OwnFit::of(&[&doge]).unwrap());
        assert!((a.fraction(110_000.0) - b.fraction(0.22)).abs() < 1e-9);
    }

    #[test]
    fn main_overlays_get_their_own_baseline_and_own_groups_share_a_fit() {
        let a = [None, Some(10.0), Some(20.0)];
        let b = [Some(4.0), Some(8.0), None];
        let c = [Some(1000.0), Some(2000.0), None];
        let items: Vec<(OverlayScale, &[Option<f64>])> = vec![
            (OverlayScale::Main, &a),
            (OverlayScale::Own(OverlayId(7)), &b),
            (OverlayScale::Own(OverlayId(7)), &c),
            (OverlayScale::Main, &[None, None, None]),
        ];
        let mapped = mappings(&items, Some(100.0));
        assert_eq!(
            mapped[0],
            Mapping::Main {
                baseline: 10.0,
                reference: 100.0
            }
        );
        let (Mapping::Own(first), Mapping::Own(second)) = (mapped[1], mapped[2]) else {
            panic!("{mapped:?}")
        };
        assert_eq!(first, second);
        assert_eq!((first.low, first.high), (4.0, 2000.0));
        assert_eq!(mapped[3], Mapping::Unmapped);
        assert_eq!(mapped[0].rebased(20.0), Some(200.0));
    }

    #[test]
    fn without_a_reference_price_a_main_overlay_is_not_drawn() {
        let a = [Some(1.0)];
        let items: Vec<(OverlayScale, &[Option<f64>])> = vec![(OverlayScale::Main, &a)];
        assert_eq!(mappings(&items, None), [Mapping::Unmapped]);
        assert_eq!(mappings(&items, Some(0.0)), [Mapping::Unmapped]);
        assert_eq!(mappings(&items, Some(f64::NAN)), [Mapping::Unmapped]);
    }
}
