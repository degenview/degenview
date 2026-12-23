//! Where orders fill, what a reversal trades, how a fee per order is shared and when
//! `pyramiding` is checked, as TradingView did each with the same scripts on `NASDAQ:AAPL` daily bars (20 December 2026).

use crate::Limits;
use crate::compiler::{self, NoLibraries, program::SymbolInfo};
use crate::runtime::session::Session;
use degenview_market_core::Kline;
use std::collections::HashMap;

/// Bars of a market with a 0.01 tick, with room for five entries on a side.
fn run(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    run_with(&format!("pyramiding=5{declaration}"), body, bars)
}

/// [`run`] with `pyramiding` left to the declaration.
fn run_with(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    let source =
        format!("//@version=6\nstrategy(\"S\", initial_capital=1000000, {declaration})\n{body}\n");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        min_contract: Some(1.0),
        min_tick: Some(0.01),
        ..SymbolInfo::default()
    };
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        symbol,
        None,
        None,
    );
    let bars: Vec<Kline> = bars
        .iter()
        .enumerate()
        .map(|(index, [open, high, low, close])| Kline {
            open_time: index as i64 * 60_000,
            close_time: (index as i64 + 1) * 60_000 - 1,
            open: *open,
            high: *high,
            low: *low,
            close: *close,
            volume: 1.0,
        })
        .collect();
    if let Err(error) = session.evaluate(&bars) {
        panic!("{error:?}");
    }
    session
}

fn position(session: &Session) -> f64 {
    session.working.broker.position_size()
}

/// The price the one order of `entry` filled at, on a bar that opens between two ticks.
fn entry_price(declaration: &str, entry: &str) -> f64 {
    let session = run(
        declaration,
        &format!("if bar_index == 0\n    strategy.entry(\"P\", {entry})"),
        &[[100.0, 100.0, 100.0, 100.0], [100.005, 103.0, 97.0, 100.0]],
    );
    session.working.broker.open_trades[0].entry_price
}

#[test]
fn orders_fill_on_ticks() {
    for (entry, price) in [
        // The market's own prices go to the nearest tick, a half up.
        ("strategy.long", 100.01),
        // A level goes to the tick the price has to reach.
        ("strategy.long, limit=99.007", 99.0),
        ("strategy.short, limit=101.003", 101.01),
        ("strategy.long, stop=101.003", 101.01),
        ("strategy.short, stop=99.007", 99.0),
    ] {
        assert_eq!(entry_price("", entry), price, "{entry}");
    }
}

#[test]
fn slippage_is_added_to_a_price_already_on_a_tick() {
    for (entry, price) in [
        ("strategy.long", 100.04),
        ("strategy.long, stop=101.003", 101.04),
        ("strategy.long, limit=99.007", 99.0),
    ] {
        let filled = entry_price(", slippage=3", entry);
        assert!((filled - price).abs() < 1e-9, "{entry}: {filled}");
    }
}

/// Four held, closing at 300 on every bar.
const FLAT: [[f64; 4]; 5] = [[300.0; 4]; 5];
const LONG: &str = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=4)";

#[test]
fn an_entry_keeps_the_reversal_it_was_placed_with() {
    // A stop the market has passed, then a market order each way: the stop fills after them, when
    // the position is already short, and still trades the four it was placed to reverse.
    let session = run(
        "",
        &format!(
            "{LONG}\nif bar_index == 1\n    \
             strategy.entry(\"d\", strategy.short, qty=2, stop=close * 1.02)\n    \
             strategy.entry(\"a\", strategy.long, qty=3)\n    \
             strategy.entry(\"c\", strategy.short, qty=1)"
        ),
        &FLAT,
    );
    assert_eq!(position(&session), -7.0);
}

#[test]
fn a_resting_entry_keeps_the_reversal_after_the_position_is_gone() {
    let session = run(
        "",
        &format!(
            "{LONG}\nif bar_index == 1\n    \
             strategy.entry(\"S\", strategy.short, qty=2, limit=301)\n\
             if bar_index == 2\n    strategy.close(\"L\")"
        ),
        &[
            [300.0; 4],
            [300.0; 4],
            [300.0; 4],
            [300.0; 4],
            [300.0, 302.0, 299.0, 300.0],
        ],
    );
    assert_eq!(position(&session), -6.0);
}

#[test]
fn only_the_entry_own_quantity_has_to_be_affordable() {
    // 4,000 at 300 is more than the account, so only the reversal of the 1,000 held is traded,
    // although by then the order before it has already closed them.
    let session = run(
        "",
        "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=1000)\n\
         if bar_index == 1\n    \
         strategy.entry(\"d\", strategy.short, qty=4000, stop=close * 1.02)\n    \
         strategy.entry(\"c\", strategy.short, qty=100)",
        &FLAT,
    );
    assert_eq!(position(&session), -1100.0);
}

#[test]
fn a_pending_order_the_account_cannot_afford_is_not_reversed() {
    let session = run(
        "",
        "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=3000)\n\
         if bar_index == 1\n    strategy.order(\"o\", strategy.long, qty=3000)\n    \
         strategy.entry(\"c\", strategy.short, qty=100)",
        &FLAT,
    );
    assert_eq!(position(&session), -100.0);
}

const FEE: &str = ", commission_type=strategy.commission.cash_per_order, commission_value=25";

/// The commission of every closed trade.
fn commissions(body: &str) -> Vec<f64> {
    run(FEE, body, &FLAT)
        .working
        .broker
        .closed_trades
        .iter()
        .map(|trade| trade.commission)
        .collect()
}

#[test]
fn one_fee_is_shared_by_all_an_order_trades() {
    // Nine bought, then a reversal that sells the nine and eight more: its 25 is split 9 to 8.
    let reversed = commissions(
        "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=9)\n\
         if bar_index == 1\n    strategy.entry(\"S\", strategy.short, qty=8)\n\
         if bar_index == 2\n    strategy.close(\"S\")",
    );
    assert_eq!(reversed.len(), 2);
    assert!((reversed[0] - (25.0 + 25.0 * 9.0 / 17.0)).abs() < 1e-9);
    assert!((reversed[1] - (25.0 * 8.0 / 17.0 + 25.0)).abs() < 1e-9);

    // One order closing two trades: each takes its share of the one fee.
    let both = commissions(
        "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=4)\n    \
         strategy.entry(\"b\", strategy.long, qty=5)\n\
         if bar_index == 2\n    strategy.close_all()",
    );
    assert_eq!(both.len(), 2);
    assert!((both[0] - (25.0 + 25.0 * 4.0 / 9.0)).abs() < 1e-9);
    assert!((both[1] - (25.0 + 25.0 * 5.0 / 9.0)).abs() < 1e-9);
}

/// The position after `body` on flat bars, with one entry allowed on a side.
fn capped(body: &str) -> f64 {
    position(&run_with("pyramiding=1", body, &FLAT))
}

/// A short limit below the market: it fills at the next open.
const SELL: &str = "strategy.entry(\"P\", strategy.short, qty=2, limit=close - 1)";
const SHORT: &str = "if bar_index == 0\n    strategy.entry(\"s\", strategy.short, qty=4)";

#[test]
fn a_price_entry_is_held_to_pyramiding_when_it_is_placed() {
    // Already at the limit: never placed, so it cannot fill later, when there would be room.
    let full = capped(&format!(
        "{SHORT}\nif bar_index == 1\n    {SELL}\nif bar_index == 2\n    strategy.close(\"s\")"
    ));
    assert_eq!(full, 0.0);

    // Placed flat: it fills however many are open by then.
    let flat = capped(&format!(
        "if bar_index == 0\n    {SELL}\n    strategy.entry(\"m\", strategy.short, qty=4)"
    ));
    assert_eq!(flat, -6.0);
}

#[test]
fn pending_market_orders_count_against_a_price_entry() {
    let taken = capped(&format!(
        "if bar_index == 0\n    strategy.entry(\"m\", strategy.short, qty=4)\n    {SELL}"
    ));
    assert_eq!(taken, -4.0);

    // The close asked for first makes the room.
    let freed = capped(&format!(
        "{SHORT}\nif bar_index == 1\n    strategy.close(\"s\")\n    {SELL}"
    ));
    assert_eq!(freed, -2.0);
}

#[test]
fn a_refused_entry_still_takes_the_order_it_was_to_replace() {
    // `P` rests below the market; asking for it again while full leaves neither.
    let position = position(&run_with(
        "pyramiding=1",
        "if bar_index == 0\n    \
         strategy.entry(\"P\", strategy.short, qty=2, stop=299)\n    \
         strategy.entry(\"s\", strategy.short, qty=4)\n\
         if bar_index == 2\n    strategy.entry(\"P\", strategy.short, qty=2, stop=150)",
        &[
            [300.0; 4],
            [300.0; 4],
            [300.0; 4],
            [300.0; 4],
            [300.0, 301.0, 290.0, 300.0],
        ],
    ));
    assert_eq!(position, -4.0);
}

/// `pyramiding` counts the entries with contracts left for their own `close`, not the open trades:
/// closing `b` takes the trade of `a`, the older one, and leaves `a` its contracts.
#[test]
fn pyramiding_counts_entries_with_contracts_left_not_open_trades() {
    let held = |first: u32, second: u32, close: &str| {
        position(&run_with(
            "pyramiding=2",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty={first})\n    \
                 strategy.entry(\"b\", strategy.long, qty={second})\n\
                 if bar_index == 1\n    {close}\n\
                 if bar_index == 2\n    strategy.entry(\"c\", strategy.long, qty=1)"
            ),
            &FLAT,
        ))
    };
    // One trade is left, but both entries still have contracts: no room for `c`.
    assert_eq!(held(2, 4, r#"strategy.close("b", qty=2)"#), 4.0);
    // Two trades are left, one entry: `c` is let in.
    assert_eq!(held(4, 2, r#"strategy.close("b")"#), 5.0);
}
