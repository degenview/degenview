//! The rest of the `ta.*` namespace: windowed statistics that need no bar data (`alma`, `cog`,
//! `mode`, `percentile_*`, `valuewhen`), the ones that read the bar's high/low/close/volume
//! (`mfi`, `vwma`, `stoch`, `wpr`, `kc`, `kcw`, `bbw`, `tsi`) and the cumulative volume variables
//! (`ta.obv`, `ta.accdist`, …). Formulas follow the Pine v6 reference.
//!
//! Every function is called once per bar per call site and remembers what it needs in the call
//! site's [`State`], so a realtime tick that is rolled back rolls these back with it.

use super::{Sample, State};
use crate::builtins::ta;
use crate::runtime::rewind::Log;
use crate::runtime::state::RuntimeState;
use crate::runtime::value::RuntimeValue;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// The `ta.*` functions this module computes (parameters in `builtins::ta::call::parameters`).
pub const FUNCTIONS: [&str; 16] = [
    "ta.alma",
    "ta.cog",
    "ta.mode",
    "ta.percentile_nearest_rank",
    "ta.percentile_linear_interpolation",
    "ta.valuewhen",
    "ta.mfi",
    "ta.vwma",
    "ta.stoch",
    "ta.wpr",
    "ta.kc",
    "ta.kcw",
    "ta.bbw",
    "ta.tsi",
    "ta.rci",
    "ta.pivot_point_levels",
];

/// How a `ta.*` variable is computed on a bar.
#[derive(Clone, Copy)]
pub enum Fold {
    /// From its own bar alone: no history and no state.
    PerBar(fn(&Kline) -> f64),
    /// A running total: the value of a bar from the bar, the bar before it and the total so far
    /// (`None` until the first value). The state remembers how many bars it has folded in, so a
    /// bar where the script did not read the variable is caught up from the committed history.
    Running(fn(&Kline, Option<&Kline>, Option<f64>) -> f64),
    /// Anchored to the UTC day, so it keeps more than a total: [`super::evaluate_vwap_variable`].
    Anchored,
}

/// A `ta.*` variable a script reads without calling it, and how it is computed.
pub struct Variable {
    pub name: &'static str,
    pub fold: Fold,
}

/// The `ta.*` variables [`cumulative`] computes. A variable's position is where its state lives.
pub const VARIABLES: [Variable; 9] = [
    Variable {
        name: "ta.obv",
        fold: Fold::Running(on_balance_volume),
    },
    Variable {
        name: "ta.accdist",
        fold: Fold::Running(accumulation_distribution),
    },
    Variable {
        name: "ta.iii",
        fold: Fold::PerBar(intraday_intensity),
    },
    Variable {
        name: "ta.nvi",
        fold: Fold::Running(negative_volume_index),
    },
    Variable {
        name: "ta.pvi",
        fold: Fold::Running(positive_volume_index),
    },
    Variable {
        name: "ta.pvt",
        fold: Fold::Running(price_volume_trend),
    },
    Variable {
        name: "ta.wad",
        fold: Fold::Running(williams_accumulation_distribution),
    },
    Variable {
        name: "ta.wvad",
        fold: Fold::PerBar(williams_variable_accumulation_distribution),
    },
    Variable {
        name: "ta.vwap",
        fold: Fold::Anchored,
    },
];

/// The variable called `name`, or `None` when `name` is not one of [`VARIABLES`].
pub fn variable(name: &str) -> Option<&'static Variable> {
    VARIABLES.iter().find(|variable| variable.name == name)
}

/// How a [`Derived`] average folds a value into the one before it.
#[derive(Clone, Copy)]
pub(super) enum Smoothing {
    /// `ta.ema`: alpha `2 / (length + 1)`.
    Exponential,
    /// `ta.rma` (Wilder's): alpha `1 / length`.
    Wilder,
}

/// One smoothed series of a function: the moving average of everything fed to it (`ta.ema`,
/// `ta.rma`, `ta.macd`'s three, `ta.kc`'s two, `ta.tsi`'s four, `ta.rsi`'s two). A missing value gives
/// no result and leaves the average as it was, so a gap neither restarts the seed nor moves the
/// line (TradingView ignores `na`); the average starts as the mean of the first `length` values
/// that exist. Only that seed is kept, and it is dropped once the average exists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Derived {
    seed: Vec<f64>,
    last: Option<f64>,
}

impl Derived {
    /// Folds `value` in: the average of the first `length` values seeds it, `alpha * x + (1 - alpha)
    /// * prior` continues it.
    pub(super) fn step(
        &mut self,
        value: Option<f64>,
        length: usize,
        smoothing: Smoothing,
    ) -> Option<f64> {
        let x = value?;
        if length == 0 {
            return None;
        }
        if let Some(prior) = self.last {
            let alpha = match smoothing {
                Smoothing::Exponential => 2.0 / (length as f64 + 1.0),
                Smoothing::Wilder => 1.0 / length as f64,
            };
            let next = alpha * x + (1.0 - alpha) * prior;
            self.last = Some(next);
            return Some(next);
        }
        self.seed.push(x);
        if self.seed.len() < length {
            return None;
        }
        let average = self.seed.iter().sum::<f64>() / length as f64;
        self.seed = Vec::new();
        self.last = Some(average);
        Some(average)
    }

    pub(super) fn ema(&mut self, value: Option<f64>, length: usize) -> Option<f64> {
        self.step(value, length, Smoothing::Exponential)
    }

    pub(super) fn rma(&mut self, value: Option<f64>, length: usize) -> Option<f64> {
        self.step(value, length, Smoothing::Wilder)
    }
}

/// `ta.rsi(source, length)` for the bar `state.inputs` just ended on: `100 - 100 / (1 + rs)` with
/// `rs` the RMA of the gains over the RMA of the losses, as TradingView defines it. The first value
/// comes once `length` changes exist. No losses is 100. A bar whose change is missing, the `na`
/// bar and the one after it, has no value and leaves both averages as they were.
pub fn rsi(state: &mut State, length: i64) -> RuntimeValue {
    let length = count(length);
    let change = match state.inputs.as_slice() {
        [.., before, now] => now
            .number()
            .zip(before.number())
            .map(|(now, before)| now - before),
        _ => None,
    };
    let gain = derived(state, 0).rma(change.map(|change| change.max(0.0)), length);
    let loss = derived(state, 1).rma(change.map(|change| (-change).max(0.0)), length);
    match (gain, loss) {
        (Some(_), Some(0.0)) => RuntimeValue::Float(100.0),
        (Some(gain), Some(loss)) => RuntimeValue::Float(100.0 - 100.0 / (1.0 + gain / loss)),
        _ => RuntimeValue::Na,
    }
}

/// The pivot point levels of `ta.pivot_point_levels`, in the order the function returns them.
pub const PIVOT_LEVELS: [&str; 11] = [
    "P", "R1", "S1", "R2", "S2", "R3", "S3", "R4", "S4", "R5", "S5",
];

/// The kinds of pivot point `ta.pivot_point_levels` takes as its `type`.
pub const PIVOT_TYPES: [&str; 6] = [
    "Traditional",
    "Fibonacci",
    "Woodie",
    "Classic",
    "DM",
    "Camarilla",
];

/// The open, high, low and close of the bars since an anchor, and the levels last worked out from
/// a finished period.
#[derive(Clone, Debug, PartialEq)]
pub struct PivotPeriod {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    levels: [Option<f64>; 11],
}

impl PivotPeriod {
    fn starting_with(bar: &Kline) -> Self {
        Self {
            open: bar.open,
            high: bar.high,
            low: bar.low,
            close: bar.close,
            levels: [None; 11],
        }
    }

    fn take(&mut self, bar: &Kline) {
        self.high = self.high.max(bar.high);
        self.low = self.low.min(bar.low);
        self.close = bar.close;
    }
}

/// `ta.pivot_point_levels(type, anchor, developing)`: `[P, R1, S1, R2, S2, R3, S3, R4, S4, R5, S5]`
/// for the period that ran from the previous anchor to this one, with `na` for a level the `type`
/// has none of. A period starts at each bar where `anchor` is true (and at the first bar); the
/// levels set when one ends hold until the next ends, and are `na` before the first. Its high and
/// low are those of the bars the call ran on; its close is `previous_close`, the chart's. With
/// `developing` they are instead worked out from the bars of the running period so far, this bar
/// included. Woodie's pivot weighs the open of the period that follows, which a running period does
/// not have, so the call refuses `developing` for it (`call.rs`, as TradingView does).
///
/// `None` when `kind` is not one of [`PIVOT_TYPES`].
pub fn pivot_point_levels(
    kind: &str,
    anchor: bool,
    developing: bool,
    bar: &Kline,
    previous_close: Option<f64>,
    state: &mut State,
) -> Option<[Option<f64>; 11]> {
    if !PIVOT_TYPES.contains(&kind) {
        return None;
    }
    match state.pivot.as_mut() {
        Some(period) if anchor => {
            // The period closed on the chart's previous bar, whether or not the call ran there.
            period.close = previous_close.unwrap_or(period.close);
            let levels = pivot_levels(kind, period, bar.open);
            let mut next = PivotPeriod::starting_with(bar);
            next.levels = levels;
            *period = next;
        }
        Some(period) => period.take(bar),
        None => {
            let mut first = PivotPeriod::starting_with(bar);
            if anchor {
                // No period to close yet: TradingView measures this bar's own range with the
                // chart's previous close, so only Woodie, which needs no close, has levels on the
                // first bar of the chart.
                let closed = PivotPeriod {
                    close: previous_close.unwrap_or(f64::NAN),
                    ..first.clone()
                };
                first.levels = pivot_levels(kind, &closed, bar.open);
            }
            state.pivot = Some(first);
        }
    }
    let period = state.pivot.as_ref()?;
    Some(if developing {
        pivot_levels(kind, period, period.open)
    } else {
        period.levels
    })
}

/// The levels of `kind` for a period; `next_open` is the open Woodie's pivot uses.
fn pivot_levels(kind: &str, period: &PivotPeriod, next_open: f64) -> [Option<f64>; 11] {
    let (open, high, low, close) = (period.open, period.high, period.low, period.close);
    let range = high - low;
    let mut levels = [None; 11];
    let mut set = |name: &str, value: f64| {
        if let Some(slot) = PIVOT_LEVELS.iter().position(|level| *level == name) {
            levels[slot] = value.is_finite().then_some(value);
        }
    };
    let typical = (high + low + close) / 3.0;
    match kind {
        "Traditional" => {
            set("P", typical);
            set("R1", typical * 2.0 - low);
            set("S1", typical * 2.0 - high);
            set("R2", typical + range);
            set("S2", typical - range);
            set("R3", typical * 2.0 + (high - 2.0 * low));
            set("S3", typical * 2.0 - (2.0 * high - low));
            set("R4", typical * 3.0 + (high - 3.0 * low));
            set("S4", typical * 3.0 - (3.0 * high - low));
            set("R5", typical * 4.0 + (high - 4.0 * low));
            set("S5", typical * 4.0 - (4.0 * high - low));
        }
        "Fibonacci" => {
            set("P", typical);
            set("R1", typical + 0.382 * range);
            set("S1", typical - 0.382 * range);
            set("R2", typical + 0.618 * range);
            set("S2", typical - 0.618 * range);
            set("R3", typical + range);
            set("S3", typical - range);
        }
        "Woodie" => {
            let pivot = (high + low + 2.0 * next_open) / 4.0;
            set("P", pivot);
            set("R1", pivot * 2.0 - low);
            set("S1", pivot * 2.0 - high);
            set("R2", pivot + range);
            set("S2", pivot - range);
            let (third_up, third_down) = (high + 2.0 * (pivot - low), low - 2.0 * (high - pivot));
            set("R3", third_up);
            set("S3", third_down);
            set("R4", third_up + range);
            set("S4", third_down - range);
        }
        "Classic" => {
            set("P", typical);
            set("R1", typical * 2.0 - low);
            set("S1", typical * 2.0 - high);
            for (multiple, up, down) in [(1.0, "R2", "S2"), (2.0, "R3", "S3"), (3.0, "R4", "S4")] {
                set(up, typical + multiple * range);
                set(down, typical - multiple * range);
            }
        }
        "DM" => {
            let x = if close < open {
                high + 2.0 * low + close
            } else if close > open {
                2.0 * high + low + close
            } else {
                high + low + 2.0 * close
            };
            set("P", x / 4.0);
            set("R1", x / 2.0 - low);
            set("S1", x / 2.0 - high);
        }
        _ => {
            // Camarilla.
            set("P", typical);
            for (fraction, up, down) in [
                (1.1 / 12.0, "R1", "S1"),
                (1.1 / 6.0, "R2", "S2"),
                (1.1 / 4.0, "R3", "S3"),
                (1.1 / 2.0, "R4", "S4"),
            ] {
                set(up, close + range * fraction);
                set(down, close - range * fraction);
            }
            let upper = high / low * close;
            set("R5", upper);
            set("S5", close - (upper - close));
        }
    }
    levels
}

/// `ta.rci(source, length)`: Spearman's rank correlation between the last `length` values of the
/// source and their bar order, from -100 (always falling) to 100 (always rising). Equal values
/// share the mean of the ranks they span. `na` up to chart bar `length - 1` and when every value is
/// equal (the correlation is undefined).
///
/// The values are those of the last `length` chart bars as [`State::ring_window`] has them. A
/// missing value is not written there and gives the last result again (TradingView).
pub fn rci(source: &RuntimeValue, length: i64, state: &mut State) -> RuntimeValue {
    state.inputs.push(source.clone());
    let at = state.advance();
    state.place(at);
    let length = count(length);
    if length < 2 || length > at {
        return RuntimeValue::Na;
    }
    let values = state.ring_window(at, length, true);
    if source.number().is_none() {
        return state.results.last().cloned().unwrap_or(RuntimeValue::Na);
    }
    let result = rank_correlation(&values);
    state.results.push(result.clone());
    result
}

/// Pearson's correlation of the ranks of `values` with their order, in percent.
fn rank_correlation(values: &[f64]) -> RuntimeValue {
    let ranks = mean_ranks(values);
    // The bar order is 1…n and has the same mean and spread as any ranking without ties.
    let n = values.len() as f64;
    let mean = (n + 1.0) / 2.0;
    let (mut covariance, mut spread_time, mut spread_value) = (0.0, 0.0, 0.0);
    for (index, rank) in ranks.iter().enumerate() {
        let time = index as f64 + 1.0 - mean;
        covariance += time * (rank - mean);
        spread_time += time * time;
        spread_value += (rank - mean) * (rank - mean);
    }
    out(Some(
        covariance / (spread_time * spread_value).sqrt() * 100.0,
    ))
}

/// The rank of each value among them, counting from 1 for the smallest; equal values get the mean
/// of the ranks they occupy.
fn mean_ranks(values: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|a, b| values[*a].total_cmp(&values[*b]));
    let mut ranks = vec![0.0; values.len()];
    let mut start = 0;
    while start < order.len() {
        let mut end = start;
        while end + 1 < order.len() && values[order[end + 1]] == values[order[start]] {
            end += 1;
        }
        let mean = (start + end) as f64 / 2.0 + 1.0;
        for position in start..=end {
            ranks[order[position]] = mean;
        }
        start = end + 1;
    }
    ranks
}

pub(super) fn derived(state: &mut State, slot: usize) -> &mut Derived {
    if state.derived.len() <= slot {
        state.derived.resize_with(slot + 1, Derived::default);
    }
    &mut state.derived[slot]
}

fn count(length: i64) -> usize {
    usize::try_from(length).unwrap_or(0)
}

/// `na` for a missing or non-finite result (0/0 in a ratio), the value otherwise.
fn out(value: Option<f64>) -> RuntimeValue {
    value
        .filter(|value| value.is_finite())
        .map_or(RuntimeValue::Na, RuntimeValue::Float)
}

/// The last `length` values of the source, or None while the window is short or has an `na`.
fn window(inputs: &[RuntimeValue], length: usize) -> Option<Vec<f64>> {
    if length == 0 || length > inputs.len() {
        return None;
    }
    inputs[inputs.len() - length..]
        .iter()
        .map(RuntimeValue::number)
        .collect()
}

/// `ta.alma(series, length, offset, sigma, floor)`: the Arnaud Legoux moving average. Weight `i` is
/// for the `i`th bar of the window counting from the oldest, so an offset near 1 favours the newest.
pub fn alma(
    source: &RuntimeValue,
    length: i64,
    offset: f64,
    sigma: f64,
    floor: bool,
    state: &mut State,
) -> RuntimeValue {
    let at = state.advance();
    state.inputs.push(source.clone());
    state.place(at);
    let length = count(length);
    let Some(values) = state.chart_window(at, length) else {
        return RuntimeValue::Na;
    };
    let mut m = offset * (length as f64 - 1.0);
    if floor {
        m = m.floor();
    }
    let s = length as f64 / sigma;
    let (mut norm, mut sum) = (0.0, 0.0);
    for (i, value) in values.iter().enumerate() {
        let weight = (-((i as f64 - m).powi(2)) / (2.0 * s * s)).exp();
        norm += weight;
        sum += value * weight;
    }
    out((norm != 0.0).then(|| sum / norm))
}

/// `ta.cog(source, length)`: the center of gravity oscillator, `-num / math.sum(source, length)`
/// with `num` weighing the last `length` chart bars, the newest 1. The sum is over the call's own
/// last `length` values (both as the reference code reads, and TradingView).
pub fn cog(source: &RuntimeValue, length: i64, state: &mut State) -> RuntimeValue {
    let at = state.advance();
    state.inputs.push(source.clone());
    state.place(at);
    let length = count(length);
    let total = ta::last_present(state.keep_input(at), length)
        .map(|window| window.iter().map(|sample| sample.value).sum::<f64>());
    let (Some(total), Some(values)) = (total, state.chart_window(at, length)) else {
        return RuntimeValue::Na;
    };
    let weighted: f64 = values
        .iter()
        .rev()
        .zip(1..)
        .map(|(value, weight)| value * f64::from(weight))
        .sum();
    out((total != 0.0).then(|| -weighted / total))
}

/// `ta.mode(source, length)`: the most frequent value of the window, the smallest on a tie.
pub fn mode(source: &RuntimeValue, length: i64, state: &mut State) -> RuntimeValue {
    state.inputs.push(source.clone());
    let at = state.advance();
    let Some(window) = ta::last_present(state.hold_input(at), count(length)) else {
        return RuntimeValue::Na;
    };
    let mut values = ta::values(window);
    values.sort_by(f64::total_cmp);
    let (mut best, mut best_run) = (values[0], 0);
    let mut start = 0;
    while start < values.len() {
        let mut end = start;
        while end < values.len() && values[end] == values[start] {
            end += 1;
        }
        if end - start > best_run {
            best_run = end - start;
            best = values[start];
        }
        start = end;
    }
    out(Some(best))
}

/// `ta.percentile_nearest_rank` / `ta.percentile_linear_interpolation` over the last `length` values.
///
/// TradingView keeps the window as a list it never sorts again: the new value goes in before the
/// first one greater than it, then the first one equal to the value that leaves goes out. No
/// comparison with `na` is true, so an `na` goes in at the end, and later values go in around it.
/// `na` when the place read holds one.
pub fn percentile(
    source: &RuntimeValue,
    length: i64,
    percentage: f64,
    interpolate: bool,
    state: &mut State,
) -> RuntimeValue {
    state.inputs.push(source.clone());
    let n = count(length);
    slide_sorted(state, n);
    if n == 0 || state.inputs.len() < n || !(0.0..=100.0).contains(&percentage) {
        return RuntimeValue::Na;
    }
    let values = &state.sorted;
    if interpolate {
        // Hazen's position, `p * n - 0.5` counting from 0, held inside the window (TradingView).
        let position = (percentage / 100.0 * n as f64 - 0.5).clamp(0.0, n as f64 - 1.0);
        let below = position.floor() as usize;
        let above = position.ceil() as usize;
        out(Some(
            values[below] + (values[above] - values[below]) * (position - below as f64),
        ))
    } else {
        let rank = ((percentage / 100.0 * n as f64).ceil() as usize).clamp(1, n);
        out(Some(values[rank - 1]))
    }
}

/// Moves the percentiles' window of `length` values on to the input just pushed.
fn slide_sorted(state: &mut State, length: usize) {
    let numbers = |values: &[RuntimeValue]| -> Vec<f64> {
        (values.iter())
            .map(|value| value.number().unwrap_or(f64::NAN))
            .collect()
    };
    let before = state.inputs.len() - 1;
    // Another length than the call before had: the window is made anew from what it covers.
    if state.sorted.len() != before.min(length) {
        state.sorted.clear();
        for value in numbers(&state.inputs[before.saturating_sub(length)..before]) {
            insert_sorted(&mut state.sorted, value);
        }
    }
    insert_sorted(&mut state.sorted, numbers(&state.inputs[before..])[0]);
    if let Some(leaving) = before.checked_sub(length) {
        let leaving = numbers(&state.inputs[leaving..=leaving])[0];
        let same = |value: &f64| *value == leaving || value.is_nan() && leaving.is_nan();
        if let Some(index) = state.sorted.iter().position(same) {
            state.sorted.remove(index);
        }
    }
}

/// Puts `value` before the first one greater than it, at the end when none is.
fn insert_sorted(values: &mut Vec<f64>, value: f64) {
    let index = (values.iter().position(|other| *other > value)).unwrap_or(values.len());
    values.insert(index, value);
}

/// `ta.valuewhen(condition, source, occurrence)`: the source on the bar the condition was last
/// true, `occurrence` true bars back (0 is the most recent).
pub fn valuewhen(
    condition: &RuntimeValue,
    source: &RuntimeValue,
    occurrence: i64,
    state: &mut State,
) -> RuntimeValue {
    if condition.bool() == Some(true) {
        state.holds_references |= source.holds_reference();
        state.seconds.push(source.clone());
    }
    let Ok(back) = usize::try_from(occurrence) else {
        return RuntimeValue::Na;
    };
    state.seconds.len().checked_sub(back + 1).map_or_else(
        // A bool the condition has not caught yet reads `false`.
        || match source {
            RuntimeValue::Bool(_) => RuntimeValue::Bool(false),
            _ => RuntimeValue::Na,
        },
        |index| state.seconds[index].clone(),
    )
}

/// `ta.mfi(series, length)`: the money flow index, `100 - 100 / (1 + up / down)` over the last
/// `length` volume-weighted flows that exist, as the reference code reads it: a missing change (the
/// first bar, the bar after a missing one) is neither up nor down, so the source counts on both
/// sides, and a missing source has no flow, which the sums skip. No down flow, with or without an
/// up flow, is 100 (TradingView).
pub fn mfi(source: &RuntimeValue, length: i64, bar: &Kline, state: &mut State) -> RuntimeValue {
    let previous = state.inputs.last().and_then(RuntimeValue::number);
    state.inputs.push(source.clone());
    let at = state.advance();
    let flow = source.number().map(|now| {
        let change = previous.map(|before| now - before);
        let up = if change.is_some_and(|change| change <= 0.0) {
            0.0
        } else {
            now
        };
        let down = if change.is_some_and(|change| change >= 0.0) {
            0.0
        } else {
            now
        };
        (bar.volume * up, bar.volume * down)
    });
    let length = count(length);
    let sum = |window: &[Sample]| window.iter().map(|sample| sample.value).sum::<f64>();
    let upper = ta::last_present(state.keep(0, at, flow.map(|(up, _)| up)), length).map(sum);
    let lower = ta::last_present(state.keep(1, at, flow.map(|(_, down)| down)), length).map(sum);
    let (Some(upper), Some(lower)) = (upper, lower) else {
        return RuntimeValue::Na;
    };
    out(Some(if lower == 0.0 {
        100.0
    } else {
        100.0 - 100.0 / (1.0 + upper / lower)
    }))
}

/// `ta.vwma(source, length)`: `sma(source * volume, length) / sma(volume, length)`. A missing
/// source is skipped by the first average only, so the two then cover different bars (TradingView).
pub fn vwma(source: &RuntimeValue, length: i64, bar: &Kline, state: &mut State) -> RuntimeValue {
    state.seconds.push(RuntimeValue::Float(bar.volume));
    let at = state.advance();
    let length = count(length);
    let weighted = source.number().map(|price| price * bar.volume);
    let weighted = ta::last_present(state.keep(0, at, weighted), length)
        .map(|window| window.iter().map(|sample| sample.value).sum::<f64>());
    let (Some(weighted), Some(volumes)) = (weighted, window(&state.seconds, length)) else {
        return RuntimeValue::Na;
    };
    let volume: f64 = volumes.iter().sum();
    out((volume != 0.0).then(|| weighted / volume))
}

/// `ta.stoch(source, high, low, length)`: `100 * (source - lowest(low)) / (highest(high) -
/// lowest(low))`, the two extremes skipping missing values as `ta.highest` does. Where that is
/// `0 / 0` or has a missing term, the previous value stays; a division of anything else by an empty
/// range is `na` (TradingView; a source 5e-11 off a flat window is already `na`, so the test is
/// exact).
pub fn stoch(
    source: &RuntimeValue,
    high: &RuntimeValue,
    low: &RuntimeValue,
    length: i64,
    state: &mut State,
) -> RuntimeValue {
    let previous = state.results.last().cloned().unwrap_or(RuntimeValue::Na);
    let at = state.advance();
    let length = count(length);
    let highest = ta::extremum(state.keep(0, at, high.number()), length, at, true);
    let lowest = ta::extremum(state.keep(1, at, low.number()), length, at, false);
    let value = match (source.number(), highest, lowest) {
        (Some(source), Some(highest), Some(lowest)) => {
            let (above, range) = (source - lowest.value, highest.value - lowest.value);
            if range != 0.0 {
                out(Some(100.0 * above / range))
            } else if above == 0.0 {
                previous
            } else {
                RuntimeValue::Na
            }
        }
        _ => previous,
    };
    state.results.push(value.clone());
    value
}

/// `ta.wpr(length)`: Williams %R, from the bar's own high, low and close, over the extremes
/// `ta.stoch` takes.
pub fn wpr(length: i64, bar: &Kline, state: &mut State) -> RuntimeValue {
    let at = state.advance();
    let length = count(length);
    let highest = ta::extremum(state.keep(0, at, Some(bar.high)), length, at, true);
    let lowest = ta::extremum(state.keep(1, at, Some(bar.low)), length, at, false);
    let (Some(highest), Some(lowest)) = (highest, lowest) else {
        return RuntimeValue::Na;
    };
    let range = highest.value - lowest.value;
    out((range != 0.0).then(|| 100.0 * (bar.close - highest.value) / range))
}

/// `ta.kc(series, length, mult, useTrueRange)` as `[basis, upper, lower]`.
pub fn keltner(
    source: &RuntimeValue,
    length: i64,
    multiplier: f64,
    use_true_range: bool,
    bar: &Kline,
    previous_close: Option<f64>,
    state: &mut State,
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let length = count(length);
    // `ta.tr`'s own form: no range on the first bar, so the average starts on the bar after it.
    let span = if use_true_range {
        ta::true_range_checked(bar, previous_close, false)
    } else {
        Some(bar.high - bar.low)
    };
    let basis = derived(state, 0).ema(source.number(), length);
    let average_range = derived(state, 1).ema(span, length);
    // The basis is the moving average on its own: it exists from its first value, the bands from
    // the first value of the range as well.
    match (basis, average_range) {
        (Some(basis), Some(average)) => (
            Some(basis),
            Some(basis + average * multiplier),
            Some(basis - average * multiplier),
        ),
        (basis, None) => (basis, None, None),
        (None, Some(_)) => (None, None, None),
    }
}

/// `ta.kcw`: the Keltner channel's width relative to its basis.
pub fn keltner_width(
    source: &RuntimeValue,
    length: i64,
    multiplier: f64,
    use_true_range: bool,
    bar: &Kline,
    previous_close: Option<f64>,
    state: &mut State,
) -> RuntimeValue {
    let (basis, upper, lower) = keltner(
        source,
        length,
        multiplier,
        use_true_range,
        bar,
        previous_close,
        state,
    );
    match (basis, upper, lower) {
        (Some(basis), Some(upper), Some(lower)) if basis != 0.0 => {
            out(Some((upper - lower) / basis))
        }
        _ => RuntimeValue::Na,
    }
}

/// `ta.bbw(series, length, mult)`: the Bollinger band width relative to the basis.
pub fn bollinger_width(
    source: &RuntimeValue,
    length: i64,
    multiplier: f64,
    state: &mut State,
) -> RuntimeValue {
    let bands = ta::evaluate_bb(source, length, multiplier, state);
    let RuntimeValue::Tuple(parts) = bands else {
        return RuntimeValue::Na;
    };
    match (parts[0].number(), parts[1].number(), parts[2].number()) {
        (Some(basis), Some(upper), Some(lower)) if basis != 0.0 => {
            // TradingView scales the width to percent, like the reference code printed for it.
            out(Some((upper - lower) / basis * 100.0))
        }
        _ => RuntimeValue::Na,
    }
}

/// `ta.tsi(source, short_length, long_length)`: the true strength index, in -1 to 1.
pub fn tsi(source: &RuntimeValue, short: i64, long: i64, state: &mut State) -> RuntimeValue {
    let previous = state.inputs.last().and_then(RuntimeValue::number);
    state.inputs.push(source.clone());
    let change = source
        .number()
        .zip(previous)
        .map(|(now, before)| now - before);
    let (short, long) = (count(short), count(long));
    let momentum = derived(state, 0)
        .ema(change, long)
        .and_then(|v| derived(state, 1).ema(Some(v), short));
    let magnitude = derived(state, 2)
        .ema(change.map(f64::abs), long)
        .and_then(|v| derived(state, 3).ema(Some(v), short));
    match (momentum, magnitude) {
        (Some(m), Some(a)) if a != 0.0 => out(Some(m / a)),
        _ => RuntimeValue::Na,
    }
}

/// The value of `variable` on the bar being drawn, `current`.
///
/// A [`Fold::Running`] variable folds the committed bars it has not folded yet (`state` remembers
/// how many it has), so a repeated read is free; the bar being drawn is folded last and left out of
/// the state, to be recomputed once its close is final.
pub fn cumulative(
    variable: &Variable,
    current: &Kline,
    grid: Grid,
    runtime: &RuntimeState,
    state: &mut State,
) -> RuntimeValue {
    let step = match variable.fold {
        Fold::Anchored => return super::evaluate_vwap_variable(current, grid, runtime, state),
        Fold::PerBar(of) => return out(Some(of(current))),
        Fold::Running(step) => step,
    };
    let series = |key: &str| runtime.histories.get(key).map_or(&[][..], Log::as_slice);
    let (open, high, low) = (series("open"), series("high"), series("low"));
    let (close, volume) = (series("close"), series("volume"));
    let bars = close.len();
    let bar_at = |index: usize| {
        let value = |values: &[RuntimeValue]| {
            values
                .get(index)
                .and_then(RuntimeValue::number)
                .unwrap_or(f64::NAN)
        };
        Kline {
            open_time: 0,
            close_time: 0,
            open: value(open),
            high: value(high),
            low: value(low),
            close: value(close),
            volume: value(volume),
        }
    };
    let total = |state: &State| state.results.last().and_then(RuntimeValue::number);
    let folded = state.results.len().min(bars);
    state.results.truncate(folded);
    for index in folded..bars {
        let before = index.checked_sub(1).map(bar_at);
        let next = step(&bar_at(index), before.as_ref(), total(state));
        state.results.push(out(Some(next)));
    }
    let before = bars.checked_sub(1).map(bar_at);
    out(Some(step(current, before.as_ref(), total(state))))
}

/// `ta.cum(math.sign(ta.change(close)) * volume)`: `ta.change` is na on the first bar, so the sum
/// starts on the second (`out` turns the NaN into na).
fn on_balance_volume(bar: &Kline, before: Option<&Kline>, total: Option<f64>) -> f64 {
    let Some(before) = before else {
        return f64::NAN;
    };
    let direction = match bar.close - before.close {
        c if c > 0.0 => 1.0,
        c if c < 0.0 => -1.0,
        _ => 0.0,
    };
    total.unwrap_or(0.0) + direction * bar.volume
}

fn accumulation_distribution(bar: &Kline, _: Option<&Kline>, total: Option<f64>) -> f64 {
    let span = bar.high - bar.low;
    let total = total.unwrap_or(0.0);
    if (bar.close == bar.high && bar.close == bar.low) || span == 0.0 {
        total
    } else {
        total + (2.0 * bar.close - bar.low - bar.high) / span * bar.volume
    }
}

/// Not cumulative, whatever its name suggests (TradingView, probe P01): per bar,
/// `(2 * close - high - low) / (high - low) * volume`, na on a bar without a range.
fn intraday_intensity(bar: &Kline) -> f64 {
    let span = bar.high - bar.low;
    if span == 0.0 {
        f64::NAN
    } else {
        (2.0 * bar.close - bar.high - bar.low) / span * bar.volume
    }
}

fn price_volume_trend(bar: &Kline, before: Option<&Kline>, total: Option<f64>) -> f64 {
    match before {
        None => f64::NAN,
        Some(b) if b.close != 0.0 => {
            total.unwrap_or(0.0) + (bar.close - b.close) / b.close * bar.volume
        }
        Some(_) => total.unwrap_or(0.0),
    }
}

/// The index starts at 1 and moves with the price on the bars its volume rule picks.
fn volume_index(
    bar: &Kline,
    before: Option<&Kline>,
    level: Option<f64>,
    moves: fn(f64, f64) -> bool,
) -> f64 {
    let level = level.filter(|level| *level != 0.0).unwrap_or(1.0);
    let Some(before) = before.filter(|before| before.close != 0.0) else {
        return level;
    };
    if moves(bar.volume, before.volume) {
        level + (bar.close - before.close) / before.close * level
    } else {
        level
    }
}

fn negative_volume_index(bar: &Kline, before: Option<&Kline>, level: Option<f64>) -> f64 {
    volume_index(bar, before, level, |now, then| now < then)
}

fn positive_volume_index(bar: &Kline, before: Option<&Kline>, level: Option<f64>) -> f64 {
    volume_index(bar, before, level, |now, then| now > then)
}

fn williams_accumulation_distribution(
    bar: &Kline,
    before: Option<&Kline>,
    total: Option<f64>,
) -> f64 {
    let total = total.unwrap_or(0.0);
    let Some(before) = before else { return total };
    let true_high = bar.high.max(before.close);
    let true_low = bar.low.min(before.close);
    let gain = match bar.close - before.close {
        m if m > 0.0 => bar.close - true_low,
        m if m < 0.0 => bar.close - true_high,
        _ => 0.0,
    };
    total + gain
}

/// Not cumulative: the volume-weighted position of the close within the bar; 0 / 0 on a bar
/// without a range is na (not measured on TradingView).
fn williams_variable_accumulation_distribution(bar: &Kline) -> f64 {
    let span = bar.high - bar.low;
    if span == 0.0 {
        f64::NAN
    } else {
        (bar.close - bar.open) / span * bar.volume
    }
}

#[cfg(test)]
mod pivot_and_rank_tests {
    use super::*;

    fn kline(open: f64, high: f64, low: f64, close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 0,
            open,
            high,
            low,
            close,
            volume: 1.0,
        }
    }

    #[test]
    fn per_bar_volume_variables_do_not_walk_the_history() {
        // `ta.iii` and `ta.wvad` read the bar they are on and nothing before it: with committed
        // bars present they must not fold them (that walk made every read cost the whole history).
        let mut runtime = RuntimeState::default();
        for name in ["open", "high", "low", "close", "volume"] {
            runtime.histories.insert(
                name.to_owned(),
                (0..50)
                    .map(|i| RuntimeValue::Float(100.0 + f64::from(i)))
                    .collect(),
            );
        }
        let bar = Kline {
            volume: 10.0,
            ..kline(100.0, 110.0, 90.0, 105.0)
        };
        let mut state = State::default();
        let iii = cumulative(
            variable("ta.iii").unwrap(),
            &bar,
            Grid::Utc,
            &runtime,
            &mut state,
        );
        close_to(&iii, (2.0 * 105.0 - 110.0 - 90.0) / 20.0 * 10.0);
        let wvad = cumulative(
            variable("ta.wvad").unwrap(),
            &bar,
            Grid::Utc,
            &runtime,
            &mut state,
        );
        close_to(&wvad, (105.0 - 100.0) / 20.0 * 10.0);
        assert!(state.results.is_empty(), "a per-bar variable keeps nothing");
        let flat = Kline {
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            ..bar
        };
        assert_eq!(
            cumulative(
                variable("ta.wvad").unwrap(),
                &flat,
                Grid::Utc,
                &runtime,
                &mut state
            ),
            RuntimeValue::Na,
            "0 / 0 is na"
        );
        // A running total still folds every committed bar once, and a second read adds nothing.
        let first = cumulative(
            variable("ta.obv").unwrap(),
            &bar,
            Grid::Utc,
            &runtime,
            &mut state,
        );
        assert_eq!(state.results.len(), 50);
        let second = cumulative(
            variable("ta.obv").unwrap(),
            &bar,
            Grid::Utc,
            &runtime,
            &mut state,
        );
        assert_eq!(first, second);
        assert_eq!(state.results.len(), 50);
    }

    fn rank(values: &[f64], length: i64) -> RuntimeValue {
        let mut state = State::default();
        let mut last = RuntimeValue::Na;
        for value in values {
            last = rci(&RuntimeValue::Float(*value), length, &mut state);
        }
        last
    }

    fn close_to(actual: &RuntimeValue, expected: f64) {
        let value = actual.number().unwrap_or_else(|| panic!("{actual:?}"));
        assert!((value - expected).abs() < 1e-9, "{value} vs {expected}");
    }

    fn alma_of(values: &[f64], length: i64, offset: f64, sigma: f64, floor: bool) -> RuntimeValue {
        let mut state = State::default();
        let mut last = RuntimeValue::Na;
        for value in values {
            last = alma(
                &RuntimeValue::Float(*value),
                length,
                offset,
                sigma,
                floor,
                &mut state,
            );
        }
        last
    }

    #[test]
    fn alma_weights_the_newest_bars_when_the_offset_is_near_one() {
        // Pine's reference sums `series[length - i - 1] * weight` with the weight peaking at
        // `offset * (length - 1)`: the window's oldest bar is index 0. Computed by hand.
        close_to(
            &alma_of(&[103.0, 104.0, 105.0], 3, 0.85, 6.0, false),
            104.685_673_600_238_26,
        );
        // On a rising ramp an offset above one half lands above the window's middle (3), an
        // offset below it under; a mirrored window swaps the two.
        let ramp = [1.0, 2.0, 3.0, 4.0, 5.0];
        let late = alma_of(&ramp, 5, 0.75, 3.0, false).number().unwrap();
        let early = alma_of(&ramp, 5, 0.25, 3.0, false).number().unwrap();
        assert!(late > 3.0 && early < 3.0, "{late}, {early}");
        assert!(
            (late + early - 6.0).abs() < 1e-9,
            "symmetric about the middle"
        );
        close_to(
            &alma_of(&ramp, 5, 0.75, 3.0, false),
            3.532_902_766_885_532_4,
        );
    }

    #[test]
    fn alma_floors_the_peak_only_when_asked() {
        // `offset * (length - 1)` is 2.25 here; flooring moves the peak to 2.
        let ramp = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let exact = alma_of(&ramp, 4, 0.75, 3.0, false).number().unwrap();
        let floored = alma_of(&ramp, 4, 0.75, 3.0, true).number().unwrap();
        assert!(floored < exact, "{floored} < {exact}");
    }

    #[test]
    fn rci_is_100_for_a_rise_minus_100_for_a_fall_and_in_between_otherwise() {
        close_to(&rank(&[7.0, 1.0, 2.0, 3.0, 4.0], 4), 100.0);
        close_to(&rank(&[7.0, 9.0, 7.0, 4.0, 1.0], 4), -100.0);
        // Ranks 1, 3, 2, 4 against 1…4: 1 - 6·2 / (4·15) = 0.8.
        close_to(&rank(&[7.0, 10.0, 30.0, 20.0, 40.0], 4), 80.0);
        // Only the last `length` values count.
        close_to(&rank(&[100.0, 0.5, 1.0, 2.0, 3.0, 4.0], 4), 100.0);
    }

    #[test]
    fn rci_gives_equal_values_the_mean_of_their_ranks() {
        // Ranks 1.5, 1.5, 3, 4 against 1…4: 4.5 / sqrt(5 · 4.5).
        close_to(
            &rank(&[7.0, 1.0, 1.0, 2.0, 3.0], 4),
            4.5 / 22.5_f64.sqrt() * 100.0,
        );
        assert_eq!(
            rank(&[7.0, 5.0, 5.0, 5.0], 3),
            RuntimeValue::Na,
            "undefined when all are equal"
        );
    }

    #[test]
    fn rci_waits_for_a_full_window() {
        assert_eq!(
            rank(&[1.0, 2.0, 3.0], 3),
            RuntimeValue::Na,
            "TradingView starts one bar after the window is full"
        );
        assert_eq!(
            rank(&[1.0, 2.0, 3.0, 4.0], 1),
            RuntimeValue::Na,
            "one value has no order"
        );
        let mut state = State::default();
        for value in [
            RuntimeValue::Float(1.0),
            RuntimeValue::Na,
            RuntimeValue::Float(3.0),
        ] {
            assert_eq!(rci(&value, 3, &mut state), RuntimeValue::Na);
        }
    }

    /// One period of two bars (O 100, H 110, L 90, C 100 after the second), then the anchor bar,
    /// whose open is 104.
    fn levels_after_a_period(kind: &str) -> [Option<f64>; 11] {
        let mut state = State::default();
        assert_eq!(
            pivot_point_levels(
                kind,
                false,
                false,
                &kline(100.0, 105.0, 95.0, 102.0),
                None,
                &mut state
            ),
            Some([None; 11]),
            "no period has ended yet"
        );
        pivot_point_levels(
            kind,
            false,
            false,
            &kline(102.0, 110.0, 90.0, 100.0),
            None,
            &mut state,
        );
        pivot_point_levels(
            kind,
            true,
            false,
            &kline(104.0, 106.0, 101.0, 105.0),
            None,
            &mut state,
        )
        .expect("a known type")
    }

    fn levels(kind: &str) -> Vec<(&'static str, f64)> {
        PIVOT_LEVELS
            .iter()
            .zip(levels_after_a_period(kind))
            .filter_map(|(name, value)| value.map(|value| (*name, value)))
            .collect()
    }

    fn assert_levels(kind: &str, expected: &[(&str, f64)]) {
        let actual = levels(kind);
        assert_eq!(actual.len(), expected.len(), "{kind}: {actual:?}");
        for ((name, value), (expected_name, expected_value)) in actual.iter().zip(expected) {
            assert_eq!(name, expected_name, "{kind}");
            assert!(
                (value - expected_value).abs() < 1e-9,
                "{kind} {name}: {value} vs {expected_value}"
            );
        }
    }

    #[test]
    fn traditional_levels_run_to_five_each_side() {
        assert_levels(
            "Traditional",
            &[
                ("P", 100.0),
                ("R1", 110.0),
                ("S1", 90.0),
                ("R2", 120.0),
                ("S2", 80.0),
                ("R3", 130.0),
                ("S3", 70.0),
                ("R4", 140.0),
                ("S4", 60.0),
                ("R5", 150.0),
                ("S5", 50.0),
            ],
        );
    }

    #[test]
    fn the_other_types_have_the_levels_their_formulas_give() {
        assert_levels(
            "Fibonacci",
            &[
                ("P", 100.0),
                ("R1", 107.64),
                ("S1", 92.36),
                ("R2", 112.36),
                ("S2", 87.64),
                ("R3", 120.0),
                ("S3", 80.0),
            ],
        );
        assert_levels(
            "Classic",
            &[
                ("P", 100.0),
                ("R1", 110.0),
                ("S1", 90.0),
                ("R2", 120.0),
                ("S2", 80.0),
                ("R3", 140.0),
                ("S3", 60.0),
                ("R4", 160.0),
                ("S4", 40.0),
            ],
        );
        // Open and close of the period are both 100: X = H + L + 2C = 400.
        assert_levels("DM", &[("P", 100.0), ("R1", 110.0), ("S1", 90.0)]);
        // Woodie weighs the open of the bar that sets the levels, here 104.
        assert_levels(
            "Woodie",
            &[
                ("P", 102.0),
                ("R1", 114.0),
                ("S1", 94.0),
                ("R2", 122.0),
                ("S2", 82.0),
                ("R3", 134.0),
                ("S3", 74.0),
                ("R4", 154.0),
                ("S4", 54.0),
            ],
        );
        let range = 20.0;
        assert_levels(
            "Camarilla",
            &[
                ("P", 100.0),
                ("R1", 100.0 + range * 1.1 / 12.0),
                ("S1", 100.0 - range * 1.1 / 12.0),
                ("R2", 100.0 + range * 1.1 / 6.0),
                ("S2", 100.0 - range * 1.1 / 6.0),
                ("R3", 100.0 + range * 1.1 / 4.0),
                ("S3", 100.0 - range * 1.1 / 4.0),
                ("R4", 100.0 + range * 1.1 / 2.0),
                ("S4", 100.0 - range * 1.1 / 2.0),
                ("R5", 110.0 / 90.0 * 100.0),
                ("S5", 100.0 - (110.0 / 90.0 * 100.0 - 100.0)),
            ],
        );
    }

    #[test]
    fn dm_pivots_lean_on_the_direction_of_the_period() {
        let mut up = State::default();
        pivot_point_levels(
            "DM",
            false,
            false,
            &kline(100.0, 110.0, 90.0, 108.0),
            None,
            &mut up,
        );
        let up = pivot_point_levels("DM", true, false, &kline(0.0, 0.0, 0.0, 0.0), None, &mut up)
            .unwrap();
        // Close above open: X = 2H + L + C = 418.
        assert_eq!(up[0], Some(418.0 / 4.0));
        let mut down = State::default();
        pivot_point_levels(
            "DM",
            false,
            false,
            &kline(108.0, 110.0, 90.0, 100.0),
            None,
            &mut down,
        );
        let down = pivot_point_levels(
            "DM",
            true,
            false,
            &kline(0.0, 0.0, 0.0, 0.0),
            None,
            &mut down,
        )
        .unwrap();
        // Close below open: X = H + 2L + C = 390.
        assert_eq!(down[0], Some(390.0 / 4.0));
    }

    /// An anchor on the very first call measures that bar's range with the chart's previous close
    /// (BINANCE:BTCUSDT 1h values from TradingView). On the chart's first bar there is no previous
    /// close, and only Woodie, which needs none, has levels.
    #[test]
    fn an_anchor_on_the_first_call_gives_levels() {
        let first = |kind, bar: &Kline, previous_close| {
            let mut state = State::default();
            pivot_point_levels(kind, true, false, bar, previous_close, &mut state).unwrap()
        };
        let rounded = |level: Option<f64>| level.map(|level| (level * 1e4).round() / 1e4);
        let late = kline(77835.2, 78183.91, 77600.0, 77663.15);
        let previous = Some(77835.19);
        assert_eq!(
            rounded(first("Traditional", &late, previous)[0]),
            Some(77873.0333)
        );
        assert_eq!(
            rounded(first("Classic", &late, previous)[1]),
            Some(78146.0667)
        );
        assert_eq!(rounded(first("DM", &late, previous)[0]), Some(77804.775));
        assert_eq!(
            rounded(first("Woodie", &late, previous)[0]),
            Some(77863.5775)
        );

        let zero = kline(77392.69, 77550.0, 76643.72, 77146.0);
        assert_eq!(rounded(first("Woodie", &zero, None)[0]), Some(77244.775));
        assert_eq!(rounded(first("Woodie", &zero, None)[8]), Some(75126.99));
        for kind in ["Traditional", "Fibonacci", "Classic", "DM", "Camarilla"] {
            assert_eq!(first(kind, &zero, None), [None; 11], "{kind}");
        }
    }

    #[test]
    fn levels_hold_between_anchors_and_developing_levels_follow_the_bars() {
        let mut state = State::default();
        let at = |state: &mut State, anchor, developing, bar: Kline| {
            pivot_point_levels("Traditional", anchor, developing, &bar, None, state).unwrap()[0]
        };
        assert_eq!(
            at(&mut state, true, false, kline(100.0, 110.0, 90.0, 100.0)),
            None
        );
        assert_eq!(
            at(&mut state, false, false, kline(100.0, 120.0, 80.0, 100.0)),
            None
        );
        // The anchor ends the period of those two bars: H 120, L 80, C 100.
        assert_eq!(
            at(&mut state, true, false, kline(100.0, 130.0, 70.0, 130.0)),
            Some(100.0)
        );
        // It holds while the new period runs …
        assert_eq!(
            at(&mut state, false, false, kline(130.0, 140.0, 125.0, 135.0)),
            Some(100.0)
        );
        // … but a developing pivot is the running period's own: bars (130,70,130) and (140,125,135).
        let developing = at(&mut state, false, true, kline(135.0, 136.0, 134.0, 135.0));
        assert_eq!(developing, Some((140.0 + 70.0 + 135.0) / 3.0));
    }

    #[test]
    fn an_unknown_type_has_no_levels() {
        let mut state = State::default();
        assert_eq!(
            pivot_point_levels(
                "Pythagorean",
                true,
                false,
                &kline(1.0, 2.0, 0.5, 1.5),
                None,
                &mut state
            ),
            None
        );
    }
}
