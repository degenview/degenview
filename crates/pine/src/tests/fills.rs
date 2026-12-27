//! Where and in which order orders fill, what a reversal trades, how a fee per order is shared
//! and when `pyramiding` and `max_position_size` are checked, as TradingView did each with the
//! same scripts on `NASDAQ:AAPL` daily bars (20 December 2026).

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
pub(super) fn run_with(declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    run_on(60_000, 1.0, declaration, body, bars)
}

/// [`run_with`] on bars `spacing` milliseconds apart.
fn run_every(spacing: i64, declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    run_on(spacing, 1.0, declaration, body, bars)
}

/// [`run_with`] on a market that trades in steps of `lot`.
fn run_in_steps(lot: f64, declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    run_on(60_000, lot, declaration, body, bars)
}

fn run_on(spacing: i64, lot: f64, declaration: &str, body: &str, bars: &[[f64; 4]]) -> Session {
    let source =
        format!("//@version=6\nstrategy(\"S\", initial_capital=1000000, {declaration})\n{body}\n");
    let program = compiler::compile(&source, Limits::default(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let symbol = SymbolInfo {
        min_contract: Some(lot),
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
            open_time: index as i64 * spacing,
            close_time: (index as i64 + 1) * spacing - 1,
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

#[test]
fn the_sharpe_ratio_leaves_out_an_open_trades_entry_commission() {
    // Daily bars: one round trip loses its two fees, then a trade is left open.
    let report = run_every(
        86_400_000,
        &format!("pyramiding=5{FEE}"),
        "if bar_index == 0 or bar_index == 2\n    strategy.entry(\"L\", strategy.long, qty=4)\n\
         if bar_index == 1\n    strategy.close(\"L\")",
        &FLAT,
    )
    .working
    .broker
    .report();
    assert_eq!(report.open_profit, -25.0);
    // Three days of returns after the first fill's: the loss, then nothing.
    let returns = [-50.0 / 1_000_000.0, 0.0, 0.0];
    let mean = returns.iter().sum::<f64>() / 3.0;
    let deviation = (returns.iter().map(|r| (r - mean) * (r - mean)).sum::<f64>() / 3.0).sqrt();
    let expected = (mean - 0.02 / 365.0) / deviation;
    let sharpe = report.sharpe_ratio.expect("two trades over four days");
    assert!((sharpe - expected).abs() < 1e-9, "{sharpe} {expected}");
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

/// The trades closed by the run, as `(entry, exit)` ids.
fn pairs(session: &Session) -> Vec<(String, String)> {
    session
        .working
        .broker
        .closed_trades
        .iter()
        .map(|trade| (trade.entry_id.clone(), trade.exit_id.clone()))
        .collect()
}

/// The trades closed, by which order, and then those open: `A3>S | S1`.
fn trades(session: &Session) -> String {
    let broker = &session.working.broker;
    let closed: Vec<String> = (broker.closed_trades.iter())
        .map(|trade| format!("{}{}>{}", trade.entry_id, trade.quantity, trade.exit_id))
        .collect();
    let open: Vec<String> = (broker.open_trades.iter())
        .map(|trade| format!("{}{}", trade.entry_id, trade.quantity))
        .collect();
    format!("{} | {}", closed.join(" "), open.join(" "))
}

/// TradingView, `BINANCE:BTCUSDT` 1m, 25 December 2026: a stop exit and an opposite stop entry at
/// one price, called on every bar. Each line is a bar, the two levels, the position and the number
/// of closed trades.
const SAME_PRICE: &str = include_str!("data/tradingview-same-price-stops.log");

#[test]
fn a_stop_exit_and_a_stop_entry_at_one_price_both_fill_in_full() {
    let rows: Vec<Vec<f64>> = SAME_PRICE
        .lines()
        .map(|line| line.split(',').map(|cell| cell.parse().unwrap()).collect())
        .collect();
    let bars: Vec<[f64; 4]> = rows
        .iter()
        .map(|row| [row[0], row[1], row[2], row[3]])
        .collect();
    let session = run_with(
        "pyramiding=0",
        "hh = ta.highest(high, 5)[1]\n\
         ll = ta.lowest(low, 5)[1]\n\
         if bar_index >= 12 and bar_index < 100\n    \
         strategy.entry(\"L\", strategy.long, stop=hh)\n    \
         strategy.entry(\"S\", strategy.short, stop=ll)\n    \
         strategy.exit(\"e\", stop=strategy.position_size > 0 ? ll : hh)\n\
         if bar_index == 100\n    \
         strategy.cancel_all()\n    \
         strategy.close_all()\n\
         plot(strategy.position_size)\n\
         plot(strategy.closedtrades)",
        &bars,
    );
    let plots = &session.output().plots;
    for (bar, row) in rows.iter().enumerate() {
        let ours = [plots[0].values[bar], plots[1].values[bar]];
        assert_eq!(ours, [Some(row[6]), Some(row[7])], "bar {bar}");
    }
}

#[test]
fn stops_reached_at_one_price_are_not_made_smaller_by_one_another() {
    // `A` 3 is open, in some also `B` 2. The orders are past at the next open. TradingView, 26
    // December 2026: the trades closed there, by which order, and what is open afterwards.
    let both = "B";
    for (open, earlier, calls, expected) in [
        ("", "", "S; e(stop=9)", "A3>S | S1 e3"),
        ("", "", "e(stop=9); S", "A3>e | S4"),
        // A call with another level counts, not when the order was first placed.
        ("", "e(stop=1)", "S; e(stop=9)", "A3>S | S1 e3"),
        ("", "Low", "e(stop=9); S", "A3>e | S4"),
        // At an open past both, the level nearer to it goes first.
        ("", "", "S; e(stop=8)", "A3>e | S4"),
        ("", "", "e(stop=10); S", "A3>S | S1 e3"),
        ("", "", "S; e(from_entry='A', stop=9)", "A3>S | S1 e3"),
        ("", "", "S; e(qty=2, stop=9)", "A3>S | S1 e2"),
        (
            "",
            "",
            "S; e1(qty=1, stop=9); e2(stop=9)",
            "A3>S | S1 e11 e22",
        ),
        ("", "", "o4; e(stop=9)", "A3>o | o1 e3"),
        ("", "", "o2; e(stop=9)", "A2>o A1>e | e2"),
        ("", "", "e(stop=9); o2", "A3>e | o2"),
        (
            both,
            "",
            "S; e(from_entry='B', stop=9)",
            "A3>S B2>S | S1 e2",
        ),
        (both, "", "S; e(stop=9)", "A3>S B2>S | S1 e3 e2"),
        (both, "", "o4; e(stop=9)", "A3>o B1>o B1>e | e2 e2"),
        // A limit is not a stop: it fills after them, and only what is left.
        ("", "", "S; e(limit=1)", "A3>S | S1"),
        ("", "", "e(limit=1); S", "A3>S | S1"),
        ("", "", "Limit; e(stop=9)", "A3>e | S4"),
        ("", "", "Limit; e(limit=1)", "A3>S | S1"),
    ] {
        let line = |call: &str| match call {
            "" => "0".to_owned(),
            "S" => "strategy.entry(\"S\", strategy.short, qty=1, stop=9)".to_owned(),
            "Low" => "strategy.entry(\"S\", strategy.short, qty=1, stop=1)".to_owned(),
            "Limit" => "strategy.entry(\"S\", strategy.short, qty=1, limit=1)".to_owned(),
            "o2" | "o4" => format!(
                "strategy.order(\"o\", strategy.short, qty={}, stop=9)",
                &call[1..]
            ),
            exit => {
                let (id, rest) = exit.split_once('(').unwrap();
                format!("strategy.exit(\"{id}\", {}", rest.replace('\'', "\""))
            }
        };
        let calls: Vec<String> = calls.split("; ").map(line).collect();
        let second = if open == both {
            "    strategy.entry(\"B\", strategy.long, qty=2)\n"
        } else {
            ""
        };
        let body = format!(
            "if bar_index == 0\n    strategy.entry(\"A\", strategy.long, qty=3)\n{second}\
             if bar_index == 2\n    {}\nif bar_index == 3\n    {}",
            line(earlier),
            calls.join("\n    ")
        );
        let session = run("", &body, &[[5.0; 4]; 6]);
        assert_eq!(trades(&session), expected, "{earlier} then {calls:?}");
    }
}

#[test]
fn an_order_called_again_keeps_its_place_unless_the_call_changes_it() {
    // `A` 3 is open and both stops are reached at once, five bars after the first of them was
    // placed. TradingView, `BINANCE:BTCUSDT` 1m, 27 December 2026.
    let sell = "strategy.entry('S', strategy.short, qty=1, stop=9)";
    let sell_two = "strategy.entry('S', strategy.short, qty=2, stop=9)";
    let sell_near = "strategy.entry('S', strategy.short, qty=1, stop=9.001 + bar_index * 0.001)";
    let sell_noted =
        "strategy.entry('S', strategy.short, qty=1, stop=9, comment=str.tostring(close))";
    let exit = "strategy.exit('e', stop=9)";
    let exit_near = "strategy.exit('e', stop=9.001 + bar_index * 0.001)";
    let exit_noted = "strategy.exit('e', stop=9, comment=str.tostring(bar_index))";
    let both = "strategy.exit('e', stop=9)\n    strategy.exit('e', 'A', stop=9)";
    let exit_three = "strategy.exit('e', qty=3, stop=9)";
    let exit_two = "strategy.exit('e', qty=2, stop=9)";
    for (first, second, again, expected) in [
        // The later call of the two on each bar would be the other way round.
        (exit, sell, [sell, exit], "A3>e | S4"),
        (sell, exit, [exit, sell], "A3>S | S1 e3"),
        // Another quantity makes it a new order.
        (exit_three, sell, [exit_two, exit_two], "A3>S | S1 e2"),
        (sell_two, exit, [sell, sell], "A3>e | S4"),
        // Another level on the same tick does not, nor another comment.
        (exit_near, sell_near, [exit_near, exit_near], "A3>e | S4"),
        (sell_near, exit_near, [sell_near, sell_near], "A3>S | S1 e3"),
        (exit_noted, sell, [exit_noted, exit_noted], "A3>e | S4"),
        (sell_noted, exit, [sell_noted, sell_noted], "A3>S | S1 e3"),
        // Two exits with one id that take the entry from each other.
        (both, sell, [both, both], "A3>e | S4"),
    ] {
        let body = format!(
            "if bar_index == 0\n    strategy.entry('A', strategy.long, qty=3)\n\
             if bar_index == 2\n    {first}\n\
             if bar_index == 3\n    {second}\n\
             if bar_index >= 4 and bar_index <= 6\n    {}\n    {}",
            again[0], again[1]
        );
        let mut bars = [[15.0; 4]; 9];
        bars[7] = [15.0, 15.0, 5.0, 5.0];
        bars[8] = [5.0; 4];
        let session = run("", &body, &bars);
        assert_eq!(trades(&session), expected, "{first}, {second}, {again:?}");
    }
}

#[test]
fn an_entry_whose_default_size_moves_with_the_equity_is_a_new_order_each_time() {
    // The same day. `S` is called first and on every bar, the exit once: the exit fills first, as
    // the profit of `A` has changed the size of `S` since.
    let body = "if bar_index == 0\n    strategy.entry('A', strategy.long, qty=300)\n\
                if bar_index >= 2 and bar_index <= 6\n    \
                strategy.entry('S', strategy.short, stop=9)\n\
                if bar_index == 3\n    strategy.exit('e', stop=9)";
    let mut bars: Vec<[f64; 4]> = (0..9).map(|bar| [15.0 + f64::from(bar); 4]).collect();
    bars[7] = [22.0, 22.0, 5.0, 5.0];
    bars[8] = [5.0; 4];
    let session = run(
        ", default_qty_type=strategy.percent_of_equity, default_qty_value=50",
        body,
        &bars,
    );
    let first = &session.working.broker.closed_trades[0];
    assert_eq!((first.exit_id.as_str(), first.quantity), ("e", 300.0));
}

#[test]
fn stops_at_one_price_under_other_rules() {
    // As above, with `A` 3 and, where `B` is named, `B` 2. TradingView, 26 December 2026.
    let any = ", close_entries_rule=\"ANY\"";
    let long_only = "strategy.risk.allow_entry_in(strategy.direction.long)\n";
    let second = "    strategy.entry(\"B\", strategy.long, qty=2)\n";
    let sell = |quantity: u32| {
        format!("    strategy.order(\"o\", strategy.short, qty={quantity}, stop=9)\n")
    };
    let entry = "    strategy.entry(\"S\", strategy.short, qty=1, stop=9)\n";
    let exit = "    strategy.exit(\"e\", stop=9)\n";
    let of = |id: &str| format!("    strategy.exit(\"e\", \"{id}\", stop=9)\n");
    for (rule, body, calls, expected) in [
        // Under `ANY` an exit takes its own entry's trades first and then the others.
        (any, second, sell(3) + &of("A"), "A3>o B2>e | e1"),
        (any, second, entry.to_owned() + exit, "A3>S B2>S | S1 e3 e2"),
        (
            any,
            second,
            entry.to_owned() + &of("A"),
            "A3>S B2>S | S1 e3",
        ),
        (any, second, sell(2) + &of("A"), "A2>o A1>e B2>e | "),
        (any, second, sell(4) + exit, "A3>o B1>o B1>e | e2 e2"),
        (any, second, sell(1) + &of("B"), "A1>o B2>e | A2"),
        (any, second, sell(4) + &of("B"), "A3>o B1>o B1>e | e1"),
        // A forbidden entry opens nothing of its own, but keeps its reversal.
        ("", long_only, entry.to_owned() + exit, "A3>S | e3"),
        ("", long_only, exit.to_owned() + entry, "A3>e | S3"),
        ("", long_only, sell(2) + exit, "A2>o A1>e | e2"),
        ("", long_only, entry.to_owned(), "A3>S | "),
    ] {
        let (rules, more) = if body == second {
            ("", second)
        } else {
            (body, "")
        };
        let source = format!(
            "{rules}if bar_index == 0\n    strategy.entry(\"A\", strategy.long, qty=3)\n{more}\
             if bar_index == 2\n{calls}"
        );
        let session = run(rule, &source, &[[5.0; 4]; 5]);
        assert_eq!(trades(&session), expected, "{calls}");
    }
}

#[test]
fn an_exit_opens_nothing_for_what_rounding_leaves() {
    // `A` less the size of `B` and back is not `A` again to the last bit.
    let session = run_in_steps(
        0.01,
        "pyramiding=5",
        "if bar_index == 0\n    \
         strategy.entry(\"A\", strategy.long, qty=14348.72)\n    \
         strategy.entry(\"B\", strategy.long, qty=5084.05)\n\
         if bar_index == 2\n    \
         strategy.exit(\"eB\", \"B\", stop=9)\n    \
         strategy.exit(\"eA\", \"A\", stop=9)",
        &[[5.0; 4]; 5],
    );
    let broker = &session.working.broker;
    assert_eq!(
        (broker.closed_trades.len(), broker.open_trades.len()),
        (3, 0)
    );
}

#[test]
fn an_open_past_several_levels_fills_the_nearest_first() {
    // TradingView, 26 December 2026. The market opens at 100. An order is `s` or `b` to sell or buy
    // at a stop, `S` or `B` at a limit, with the level; the result is the order they fill in.
    for (calls, expected) in [
        ("s210 s200 s220", "s200 s210 s220"),
        ("s200 s220 s210", "s200 s210 s220"),
        ("b45 b50 b40", "b50 b45 b40"),
        ("S45 S50 S40", "S50 S45 S40"),
        ("B210 B200 B220", "B200 B210 B220"),
        ("S99 s220 s200 S98", "s200 s220 S99 S98"),
        ("B102 b50 B101 b99", "b99 b50 B101 B102"),
        // Buys go before sells however far their level is.
        ("s101 b50", "b50 s101"),
        ("b99 s200", "b99 s200"),
        ("S99 B200", "B200 S99"),
        ("s120 s101 b90", "b90 s101 s120"),
    ] {
        let orders: Vec<String> = (calls.split(' '))
            .map(|id| {
                let (kind, level) = id.split_at(1);
                let side = if kind.eq_ignore_ascii_case("b") {
                    "long"
                } else {
                    "short"
                };
                let at = if kind.chars().all(char::is_lowercase) {
                    "stop"
                } else {
                    "limit"
                };
                format!("    strategy.order(\"{id}\", strategy.{side}, qty=1, {at}={level})")
            })
            .collect();
        let body = format!("if bar_index == 0\n{}", orders.join("\n"));
        let session = run("", &body, &[[100.0; 4]; 2]);
        let broker = &session.working.broker;
        // A trade closed by a later order names both, in turn.
        let mut filled: Vec<String> = Vec::new();
        for trade in broker.closed_trades.iter() {
            filled.push(trade.entry_id.clone());
            filled.push(trade.exit_id.clone());
        }
        filled.extend(
            broker
                .open_trades
                .iter()
                .map(|trade| trade.entry_id.clone()),
        );
        assert_eq!(filled.join(" "), expected, "{calls}");
    }
}

#[test]
fn a_stop_reached_after_another_closed_the_position_does_not_fill() {
    // The same day: the entry's level lies above the exit's, so the price is there first.
    let session = run(
        "",
        "if bar_index == 0\n    \
         strategy.entry(\"A\", strategy.long, qty=3)\n\
         if bar_index == 2\n    \
         strategy.entry(\"S\", strategy.short, qty=1, stop=290)\n    \
         strategy.exit(\"e\", stop=289)",
        &[
            [300.0; 4],
            [300.0; 4],
            [300.0; 4],
            [300.0, 301.0, 280.0, 300.0],
        ],
    );
    assert_eq!(position(&session), -1.0);
}

#[test]
fn market_buys_of_a_bar_fill_before_its_sells() {
    let session = run(
        "",
        "if bar_index == 0\n    \
         strategy.order(\"a\", strategy.short, qty=2)\n    \
         strategy.order(\"b\", strategy.long, qty=3)\n    \
         strategy.order(\"c\", strategy.short, qty=4)\n    \
         strategy.order(\"d\", strategy.long, qty=5)",
        &[[300.0; 4], [300.0; 4], [300.0; 4]],
    );
    let expected = [("b", "a"), ("b", "c"), ("d", "c")];
    assert_eq!(
        pairs(&session),
        expected.map(|(entry, exit)| (entry.to_owned(), exit.to_owned()))
    );
}

#[test]
fn price_orders_at_one_price_fill_stops_first_and_then_buys() {
    // Which of a sell `a` and a buy `b` filled first, both reached on the bar.
    let first = |sell: &str, buy: &str, bar: [f64; 4]| {
        let session = run(
            "",
            &format!(
                "if bar_index == 0\n    \
                 strategy.order(\"a\", strategy.short, qty=2, {sell})\n    \
                 strategy.order(\"b\", strategy.long, qty=3, {buy})"
            ),
            &[[300.0; 4], bar],
        );
        pairs(&session)[0].0.clone()
    };
    // On the way to a level, and with the open already past both.
    assert_eq!(
        first("stop=290", "limit=290", [300.0, 301.0, 280.0, 300.0]),
        "a"
    );
    assert_eq!(
        first("limit=310", "stop=310", [300.0, 320.0, 299.0, 300.0]),
        "b"
    );
    assert_eq!(first("stop=350", "limit=350", [300.0; 4]), "a");
    assert_eq!(first("limit=250", "limit=350", [300.0; 4]), "b");
    assert_eq!(first("stop=350", "stop=250", [300.0; 4]), "b");
}

#[test]
fn a_stop_exit_fills_before_a_limit_exit_at_the_open() {
    // Both are past at the open, so the stop takes the oldest contract.
    let session = run(
        "",
        "if bar_index == 0\n    \
         strategy.order(\"A\", strategy.long, qty=1)\n    \
         strategy.order(\"B\", strategy.long, qty=2)\n\
         if bar_index == 2\n    \
         strategy.exit(\"limit\", \"B\", limit=250)\n    \
         strategy.exit(\"stop\", \"A\", stop=350)",
        &[[300.0; 4], [300.0; 4], [300.0; 4], [300.0; 4]],
    );
    let expected = [("A", "stop"), ("B", "limit")];
    assert_eq!(
        pairs(&session),
        expected.map(|(entry, exit)| (entry.to_owned(), exit.to_owned()))
    );
}

#[test]
fn a_market_entry_is_held_to_pyramiding_when_it_is_placed() {
    // The close called after the entry frees no room for it, though it fills first.
    let short = |second: &str| {
        position(&run_with(
            "pyramiding=1",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"H\", strategy.short, qty=4)\n\
                 if bar_index == 1\n    {second}"
            ),
            &[[300.0; 4], [300.0; 4], [300.0; 4]],
        ))
    };
    assert_eq!(
        short("strategy.entry(\"A\", strategy.short, qty=3)\n    strategy.close(\"H\")"),
        0.0
    );
    assert_eq!(
        short("strategy.close(\"H\")\n    strategy.entry(\"A\", strategy.short, qty=3)"),
        -3.0
    );
}

#[test]
fn a_reissued_market_entry_does_not_count_itself_against_pyramiding() {
    // A price order is counted against it, is refused and takes it with it.
    for (second, held) in [
        ("strategy.entry(\"A\", strategy.short, qty=3)", -3.0),
        (
            "strategy.entry(\"A\", strategy.short, qty=3, limit=250)",
            0.0,
        ),
    ] {
        let session = run_with(
            "pyramiding=1",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"A\", strategy.short, qty=2)\n    {second}"
            ),
            &[[300.0; 4], [300.0; 4], [300.0; 4]],
        );
        assert_eq!(position(&session), held, "{second}");
    }
}

#[test]
fn max_position_size_is_fitted_when_the_order_is_placed() {
    let capped = |body: &str| {
        position(&run_with(
            "pyramiding=5",
            &format!("strategy.risk.max_position_size(5)\n{body}"),
            &[[300.0; 4], [300.0; 4], [300.0; 4], [300.0; 4]],
        ))
    };
    // Two price entries placed flat do not count each other.
    assert_eq!(
        capped(
            "if bar_index == 0\n    \
             strategy.entry(\"a\", strategy.short, qty=3, limit=250)\n    \
             strategy.entry(\"b\", strategy.short, qty=4, limit=250)"
        ),
        -7.0
    );
    // A pending market order counts.
    assert_eq!(
        capped(
            "if bar_index == 0\n    \
             strategy.entry(\"a\", strategy.long, qty=4)\n    \
             strategy.entry(\"b\", strategy.long, qty=5)"
        ),
        5.0
    );
    // Room freed after the order was placed does not reach it.
    assert_eq!(
        capped(
            "if bar_index == 0\n    strategy.entry(\"H\", strategy.long, qty=5)\n\
             if bar_index == 1\n    \
             strategy.entry(\"a\", strategy.long, qty=3)\n    \
             strategy.close(\"H\")"
        ),
        0.0
    );
}

#[test]
fn an_order_the_account_cannot_pay_for_is_not_revived_by_a_buy_filling_first() {
    // `s` adds to a short past what the margin allows. The buy placed after it fills first and
    // closes the short, which gives `s` neither margin nor a position to close.
    let session = run(
        "",
        "if bar_index == 0\n    strategy.entry(\"H\", strategy.short, qty=3000)\n\
         if bar_index == 1\n    \
         strategy.order(\"s\", strategy.short, qty=1000)\n    \
         strategy.entry(\"L\", strategy.long, qty=100)",
        &[[300.0; 4], [300.0; 4], [300.0; 4], [300.0; 4]],
    );
    assert_eq!(position(&session), 100.0);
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

/// `close_all` opens the other side only for an adding order called before it.
#[test]
fn a_close_all_opens_nothing_for_an_entry_called_after_it() {
    // `x` takes three of the four short, so `close_all` has one left to buy.
    let session = run(
        "",
        "if bar_index == 0\n    strategy.entry(\"a\", strategy.short, qty=4)\n\
         if bar_index == 1\n    \
         strategy.order(\"x\", strategy.long, qty=3)\n    \
         strategy.close_all()\n    \
         strategy.entry(\"c\", strategy.short, qty=4)",
        &[[300.0; 4], [300.0; 4], [300.0; 4], [300.0; 4]],
    );
    assert_eq!(position(&session), -4.0);
}

/// With `process_orders_on_close`, a stop or limit the close has already passed fills at it.
#[test]
fn a_passed_price_order_fills_at_the_close() {
    for (order, held) in [
        (
            "strategy.entry(\"a\", strategy.long, qty=2, limit=close + 1)",
            2.0,
        ),
        (
            "strategy.entry(\"a\", strategy.long, qty=2, stop=close - 1)",
            2.0,
        ),
        (
            "strategy.order(\"a\", strategy.short, qty=2, limit=close - 1)",
            -2.0,
        ),
        (
            "strategy.entry(\"a\", strategy.long, qty=2, stop=close - 1, limit=close + 1)",
            2.0,
        ),
        // Not passed: it waits.
        (
            "strategy.entry(\"a\", strategy.long, qty=2, limit=close - 1)",
            0.0,
        ),
        // The exit of an entry filling on the same close.
        (
            "strategy.entry(\"a\", strategy.long, qty=2)\n    \
             strategy.exit(\"x\", \"a\", stop=close + 1)",
            0.0,
        ),
    ] {
        let session = run_with(
            "process_orders_on_close=true",
            &format!("if bar_index == 1\n    {order}"),
            &[[300.0; 4], [300.0; 4]],
        );
        assert_eq!(position(&session), held, "{order}");
    }
}

/// An ignored `close_all` takes the pending exits from the entries the orders beside it leave
/// whole; one they partly spend keeps them, and an exit called again covers any.
#[test]
fn an_ignored_close_all_cancels_the_exits_of_untouched_entries() {
    // `s` sells all of `a` and, with 3, two of `b`'s four.
    for (sold, again, held) in [(1, "", 4.0), (3, "", 0.0), (1, "x", 0.0)] {
        let again = if again.is_empty() {
            ""
        } else {
            "\n    strategy.exit(\"x\", stop=1000)"
        };
        let session = run_with(
            "pyramiding=2",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=1)\n    \
                 strategy.entry(\"b\", strategy.long, qty=4)\n\
                 if bar_index == 1\n    \
                 strategy.exit(\"x\", stop=1000)\n    \
                 strategy.order(\"s\", strategy.short, qty={sold})\n    \
                 strategy.close_all(){again}"
            ),
            &[[300.0; 4]; 4],
        );
        assert_eq!(position(&session), held, "{sold}");
    }
}

/// On a short, what other orders took of a `close`'s size before it fills, it opens long for a
/// short entry called before it. `close_all` does so after an order only where the position was
/// one entry.
#[test]
fn a_short_close_opens_long_what_it_can_no_longer_close() {
    // Short 4, or `a` 2 and `b` 2; `x` buys it all back and the short `c` sells last.
    for (second, close, held) in [
        ("", "strategy.close_all()", 0.0),
        ("b", "strategy.close_all()", -4.0),
        ("b", "strategy.close(\"a\")", -2.0),
    ] {
        let (first, more) = if second.is_empty() {
            (4, "")
        } else {
            (2, "\n    strategy.entry(\"b\", strategy.short, qty=2)")
        };
        let session = run_with(
            "pyramiding=3",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"a\", strategy.short, qty={first}){more}\n\
                 if bar_index == 1\n    \
                 strategy.entry(\"c\", strategy.short, qty=4)\n    \
                 strategy.order(\"x\", strategy.long, qty=4)\n    {close}"
            ),
            &[[300.0; 4]; 4],
        );
        assert_eq!(position(&session), held, "{second} {close}");
    }
}

/// At an open a buy stop it has passed fills before a market sell, a passed buy limit after it.
#[test]
fn a_passed_buy_stop_fills_before_a_market_sell() {
    // `a` sells short and `b` buys: the one filled first is the trade the other closes.
    for (level, first) in [("stop=1", "b"), ("limit=1000", "a")] {
        let session = run_with(
            "pyramiding=2",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"a\", strategy.short, qty=3)\n    \
                 strategy.order(\"b\", strategy.long, qty=2, {level})"
            ),
            &[[300.0; 4]; 3],
        );
        let closed = &session.working.broker.closed_trades[0];
        assert_eq!(closed.entry_id, first, "{level}");
    }
}

/// A close with `immediately` fills at the close of its bar, taking only what the pending market
/// orders will leave open.
#[test]
fn an_immediate_close_fills_at_its_own_bar() {
    // Holding 4, what is still held at the close of the bar the close was placed on.
    for (sold, held) in [(0, 0.0), (1, 1.0), (4, 4.0)] {
        for close in ["strategy.close(\"a\", ", "strategy.close_all("] {
            let before = if sold > 0 {
                format!("strategy.order(\"s\", strategy.short, qty={sold})\n    ")
            } else {
                String::new()
            };
            // That bar is the last: the sell waiting for the next open never fills.
            let session = run_with(
                "pyramiding=2",
                &format!(
                    "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=4)\n\
                     if bar_index == 1\n    {before}{close}immediately=true)"
                ),
                &[[300.0; 4]; 2],
            );
            assert_eq!(position(&session), held, "{sold} {close}");
        }
    }
}

/// What `close_all` sells: not what a call made after it buys, and nothing where `close` calls
/// already take a position of several entries, whatever waits to buy it back.
#[test]
fn a_close_all_leaves_later_buys_and_is_dropped_when_nothing_is_left() {
    for (calls, held) in [
        // 4 less the 1 closed; the 6 bought by the later call stay.
        (
            "strategy.close(\"a\", qty=1)\n    strategy.close_all()\n    \
             strategy.entry(\"c\", strategy.long, qty=6)",
            6.0,
        ),
        // An immediate close took the position, so the waiting `close_all` sells the later buy.
        (
            "strategy.close_all()\n    strategy.entry(\"c\", strategy.long, qty=1)\n    \
             strategy.close(\"a\", immediately=true)",
            0.0,
        ),
        // An order placed again under its id counts from its first placing: it is not \"later\".
        (
            "strategy.order(\"o\", strategy.long, qty=7)\n    strategy.close(\"a\", qty=6)\n    \
             strategy.close_all()\n    strategy.order(\"o\", strategy.long, qty=7)",
            3.0,
        ),
        // Called again after the buy, `close_all` sells it.
        (
            "strategy.order(\"s\", strategy.short, qty=4)\n    strategy.close_all()\n    \
             strategy.order(\"o\", strategy.long, qty=2)\n    strategy.close_all()",
            0.0,
        ),
        // A reversal bought back before the call: `close_all` still sells the position's size.
        (
            "strategy.entry(\"r\", strategy.short, qty=1)\n    \
             strategy.entry(\"c\", strategy.long, qty=5)\n    strategy.close_all()",
            1.0,
        ),
        // Both entries go by their own `close`, so the order's contract is not sold.
        (
            "strategy.close(\"a\")\n    strategy.close(\"b\")\n    \
             strategy.order(\"o\", strategy.long, qty=1)\n    strategy.close_all()",
            1.0,
        ),
    ] {
        let second = if calls.contains("\"b\"") {
            "\n    strategy.entry(\"b\", strategy.long, qty=2)"
        } else {
            ""
        };
        let session = run_with(
            "pyramiding=3",
            &format!(
                "if bar_index == 0\n    strategy.entry(\"a\", strategy.long, qty=4){second}\n\
                 if bar_index == 1\n    {calls}"
            ),
            &[[300.0; 4]; 3],
        );
        assert_eq!(position(&session), held, "{calls}");
    }
}

/// Rust's own sum of no floats is `-0.0`, which a report printed as "-0.00".
#[test]
fn a_total_of_no_trades_is_zero_and_not_minus_zero() {
    let falling = [[300.0; 4], [300.0; 4], [200.0; 4], [200.0; 4], [200.0; 4]];
    let lost = run(
        "",
        "if bar_index == 0\n    strategy.entry(\"L\", strategy.long, qty=4)\n\
         if bar_index == 2\n    strategy.close_all()",
        &falling,
    );
    let broker = &lost.working.broker;
    let report = broker.report();
    // One losing trade and nothing open.
    assert_eq!(
        report.profit_factor().map(f64::to_bits),
        Some(0.0_f64.to_bits())
    );
    let idle = run("", "", &FLAT).working.broker.report();
    for total in [
        report.gross_profit(),
        broker.position_size(),
        broker.open_profit(200.0),
        idle.net_profit(),
        idle.gross_loss(),
    ] {
        assert!(total.is_sign_positive(), "{total}");
    }
}
