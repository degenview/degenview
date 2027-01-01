//! The price axis: the step between two labelled prices, the labelled prices, and which of them are
//! bold.
//!
//! A port of the rules of TradingView's price scale (its `tickSpan` and tick-mark builder, read from
//! the chart's own code and sampled on live scales of every kind, 2026-12-02):
//!
//! * Labels are at least [`min_gap`] apart on the screen, which is two and a half times the font
//!   size. The step is the smallest one of the ladders below that is not under what that distance is
//!   worth in prices.
//! * Starting from the power of ten above the range, the step is divided by `2, 2.5, 2`, `2, 2, 2.5`
//!   or `2.5, 2, 2` while it stays big enough, and the smallest of the three results is taken: steps
//!   of 10, 5, 4, 2.5, 2 and 1 times a power of ten. Below 1 the ladder is `1, 0.5, 0.2, 0.1, 0.05,
//!   0.02, 0.01`, never 0.25.
//! * On a logarithmic scale the step is worked out again after every label, from the price just
//!   labelled down to the bottom, so the labels crowd together toward the low prices.
//! * The bold labels are the round ones: the subset that stands on a coarser grid (a step of 10 makes
//!   350 and 300 bold, a step of 1 every fifth), and none when there are seven labels or fewer.

/// How far apart two labels are at least, in points, for a font of `font_size` points.
pub fn min_gap(font_size: f32) -> f32 {
    (2.5 * font_size).ceil()
}

/// A scale to label.
pub struct PriceAxis<'a> {
    /// The price at the top of the plot.
    pub top: f64,
    /// The price at the bottom of the plot.
    pub bottom: f64,
    /// The plot's height in points.
    pub height: f32,
    /// [`min_gap`] of the label font.
    pub min_gap: f32,
    /// The number of decimals the scale is read in, when it has a fixed one (a percentage reads two):
    /// the step is never finer than that. `None` for a price written with as many places as it needs.
    pub decimals: Option<u32>,
    /// Whether the scale is logarithmic.
    pub logarithmic: bool,
    /// Where a price stands, in points from the top of the plot.
    pub y: &'a dyn Fn(f64) -> f32,
}

/// A labelled price.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PriceMark {
    pub value: f64,
    pub bold: bool,
}

/// The range of `axis`, highest first, and what its steps are made from; `None` when it cannot be
/// labelled.
fn measured(axis: &PriceAxis) -> Option<(f64, f64, Spacing)> {
    let (high, low) = (axis.top.max(axis.bottom), axis.top.min(axis.bottom));
    if !(high.is_finite() && low.is_finite())
        || high == low
        || !(axis.height > 0.0 && axis.min_gap > 0.0)
    {
        return None;
    }
    let spacing = Spacing {
        height: f64::from(axis.height),
        min_gap: f64::from(axis.min_gap),
        base: Base::new(axis.decimals),
    };
    Some((high, low, spacing))
}

/// The step between the labels of a linear `axis`, also where only one of them is on the screen; on
/// a logarithmic one, the step under its highest label. 0 when it cannot be labelled.
pub fn step(axis: &PriceAxis) -> f64 {
    measured(axis).map_or(0.0, |(high, low, spacing)| spacing.step(high, low, 0.0))
}

/// The labelled prices of `axis`, from the highest down, and which are bold.
pub fn marks(axis: &PriceAxis) -> Vec<PriceMark> {
    let Some((high, low, spacing)) = measured(axis) else {
        return Vec::new();
    };
    let base = spacing.base;
    let mut step = spacing.step(high, low, 0.0);
    let mut offset = high % step;
    if offset < 0.0 {
        offset += step;
    }
    let mut kept: Vec<f64> = Vec::new();
    let mut last_y: Option<f32> = None;
    let mut last_price = f64::NAN;
    let mut price = high - offset;
    // A scale that cannot be labelled (a step the float cannot move by) stops, not hangs.
    for _ in 0..MAX_STEPS {
        if price <= low {
            break;
        }
        if price == last_price {
            step = spacing.step(high, low, step);
        }
        last_price = price;
        let y = (axis.y)(price);
        if last_y.is_none_or(|last| (y - last).abs() >= axis.min_gap) {
            // A linear scale's labels are whole multiples of the step, not what a run of
            // subtractions left (a zero is 0, not 1.4e-16).
            kept.push(if axis.logarithmic {
                price
            } else {
                (price / step).round() * step
            });
            last_y = Some(y);
            if axis.logarithmic {
                step = spacing.step(price, low, 0.0);
            }
        }
        price -= step;
    }
    let bold = bold_prices(&kept, base.scale_for(step));
    let tolerance = 1.0 / (100.0 * base.scale_for(step));
    kept.into_iter()
        .map(|value| PriceMark {
            value,
            bold: bold.iter().any(|round| (round - value).abs() < tolerance),
        })
        .collect()
}

const MAX_STEPS: usize = 10_000;

/// The finest step a scale allows: one unit in its last decimal.
#[derive(Clone, Copy)]
struct Base {
    /// `base = 10^exponent`, when the scale has a fixed number of decimals.
    exponent: Option<i32>,
}

impl Base {
    fn new(decimals: Option<u32>) -> Self {
        Self {
            exponent: decimals.map(|decimals| decimals.min(18) as i32),
        }
    }

    /// The smallest step, `1 / base`, or 0 without a base.
    fn finest(self) -> f64 {
        self.exponent.map_or(0.0, |exponent| 10f64.powi(-exponent))
    }

    /// The factor the labelled prices are scaled by to tell whole units apart: the base, else a power
    /// of ten under the last step (a step of 10 reads in tens, one of 0.05 in tens too: TradingView
    /// rounds there, and so do the round labels it picks).
    fn scale_for(self, step: f64) -> f64 {
        match self.exponent {
            Some(exponent) => 10f64.powi(exponent),
            None => 10f64.powf(-step.log10().ceil()),
        }
    }
}

/// What the steps are made from.
struct Spacing {
    height: f64,
    min_gap: f64,
    base: Base,
}

impl Spacing {
    /// The step for a scale from `low` up to `high`, the smallest one over `above`.
    fn step(&self, high: f64, low: f64, above: f64) -> f64 {
        let range = high - low;
        let wanted = range * self.min_gap / self.height;
        let smallest = INTEGRAL_LADDERS
            .iter()
            .map(|ladder| ladder_step(ladder, range, wanted, self.base))
            .filter(|step| *step > above)
            .fold(f64::INFINITY, f64::min);
        if smallest > 0.0 && smallest.is_finite() {
            smallest
        } else {
            range
        }
    }
}

/// A divisor a step is cut by, kept exact: dividing by 2 is times 5 and a decimal place, by 2.5
/// times 4 and a decimal place.
#[derive(Clone, Copy)]
enum Divider {
    Two,
    TwoAndAHalf,
}

impl Divider {
    fn value(self) -> f64 {
        match self {
            Self::Two => 2.0,
            Self::TwoAndAHalf => 2.5,
        }
    }
}

const INTEGRAL_LADDERS: [[Divider; 3]; 3] = [
    [Divider::Two, Divider::TwoAndAHalf, Divider::Two],
    [Divider::Two, Divider::Two, Divider::TwoAndAHalf],
    [Divider::TwoAndAHalf, Divider::Two, Divider::Two],
];

const FRACTIONAL_LADDER: [Divider; 3] = [Divider::Two, Divider::TwoAndAHalf, Divider::Two];

/// `mantissa × 10^exponent`, so the divisions a step goes through lose nothing.
#[derive(Clone, Copy)]
struct Decimal {
    mantissa: i128,
    exponent: i32,
}

impl Decimal {
    fn power_of_ten(exponent: i32) -> Self {
        Self {
            mantissa: 1,
            exponent,
        }
    }

    fn divided_by(self, divider: Divider) -> Self {
        let mantissa = self.mantissa
            * if matches!(divider, Divider::Two) {
                5
            } else {
                4
            };
        Self {
            mantissa,
            exponent: self.exponent - 1,
        }
        .trimmed()
    }

    fn trimmed(mut self) -> Self {
        while self.mantissa != 0 && self.mantissa % 10 == 0 {
            self.mantissa /= 10;
            self.exponent += 1;
        }
        self
    }

    fn value(self) -> f64 {
        if self.exponent >= 0 {
            self.mantissa as f64 * 10f64.powi(self.exponent)
        } else {
            self.mantissa as f64 / 10f64.powi(-self.exponent)
        }
    }

    /// Whether this is a whole number of the base's smallest units.
    fn is_multiple_of(self, base: Base) -> bool {
        match base.exponent {
            None => true,
            Some(exponent) => self.exponent + exponent >= 0,
        }
    }
}

/// `a >= b`, give or take `tolerance`.
fn at_least(a: f64, b: f64, tolerance: f64) -> bool {
    b - a <= tolerance
}

/// One ladder of TradingView's `tickSpan`: the step for `range`, not under `wanted`.
fn ladder_step(ladder: &[Divider; 3], range: f64, wanted: f64, base: Base) -> f64 {
    let finest = base.finest();
    let tolerance = (1e-14f64).min(range / 1e3);
    let mut step = Decimal::power_of_ten((range.log10().ceil().max(0.0)) as i32);
    if !step.value().is_finite() {
        return 1e305;
    }
    let mut index = 0;
    loop {
        let divider = ladder[index % 3];
        let now = step.value();
        let next = step.divided_by(divider);
        let allowed = at_least(now, finest, tolerance)
            && now > finest + tolerance
            && at_least(now, wanted * divider.value(), tolerance)
            && at_least(now, 1.0, tolerance)
            && next.is_multiple_of(base);
        if !allowed {
            break;
        }
        step = next;
        index += 1;
    }
    // The whole steps never go under 1; the decimal ones carry on from there.
    if step.value() <= finest + tolerance || step.value() < 1.0 {
        step = Decimal::power_of_ten(0);
    }
    if (step.value() - 1.0).abs() < tolerance {
        let mut index = 0;
        loop {
            let divider = FRACTIONAL_LADDER[index % 3];
            let now = step.value();
            let next = step.divided_by(divider);
            let allowed = at_least(now, wanted * divider.value(), tolerance)
                && now > finest + tolerance
                && next.is_multiple_of(base);
            if !allowed {
                break;
            }
            step = next;
            index += 1;
        }
    }
    step.value()
}

/// The prices among `prices` that stand on a coarser grid: those still divisible after the grid
/// is made 10 or 5 times, then 2 times, coarser, until at most half the prices are left.
fn bold_prices(prices: &[f64], scale: f64) -> Vec<f64> {
    if prices.len() <= 1 {
        return Vec::new();
    }
    let round = |value: f64| (value + 0.5).floor();
    let mut whole: Vec<f64> = prices.iter().map(|price| round(price * scale)).collect();
    let mut factor = 1.0;
    let back = |whole: &[f64], factor: f64| -> Vec<f64> {
        whole.iter().map(|value| value * factor / scale).collect()
    };
    let enough = |left: usize| prices.len() > 6 && (prices.len() + 1) as f64 / left as f64 >= 2.0;
    for _ in 0..30 {
        if enough(whole.len()) {
            return back(&whole, factor);
        }
        // A scale read in whole units tries 10 and 5, then 2.
        let groups: &[&[f64]] = &[&[10.0, 5.0], &[2.0]];
        let mut moved = false;
        for group in groups {
            let candidates: Vec<(f64, Vec<f64>)> = group
                .iter()
                .map(|divider| {
                    (
                        *divider,
                        whole
                            .iter()
                            .copied()
                            .filter(|value| value.abs() % divider == 0.0)
                            .collect(),
                    )
                })
                .collect();
            let (divider, values) = pick(candidates, |values| enough(values.len()));
            if !values.is_empty() {
                whole = values.iter().map(|value| value / divider).collect();
                factor *= divider;
                moved = true;
                break;
            }
        }
        if !moved {
            return if whole.len() == prices.len() {
                Vec::new()
            } else {
                back(&whole, factor)
            };
        }
    }
    Vec::new()
}

/// The candidate that is enough and holds the most values, else the first with any.
fn pick(candidates: Vec<(f64, Vec<f64>)>, enough: impl Fn(&[f64]) -> bool) -> (f64, Vec<f64>) {
    let mut best: Option<usize> = None;
    for (index, (_, values)) in candidates.iter().enumerate() {
        if enough(values) && best.is_none_or(|b| values.len() > candidates[b].1.len()) {
            best = Some(index);
        }
    }
    let index = best
        .or_else(|| candidates.iter().position(|(_, values)| !values.is_empty()))
        .unwrap_or(0);
    candidates
        .into_iter()
        .nth(index)
        .unwrap_or((1.0, Vec::new()))
}

#[cfg(test)]
mod tests;
