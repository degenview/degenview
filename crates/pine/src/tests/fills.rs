//! Where orders fill, what a reversal trades and how a fee per order is shared, as TradingView
//! did each with the same scripts on `NASDAQ:AAPL` daily bars (20 December 2026).

use crate::Limits;
use crate::compiler::{self, NoLibraries, program::SymbolInfo};
use crate::runtime::session::Session;
use degenview_market_core::Kline;
use std::collections::HashMap;

/// Bars of a market with a 0.01 tick.
fn run(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    let source = format!(
        "//@version=6\nstrategy(\"S\", initial_capital=1000000, pyramiding=5{declaration})\n{body}\n"
    );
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
