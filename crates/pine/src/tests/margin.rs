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
