//! `strategy.exit` fills each entry once and reserves what it asks for, as TradingView did with
//! the same scripts (`NASDAQ:AAPL` daily, 19 December 2026). The limit at 1 always fills and the
//! one at 100000 never does, so the figures do not depend on the prices.

use crate::Limits;
use crate::compiler::{self, NoLibraries, program::SymbolInfo};
use crate::runtime::session::{RunError, Session};
use degenview_market_core::Kline;
use std::collections::HashMap;

/// Runs `cases` in blocks of ten bars: `n` is the block, `j` the bar in it. Each block ends by
/// noting the position and going flat. Returns the positions, then every trade an exit order or a
/// `strategy.close` closed as `block:entry_id size-exit_id@bar`.
fn run(cases: &str, blocks: usize) -> String {
    let source = format!(
        r#"//@version=6
strategy("S", initial_capital=1000000, pyramiding=5)
start = last_bar_index - 200
k = bar_index - start
n = k >= 0 ? math.floor(k / 10) : -1
j = k >= 0 ? k % 10 : -1
var s = ""
L = 1.0
H = 100000.0
{cases}
if n >= 0 and n < {blocks} and j == 8
    s += " #" + str.tostring(n) + "=" + str.tostring(strategy.position_size)
    strategy.cancel_all()
    strategy.close_all()
if barstate.islast
    s += " ||"
    for i = 0 to strategy.closedtrades - 1
        eb = strategy.closedtrades.entry_bar_index(i) - start
        xb = strategy.closedtrades.exit_bar_index(i) - start
        xid = strategy.closedtrades.exit_id(i)
        if eb >= 0 and xid != "Close position order"
            s += " " + str.tostring(math.floor(eb / 10)) + ":" + strategy.closedtrades.entry_id(i) + str.tostring(strategy.closedtrades.size(i)) + "-" + xid + "@" + str.tostring(xb % 10)
    runtime.error(s)
"#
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
    let bars: Vec<Kline> = (0..210)
        .map(|index| Kline {
            open_time: index * 60_000,
            close_time: (index + 1) * 60_000 - 1,
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            volume: 1.0,
        })
        .collect();
    let Err(RunError::Script(error)) = session.evaluate(&bars) else {
        panic!("the script ends in runtime.error");
    };
    error.message.trim().to_owned()
}

/// Issued again every bar, changed, or beside other exits.
#[test]
fn an_exit_fills_an_entry_once() {
    let cases = r#"if j == 0 and n >= 0 and n <= 3
    strategy.entry("L", strategy.long, qty=n == 3 ? 3 : 4)
if j == 0 and n >= 4 and n <= 9
    strategy.entry("L", strategy.long, qty=4)
if n == 0 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 1 and j >= 1 and j <= 5 and strategy.position_size > 0
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 2 and j >= 1 and j <= 5 and strategy.position_size > 0
    strategy.exit("a", "L", qty=1, limit=L)
if n == 3 and j >= 1 and j <= 5 and strategy.position_size > 0
    strategy.exit("a", "L", qty_percent=50, limit=L)
    strategy.exit("b", "L", qty_percent=50, limit=L)
if n == 4 and j == 1
    strategy.exit("a", "L", qty_percent=75, limit=H)
    strategy.exit("b", "L", qty_percent=75, limit=L)
if n == 5 and j == 1
    strategy.exit("a", "L", qty=3, limit=L)
    strategy.exit("b", "L", qty=3, limit=L)
if n == 6 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 6 and j == 3
    strategy.exit("c", "L", qty_percent=50, limit=L)
if n == 7 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 7 and j == 3
    strategy.exit("a", "L", qty_percent=75, limit=L)
if n == 8 and j >= 1 and j <= 6 and strategy.position_size > 0
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 8 and j == 3
    strategy.entry("L", strategy.long, qty=4)
if n == 9 and j == 1
    strategy.entry("L", strategy.long, qty=4)
if n == 9 and j == 3
    strategy.exit("a", "L", qty=5, limit=L)
if n == 10 and j == 0
    strategy.entry("u", strategy.long, qty=4)
    strategy.entry("v", strategy.long, qty=2)
if n == 10 and j >= 2 and j <= 5 and strategy.position_size > 0
    strategy.exit("x", qty_percent=50, limit=L)
if n == 11 and j == 0
    strategy.entry("L", strategy.long, qty=4)
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 12 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 12 and j >= 1 and j <= 5 and strategy.position_size > 0
    strategy.exit("a", "L", qty_percent=50, limit=k * 0.001)
if n == 13 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 13 and j >= 1 and j <= 7 and strategy.position_size > 0
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 13 and j == 3
    strategy.close_all()
if n == 13 and j == 4
    strategy.entry("L", strategy.long, qty=4)
if n == 14 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 14 and j == 1
    strategy.exit("a", "L", qty_percent=75, limit=H)
    strategy.exit("b", "L", limit=L)
if n == 14 and j == 3
    strategy.cancel("a")
if n == 15 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 15 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=H)
if n == 15 and j == 3
    strategy.exit("a", "L", qty_percent=75, limit=L)"#;
    // TradingView lists the second trade of block 10 under "u": it closes first in, first
    // out. Here each exit closes the entry it reserved on.
    assert_eq!(
        run(cases, 16),
        "#0=2 #1=2 #2=3 #3=1 #4=3 #5=0 #6=0 #7=2 #8=4 #9=0 #10=3 #11=2 #12=2 #13=2 #14=3 #15=1 || 0:L2-a@2 1:L2-a@2 2:L1-a@2 3:L1-a@2 3:L1-b@2 4:L1-b@2 5:L3-a@2 5:L1-b@2 6:L2-a@2 6:L2-c@4 7:L2-a@2 8:L2-a@2 8:L2-a@4 9:L4-a@4 9:L4-a@4 10:u2-x@3 10:v1-x@3 11:L2-a@1 12:L2-a@2 13:L2-a@2 13:L2-a@6 14:L1-b@2 15:L3-a@4"
    );
}

/// Cancelling frees a reservation, changing an order keeps its turn, and only a new entry arms
/// a filled exit again.
#[test]
fn an_exit_reserves_what_the_older_ones_left() {
    let cases = r#"if j == 0 and n >= 0 and n <= 9
    strategy.entry("L", strategy.long, qty=4)
if n == 0 and j == 1
    strategy.exit("a", "L", qty_percent=75, limit=H)
    strategy.exit("b", "L", qty_percent=75, limit=H)
if n == 0 and j == 3
    strategy.exit("a", "L", qty_percent=75, limit=L)
if n == 1 and (j == 1 or j == 4)
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 1 and j == 3
    strategy.cancel("a")
if n == 2 and j == 1
    strategy.exit("a", "L", qty_percent=75, limit=H)
    strategy.exit("b", "L", limit=H)
if n == 2 and j == 3
    strategy.cancel("a")
if n == 2 and j == 4
    strategy.exit("b", "L", limit=L)
if n == 3 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=H)
if n == 3 and j == 2
    strategy.close("L", qty=3)
if n == 3 and j == 4
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 4 and j == 1
    strategy.exit("a", "L", qty=1, limit=L)
    strategy.exit("b", "L", limit=H)
if n == 4 and j == 3
    strategy.exit("b", "L", limit=L)
if n == 5 and j == 0
    strategy.exit("a", "L", qty_percent=75, limit=H)
    strategy.exit("b", "L", qty_percent=75, limit=H)
if n == 5 and j == 3
    strategy.exit("b", "L", qty_percent=75, limit=L)
if n == 6 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 6 and j == 3
    strategy.exit("a", "L", qty_percent=50, stop=H)
if n == 7 and j == 1
    strategy.entry("L", strategy.long, qty=4)
if n == 7 and j == 3
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 7 and j == 5
    strategy.entry("L", strategy.long, qty=4)
if n == 7 and j == 6
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 8 and j == 1
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 8 and j == 4
    strategy.entry("L", strategy.long, qty=4)
if n == 9 and j == 1
    strategy.exit("x", qty_percent=50, limit=L)
if n == 9 and j == 4
    strategy.entry("v", strategy.long, qty=2)"#;
    // TradingView lists the last trade under "L": it closes first in, first out.
    assert_eq!(
        run(cases, 10),
        "#0=1 #1=2 #2=0 #3=0 #4=0 #5=3 #6=2 #7=6 #8=4 #9=3 || 0:L3-a@4 1:L2-a@2 2:L4-b@5 3:L3-Close entry(s) order L@3 3:L1-a@5 4:L1-a@2 4:L3-b@4 5:L1-b@4 6:L2-a@2 7:L2-a@4 7:L2-a@4 7:L2-a@6 8:L2-a@2 8:L2-a@5 9:L2-x@2 9:v1-x@5"
    );
}

/// Not of what a `strategy.close` left, which only caps it.
#[test]
fn a_percentage_is_of_the_size_the_entry_opened_with() {
    let cases = r#"if j == 0 and n >= 0 and n <= 1
    strategy.entry("L", strategy.long, qty=4)
if n == 0 and j == 1
    strategy.close("L", qty=1)
if n == 0 and j == 3
    strategy.exit("a", "L", qty_percent=50, limit=L)
if n == 1 and j == 1
    strategy.close("L", qty=2)
if n == 1 and j == 3
    strategy.exit("a", "L", qty_percent=75, limit=L)"#;
    assert_eq!(
        run(cases, 2),
        "#0=1 #1=0 || 0:L1-Close entry(s) order L@2 0:L2-a@4 1:L2-Close entry(s) order L@2 1:L2-a@4"
    );
}
