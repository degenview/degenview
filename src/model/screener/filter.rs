//! The filters of a screen and what each keeps. A filter is evaluated on a [`Row`]'s stored values
//! alone, so changing one never needs a scan: the row keeps the last two bars of every plot and
//! of the prices.

use super::row::{Bar, Row};
use serde::{Deserialize, Serialize};

/// How a plot is compared with its target: TradingView's list, in its order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Above,
    AboveOrEqual,
    Below,
    BelowOrEqual,
    /// Above the target by at least the given percent of it.
    AboveByPercent,
    /// Below the target by at least the given percent of it.
    BelowByPercent,
    Crosses,
    CrossesUp,
    CrossesDown,
    /// Within the two values, ends included.
    Between,
    /// Outside the two values.
    Outside,
    Equal,
}

impl Condition {
    pub const ALL: [Self; 12] = [
        Self::Above,
        Self::AboveOrEqual,
        Self::Below,
        Self::BelowOrEqual,
        Self::AboveByPercent,
        Self::BelowByPercent,
        Self::Crosses,
        Self::CrossesUp,
        Self::CrossesDown,
        Self::Between,
        Self::Outside,
        Self::Equal,
    ];

    /// A range asks for two numbers and has no other target.
    pub fn is_range(self) -> bool {
        matches!(self, Self::Between | Self::Outside)
    }

    /// A percent is of another series' value, so it has no number to be a percent of.
    pub fn is_percent(self) -> bool {
        matches!(self, Self::AboveByPercent | Self::BelowByPercent)
    }
}

/// What a plot is compared with.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// A number the user types.
    Value,
    /// The last close.
    Price,
    High,
    Low,
    Open,
    /// Another plot of the script, by its call site.
    Plot(usize),
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FilterKind {
    /// A plot against a target. `values` holds what the user typed: one number, or two for a range;
    /// for a percent condition the percent.
    Plot {
        site: usize,
        condition: Condition,
        target: Target,
        values: [Option<f64>; 2],
    },
    /// An `alertcondition()` that has to be on at the last bar.
    Alert { site: usize, on: bool },
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Filter {
    #[serde(flatten)]
    pub kind: FilterKind,
}

/// Two floats are equal within Pine's own tolerance.
const EQUAL: f64 = 1e-10;

impl Filter {
    pub fn plot(site: usize) -> Self {
        Self {
            kind: FilterKind::Plot {
                site,
                condition: Condition::Above,
                target: Target::Value,
                values: [None, None],
            },
        }
    }

    pub fn alert(site: usize) -> Self {
        Self {
            kind: FilterKind::Alert { site, on: true },
        }
    }

    /// The plot or alert the filter reads.
    pub fn site(&self) -> usize {
        match self.kind {
            FilterKind::Plot { site, .. } | FilterKind::Alert { site, .. } => site,
        }
    }

    /// Whether the filter asks anything yet: a plot's needs its numbers, an alert's to be on. An
    /// inactive filter keeps every row.
    pub fn is_active(&self) -> bool {
        match &self.kind {
            FilterKind::Alert { on, .. } => *on,
            FilterKind::Plot {
                condition,
                target,
                values,
                ..
            } => {
                if condition.is_range() {
                    *target == Target::Value && values.iter().all(Option::is_some)
                } else if condition.is_percent() {
                    *target != Target::Value && values[0].is_some()
                } else if *target == Target::Value {
                    values[0].is_some()
                } else {
                    true
                }
            }
        }
    }

    /// Whether `row` stays. A row with nothing to compare (the plot is `na`, the market failed)
    /// never satisfies an active filter.
    pub fn keeps(&self, row: &Row) -> bool {
        if !self.is_active() {
            return true;
        }
        if !row.is_ready() {
            return false;
        }
        match &self.kind {
            FilterKind::Alert { site, .. } => row.alerts.get(site).copied().unwrap_or(false),
            FilterKind::Plot {
                site,
                condition,
                target,
                values,
            } => {
                let Some(cell) = row.cell(*site) else {
                    return false;
                };
                let Some(last) = cell.last else {
                    return false;
                };
                let number = |index: usize| values[index];
                if condition.is_range() {
                    let (Some(a), Some(b)) = (number(0), number(1)) else {
                        return false;
                    };
                    let (low, high) = (a.min(b), a.max(b));
                    return if *condition == Condition::Between {
                        last >= low && last <= high
                    } else {
                        last < low || last > high
                    };
                }
                let last_target = target_value(row, *target, number(0), Which::Last);
                let Some(t) = last_target else {
                    return false;
                };
                match condition {
                    Condition::Above => last > t,
                    Condition::AboveOrEqual => last >= t || (last - t).abs() <= EQUAL,
                    Condition::Below => last < t,
                    Condition::BelowOrEqual => last <= t || (last - t).abs() <= EQUAL,
                    Condition::Equal => (last - t).abs() <= EQUAL,
                    Condition::AboveByPercent => {
                        number(0).is_some_and(|percent| last > t + t.abs() * percent / 100.0)
                    }
                    Condition::BelowByPercent => {
                        number(0).is_some_and(|percent| last < t - t.abs() * percent / 100.0)
                    }
                    Condition::Crosses | Condition::CrossesUp | Condition::CrossesDown => {
                        let (Some(before), Some(before_target)) = (
                            cell.previous,
                            target_value(row, *target, number(0), Which::Previous),
                        ) else {
                            return false;
                        };
                        let up = before <= before_target && last > t;
                        let down = before >= before_target && last < t;
                        match condition {
                            Condition::CrossesUp => up,
                            Condition::CrossesDown => down,
                            _ => up || down,
                        }
                    }
                    Condition::Between | Condition::Outside => unreachable!("ranges returned"),
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Which {
    Last,
    Previous,
}

/// The number a target stands for on the last or the previous bar.
fn target_value(row: &Row, target: Target, typed: Option<f64>, which: Which) -> Option<f64> {
    let bar = |pick: fn(&Bar) -> f64| {
        let bar = match which {
            Which::Last => row.last_bar.as_ref(),
            Which::Previous => row.previous_bar.as_ref(),
        };
        bar.map(pick)
    };
    match target {
        Target::Value => typed,
        Target::Price => bar(|bar| bar.close),
        Target::High => bar(|bar| bar.high),
        Target::Low => bar(|bar| bar.low),
        Target::Open => bar(|bar| bar.open),
        Target::Plot(site) => {
            let cell = row.cell(site)?;
            match which {
                Which::Last => cell.last,
                Which::Previous => cell.previous,
            }
        }
    }
}

/// Whether `row` stays under every filter.
pub fn keeps_all(filters: &[Filter], row: &Row) -> bool {
    filters.iter().all(|filter| filter.keeps(row))
}
