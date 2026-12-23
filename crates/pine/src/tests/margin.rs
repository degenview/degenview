//! Order sizes, affordability and margin calls, with the figures TradingView gave on
//! `NASDAQ:AAPL` daily bars for the same scripts (19 December 2026).

use crate::Limits;
use crate::compiler::{self, NoLibraries, program::SymbolInfo};
use crate::runtime::session::Session;
use crate::runtime::value::RuntimeValue;
use degenview_market_core::Kline;
use std::collections::HashMap;

/// The signal bar, which closes at 333.02, and the 26 that followed it.
const AAPL: [[f64; 4]; 27] = [
    [333.02, 333.02, 333.02, 333.02],
    [330.0, 332.4816, 325.81, 330.32],
    [333.26, 334.54, 330.61, 333.69],
    [332.815, 336.21, 331.65, 332.89],
    [332.28, 334.38, 330.62, 333.63],
    [336.96, 338.67, 332.78, 336.67],
    [336.815, 341.57, 335.9, 340.42],
    [331.695, 338.61, 330.7, 336.64],
    [338.215, 342.63, 337.6, 340.97],
    [344.665, 348.1499, 340.74, 341.27],
    [344.605, 347.09, 341.72, 342.96],
    [346.95, 347.85, 341.6, 342.0],
    [346.085, 347.82, 340.46, 343.46],
    [340.775, 346.0, 340.115, 342.94],
    [339.86, 343.06, 338.7, 339.5],
    [339.36, 345.25, 338.83, 343.99],
    [344.94, 348.36, 342.28, 348.22],
    [349.115, 351.73, 345.75, 347.725],
    [343.92, 347.09, 341.03, 343.91],
    [343.165, 347.78, 342.39, 347.1],
    [346.92, 347.18, 343.52, 343.83],
    [348.0, 351.43, 347.3, 348.91],
    [346.715, 349.19, 334.35, 344.63],
    [342.67, 343.8, 335.82, 338.32],
    [325.58, 334.5, 325.33, 331.9],
    [341.565, 354.5, 340.99, 349.51],
    [353.89, 355.38, 342.06, 344.17],
];

/// Signal and fill of an entry that gaps down (the fill is cheaper than the close it was sized
/// at), and of one that gaps up.
const GAP_DOWN: [[f64; 4]; 2] = [AAPL[0], AAPL[1]];
const GAP_UP: [[f64; 4]; 2] = [
    [335.92, 335.92, 335.92, 335.92],
    [336.04, 341.67, 334.53, 341.07],
];

/// Runs `strategy("S", <declaration>)` with `body` over `bars` of a market that trades in steps of
/// `step`, a point of which is worth `point_value`.
fn run_on(
    declaration: &str,
    body: &str,
    bars: &[[f64; 4]],
    step: Option<f64>,
    point_value: f64,
) -> Session {
    let source = format!(
        "//@version=6\nstrategy(\"S\", initial_capital=1000000{declaration})\n{body}\n\
         size = strategy.position_size\n\
         held = strategy.opentrades.capital_held\n\
         liquidation = strategy.margin_liquidation_price\n\
         step = syminfo.mincontract\n"
    );
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        min_contract: step,
        min_tick: Some(0.01),
        point_value,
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

/// [`run_on`] with whole shares.
fn run(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    run_on(declaration, body, bars, Some(1.0), 1.0)
}

fn number(session: &Session, name: &str) -> f64 {
    match session.working.variables.get(name) {
        Some(RuntimeValue::Float(number)) => *number,
        other => panic!("{name} is {other:?}"),
    }
}

/// `(exit bar, quantity, exit price, exit id)` of every closed trade.
fn closed(session: &Session) -> Vec<(usize, f64, f64, String)> {
    session
        .working
        .broker
        .closed_trades
        .iter()
        .map(|trade| {
            (
                trade.exit_bar,
                trade.quantity,
                trade.exit_price,
                trade.exit_id.clone(),
            )
        })
        .collect()
}

fn assert_calls(session: &Session, expected: &[(usize, f64, f64)]) {
    let calls = closed(session);
    assert_eq!(calls.len(), expected.len(), "{calls:?}");
    for ((bar, quantity, price, id), want) in calls.iter().zip(expected) {
        assert_eq!((*bar, *quantity), (want.0, want.1), "{calls:?}");
        // TradingView's figures were read to the cent.
        assert!((price - want.2).abs() < 0.006, "{calls:?}");
        assert_eq!(id, "Close position order");
        assert!(
            session
                .working
                .broker
                .closed_trades
                .iter()
                .all(|trade| trade.exit_comment == "Margin call")
        );
    }
}

const ONCE_LONG: &str = "if bar_index == 0\n    strategy.entry(\"P\", strategy.long)";
const ONCE_SHORT: &str = "if bar_index == 0\n    strategy.entry(\"P\", strategy.short)";
const ALL_IN: &str = ", default_qty_type=strategy.percent_of_equity, default_qty_value=100";

#[test]
fn a_short_is_called_at_each_new_high() {
    let session = run(ALL_IN, ONCE_SHORT, &AAPL);
    assert_calls(
        &session,
        &[
            (1, 64.0, 332.4816),
            (3, 72.0, 336.21),
            (6, 148.0, 341.57),
            (17, 36.0, 349.115),
            (17, 52.0, 351.73),
            (25, 8.0, 354.5),
            (26, 28.0, 355.38),
        ],
    );
    assert_eq!(number(&session, "size"), -2594.0);
    assert_eq!(number(&session, "liquidation"), 356.79);
}

#[test]
fn a_leveraged_long_is_called_for_its_commission_and_has_a_liquidation_price() {
    let session = run(
        ", default_qty_type=strategy.percent_of_equity, default_qty_value=400, margin_long=25, \
         commission_type=strategy.commission.percent, commission_value=1",
        ONCE_LONG,
        &AAPL,
    );
    // 11,892 bought at 330, and 984 of them straight back.
    assert_calls(&session, &[(1, 984.0, 330.0)]);
    assert_eq!(number(&session, "size"), 10_908.0);
    assert_eq!(number(&session, "liquidation"), 322.95);
    // The entry value, whatever share of it margin asks for.
    assert_eq!(number(&session, "held"), 10_908.0 * 330.0);
}

#[test]
fn a_call_short_of_one_step_takes_one() {
    let session = run(
        &format!("{ALL_IN}, commission_type=strategy.commission.percent, commission_value=5"),
        ONCE_LONG,
        &GAP_UP,
    );
    assert_calls(&session, &[(1, 1.0, 336.04)]);
    assert_eq!(number(&session, "size"), 2834.0);
}

#[test]
fn a_long_held_in_full_has_no_liquidation_price() {
    let session = run(ALL_IN, ONCE_LONG, &AAPL);
    assert!(closed(&session).is_empty());
    assert_eq!(
        session.working.variables.get("liquidation"),
        Some(&RuntimeValue::Na)
    );
}

/// The position an entry leaves on each pair of bars.
fn size_of(declaration: &str, body: &str, bars: &[[f64; 4]]) -> f64 {
    number(&run(declaration, body, bars), "size")
}

#[test]
fn a_share_of_equity_is_sized_at_the_signal_bar_and_leaves_room_for_commission() {
    assert_eq!(size_of(ALL_IN, ONCE_LONG, &GAP_DOWN), 3002.0);
    let per_contract = format!(
        "{ALL_IN}, commission_type=strategy.commission.cash_per_contract, commission_value=30"
    );
    // 2,732 asked for, one of them called for the fee.
    assert_eq!(size_of(&per_contract, ONCE_LONG, &GAP_UP), 2731.0);
    let cash = ", default_qty_type=strategy.cash, default_qty_value=500000, \
                commission_type=strategy.commission.percent, commission_value=5";
    // A sum of cash buys what it buys: the commission comes on top.
    assert_eq!(size_of(cash, ONCE_LONG, &GAP_UP), 1488.0);
}

#[test]
fn an_entry_the_account_cannot_afford_is_dropped() {
    // Dearer at the fill than the account holds.
    assert_eq!(size_of(ALL_IN, ONCE_LONG, &GAP_UP), 0.0);
    // Cheaper at the fill, but dearer at the close the order was placed on.
    let explicit = "if bar_index == 0\n    strategy.entry(\"P\", strategy.long, qty=3012)";
    assert_eq!(size_of("", explicit, &GAP_DOWN), 0.0);
    // Without margin there is nothing to afford.
    assert_eq!(
        size_of(&format!("{ALL_IN}, margin_long=0"), ONCE_LONG, &GAP_UP),
        2976.0
    );
}

#[test]
fn slippage_counts_in_the_size_and_at_the_fill() {
    let slipped = format!("{ALL_IN}, slippage=400");
    assert_eq!(size_of(&slipped, ONCE_LONG, &GAP_UP), 0.0);
    assert_eq!(size_of(&slipped, ONCE_LONG, &GAP_DOWN), 2967.0);
}

#[test]
fn a_price_order_is_sized_at_its_own_price() {
    let half = ", default_qty_type=strategy.percent_of_equity, default_qty_value=50";
    let limit = "if bar_index == 0\n    strategy.entry(\"P\", strategy.long, limit=close * 0.99)";
    assert_eq!(size_of(half, limit, &GAP_DOWN), 1516.0);
    // The whole equity at the limit is more than it at the close: the order never fills.
    assert_eq!(size_of(ALL_IN, limit, &GAP_DOWN), 0.0);
}

/// Two contracts fit a million at 7,000 points of 50; five do not.
#[test]
fn an_unaffordable_reversal_only_closes_and_an_unaffordable_addition_is_dropped() {
    let body = "if bar_index == 0\n    strategy.entry(\"big\", strategy.long, qty=5)\n\
                if bar_index == 2\n    strategy.entry(\"fit\", strategy.long, qty=2)\n\
                if bar_index == 4\n    strategy.entry(\"more\", strategy.long, qty=1)\n\
                if bar_index == 6\n    strategy.entry(\"rev\", strategy.short, qty=10)";
    let bars = [[7_000.0; 4]; 9];
    let session = run_on(", pyramiding=3", body, &bars, Some(1.0), 50.0);
    assert_eq!(closed(&session), [(7, 2.0, 7_000.0, "rev".to_owned())]);
    assert_eq!(number(&session, "size"), 0.0);
}

#[test]
fn a_part_that_is_less_than_a_step_closes_one() {
    let body = "if bar_index == 0\n    strategy.entry(\"one\", strategy.long, qty=1)\n\
                if bar_index == 1\n    strategy.close(\"one\", qty_percent=33)\n\
                if bar_index == 2\n    strategy.entry(\"three\", strategy.long, qty=3.9)\n\
                if bar_index == 3\n    strategy.close(\"three\", qty_percent=50)\n\
                if bar_index == 5\n    strategy.entry(\"under\", strategy.long, qty=0.4)";
    let session = run(", pyramiding=5", body, &[[100.0; 4]; 7]);
    let quantities: Vec<f64> = closed(&session).iter().map(|trade| trade.1).collect();
    assert_eq!(quantities, [1.0, 1.0]);
    // Two of the three are left, and nothing of the 0.4.
    assert_eq!(number(&session, "size"), 2.0);
}

#[test]
fn sizes_are_cut_to_the_markets_step() {
    let body = "if bar_index == 0\n    strategy.entry(\"P\", strategy.long, qty=2.567)";
    let flat = [[100.0; 4]; 2];
    let hundredths = run_on("", body, &flat, Some(0.01), 1.0);
    assert_eq!(number(&hundredths, "size"), 2.56);
    assert_eq!(number(&hundredths, "step"), 0.01);
    // Where the step is unknown, nothing is cut.
    let unknown = run_on("", body, &flat, None, 1.0);
    assert_eq!(number(&unknown, "size"), 2.567);
}

/// A quote that does not move, then one bar of `next`.
fn then(next: [f64; 4]) -> [[f64; 4]; 3] {
    [[100.0; 4], [100.0; 4], next]
}

/// Ten short, then a reversal all in: affordable at the close, out of reach at the open.
#[test]
fn a_reversal_the_gap_priced_out_does_not_close_either() {
    let body = "if bar_index == 0\n    strategy.entry(\"S\", strategy.short, qty=10)\n\
                if bar_index == 1\n    strategy.entry(\"L\", strategy.long, qty=10000)";
    let session = run("", body, &then([102.0; 4]));
    assert_eq!(number(&session, "size"), -10.0);
    assert!(closed(&session).is_empty());
}

/// The same reversal cut to 100 by `max_position_size` is judged at 100, which the gap leaves
/// affordable.
#[test]
fn a_capped_reversal_is_not_priced_out_by_what_it_asked_for() {
    let body = "strategy.risk.max_position_size(100)\n\
                if bar_index == 0\n    strategy.entry(\"S\", strategy.short, qty=10)\n\
                if bar_index == 1\n    strategy.entry(\"L\", strategy.long, qty=10000)";
    let session = run("", body, &then([102.0; 4]));
    assert_eq!(number(&session, "size"), 100.0);
}

/// The long's gain over the same gap would pay for it; TradingView does not count it.
#[test]
fn a_reversal_is_checked_against_the_account_it_was_placed_in() {
    let body = "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=9900)\n\
                if bar_index == 1\n    strategy.entry(\"S\", strategy.short, qty=10000)";
    let session = run("", body, &then([102.0; 4]));
    assert_eq!(number(&session, "size"), 9900.0);
}

/// Each order is checked without the other, both fill, and the margin call comes at the open, the
/// stop the open has passed included.
#[test]
fn orders_filling_together_are_each_affordable_and_then_called() {
    for second in ["", ", stop=98"] {
        let body = format!(
            "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=6000)\n    \
             strategy.order(\"b\", strategy.long, qty=6000{second})"
        );
        let session = run("", &body, &[[100.0; 4], [100.0, 110.0, 99.0, 105.0]]);
        assert_calls(&session, &[(1, 6000.0, 100.0), (1, 2000.0, 100.0)]);
    }
}

/// TradingView sizes the call as a fill leaves the account short, and makes it after every order
/// at that price: from what is then open, whichever way round.
#[test]
fn a_fill_that_leaves_the_account_short_is_called_even_if_a_later_one_covers_it() {
    for (sells, left) in [
        // Covers the shortfall: the call for 8000 stands.
        (
            "strategy.order(\"s\", strategy.short, qty=3000, limit=1)",
            1000.0,
        ),
        // Still short: the call is sized again, for 4000.
        (
            "strategy.order(\"s\", strategy.short, qty=1000, limit=1)",
            7000.0,
        ),
        // As a market order.
        ("strategy.order(\"s\", strategy.short, qty=3000)", 1000.0),
        // Turns the position round: the call takes from the other side.
        (
            "strategy.order(\"s\", strategy.short, qty=9000, limit=1)\n    \
             strategy.order(\"t\", strategy.short, qty=9000, limit=1)",
            0.0,
        ),
    ] {
        let body = format!(
            "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=6000)\n    \
             strategy.entry(\"b\", strategy.long, qty=6000)\n    {sells}"
        );
        let session = run(
            ", pyramiding=2",
            &body,
            &[[100.0; 4], [100.0; 4], [100.0; 4]],
        );
        assert_eq!(number(&session, "size"), left, "{sells}");
    }
}

/// The limit is reached bars after the position it was not checked against.
#[test]
fn a_resting_order_is_not_checked_against_later_fills() {
    let body = "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=9000)\n    \
                strategy.order(\"P\", strategy.long, qty=9000, limit=99)";
    let session = run("", body, &[[100.0; 4], [100.0; 4], [99.0; 4]]);
    assert!(
        closed(&session)
            .iter()
            .any(|trade| trade.3 == "Close position order")
    );
    assert!(number(&session, "size") < 9000.0);
}

#[test]
fn a_stop_the_gap_passed_fills_before_the_margin_is_checked() {
    let body = "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=39000)\n\
                if bar_index == 1\n    strategy.exit(\"x\", \"a\", stop=99)";
    let session = run(", margin_long=25", body, &then([97.0; 4]));
    assert_eq!(closed(&session), [(2, 39000.0, 97.0, "x".to_owned())]);
}

/// A price the market is already past is worth the close; a stop-limit waits for its stop.
#[test]
fn a_price_order_is_sized_where_it_can_fill() {
    // No margin, so that no call shrinks what was filled.
    let half = ", default_qty_type=strategy.percent_of_equity, default_qty_value=50, \
                margin_long=0, margin_short=0";
    let size = |order: &str| {
        let body = format!("if bar_index == 0\n    strategy.entry(\"P\", strategy.{order})");
        let session = run(half, &body, &[[100.0; 4], [100.0, 130.0, 70.0, 100.0]]);
        number(&session, "size")
    };
    assert_eq!(size("long, stop=80"), 5000.0);
    assert_eq!(size("long, limit=125"), 5000.0);
    assert_eq!(size("short, stop=125"), -5000.0);
    assert_eq!(size("short, limit=80"), -5000.0);
    assert_eq!(size("long, stop=125, limit=200"), 4000.0);
    assert_eq!(size("short, stop=80, limit=50"), -6250.0);
    assert_eq!(size("long, stop=80, limit=200"), 5000.0);
}

/// An order is held to what is open as it is placed, not to what pending orders will open:
/// `strategy.order` has to afford what it opens past that, a price `strategy.entry` its reversal
/// too, unless its own quantity is already too much.
#[test]
fn an_order_is_checked_against_what_is_open_when_it_is_placed() {
    // 1,000,000 buys 3,333 at 300.
    let two_longs = "strategy.entry(\"a\", strategy.long, qty=2000)\n    \
                     strategy.entry(\"b\", strategy.long, qty=1000)";
    for (order, expected) in [
        // Closes the 3,000 to come and opens nothing, but asks for all of them from flat.
        (
            "strategy.order(\"s\", strategy.short, qty=3000, limit=1)",
            0.0,
        ),
        (
            "strategy.order(\"s\", strategy.short, qty=3400, limit=1)",
            3000.0,
        ),
        (
            "strategy.entry(\"s\", strategy.short, qty=1000, limit=1)",
            3000.0,
        ),
        // Too much of its own: it only closes.
        (
            "strategy.entry(\"s\", strategy.short, qty=3400, limit=1)",
            0.0,
        ),
    ] {
        let session = run(
            ", pyramiding=5, margin_long=100, margin_short=100",
            &format!("if bar_index == 1\n    {two_longs}\n    {order}"),
            &[[300.0; 4], [300.0; 4], [300.0; 4], [300.0; 4]],
        );
        assert_eq!(session.working.broker.position_size(), expected, "{order}");
    }
}

/// Reversing an entry that is still waiting to fill takes margin for it too, as TradingView
/// does; reversing an open position is free.
#[test]
fn a_reversal_of_a_waiting_entry_needs_margin_for_it() {
    let long = "strategy.entry(\"a\", strategy.long, qty=3000)";
    for (short, later, expected) in [
        // 3,000 waiting and 500 more are beyond 1,000,000 at 300.
        (
            "strategy.entry(\"b\", strategy.short, qty=500)",
            false,
            3000.0,
        ),
        (
            "strategy.entry(\"b\", strategy.short, qty=500, stop=close * 1.01)",
            false,
            3000.0,
        ),
        // 3,300 in all are not.
        (
            "strategy.entry(\"b\", strategy.short, qty=300)",
            false,
            -300.0,
        ),
        // Too much of its own: it closes what waits and opens nothing.
        (
            "strategy.entry(\"b\", strategy.short, qty=3400)",
            false,
            0.0,
        ),
        // Open before the reversal is placed: only its own 500 count.
        (
            "strategy.entry(\"b\", strategy.short, qty=500)",
            true,
            -500.0,
        ),
    ] {
        let (first, second) = if later {
            (long.to_string(), short.to_string())
        } else {
            (format!("{long}\n    {short}"), "na".to_string())
        };
        let session = run(
            "",
            &format!("if bar_index == 0\n    {first}\nif bar_index == 1\n    {second}"),
            &[[300.0; 4]; 4],
        );
        let held = session.working.broker.position_size();
        assert_eq!(held, expected, "{short} {later}");
    }
}

/// The waiting part of a reversal is checked at the fill price too, so a gap can refuse it.
#[test]
fn a_gap_refuses_a_reversal_of_a_waiting_entry() {
    // 1,000,000 buys 3,333 at 300 and 3,225 at 310.
    for (bar, expected) in [(300.0, -300.0), (310.0, 3000.0)] {
        let session = run(
            "",
            "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=3000)\n    \
             strategy.entry(\"b\", strategy.short, qty=300)",
            &[[300.0; 4], [bar; 4], [bar; 4]],
        );
        assert_eq!(session.working.broker.position_size(), expected, "{bar}");
    }
}
