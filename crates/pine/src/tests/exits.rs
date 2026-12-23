//! Which contracts `strategy.exit` and `strategy.close` take: each exit fills each entry once and
//! reserves what it asks for, and closes go first in, first out unless `close_entries_rule` is
//! "ANY". The figures are what TradingView gave for the same scripts (`NASDAQ:AAPL` daily, 19 December 2026). The limit at 1 always fills and the
//! one at 100000 never does, so the figures do not depend on the prices.

use crate::Limits;
use crate::compiler::{self, NoLibraries, program::SymbolInfo};
use crate::runtime::session::{RunError, Session};
use degenview_market_core::Kline;
use std::collections::HashMap;

/// Runs `cases` in blocks of ten bars: `n` is the block, `j` the bar in it. Each block ends by
/// noting the position and going flat. Returns the positions (and `open`'s text), then every trade
/// closed before that as `block:entry_id size-exit_id@bar`.
fn run(cases: &str, blocks: usize) -> String {
    run_with("", "", cases, blocks)
}

fn run_with(declaration: &str, open: &str, cases: &str, blocks: usize) -> String {
    let source = format!(
        r#"//@version=6
strategy("S", initial_capital=1000000, pyramiding=5{declaration})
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
{open}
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
    assert_eq!(
        run(cases, 16),
        "#0=2 #1=2 #2=3 #3=1 #4=3 #5=0 #6=0 #7=2 #8=4 #9=0 #10=3 #11=2 #12=2 #13=2 #14=3 #15=1 || 0:L2-a@2 1:L2-a@2 2:L1-a@2 3:L1-a@2 3:L1-b@2 4:L1-b@2 5:L3-a@2 5:L1-b@2 6:L2-a@2 6:L2-c@4 7:L2-a@2 8:L2-a@2 8:L2-a@4 9:L4-a@4 9:L4-a@4 10:u2-x@3 10:u1-x@3 11:L2-a@1 12:L2-a@2 13:L2-a@2 13:L2-a@6 14:L1-b@2 15:L3-a@4"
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
    assert_eq!(
        run(cases, 10),
        "#0=1 #1=2 #2=0 #3=0 #4=0 #5=3 #6=2 #7=6 #8=4 #9=3 || 0:L3-a@4 1:L2-a@2 2:L4-b@5 3:L3-Close entry(s) order L@3 3:L1-a@5 4:L1-a@2 4:L3-b@4 5:L1-b@4 6:L2-a@2 7:L2-a@4 7:L2-a@4 7:L2-a@6 8:L2-a@2 8:L2-a@5 9:L2-x@2 9:L1-x@5"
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

/// The open trades as `[entry_id size ...]`.
const OPEN_TRADES: &str = r#"    s += "["
    if strategy.opentrades > 0
        for i = 0 to strategy.opentrades - 1
            s += strategy.opentrades.entry_id(i) + str.tostring(strategy.opentrades.size(i)) + " "
    s += "]""#;

/// `u` of 4 contracts, then `v` of 2, closed by id in every way.
const CLOSES: &str = r#"if j == 0 and n >= 0 and n <= 15
    strategy.entry("u", strategy.long, qty=4)
if j == 1 and n >= 0 and n <= 15
    strategy.entry("v", strategy.long, qty=2)
if n == 0 and j == 3
    strategy.close("v")
if n == 1 and (j == 3 or j == 5)
    strategy.close("v")
if n == 2 and j == 3
    strategy.close("v")
if n == 2 and j == 5
    strategy.close("u")
if n == 3 and j == 3
    strategy.close("u")
if n == 3 and j == 5
    strategy.close("v")
if n == 4 and j == 3
    strategy.exit("x", "v", limit=L)
if n == 4 and j == 5
    strategy.exit("y", "u", limit=L)
if n == 5 and j == 3
    strategy.exit("x", "v", qty_percent=50, limit=L)
if n == 5 and j == 5
    strategy.close("v")
if n == 6 and j == 3
    strategy.exit("y", "u", limit=L)
if n == 6 and j == 5
    strategy.exit("x", "v", limit=L)
if n == 7 and j == 3
    strategy.close("v")
if n == 7 and j == 5
    strategy.exit("y", "u", qty_percent=50, limit=L)
if n == 8 and j == 3
    strategy.close("v")
if n == 8 and j == 5
    strategy.exit("x", "v", limit=L)
if n == 10 and j == 3
    strategy.close("v", qty=1)
if n == 10 and j == 5
    strategy.close("v")
if n == 11 and j == 3
    strategy.exit("x", "v", qty=1, limit=L)
if n == 11 and j == 5
    strategy.close("v")
if n == 12 and j == 2
    strategy.exit("y", "u", limit=H)
if n == 12 and j == 3
    strategy.close("v")
if n == 12 and j == 5
    strategy.exit("y", "u", limit=L)
if n == 13 and j == 3
    strategy.order("s", strategy.short, qty=3)
if n == 13 and j == 5
    strategy.close("u")
if n == 14 and j == 3
    strategy.order("s", strategy.short, qty=3)
if n == 14 and j == 5
    strategy.close("v")
if n == 15 and j == 3
    strategy.close("u", qty_percent=50)
if n == 15 and j == 5
    strategy.close("v", qty_percent=50)"#;

fn short_ids(trades: String) -> String {
    trades.replace("Close entry(s) order ", "c")
}

#[test]
fn closes_take_the_oldest_contracts_and_spend_the_named_entry() {
    assert_eq!(
        short_ids(run_with("", OPEN_TRADES, CLOSES, 16)),
        "#0=4[u2 v2 ] #1=4[u2 v2 ] #2=0[] #3=0[] #4=0[] #5=4[u2 v2 ] #6=0[] #7=2[v2 ] #8=4[u2 v2 ] #9=6[u4 v2 ] #10=4[u2 v2 ] #11=4[u2 v2 ] #12=0[] #13=2[v2 ] #14=1[v1 ] #15=3[u1 v2 ] || 0:u2-cv@4 1:u2-cv@4 2:u2-cv@4 2:u2-cu@6 2:v2-cu@6 3:u4-cu@4 3:v2-cv@6 4:u2-x@4 4:u2-y@6 4:v2-y@6 5:u1-x@4 5:u1-cv@6 6:u4-y@4 6:v2-x@6 7:u2-cv@4 7:u2-y@6 8:u2-cv@4 10:u1-cv@4 10:u1-cv@6 11:u1-x@4 11:u1-cv@6 12:u2-cv@4 12:u2-y@6 12:v2-y@6 13:u3-s@4 13:u1-cu@6 14:u3-s@4 14:u1-cv@6 14:v1-cv@6 15:u2-cu@4 15:u1-cv@6"
    );
}

#[test]
fn close_entries_rule_any_takes_the_entry_named() {
    assert_eq!(
        short_ids(run_with(
            ", close_entries_rule=\"ANY\"",
            OPEN_TRADES,
            CLOSES,
            16
        )),
        "#0=4[u4 ] #1=4[u4 ] #2=0[] #3=0[] #4=0[] #5=4[u4 ] #6=0[] #7=2[u2 ] #8=4[u4 ] #9=6[u4 v2 ] #10=4[u4 ] #11=4[u4 ] #12=0[] #13=2[v2 ] #14=1[u1 ] #15=3[u2 v1 ] || 0:v2-cv@4 1:v2-cv@4 2:v2-cv@4 2:u4-cu@6 3:u4-cu@4 3:v2-cv@6 4:v2-x@4 4:u4-y@6 5:v1-x@4 5:v1-cv@6 6:u4-y@4 6:v2-x@6 7:v2-cv@4 7:u2-y@6 8:v2-cv@4 10:v1-cv@4 10:v1-cv@6 11:v1-x@4 11:v1-cv@6 12:v2-cv@4 12:u4-y@6 13:u3-s@4 13:u1-cu@6 14:u3-s@4 14:v2-cv@6 15:u2-cu@4 15:v1-cv@6"
    );
}

/// `strategy.order`, a reversal and `close_all` name no entry: they spend the oldest ones, so a
/// later `strategy.close` finds that much less under the id.
#[test]
fn a_reduction_naming_no_entry_spends_the_oldest() {
    let cases = r#"if j == 0 and n >= 0 and n <= 3
    strategy.entry("u", strategy.long, qty=4)
if j == 1 and n >= 0 and n <= 3
    strategy.entry("v", strategy.long, qty=2)
if j == 2 and n >= 0 and n <= 3
    strategy.entry("w", strategy.long, qty=5)
if j == 3 and n >= 0 and n <= 3
    strategy.close("v")
if j == 5 and n == 0
    strategy.order("s", strategy.short, qty=3)
if j == 5 and n == 1
    strategy.order("s", strategy.short, qty=7)
if j == 6 and (n == 0 or n == 1)
    strategy.close("u")
if j == 5 and n == 2
    strategy.entry("S", strategy.short, qty=1)
if j == 5 and n == 3
    strategy.close("w")
if j == 6 and n == 3
    strategy.close("u")"#;
    assert_eq!(
        short_ids(run(cases, 4)),
        "#0=5 #1=2 #2=-1 #3=0 || 0:u2-cv@4 0:u2-s@6 0:v1-s@6 0:v1-cu@7 1:u2-cv@4 1:u2-s@6 \
         1:v2-s@6 1:w3-s@6 2:u2-cv@4 2:u2-S@6 2:v2-S@6 2:w5-S@6 3:u2-cv@4 3:u2-cw@6 3:v2-cw@6 \
         3:w1-cw@6 3:w4-cu@7"
    );
}

/// A close takes what is open as it is called: flat it is ignored, a later entry's contracts are
/// not its to take, and two calls on one bar are two orders.
#[test]
fn a_close_takes_what_is_open_when_it_is_called() {
    let cases = r#"if n == 0 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 0 and j == 2
    strategy.entry("a", strategy.long, qty=4)
    strategy.close("a")
if n == 1 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 1 and j == 2
    strategy.entry("a", strategy.long, qty=4)
    strategy.close("a", qty_percent=50)
if n == 2 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 2 and j == 2
    strategy.entry("a", strategy.long, qty=4)
    strategy.close_all()
if n == 3 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 3 and j == 2
    strategy.order("o", strategy.short, qty=2)
    strategy.close_all()
if n == 4 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 4 and j == 2
    strategy.close("a", qty=3)
    strategy.close_all()
if n == 5 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 5 and j == 2
    strategy.close("a", qty_percent=50)
    strategy.close("a", qty_percent=50)
if n == 6 and j == 0
    strategy.entry("a", strategy.long, qty=8)
if n == 6 and j == 2
    strategy.close("a", qty_percent=50)
    strategy.close("a", qty_percent=50)
    strategy.close("a", qty_percent=50)
if n == 7 and j == 0
    strategy.entry("a", strategy.long, qty=4)
if n == 7 and j == 2
    strategy.close_all()
    strategy.close_all()
if n == 8 and j == 0
    strategy.entry("a", strategy.short, qty=4)
if n == 8 and j == 2
    strategy.close("a")
    strategy.entry("b", strategy.long, qty=4)
if n == 9 and j == 0
    strategy.entry("a", strategy.short, qty=4)
if n == 9 and j == 2
    strategy.close_all()
    strategy.entry("b", strategy.long, qty=4)
if n == 10 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.exit("x", limit=H)
if n == 10 and j == 2
    strategy.entry("b", strategy.long, qty=4)
    strategy.close("a")"#;
    assert_eq!(
        run(cases, 11),
        "#0=4 #1=6 #2=4 #3=0 #4=0 #5=0 #6=0 #7=0 #8=4 #9=4 #10=4 || 0:a4-Close entry(s) order a@3 1:a2-Close entry(s) order a@3 3:a2-o@3 4:a3-Close entry(s) order a@3 5:a2-Close entry(s) order a@3 5:a2-Close entry(s) order a@3 6:a4-Close entry(s) order a@3 6:a4-Close entry(s) order a@3 8:a-4-Close entry(s) order a@3 10:a4-Close entry(s) order a@3"
    );
}

/// An exit is ignored with nothing to cover, waits while it has covered nothing, and ends with the
/// last trade it covered.
#[test]
fn an_exit_ends_with_the_trades_it_covered() {
    let cases = r#"if n == 0 and j == 0
    strategy.entry("K", strategy.long, qty=4)
if n == 0 and j == 1
    strategy.entry("L", strategy.long, qty=4)
if n == 0 and j == 2
    strategy.exit("x", "L", limit=H)
if n == 0 and j == 3
    strategy.close("L")
if n == 0 and j == 4
    strategy.entry("L", strategy.long, qty=4)
if n == 0 and j == 6
    strategy.exit("y", "L", limit=L)
if n == 1 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 1 and j == 1
    strategy.exit("x", "L", limit=H)
if n == 1 and j == 2
    strategy.close("L")
    strategy.entry("L", strategy.long, qty=3)
if n == 1 and j == 4
    strategy.exit("y", "L", limit=L)
if n == 2 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 2 and j == 1
    strategy.exit("x", limit=H)
if n == 2 and j == 2
    strategy.close_all()
if n == 2 and j == 3
    strategy.entry("M", strategy.long, qty=3)
if n == 2 and j == 5
    strategy.exit("y", limit=L)
if n == 3 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 3 and j == 1
    strategy.exit("x", "L", limit=H)
if n == 3 and j == 2
    strategy.entry("L", strategy.long, qty=4, stop=H)
    strategy.close("L")
if n == 3 and j == 4
    strategy.entry("L", strategy.long, qty=3)
if n == 3 and j == 6
    strategy.exit("y", "L", limit=L)
if n == 4 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 4 and j == 1
    strategy.exit("x", "L", limit=H)
if n == 4 and j == 3
    strategy.entry("L", strategy.long, qty=2)
if n == 4 and j == 5
    strategy.exit("y", "L", limit=L)
if n == 5 and j == 0
    strategy.entry("L", strategy.long, qty=4, stop=H)
    strategy.exit("x", "L", limit=H)
if n == 5 and j == 2
    strategy.cancel("L")
if n == 5 and j == 3
    strategy.entry("M", strategy.long, qty=4)
if n == 5 and j == 4
    strategy.exit("y", limit=L)
if n == 6 and j == 0
    strategy.entry("L", strategy.long, qty=4, stop=H)
    strategy.exit("x", "L", limit=H)
if n == 6 and j == 2
    strategy.cancel("L")
if n == 6 and j == 3
    strategy.entry("L", strategy.long, qty=4)
if n == 6 and j == 4
    strategy.exit("y", "L", limit=L)
if n == 7 and j == 0
    strategy.entry("L", strategy.long, qty=4, stop=H)
if n == 7 and j == 1
    strategy.exit("x", "L", limit=L)
if n == 7 and j == 2
    strategy.cancel("L")
if n == 7 and j == 3
    strategy.entry("M", strategy.long, qty=4)
if n == 7 and j == 4
    strategy.exit("x", "L", limit=H)
if n == 7 and j == 5
    strategy.entry("L", strategy.long, qty=2)
if n == 8 and j == 0
    strategy.entry("K", strategy.long, qty=4)
    strategy.entry("L", strategy.long, qty=4, stop=H)
    strategy.exit("x", limit=H)
if n == 8 and j == 2
    strategy.cancel("L")
if n == 8 and j == 3
    strategy.close_all()
if n == 8 and j == 4
    strategy.entry("L", strategy.long, qty=4)
if n == 8 and j == 6
    strategy.exit("y", limit=L)
if n == 9 and j == 0
    strategy.entry("S", strategy.short, qty=4)
if n == 9 and j == 1
    strategy.exit("x", limit=L)
if n == 9 and j == 2
    strategy.entry("L", strategy.long, qty=4)
if n == 9 and j == 4
    strategy.entry("S", strategy.short, qty=4)"#;
    assert_eq!(
        run(cases, 10),
        "#0=4 #1=3 #2=0 #3=0 #4=6 #5=0 #6=4 #7=4 #8=0 #9=-4 || 0:K4-Close entry(s) order L@4 0:L4-y@7 1:L4-Close entry(s) order L@3 2:M3-y@6 3:L4-Close entry(s) order L@3 3:L3-y@7 5:M4-y@5 7:M2-x@6 8:L4-y@7 9:S-4-L@3 9:L4-S@5"
    );
}

/// The call for one entry takes its share of an exit for every entry, and the other way round.
#[test]
fn a_later_exit_call_takes_over_the_entries_it_shares() {
    let cases = r#"if n == 0 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 0 and j == 2
    strategy.exit("x", "a", limit=L)
    strategy.exit("x", "b", limit=L)
if n == 1 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 1 and j == 2
    strategy.exit("x", "a", limit=H)
if n == 1 and j == 3
    strategy.exit("x", "b", limit=H)
if n == 1 and j == 4
    strategy.exit("y", "a", limit=L)
if n == 2 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 2 and j == 2
    strategy.exit("x", "a", limit=H)
if n == 2 and j == 3
    strategy.exit("x", "b", limit=H)
if n == 2 and j == 4
    strategy.exit("y", "b", limit=L)
if n == 3 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 3 and j == 2
    strategy.exit("x", limit=H)
if n == 3 and j == 3
    strategy.exit("x", "b", limit=H)
if n == 3 and j == 4
    strategy.exit("y", "a", limit=L)
if n == 4 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 4 and j == 2
    strategy.exit("x", "a", limit=H)
if n == 4 and j == 3
    strategy.exit("x", limit=H)
if n == 4 and j == 4
    strategy.exit("y", "a", limit=L)
if n == 5 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 5 and j == 2
    strategy.exit("x", "a", limit=H)
if n == 5 and j == 3
    strategy.exit("x", "b", limit=H)
if n == 5 and j == 4
    strategy.cancel("x")
if n == 5 and j == 5
    strategy.exit("y", limit=L)
if n == 6 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 6 and j == 2
    strategy.exit("x", "a", qty=1, limit=L)
if n == 6 and j == 4
    strategy.exit("x", "b", qty=1, limit=L)
if n == 6 and j == 6
    strategy.exit("x", "a", qty=1, limit=L)
if n == 7 and j == 0
    strategy.entry("L", strategy.long, qty=4)
if n == 7 and j == 2
    strategy.exit("x", "L", limit=H)
if n == 7 and j == 3
    strategy.exit("x", "L", limit=L)
    strategy.close("L")
if n == 7 and j == 5
    strategy.entry("L", strategy.long, qty=3)"#;
    assert_eq!(
        run(cases, 8),
        "#0=0 #1=8 #2=8 #3=8 #4=8 #5=0 #6=6 #7=3 || 0:a4-x@3 0:b4-x@3 5:a4-y@6 5:b4-y@6 6:a1-x@3 6:a1-x@5 7:L4-Close entry(s) order L@4"
    );
}

#[test]
fn an_exit_narrowed_or_widened_keeps_its_turn() {
    // `x` holds all four contracts in every block, so `y`, marketable, never gets one.
    let cases = r#"if j == 0 and n >= 0 and n <= 4
    strategy.entry("A", strategy.long, qty=4)
if n == 0 and j == 2
    strategy.exit("x", limit=H)
    strategy.exit("y", "A", limit=L)
if n == 0 and j == 4
    strategy.exit("x", "A", limit=H)
if n == 1 and j == 2
    strategy.exit("x", limit=H)
if n == 1 and j == 3
    strategy.exit("y", "A", limit=L)
if n == 1 and j == 5
    strategy.exit("x", "A", limit=H)
if n == 2 and j == 2
    strategy.exit("x", limit=H)
    strategy.exit("y", "A", limit=L)
if n == 3 and j == 2
    strategy.exit("y", "A", limit=H)
if n == 3 and j == 3
    strategy.exit("x", limit=L)
if n == 3 and j == 5
    strategy.exit("x", "A", limit=L)
if n == 4 and j == 2
    strategy.exit("x", "A", limit=H)
    strategy.exit("y", "A", limit=L)
if n == 4 and j == 4
    strategy.exit("x", limit=H)"#;
    assert_eq!(run(cases, 5), "#0=4 #1=4 #2=4 #3=4 #4=4 ||");
}

/// Each `strategy.close` is an order of the size it was placed with, even where a fill before it
/// has taken what its entry had; a second `close_all` waiting beside one is ignored.
#[test]
fn repeated_closes_sell_what_each_was_placed_with() {
    let cases = r#"if j == 0 and (n == 0 or n == 1 or n == 2 or n == 4 or n == 6)
    strategy.entry("A", strategy.long, qty=4)
    strategy.entry("B", strategy.long, qty=4)
if j == 0 and (n == 3 or n == 5)
    strategy.entry("A", strategy.long, qty=4)
    strategy.entry("B", strategy.long, qty=4)
    strategy.entry("D", strategy.long, qty=4)
if j == 0 and n == 7
    strategy.entry("S", strategy.short, qty=4)
if n == 0 and j == 2
    strategy.close("A")
    strategy.close("A")
if n == 1 and j == 2
    strategy.order("s", strategy.short, qty=4)
    strategy.close("A")
if n == 2 and j == 2
    strategy.order("s", strategy.short, qty=4)
if n == 2 and j == 4
    strategy.close("A")
if n == 3 and j == 2
    strategy.close("A")
    strategy.close("A")
    strategy.close("A")
if n == 4 and j == 2
    strategy.close("A", qty=2)
    strategy.close("A", qty=2)
    strategy.close("A", qty=2)
if n == 5 and j == 2
    strategy.close("A")
    strategy.close("A")
if n == 5 and j == 4
    strategy.close("B")
if n == 6 and j == 2
    strategy.order("s", strategy.short, qty=6)
    strategy.close("A")
if n == 7 and j == 2
    strategy.close_all()
    strategy.order("o", strategy.long, qty=4)
    strategy.close_all()"#;
    assert_eq!(
        run(cases, 8),
        "#0=0 #1=0 #2=4 #3=0 #4=2 #5=4 #6=0 #7=4 || 0:A4-Close entry(s) order A@3 0:B4-Close entry(s) order A@3 1:A4-s@3 1:B4-Close entry(s) order A@3 2:A4-s@3 3:A4-Close entry(s) order A@3 3:B4-Close entry(s) order A@3 3:D4-Close entry(s) order A@3 4:A2-Close entry(s) order A@3 4:A2-Close entry(s) order A@3 4:B2-Close entry(s) order A@3 5:A4-Close entry(s) order A@3 5:B4-Close entry(s) order A@3 6:A4-s@3 6:B2-s@3 6:B2-Close entry(s) order A@3"
    );
}

/// A short closed and opened again on one bar buys back first, so it is flat in between: the old
/// exit is gone, and so is one placed beside those two calls. Another entry staying open changes
/// nothing for an exit naming the closed one; an exit for every entry stays while the position
/// does. A long opens before it closes, is never flat, and keeps its exit.
#[test]
fn an_exit_does_not_outlive_its_entry_between_two_fills() {
    let cases = r#"if j == 0 and (n == 0 or n == 1 or n == 2)
    strategy.entry("A", strategy.short, qty=4)
    strategy.entry("B", strategy.short, qty=4)
if j == 0 and n == 3
    strategy.entry("A", strategy.short, qty=4)
if j == 0 and n == 4
    strategy.entry("A", strategy.long, qty=4)
if j == 2 and n == 0
    strategy.exit("x", "A", limit=L)
if j == 2 and (n == 2 or n == 3)
    strategy.exit("x", limit=L)
if j == 4 and n >= 0 and n <= 3
    strategy.close("A")
    strategy.entry("A", strategy.short, qty=4)
if j == 4 and n == 1
    strategy.exit("z", "A", limit=H)
if j == 6 and (n == 0 or n == 2 or n == 3)
    strategy.exit("y", "A", limit=H)
if j == 4 and n == 4
    strategy.close("A")
    strategy.entry("A", strategy.long, qty=4)
    strategy.exit("x", "A", limit=H)
if j == 6 and n == 4
    strategy.exit("y", "A", limit=L)"#;
    assert_eq!(
        run(cases, 5),
        "#0=-4 #1=-8 #2=-8 #3=0 #4=4 || 0:A-4-Close entry(s) order A@5 0:B-4-y@7 1:A-4-Close entry(s) order A@5 2:A-4-Close entry(s) order A@5 3:A-4-Close entry(s) order A@5 3:A-4-y@7 4:A4-Close entry(s) order A@5"
    );
}

/// A `close` waiting to fill that takes all an entry order bought leaves no `close_all` placed
/// after it, unless an order adding to the position waits too. Taking only a part, even all of
/// what one trade has left, or an entry's whole share in two calls of it each, is what decides.
#[test]
fn a_close_all_is_not_placed_once_an_entry_is_used_up() {
    let cases = r#"if j == 0 and n >= 0 and n <= 8 and n != 1 and n != 4
    strategy.entry("A", strategy.long, qty=n == 0 ? 2 : 4)
    strategy.entry("B", strategy.long, qty=n == 0 ? 6 : 4)
if j == 0 and n == 1
    strategy.entry("A", strategy.long, qty=6)
    strategy.entry("B", strategy.long, qty=2)
if n == 0 and j == 2
    strategy.close("A")
    strategy.close_all()
if n == 1 and j == 2
    strategy.close("B", qty=2)
    strategy.close_all()
if n == 2 and j == 2
    strategy.close("A", qty=3)
    strategy.close_all()
if n == 3 and j == 2
    strategy.close("A", qty=2)
    strategy.close("B", qty=2)
    strategy.close_all()
if j == 0 and n == 4
    strategy.entry("A", strategy.long, qty=4)
    strategy.entry("B", strategy.long, qty=4)
if j == 1 and n == 4
    strategy.entry("A", strategy.long, qty=4)
if n == 4 and j == 3
    strategy.close("A", qty=4)
    strategy.close_all()
if n == 5 and j == 2
    strategy.order("s", strategy.short, qty=1)
    strategy.close("A")
    strategy.close_all()
if n == 6 and j == 2
    strategy.order("s", strategy.short, qty=4)
    strategy.close_all()
if n == 7 and j == 2
    strategy.close("A")
    strategy.close_all()
if n == 7 and j == 4
    strategy.close_all()
if n == 8 and j == 2
    strategy.close("A")
    strategy.close_all()
    strategy.entry("S", strategy.short, qty=3)"#;
    assert_eq!(
        run(cases, 9),
        "#0=6 #1=6 #2=0 #3=0 #4=8 #5=3 #6=4 #7=0 #8=-3 || 0:A2-Close entry(s) order A@3 1:A2-Close entry(s) order B@3 2:A3-Close entry(s) order A@3 3:A2-Close entry(s) order A@3 3:A2-Close entry(s) order B@3 4:A4-Close entry(s) order A@4 5:A1-s@3 5:A3-Close entry(s) order A@3 5:B1-Close entry(s) order A@3 6:A4-s@3 7:A4-Close entry(s) order A@3 8:A4-Close entry(s) order A@3 8:B4-S@3"
    );
}

/// With an order adding to the position waiting, the `close_all` is placed and trades the size the
/// position had. Sells fill after buys, so on a short it buys what the close before it has already
/// bought back, and the waiting short closes that.
#[test]
fn a_close_all_beside_an_entry_keeps_the_size_it_was_placed_with() {
    let cases = r#"if j == 0 and n >= 0 and n <= 2
    strategy.entry("A", strategy.long, qty=4)
    strategy.entry("B", strategy.long, qty=4)
if j == 0 and (n == 3 or n == 4)
    strategy.entry("A", strategy.short, qty=4)
    strategy.entry("B", strategy.short, qty=4)
if n == 0 and j == 2
    strategy.close("A")
    strategy.entry("D", strategy.long, qty=4)
    strategy.close_all()
if n == 1 and j == 2
    strategy.close("A")
    strategy.close_all()
    strategy.entry("D", strategy.long, qty=4)
if n == 2 and j == 2
    strategy.close("A")
    strategy.close_all(comment="p")
    strategy.entry("D", strategy.long, qty=4)
    strategy.close_all(comment="q")
if n == 3 and j == 2
    strategy.close("A", qty=2)
    strategy.entry("D", strategy.short, qty=4)
    strategy.close_all()
if n == 4 and j == 2
    strategy.entry("D", strategy.short, qty=4)
    strategy.close("A")
    strategy.close_all()"#;
    assert_eq!(
        run(cases, 5),
        "#0=0 #1=8 #2=0 #3=-2 #4=0 || 0:A4-Close entry(s) order A@3 1:A4-Close entry(s) order A@3 2:A4-Close entry(s) order A@3 3:A-2-Close entry(s) order A@3 3:Close position order2-D@3 4:A-4-Close entry(s) order A@3 4:Close position order4-D@3"
    );
}

/// An order without a comment, or with an empty one, has its ID where a script reads the comment,
/// and an empty comment for one level of an exit leaves the general one.
#[test]
fn a_trade_without_a_comment_reads_as_its_order_id() {
    let cases = r#"k2 = bar_index - start
if k2 == 0
    strategy.entry("L", strategy.long, qty=4, comment="ec")
    strategy.entry("M", strategy.long, qty=4, comment="")
if k2 == 1
    s += " " + strategy.opentrades.entry_comment(0) + "," + strategy.opentrades.entry_comment(1)
if k2 == 2
    strategy.close("L", comment="cc")
    strategy.close("M")
if k2 == 4 or k2 == 8 or k2 == 12
    strategy.entry("L", strategy.long, qty=4)
if k2 == 6
    strategy.exit("x", "L", limit=L, comment="xc", comment_profit="")
if k2 == 10
    strategy.order("o", strategy.short, qty=4)
if k2 == 14
    strategy.close_all()
if barstate.islast
    for i = 0 to strategy.closedtrades - 1
        s += " " + strategy.closedtrades.entry_comment(i) + ">" + strategy.closedtrades.exit_comment(i)"#;
    assert_eq!(
        run(cases, 0),
        "ec,M ec>cc M>Close entry(s) order M L>xc L>o L>Close position order || 0:L4-Close entry(s) order L@3 0:M4-Close entry(s) order M@3 0:L4-x@7 0:L4-o@1"
    );
}

/// Of the size it was placed with, what the fills before it have taken it opens the other way, as
/// far as the entries still to fill will take it back; with its side already gone too. An entry
/// cut to no contract is none of them.
#[test]
fn a_close_all_opens_what_later_entries_close_again() {
    let cases = r#"if n == 0 and j == 0
    strategy.entry("a", strategy.long, qty=4)
    strategy.entry("b", strategy.long, qty=4)
if n == 0 and j == 2
    strategy.close("a")
    strategy.entry("c", strategy.long, qty=0.5)
    strategy.close_all()
if n >= 1 and n <= 5 and j == 0
    strategy.entry("a", strategy.short, qty=4)
if n == 1 and j == 2
    strategy.close("a")
    strategy.entry("c", strategy.short, qty=4)
    strategy.close_all()
if n == 2 and j == 2
    strategy.order("x", strategy.long, qty=8)
    strategy.entry("c", strategy.short, qty=4)
    strategy.close_all()
if n == 3 and j == 2
    strategy.order("x", strategy.long, qty=4)
    strategy.entry("c", strategy.short, qty=4)
    strategy.close_all()
if n == 4 and j == 2
    strategy.close("a")
    strategy.entry("c", strategy.short, qty=2)
    strategy.close_all()
if n == 5 and j == 2
    strategy.close("a")
    strategy.entry("c", strategy.short, qty=6)
    strategy.close_all()"#;
    assert_eq!(
        run(cases, 6),
        "#0=4 #1=0 #2=0 #3=0 #4=0 #5=-2 || 0:a4-Close entry(s) order a@3 1:a-4-Close entry(s) order a@3 1:Close position order4-c@3 2:a-4-x@3 2:x4-c@3 2:Close position order4-c@3 3:a-4-x@3 3:Close position order4-c@3 4:a-4-Close entry(s) order a@3 4:Close position order2-c@3 5:a-4-Close entry(s) order a@3 5:Close position order4-c@3"
    );
}

/// What is projected for a later entry's size limit is what fills.
#[test]
fn an_entry_after_a_close_all_is_sized_for_what_it_will_leave() {
    let cases = r#"strategy.risk.max_position_size(8)
if n == 0 and j == 0
    strategy.entry("a", strategy.short, qty=4)
    strategy.entry("b", strategy.short, qty=4)
if n == 0 and j == 2
    strategy.close("a")
    strategy.entry("c", strategy.short, qty=4)
    strategy.close_all()
    strategy.entry("d", strategy.short, qty=8)"#;
    assert!(run(cases, 1).starts_with("#0=-8 "));
}

/// Beside a buy on one bar, in either order, `close_all` sells what was held as it was called; under
/// `ANY` it takes the buy too.
#[test]
fn a_close_all_takes_a_same_bar_buy_only_under_any() {
    let cases = r#"if n >= 0 and n <= 3 and j == 0
    strategy.entry("a", strategy.long, qty=3)
if n == 0 and j == 2
    strategy.close_all()
    strategy.order("o", strategy.long, qty=5)
if n == 1 and j == 2
    strategy.order("o", strategy.long, qty=5)
    strategy.close_all()
if n == 2 and j == 2
    strategy.entry("b", strategy.long, qty=5)
    strategy.close_all()
if n == 3 and j == 2
    strategy.close_all()
    strategy.entry("b", strategy.long, qty=5)"#;
    for (declaration, positions) in [
        ("", "#0=5 #1=5 #2=5 #3=5 "),
        (", close_entries_rule=\"ANY\"", "#0=0 #1=0 #2=0 #3=0 "),
    ] {
        let result = run_with(declaration, "", cases, 4);
        assert!(result.starts_with(positions), "{declaration}: {result}");
    }
}
