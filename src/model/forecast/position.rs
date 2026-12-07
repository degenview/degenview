//! The Long and Short position drawings: the risk, reward and size of a **hypothetical** trade.
//!
//! A position drawing is an analytical tool. It never places, changes or cancels an order, and
//! nothing here knows of the paper-trading engine: it turns an entry, a stop, a target and the
//! settings into numbers, and reads the bars the chart draws to say whether the price has since
//! reached the target or the stop.
//!
//! The formulas are the ones on TradingView's page "How to use long and short position drawing
//! tools". Everything is worked from the stored prices (never pixels), the direction of the trade is
//! carried by [`Side`] and not by sign tricks, and a configuration that makes no sense (a stop on
//! the wrong side of the entry, a zero distance) reports `None` for what it cannot say instead of a
//! number that would mislead. Pure: no egui types.

use degenview_market_core::Kline;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

/// Which way the trade is taken.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Long,
    Short,
}

impl Side {
    /// `+1` for a long, `-1` for a short: the direction a profit lies in.
    pub const fn sign(self) -> f64 {
        match self {
            Self::Long => 1.0,
            Self::Short => -1.0,
        }
    }
}

/// The three prices of a position, by name: nothing has to remember an order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub entry: f64,
    pub stop: f64,
    pub target: f64,
}

/// The settings a position is sized by. Account and risk are in the account's currency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizing {
    pub account: f64,
    /// The smallest amount of the instrument traded: a quantity is in lots of this.
    pub lot: f64,
    /// Risked per trade: a percentage of the account when `risk_is_percent`, else an amount.
    pub risk: f64,
    pub risk_is_percent: bool,
    pub leverage: f64,
    /// What one unit of price movement is worth per lot: `1` for an instrument priced in the
    /// currency it is traded in (no contract multiplier is known for any market here).
    pub point_value: f64,
    /// Decimal places the quantity is rounded to.
    pub qty_precision: u8,
}

/// What a position works out to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// How far the target is in the direction of profit, in price (negative when it is on the
    /// losing side of the entry).
    pub target_distance: f64,
    /// The same as a percentage of the entry price.
    pub target_percent: Option<f64>,
    /// How far the stop is in the direction of loss, in price (negative when it is on the
    /// winning side).
    pub stop_distance: f64,
    pub stop_percent: Option<f64>,
    /// Reward over risk: the target's distance over the stop's. `None` unless the stop is on the
    /// losing side of the entry (there is no risk to divide by otherwise).
    pub risk_reward: Option<f64>,
    /// The amount at risk.
    pub risk_size: f64,
    /// The quantity in lots, the smaller of what the risk and the leverage allow, rounded to the
    /// precision. `None` when the stop is not on the losing side or a setting is not usable.
    pub quantity: Option<f64>,
    /// The profit at the target and the loss at the stop (negative), in the account's currency.
    pub profit: Option<f64>,
    pub loss: Option<f64>,
    /// The account after the target and after the stop.
    pub balance_at_target: Option<f64>,
    pub balance_at_stop: Option<f64>,
}

/// `value` when it is a finite number.
fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

/// Rounds to `places` decimals (at most 8).
fn round_to(value: f64, places: u8) -> f64 {
    let scale = 10f64.powi(i32::from(places.min(8)));
    (value * scale).round() / scale
}

/// What a `side` position with these `levels` and `sizing` works out to.
///
/// - Reward over risk: `(target − entry) / (entry − stop)` for a long, the same with the entry
///   first for a short.
/// - Quantity: `min(risk quantity, leverage quantity)`, where the risk quantity is
///   `risk size / (stop distance × point value) / lot` and the leverage quantity
///   `account × leverage / (entry × point value) / lot`. (TradingView's page words the second as
///   "divided by entry price, times point value, divided by lot size"; with a point value of one
///   the two readings agree, and this one keeps the unit of a quantity.)
/// - Profit at the target `distance × quantity × point value × lot`, the loss at the stop the same
///   with its distance, and the balances add them to the account.
pub fn stats(side: Side, levels: Levels, sizing: &Sizing) -> Stats {
    let Levels {
        entry,
        stop,
        target,
    } = levels;
    let sign = side.sign();
    let target_distance = sign * (target - entry);
    let stop_distance = sign * (entry - stop);
    let percent = |distance: f64| {
        (entry != 0.0 && entry.is_finite())
            .then(|| distance / entry.abs() * 100.0)
            .and_then(finite)
    };
    let risk_size = if sizing.risk_is_percent {
        sizing.account * sizing.risk / 100.0
    } else {
        sizing.risk
    };
    let usable = |value: f64| value.is_finite() && value > 0.0;
    // The risk quantity needs somewhere for the stop to be hit.
    let by_risk = (stop_distance > 0.0 && usable(sizing.point_value) && usable(sizing.lot))
        .then(|| risk_size / (stop_distance * sizing.point_value) / sizing.lot)
        .and_then(finite)
        .filter(|quantity| *quantity >= 0.0);
    let by_leverage = (usable(entry.abs())
        && usable(sizing.leverage)
        && usable(sizing.point_value)
        && usable(sizing.lot))
    .then(|| sizing.account * sizing.leverage / (entry.abs() * sizing.point_value) / sizing.lot)
    .and_then(finite)
    .filter(|quantity| *quantity >= 0.0);
    let quantity = match (by_risk, by_leverage) {
        (Some(risk), Some(leverage)) => Some(risk.min(leverage)),
        _ => None,
    }
    .map(|quantity| round_to(quantity, sizing.qty_precision));
    let money = |distance: f64| {
        quantity.and_then(|quantity| finite(distance * quantity * sizing.point_value * sizing.lot))
    };
    let profit = money(target_distance);
    let loss = money(-stop_distance);
    Stats {
        target_distance,
        target_percent: percent(target_distance),
        stop_distance,
        stop_percent: percent(stop_distance),
        risk_reward: (stop_distance > 0.0)
            .then(|| target_distance / stop_distance)
            .and_then(finite),
        risk_size,
        quantity,
        profit,
        loss,
        balance_at_target: profit.map(|profit| sizing.account + profit),
        balance_at_stop: loss.map(|loss| sizing.account + loss),
    }
}

/// How a position stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Neither level has been reached by the last bar of the span.
    Open,
    Target,
    Stop,
}

/// Where a hypothetical position started and where it got to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Evaluation {
    /// The bar that first traded the entry (an index into the bars given).
    pub entry_bar: usize,
    /// The bar a level was reached on, or the last bar of the span while open.
    pub exit_bar: usize,
    /// The level reached, or that bar's close while open: what the profit or loss is measured to.
    pub exit_price: f64,
    pub outcome: Outcome,
}

/// Whether the price reached the target or stop after entering within `span`, the times the
/// drawing covers. A bar belongs to the span when it opened within it, which is where the chart
/// draws it: times are never rounded to a neighbouring bar. A position starts on the first such
/// bar whose traded range contains the entry; earlier target/stop touches do not belong to it.
///
/// The bars do not say in what order a bar made its high and low, so the cautious reading is
/// taken, the one that never states a win that may not have happened: a stop the entry bar reached
/// counts even if it may have traded before the entry, a target on that bar only when the bar shows
/// it traded after ([`traded_after_entry`]), and a bar that reaches both is the stop (**inferred**).
/// Only supplied bars are read, including during replay. `None` means there is
/// nothing to say: entry has not been reached, no bar opened within the span, or the span starts
/// before the first supplied bar, so the entry could be in history that is not loaded.
pub fn evaluate(
    side: Side,
    levels: Levels,
    bars: &[Kline],
    span: RangeInclusive<i64>,
) -> Option<Evaluation> {
    if *span.start() < bars.first()?.open_time {
        return None;
    }
    let Levels {
        entry,
        stop,
        target,
    } = levels;
    let first = bars.partition_point(|bar| bar.open_time < *span.start());
    let end = bars.partition_point(|bar| bar.open_time <= *span.end());
    let entry_bar = first
        + bars
            .get(first..end)?
            .iter()
            .position(|bar| bar.low <= entry && entry <= bar.high)?;
    let reached = bars[entry_bar..end]
        .iter()
        .zip(entry_bar..)
        .find_map(|(bar, index)| {
            let (stopped, targeted) = match side {
                Side::Long => (bar.low <= stop, bar.high >= target),
                Side::Short => (bar.high >= stop, bar.low <= target),
            };
            if stopped {
                Some((index, stop, Outcome::Stop))
            } else if targeted && (index > entry_bar || traded_after_entry(bar, entry, target)) {
                Some((index, target, Outcome::Target))
            } else {
                None
            }
        });
    let (exit_bar, exit_price, outcome) =
        reached.unwrap_or_else(|| (end - 1, bars[end - 1].close, Outcome::Open));
    Some(Evaluation {
        entry_bar,
        exit_bar,
        exit_price,
        outcome,
    })
}

/// Whether the bar that traded `entry` shows that `level`, which it also reached, traded after it.
/// A bar says where it opened and closed, not in what order it made its high and low. A level
/// across the entry from the open cannot be got to without trading the entry first; and the close
/// comes last, so a level it ends at or beyond was passed after the entry too.
fn traded_after_entry(bar: &Kline, entry: f64, level: f64) -> bool {
    (bar.open - entry) * (level - entry) <= 0.0 || (bar.close - level) * (level - entry) >= 0.0
}

/// How a position forecast turned out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastResult {
    /// The price reached the target.
    Success,
    /// The time to the target has passed and the price never did.
    Failure,
}

/// Whether a forecast from the price `source` to the price `target` came true over `span`, from
/// the time it starts to the time it runs out, reading the bars that opened after its start and no
/// later than its end.
///
/// It is a success the moment a bar reaches the target (its high for a target above the source, its
/// low for one below), a failure once a bar has opened at or past the end without one, and `None`
/// while either could still happen. `None` too when there is nothing to judge by: no bar opened
/// within the span, or the span starts before the first supplied bar. TradingView says only that
/// the forecast "will automatically be deemed a success or a failure"; the rule is **inferred**.
/// A target level with the source has no direction and no result.
pub fn forecast_result(
    source: f64,
    target: f64,
    bars: &[Kline],
    span: RangeInclusive<i64>,
) -> Option<ForecastResult> {
    if !(source.is_finite() && target.is_finite())
        || target == source
        || *span.start() < bars.first()?.open_time
    {
        return None;
    }
    let up = target > source;
    let first = bars.partition_point(|bar| bar.open_time <= *span.start());
    let end = bars.partition_point(|bar| bar.open_time <= *span.end());
    let run = bars.get(first..end).filter(|run| !run.is_empty())?;
    let reached = run.iter().any(|bar| {
        if up {
            bar.high >= target
        } else {
            bar.low <= target
        }
    });
    if reached {
        return Some(ForecastResult::Success);
    }
    (bars.last()?.open_time >= *span.end()).then_some(ForecastResult::Failure)
}

/// The profit or loss at `price` (negative for a loss), for the open position and the closed one.
pub fn profit_at(
    side: Side,
    entry: f64,
    price: f64,
    quantity: f64,
    sizing: &Sizing,
) -> Option<f64> {
    finite(side.sign() * (price - entry) * quantity * sizing.point_value * sizing.lot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizing() -> Sizing {
        Sizing {
            account: 1_000.0,
            lot: 1.0,
            risk: 25.0,
            risk_is_percent: true,
            leverage: 1.0,
            point_value: 1.0,
            qty_precision: 2,
        }
    }

    fn bar(low: f64, high: f64, close: f64) -> Kline {
        Kline {
            open_time: 0,
            close_time: 0,
            open: close,
            high,
            low,
            close,
            volume: 1.0,
        }
    }

    fn levels(entry: f64, stop: f64, target: f64) -> Levels {
        Levels {
            entry,
            stop,
            target,
        }
    }

    fn candle(open: f64, high: f64, low: f64, close: f64) -> Kline {
        Kline {
            open,
            ..bar(low, high, close)
        }
    }

    /// The outcome, exit bar and exit price of a position drawn from bar `from` to bar `to`, the bars a minute apart.
    fn outcome(
        side: Side,
        levels: Levels,
        bars: &[Kline],
        from: i64,
        to: i64,
    ) -> Option<(Outcome, usize, f64)> {
        evaluate(side, levels, &timed(bars), from * 60_000..=to * 60_000)
            .map(|found| (found.outcome, found.exit_bar, found.exit_price))
    }

    /// `bars` a minute apart, the first at time zero.
    fn timed(bars: &[Kline]) -> Vec<Kline> {
        (0..)
            .zip(bars)
            .map(|(index, bar)| Kline {
                open_time: index * 60_000,
                ..*bar
            })
            .collect()
    }

    /// The result of a forecast from bar `from` to bar `to`, the bars a minute apart.
    fn judged(
        source: f64,
        target: f64,
        bars: &[Kline],
        from: i64,
        to: i64,
    ) -> Option<ForecastResult> {
        forecast_result(source, target, &timed(bars), from * 60_000..=to * 60_000)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_long_with_a_two_to_one_reward_works_out_by_hand() {
        // Entry 100, stop 95 (risk 5), target 110 (reward 10). Account 1,000, risking 25 %: 250.
        // Risk quantity 250 / 5 = 50; leverage quantity 1,000 / 100 = 10: the smaller is 10.
        let stats = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing());
        assert!(close(stats.target_distance, 10.0));
        assert!(close(stats.stop_distance, 5.0));
        assert!(close(stats.target_percent.unwrap(), 10.0));
        assert!(close(stats.stop_percent.unwrap(), 5.0));
        assert!(close(stats.risk_reward.unwrap(), 2.0));
        assert!(close(stats.risk_size, 250.0));
        assert!(close(stats.quantity.unwrap(), 10.0));
        // 10 lots: +100 at the target, -50 at the stop.
        assert!(close(stats.profit.unwrap(), 100.0));
        assert!(close(stats.loss.unwrap(), -50.0));
        assert!(close(stats.balance_at_target.unwrap(), 1_100.0));
        assert!(close(stats.balance_at_stop.unwrap(), 950.0));
    }

    #[test]
    fn leverage_lifts_the_cap_on_the_quantity_and_the_risk_sets_it_when_smaller() {
        // The same trade at 10 x leverage: the leverage quantity is 100, so the risk quantity of 50
        // is the smaller.
        let mut sizing = sizing();
        sizing.leverage = 10.0;
        let stats = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing);
        assert!(close(stats.quantity.unwrap(), 50.0));
        assert!(close(stats.profit.unwrap(), 500.0));
        assert!(close(stats.loss.unwrap(), -250.0), "the whole risk, lost");
    }

    #[test]
    fn a_short_is_the_mirror_of_a_long() {
        // Entry 100, stop 105, target 90: the same distances the other way.
        let short = stats(Side::Short, levels(100.0, 105.0, 90.0), &sizing());
        let long = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing());
        assert!(close(short.target_distance, 10.0));
        assert!(close(short.stop_distance, 5.0));
        assert!(close(short.risk_reward.unwrap(), 2.0));
        assert_eq!(short.quantity, long.quantity);
        assert!(close(short.profit.unwrap(), long.profit.unwrap()));
        assert!(close(short.loss.unwrap(), long.loss.unwrap()));
        assert!(close(short.balance_at_target.unwrap(), 1_100.0));
    }

    #[test]
    fn a_short_loses_when_the_price_rises_and_a_long_when_it_falls() {
        let sizing = sizing();
        assert!(close(
            profit_at(Side::Long, 100.0, 103.0, 10.0, &sizing).unwrap(),
            30.0
        ));
        assert!(close(
            profit_at(Side::Long, 100.0, 97.0, 10.0, &sizing).unwrap(),
            -30.0
        ));
        assert!(close(
            profit_at(Side::Short, 100.0, 103.0, 10.0, &sizing).unwrap(),
            -30.0
        ));
        assert!(close(
            profit_at(Side::Short, 100.0, 97.0, 10.0, &sizing).unwrap(),
            30.0
        ));
    }

    #[test]
    fn a_risk_amount_is_used_as_it_is_and_the_point_value_and_lot_scale_the_money() {
        // Risk a flat 100 on a 5 stop: 20 contracts at one lot; with lots of 0.5 it is 40 lots,
        // and each lot is worth half a unit per price point (point value 2 doubles the move).
        let mut sizing = sizing();
        sizing.risk = 100.0;
        sizing.risk_is_percent = false;
        sizing.leverage = 100.0;
        let plain = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing);
        assert!(close(plain.risk_size, 100.0));
        assert!(close(plain.quantity.unwrap(), 20.0));
        assert!(close(plain.loss.unwrap(), -100.0));
        sizing.lot = 0.5;
        sizing.point_value = 2.0;
        let scaled = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing);
        // 100 / (5 x 2) / 0.5 = 20 lots; each lot is 0.5 x 2 = 1 per point: the loss is 5 x 20.
        assert!(close(scaled.quantity.unwrap(), 20.0));
        assert!(
            close(scaled.loss.unwrap(), -100.0),
            "the risk is still the risk"
        );
    }

    #[test]
    fn the_quantity_is_rounded_to_its_precision() {
        let mut sizing = sizing();
        sizing.risk = 10.0; // 100 at risk on a 3 stop: 33.33...
        sizing.leverage = 100.0;
        sizing.qty_precision = 2;
        let two = stats(Side::Long, levels(100.0, 97.0, 103.0), &sizing);
        assert_eq!(two.quantity, Some(33.33));
        sizing.qty_precision = 0;
        let none = stats(Side::Long, levels(100.0, 97.0, 103.0), &sizing);
        assert_eq!(none.quantity, Some(33.0));
    }

    #[test]
    fn a_stop_on_the_wrong_side_has_no_risk_to_size() {
        // A long with its stop above the entry: no reward over risk, no quantity, no money.
        let stats = stats(Side::Long, levels(100.0, 105.0, 110.0), &sizing());
        assert!(close(stats.stop_distance, -5.0));
        assert_eq!(stats.risk_reward, None);
        assert_eq!(stats.quantity, None);
        assert_eq!((stats.profit, stats.loss), (None, None));
        assert_eq!(stats.balance_at_target, None);
        // The distances are still honest.
        assert!(close(stats.target_distance, 10.0));
    }

    #[test]
    fn a_target_on_the_wrong_side_is_a_loss_not_an_error() {
        // A long whose target is below the entry: reward over risk is negative and the "profit"
        // at the target is a loss.
        let stats = stats(Side::Long, levels(100.0, 95.0, 90.0), &sizing());
        assert!(close(stats.target_distance, -10.0));
        assert!(close(stats.risk_reward.unwrap(), -2.0));
        assert!(stats.profit.unwrap() < 0.0);
    }

    #[test]
    fn nothing_is_nan_or_infinite_whatever_the_inputs() {
        let degenerate = [
            (100.0, 100.0, 100.0),
            (0.0, 0.0, 0.0),
            (100.0, f64::NAN, 110.0),
            (f64::INFINITY, 95.0, 110.0),
            (-100.0, -95.0, -110.0),
            (1e-300, 0.0, 1e300),
        ];
        for (entry, stop, target) in degenerate {
            for side in [Side::Long, Side::Short] {
                let s = stats(side, levels(entry, stop, target), &sizing());
                for value in [
                    s.target_percent,
                    s.stop_percent,
                    s.risk_reward,
                    s.quantity,
                    s.profit,
                    s.loss,
                    s.balance_at_target,
                    s.balance_at_stop,
                ]
                .into_iter()
                .flatten()
                {
                    assert!(value.is_finite(), "{side:?} {entry} {stop} {target}");
                }
            }
        }
    }

    #[test]
    fn a_zero_distance_stop_has_no_reward_over_risk() {
        let stats = stats(Side::Long, levels(100.0, 100.0, 110.0), &sizing());
        assert_eq!(stats.risk_reward, None);
        assert_eq!(stats.quantity, None);
    }

    #[test]
    fn unusable_settings_give_no_quantity() {
        for change in [
            |s: &mut Sizing| s.lot = 0.0,
            |s: &mut Sizing| s.leverage = 0.0,
            |s: &mut Sizing| s.point_value = -1.0,
            |s: &mut Sizing| s.account = f64::NAN,
        ] {
            let mut sizing = sizing();
            change(&mut sizing);
            let stats = stats(Side::Long, levels(100.0, 95.0, 110.0), &sizing);
            assert_eq!(stats.quantity, None);
        }
        // Zero risk is a valid setting: a quantity of nothing.
        let mut none = sizing();
        none.risk = 0.0;
        assert_eq!(
            stats(Side::Long, levels(100.0, 95.0, 110.0), &none).quantity,
            Some(0.0)
        );
    }

    #[test]
    fn exit_levels_before_entry_do_not_close_a_position() {
        for side in [Side::Long, Side::Short] {
            let mirror = |price: f64| 100.0 + side.sign() * (price - 100.0);
            let bars: Vec<_> = [115.0, 112.0, 100.0, 104.0, 111.0]
                .into_iter()
                .map(|price| bar(mirror(price) - 1.0, mirror(price) + 1.0, mirror(price)))
                .collect();
            let prices = levels(100.0, mirror(95.0), mirror(110.0));
            assert_eq!(outcome(side, prices, &bars[..2], 0, 9), None);
            assert_eq!(outcome(side, prices, &bars, 0, 1), None);
            assert_eq!(
                outcome(side, prices, &bars[..4], 0, 9),
                Some((Outcome::Open, 3, mirror(104.0)))
            );
            assert_eq!(
                outcome(side, prices, &bars, 0, 9),
                Some((Outcome::Target, 4, mirror(110.0)))
            );
        }
    }

    #[test]
    fn the_first_level_reached_after_the_entry_decides() {
        // A long from 100, stop 95, target 110, entered on bar 0.
        let bars = [
            bar(99.0, 101.0, 100.0), // the entry bar: it reaches neither level
            bar(98.0, 104.0, 103.0),
            bar(100.0, 111.0, 110.0), // reaches the target
            bar(90.0, 100.0, 92.0),   // and later the stop: too late
        ];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 0, 3),
            Some((Outcome::Target, 2, 110.0))
        );
        // The stop first when the bars say so.
        let falling = [
            bar(99.0, 101.0, 100.0),
            bar(94.0, 100.0, 95.0),
            bar(100.0, 112.0, 111.0),
        ];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &falling, 0, 2),
            Some((Outcome::Stop, 1, 95.0))
        );
    }

    #[test]
    fn a_level_across_the_entry_from_the_open_is_reached_on_the_entry_bar() {
        for side in [Side::Long, Side::Short] {
            let mirror = |price: f64| 100.0 + side.sign() * (price - 100.0);
            let prices = levels(100.0, mirror(95.0), mirror(110.0));
            let candle = |open, high, low, close| {
                let (high, low) = (mirror(high), mirror(low));
                candle(mirror(open), high.max(low), high.min(low), mirror(close))
            };
            // Came to the entry from the winning side and went on through the stop; the target
            // reached later is too late.
            let through_stop = [
                candle(104.0, 105.0, 94.0, 97.0),
                candle(97.0, 112.0, 96.0, 111.0),
            ];
            assert_eq!(
                outcome(side, prices, &through_stop, 0, 1),
                Some((Outcome::Stop, 0, mirror(95.0)))
            );
            // Came from the losing side and went on to the target.
            let through_target = [candle(97.0, 111.0, 96.0, 105.0)];
            assert_eq!(
                outcome(side, prices, &through_target, 0, 0),
                Some((Outcome::Target, 0, mirror(110.0)))
            );
        }
    }

    #[test]
    fn a_target_on_the_open_side_counts_on_the_entry_bar_only_if_the_close_is_past_it() {
        // Opened above the entry: the high may have come before the entry traded.
        let unknown = [candle(104.0, 111.0, 99.0, 103.0)];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &unknown, 0, 0),
            Some((Outcome::Open, 0, 103.0))
        );
        // Closing past the target, it traded there after the entry.
        let closed_past = [candle(104.0, 112.0, 99.0, 111.0)];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &closed_past, 0, 0),
            Some((Outcome::Target, 0, 110.0))
        );
    }

    #[test]
    fn a_stop_reached_on_the_entry_bar_counts_whatever_came_first() {
        for side in [Side::Long, Side::Short] {
            let mirror = |price: f64| 100.0 + side.sign() * (price - 100.0);
            // Opened on the losing side of the entry and closed back above the stop: the bar
            // cannot say whether the stop traded before the entry or after it.
            let (high, low) = (mirror(101.0), mirror(93.0));
            let bars = [candle(
                mirror(97.0),
                high.max(low),
                high.min(low),
                mirror(100.5),
            )];
            let prices = levels(100.0, mirror(95.0), mirror(110.0));
            assert_eq!(
                outcome(side, prices, &bars, 0, 0),
                Some((Outcome::Stop, 0, mirror(95.0)))
            );
        }
    }

    #[test]
    fn recorded_entry_bars_are_never_read_as_an_unearned_win() {
        // BTCUSDT 1h candles, December 2026, with the order their minute bars show.
        let read = |bar, prices| outcome(Side::Long, prices, &[bar], 0, 0).unwrap().0;
        // Entry at once, the stop nine minutes later.
        let stopped_after = candle(46_018.57, 46_147.92, 42_000.0, 45_500.0);
        assert_eq!(
            read(stopped_after, levels(46_096.0, 42_530.0, 46_348.0)),
            Outcome::Stop
        );
        // The stop half an hour before the entry: counted all the same.
        let stopped_before = candle(41_328.11, 42_665.97, 40_832.87, 42_256.06);
        assert_eq!(
            read(stopped_before, levels(42_131.0, 41_080.0, 45_198.0)),
            Outcome::Stop
        );
        // The target in the first minute, the entry in the last: no win.
        let target_before = candle(50_184.04, 50_288.87, 48_920.27, 49_005.2);
        assert_eq!(
            read(target_before, levels(48_988.0, 41_160.0, 50_257.0)),
            Outcome::Open
        );
    }

    #[test]
    fn a_bar_that_reaches_both_counts_as_the_stop() {
        let bars = [bar(99.0, 101.0, 100.0), bar(90.0, 115.0, 100.0)];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 0, 1),
            Some((Outcome::Stop, 1, 95.0))
        );
    }

    #[test]
    fn a_short_reaches_its_target_below_and_its_stop_above() {
        let bars = [
            bar(99.0, 101.0, 100.0),
            bar(96.0, 103.0, 97.0),
            bar(89.0, 98.0, 90.0),
        ];
        assert_eq!(
            outcome(Side::Short, levels(100.0, 105.0, 90.0), &bars, 0, 2),
            Some((Outcome::Target, 2, 90.0))
        );
        let rising = [bar(99.0, 101.0, 100.0), bar(99.0, 106.0, 105.0)];
        assert_eq!(
            outcome(Side::Short, levels(100.0, 105.0, 90.0), &rising, 0, 1),
            Some((Outcome::Stop, 1, 105.0))
        );
    }

    #[test]
    fn open_profit_reads_the_end_of_the_position_not_later_bars() {
        let bars = [
            bar(99.0, 101.0, 100.0),
            bar(100.0, 106.0, 104.0),
            bar(98.0, 101.0, 99.0),
        ];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 0, 1),
            Some((Outcome::Open, 1, 104.0))
        );
    }

    #[test]
    fn a_position_nothing_has_reached_is_open_at_the_last_close() {
        let bars = [
            bar(99.0, 101.0, 100.0),
            bar(98.0, 104.0, 103.0),
            bar(100.0, 106.0, 104.5),
        ];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 0, 2),
            Some((Outcome::Open, 2, 104.5))
        );
        // The right edge of the drawing past the last bar looks no further than the bars go.
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 0, 99),
            Some((Outcome::Open, 2, 104.5))
        );
        // A position drawn in the future has not entered.
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &bars, 50, 60),
            None
        );
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &[], 0, 5),
            None
        );
    }

    #[test]
    fn a_bar_belongs_to_the_position_when_it_opened_within_its_span() {
        let bars: Vec<_> = [100.0, 104.0, 103.0, 106.0]
            .into_iter()
            .enumerate()
            .map(|(index, close)| Kline {
                open_time: (index as i64 + 1) * 60_000,
                ..bar(99.0, 107.0, close)
            })
            .collect();
        let read = |span| evaluate(Side::Long, levels(100.0, 95.0, 110.0), &bars, span);
        // Edges between two bars take neither of the bars outside them.
        assert_eq!(
            read(96_000..=216_000),
            Some(Evaluation {
                entry_bar: 1,
                exit_bar: 2,
                exit_price: 103.0,
                outcome: Outcome::Open,
            })
        );
        // No bar opened between the edges.
        assert_eq!(read(96_000..=108_000), None);
        // Starting before the first bar, the entry may be in history that is not loaded.
        assert_eq!(read(0..=180_000), None);
        assert_eq!(read(-600_000..=-300_000), None);
    }

    #[test]
    fn only_the_bars_given_are_read() {
        // Hands the function the bars a replay has shown: the target the full data reaches on
        // bar 3 is not found in the first three.
        let all = [
            bar(99.0, 101.0, 100.0),
            bar(98.0, 104.0, 103.0),
            bar(100.0, 106.0, 104.5),
            bar(104.0, 120.0, 118.0),
        ];
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &all[..3], 0, 10),
            Some((Outcome::Open, 2, 104.5))
        );
        assert_eq!(
            outcome(Side::Long, levels(100.0, 95.0, 110.0), &all, 0, 10),
            Some((Outcome::Target, 3, 110.0))
        );
    }

    #[test]
    fn nothing_that_trades_or_alerts_reads_the_drawings() {
        // A position is a drawing, never an order: the engines that place orders, fill them and
        // watch prices read no drawing, so a drawing (and its stop and target) cannot reach them.
        let sources = [
            ("paper_engine", include_str!("../paper/engine.rs")),
            ("paper", include_str!("../paper/mod.rs")),
            ("alert_engine", include_str!("../alert/engine.rs")),
            ("alert", include_str!("../alert/mod.rs")),
            ("paper_host", include_str!("../../host/paper/mod.rs")),
            ("alert_host", include_str!("../../host/alert/mod.rs")),
            ("alert_runtime", include_str!("../../host/alert/runtime.rs")),
        ];
        for (name, source) in sources {
            for word in [
                "Geometry",
                "DrawingCommand",
                "Drawing::",
                "model::forecast::position",
            ] {
                assert!(!source.contains(word), "{name} mentions {word}");
            }
        }
    }

    #[test]
    fn a_forecast_succeeds_when_a_bar_reaches_the_target_and_fails_when_time_runs_out() {
        let bars = [
            bar(99.0, 101.0, 100.0),
            bar(98.0, 103.0, 102.0),
            bar(100.0, 108.0, 107.0),
            bar(104.0, 112.0, 110.0),
        ];
        // From 100 to 106 by bar 3: bar 2 reaches 108 first.
        assert_eq!(
            judged(100.0, 106.0, &bars, 0, 3),
            Some(ForecastResult::Success)
        );
        // To 115: no bar gets there, and bar 3 is the target bar: a failure.
        assert_eq!(
            judged(100.0, 115.0, &bars, 0, 3),
            Some(ForecastResult::Failure)
        );
        // To 115 with the target bar still to come: neither yet.
        assert_eq!(judged(100.0, 115.0, &bars, 0, 9), None);
        // A target below the source is reached by a low.
        assert_eq!(
            judged(100.0, 98.5, &bars, 0, 3),
            Some(ForecastResult::Success)
        );
        assert_eq!(
            judged(100.0, 90.0, &bars, 0, 3),
            Some(ForecastResult::Failure)
        );
    }

    #[test]
    fn a_forecast_with_nothing_to_judge_has_no_result() {
        let bars = [bar(99.0, 101.0, 100.0), bar(98.0, 103.0, 102.0)];
        assert_eq!(judged(100.0, 100.0, &bars, 0, 1), None, "no direction");
        assert_eq!(judged(100.0, 110.0, &[], 0, 1), None);
        assert_eq!(judged(f64::NAN, 110.0, &bars, 0, 1), None);
        // No time between the two: nothing to judge by.
        assert_eq!(judged(100.0, 110.0, &bars, 1, 1), None);
        // Wholly in the future.
        assert_eq!(judged(100.0, 110.0, &bars, 5, 9), None);
    }

    #[test]
    fn a_forecast_is_judged_only_within_its_span() {
        let bars = timed(&[
            bar(99.0, 120.0, 100.0),
            bar(98.0, 103.0, 102.0),
            bar(100.0, 104.0, 103.0),
        ]);
        let judged = |span| forecast_result(100.0, 110.0, &bars, span);
        // Starting before the first bar, the target may have been reached in unloaded history.
        assert_eq!(judged(-60_000..=60_000), None);
        assert_eq!(judged(-600_000..=-300_000), None);
        // No bar opened between the edges.
        assert_eq!(judged(66_000..=108_000), None);
        // Run out only once a bar has opened at or past the end.
        assert_eq!(forecast_result(100.0, 110.0, &bars[..2], 0..=108_000), None);
        assert_eq!(judged(0..=108_000), Some(ForecastResult::Failure));
    }

    #[test]
    fn a_forecast_reads_only_the_bars_it_is_given() {
        let all = [
            bar(99.0, 101.0, 100.0),
            bar(98.0, 103.0, 102.0),
            bar(100.0, 120.0, 118.0),
        ];
        // A replay that has shown two bars cannot know the third reaches 110.
        assert_eq!(judged(100.0, 110.0, &all[..2], 0, 2), None);
        assert_eq!(
            judged(100.0, 110.0, &all, 0, 2),
            Some(ForecastResult::Success)
        );
    }
}
