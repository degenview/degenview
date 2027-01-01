//! Leverage liquidation check for a finished backtest. The run itself knows only the script's own
//! margin settings and margin calls, as the chart's does; this asks whether an account at the
//! exchange's leverage holding the same net position would have been wiped out by an adverse move,
//! judged on bar extremes (last price, not mark price; funding is not modelled).

use super::metrics::open_spans;
use degenview_market_core::Kline;
use degenview_pine::strategy::StrategyReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Liquidations {
    /// Positions that were liquidated; a position counts once however long it stays below the level.
    pub count: usize,
    /// Open time of the bar of the first liquidation.
    pub first_time: Option<i64>,
}

/// Quantity and cost of the slices of one side that start or end at a bar.
#[derive(Clone, Copy, Default)]
struct Change {
    slices: i64,
    quantity: f64,
    cost: f64,
}

/// One side (long or short) of the book: what is open, and whether this episode was counted.
#[derive(Clone, Copy, Default)]
struct Side {
    open: Change,
    counted: bool,
}

/// Walks the bars and checks the long and the short side independently, each on every bar it is
/// open. A trade counts from its entry bar through its exit bar, inclusive: the position is held
/// until the exit fills. On its entry bar a trade is checked only when it filled at the bar's open:
/// one filled later (at the close, with `process_orders_on_close`, or partway through the bar, a
/// limit or stop entry) did not exist for the part of the bar before its fill, and the bar's
/// extreme may lie there, so it is checked from the next bar. A fill within the run's slippage
/// (`slippage` ticks of `mintick`, the step the broker slipped it by, and half a tick, as it fills
/// on whole ones) of the open filled at the
/// open, a market entry or a stop on a gap; with `process_orders_on_close` every entry filled at a
/// close, even one where the bar closed at its open. (A trade that also exits on its entry
/// bar is checked there, held only to the worst price it saw, as below.) On its exit bar a closed
/// trade is held only as far as the price went before the exit filled: the worst price the broker
/// recorded for it while it was open (along the bar's assumed path, or the magnifier's candles),
/// never beyond the bar's extreme. So a stop that fills before the liquidation level closes the
/// trade first, as it would on the exchange, while a trade still open sees the whole bar. On a
/// reversal bar both the exiting and the entering side are checked. (The exposure figures leave the
/// exit bar out.) A side's margin is `quantity * average entry / leverage`; it is liquidated when
/// the loss at the bar's adverse extreme (low for a long, high for a short) reaches the margin less
/// the maintenance margin `maintenance_margin_rate * quantity * extreme`. A side's episode starts
/// when it goes from nothing open to something open and ends when it returns to nothing (an exit
/// followed by an entry on the next bar are two episodes); each episode is at most one
/// liquidation. `point_value` is what one point is worth on one contract, which the broker's amounts
/// of money count and a price does not. Linear in bars plus trades.
pub fn liquidations(
    report: &StrategyReport,
    bars: &[Kline],
    leverage: f64,
    maintenance_margin_rate: f64,
    mintick: f64,
    point_value: f64,
) -> Liquidations {
    let mut result = Liquidations::default();
    if leverage <= 0.0 || point_value <= 0.0 {
        return result;
    }
    let count = bars.len();
    // By side (0 long, 1 short): the slices starting at a bar and those ending before it.
    let mut starts = vec![[Change::default(); 2]; count + 1];
    let mut ends = vec![[Change::default(); 2]; count + 1];
    for span in open_spans(report, count, true) {
        if span.from >= span.to {
            continue;
        }
        let side = usize::from(!span.is_long);
        let cost = span.quantity * span.entry_price;
        for (table, at) in [(&mut starts, span.from), (&mut ends, span.to)] {
            let change = &mut table[at][side];
            change.slices += 1;
            change.quantity += span.quantity;
            change.cost += cost;
        }
    }
    // By side: the slices that start at a bar after its open and stay past it, left out of that
    // bar's check (see above).
    let mut late = vec![[Change::default(); 2]; count];
    let entered_late = report
        .trades
        .iter()
        .filter(|trade| trade.exit_bar > trade.entry_bar)
        .map(|trade| {
            (
                trade.is_long,
                trade.entry_bar,
                trade.quantity,
                trade.entry_price,
            )
        })
        .chain(report.open_trades.iter().map(|trade| {
            (
                trade.is_long,
                trade.entry_bar,
                trade.quantity,
                trade.entry_price,
            )
        }));
    let settings = &report.settings;
    let slippage = (settings.slippage as f64 + 0.5) * mintick.max(0.0);
    let at_open = |open: f64, price: f64| {
        // Room for the float steps a price goes through on its way to the fill.
        let rounding = 1e-9 * open.abs().max(1.0);
        !settings.process_orders_on_close && (price - open).abs() <= slippage + rounding
    };
    for (is_long, entry_bar, quantity, entry_price) in entered_late {
        let quantity = quantity.abs();
        if entry_bar >= count || at_open(bars[entry_bar].open, entry_price) {
            continue;
        }
        let change = &mut late[entry_bar][usize::from(!is_long)];
        change.slices += 1;
        change.quantity += quantity;
        change.cost += quantity * entry_price;
    }
    // By side: the closed trades leaving at a bar, as their quantity, entry price and the worst price
    // each was held to (see above).
    let mut exits: Vec<[Vec<(f64, f64, f64)>; 2]> = vec![Default::default(); count];
    for trade in &report.trades {
        let quantity = trade.quantity.abs();
        if trade.exit_bar >= count || quantity <= 0.0 || trade.entry_bar >= count {
            continue;
        }
        let reach = trade.max_drawdown.max(0.0) / (quantity * point_value);
        let worst = if trade.is_long {
            trade.entry_price - reach
        } else {
            trade.entry_price + reach
        };
        if worst.is_finite() {
            exits[trade.exit_bar][usize::from(!trade.is_long)].push((
                quantity,
                trade.entry_price,
                worst,
            ));
        }
    }
    let mut sides = [Side::default(); 2];
    for (index, bar) in bars.iter().enumerate() {
        for (side, state) in sides.iter_mut().enumerate() {
            // Ends first: a side that empties here starts its next episode afresh.
            let end = ends[index][side];
            state.open.slices -= end.slices;
            state.open.quantity -= end.quantity;
            state.open.cost -= end.cost;
            if state.open.slices == 0 {
                state.open = Change::default(); // No rounding residue once a side is empty.
                state.counted = false;
            }
            let start = starts[index][side];
            state.open.slices += start.slices;
            state.open.quantity += start.quantity;
            state.open.cost += start.cost;
            // What this bar checks: the side less the slices that filled after its open.
            let after_open = late[index][side];
            let open = Change {
                slices: state.open.slices - after_open.slices,
                quantity: state.open.quantity - after_open.quantity,
                cost: state.open.cost - after_open.cost,
            };
            if open.slices == 0 || state.counted || open.quantity <= 0.0 {
                continue;
            }
            let is_long = side == 0;
            let extreme = if is_long { bar.low } else { bar.high };
            // What the side is worth at its worst: the trades leaving here at the price each was
            // held to, the rest at the bar's extreme.
            let mut leaving = 0.0;
            let mut leaving_cost = 0.0;
            let mut leaving_value = 0.0;
            for &(quantity, entry, worst) in &exits[index][side] {
                let held_to = if is_long {
                    worst.max(extreme)
                } else {
                    worst.min(extreme)
                };
                leaving += quantity;
                leaving_cost += quantity * entry;
                leaving_value += quantity * held_to;
            }
            // Every closed trade leaving here is one of the side's slices, so whether anything stays
            // is a count; the quantities would leave a rounding residue that reads as a position.
            let staying =
                if i64::try_from(exits[index][side].len()).is_ok_and(|gone| gone < open.slices) {
                    (open.quantity - leaving).max(0.0)
                } else {
                    0.0
                };
            let lost = |quantity: f64, cost: f64, value: f64| {
                let loss = if is_long { cost - value } else { value - cost };
                quantity > 0.0 && loss >= cost / leverage - maintenance_margin_rate * value
            };
            // The whole side until the leaving trades filled, then what stays after they left
            // (with its own margin) down to the bar's extreme.
            let whole = lost(open.quantity, open.cost, staying * extreme + leaving_value);
            let rest = leaving > 0.0
                && lost(
                    staying,
                    (open.cost - leaving_cost).max(0.0),
                    staying * extreme,
                );
            if whole || rest {
                state.counted = true;
                result.count += 1;
                result.first_time.get_or_insert(bar.open_time);
            }
        }
    }
    result
}
