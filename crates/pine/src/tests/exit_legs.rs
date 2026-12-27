//! The order in which a `strategy.exit` fills on several open entries, as TradingView did it on
//! `BINANCE:BTCUSDT` 1m (27 December 2026). Each fill closes the oldest contracts, so the sizes of
//! the trades tell which entry's came first.

use super::fills::run_with;
use crate::runtime::session::Session;
use std::collections::BTreeMap;

/// The sizes of the trades each group of entries closed: `script group: sizes`.
const RECORDED: &str = include_str!("data/tradingview-exit-legs.log");

/// The names the scripts take the ids of their entries from.
const NAMES: &str = "var names = array.from(\"A\", \"B\", \"C\", \"D\", \"Long\", \"Short\", \"L1\", \
                     \"L2\", \"L3\", \"buy\", \"Buy 1\", \"entry\", \"E10\", \"E11\", \"x\", \
                     \"Trend\", \"a_b\", \"Zz\", \"long\", \"Q7\")";

/// The sizes of the trades `x` closed, by the group of `period` bars their entry is in.
fn closed(session: &Session, period: usize) -> BTreeMap<usize, String> {
    let mut groups: BTreeMap<usize, String> = BTreeMap::new();
    for trade in session.working.broker.closed_trades.iter() {
        if trade.exit_id == "x" {
            let sizes = groups.entry(trade.entry_bar / period).or_default();
            if !sizes.is_empty() {
                sizes.push(' ');
            }
            sizes.push_str(&trade.quantity.to_string());
        }
    }
    groups
}

/// Compares what `script` recorded with what `session` closed.
fn assert_recorded(script: &str, count: usize, session: &Session, period: usize) {
    let closed = closed(session, period);
    let rows: Vec<(usize, &str)> = RECORDED
        .lines()
        .filter_map(|line| line.strip_prefix(script)?.trim_start().split_once(": "))
        .map(|(group, sizes)| (group.parse().unwrap(), sizes))
        .collect();
    assert_eq!(rows.len(), count);
    for (group, sizes) in rows {
        assert_eq!(closed[&group], sizes, "{script} {group}");
    }
}

#[test]
fn an_exit_fills_on_its_entries_in_the_order_of_their_ids_in_the_table() {
    // Four entries, 5, 7, 11 and 17. The exit is called once with all open, or on every bar with
    // another level each time.
    let body = format!(
        "{NAMES}\n\
         k = bar_index % 12\n\
         g = math.floor(bar_index / 12)\n\
         m = g % 4\n\
         id(int i) => names.get((g * 7 + i * (3 + g % 5)) % 20) + \
         (g % 3 == 0 ? \"\" : str.tostring((g * 13 + i) % 40))\n\
         if k == 1\n    strategy.entry(id(0), strategy.long, qty=5)\n\
         if k == 3\n    strategy.entry(id(1), strategy.long, qty=7)\n\
         if k == 5\n    strategy.entry(id(2), strategy.long, qty=11)\n\
         if k == 7\n    strategy.entry(id(3), strategy.long, qty=17)\n\
         last = m == 2 ? 9 : 8\n\
         if m == 0 ? false : m == 3 ? k == 5 : k >= 2 and k < last\n    \
         strategy.exit(\"x\", stop=close * 0.5)\n\
         if k == last\n    strategy.exit(\"x\", stop=close * 2)\n\
         if k == 11\n    strategy.cancel_all()\n    strategy.close_all()"
    );
    let session = run_with("pyramiding=10", &body, &[[100.0; 4]; 48 * 12 + 2]);
    assert_recorded("called", 48, &session, 12);
}

#[test]
fn an_exit_that_stands_fills_on_later_entries_after_the_earlier_ones() {
    // By group: the exit is called on every bar with one level; first with all four open; on every
    // bar, with another level from the seventh; once with two open and again from the seventh.
    // From the 150th group on, two entries of each never fill. They have no place in the table.
    let body = format!(
        "{NAMES}\n\
         var float level = na\n\
         k = bar_index % 24\n\
         g = math.floor(bar_index / 24)\n\
         m = g % 4\n\
         id(int i) => names.get((g * 7 + i * (3 + g % 5)) % 20) + \
         (g % 3 == 0 ? \"\" : str.tostring((g * 13 + i) % 60))\n\
         waiting(int i) => \"u\" + str.tostring(g * 2 + i)\n\
         if k == 0\n    level := close - 20 - (g % 7) * 5\n\
         if k == 1\n    strategy.entry(id(0), strategy.long, qty=5)\n\
         if k == 2\n    strategy.entry(id(1), strategy.long, qty=7)\n\
         if k == 3\n    strategy.entry(id(2), strategy.long, qty=11)\n\
         if k == 4\n    strategy.entry(id(3), strategy.long, qty=17)\n    \
         if g >= 150\n        \
         strategy.entry(waiting(0), strategy.long, qty=1, limit=close * 0.5)\n        \
         strategy.entry(waiting(1), strategy.long, qty=1, limit=close * 0.5)\n\
         if k == 6\n    strategy.cancel(waiting(0))\n    strategy.cancel(waiting(1))\n\
         stop = m == 2 and k >= 6 ? level + syminfo.mintick : level\n\
         if (m == 0 or m == 2 ? k >= 1 : m == 1 ? k >= 6 : k == 3 or k >= 6) and k < 21\n    \
         strategy.exit(\"x\", stop=stop)\n\
         if k == 21\n    strategy.cancel_all()\n    strategy.close_all()"
    );
    let mut bars = vec![[1000.0; 4]; 340 * 24];
    for bar in bars.iter_mut().skip(12).step_by(24) {
        bar[2] = 800.0;
    }
    let session = run_with("pyramiding=10", &body, &bars);
    assert_recorded("standing", 70, &session, 24);
}

#[test]
fn an_exit_fills_on_each_of_several_entries_with_one_id() {
    // Four entries under two or three ids, in every second group also a `strategy.order` of 2.
    let body = format!(
        "{NAMES}\n\
         var patterns = array.from(\"0012\", \"0102\", \"0120\", \"1001\", \"0001\", \"1010\")\n\
         k = bar_index % 12\n\
         g = math.floor(bar_index / 12)\n\
         id(int i) =>\n    \
         int name = int(str.tonumber(str.substring(patterns.get(g % 6), i, i + 1)))\n    \
         names.get((g * 3 + name * 7) % 20)\n\
         if k == 1\n    strategy.entry(id(0), strategy.long, qty=5)\n\
         if k == 3\n    strategy.entry(id(1), strategy.long, qty=7)\n\
         if k == 5\n    strategy.entry(id(2), strategy.long, qty=11)\n\
         if k == 7\n    strategy.entry(id(3), strategy.long, qty=17)\n\
         if k == 8 and g % 2 == 1\n    strategy.order(\"o\", strategy.long, qty=2)\n\
         if k == 8 + g % 2\n    strategy.exit(\"x\", stop=close * 2)\n\
         if k == 11\n    strategy.cancel_all()\n    strategy.close_all()"
    );
    let session = run_with("pyramiding=10", &body, &[[100.0; 4]; 60 * 12 + 2]);
    assert_recorded("repeated", 60, &session, 12);
}

#[test]
fn an_exit_that_waits_for_its_entries_fills_in_the_order_they_opened() {
    // Three of the four are still pending as the exit is called. By their ids it would be another
    // order: `B` comes before `Long`.
    let body = "if bar_index == 0\n    strategy.entry(\"x\", strategy.long, qty=5)\n\
                if bar_index == 2\n    \
                strategy.entry(\"Long\", strategy.long, qty=7)\n    \
                strategy.entry(\"B\", strategy.long, qty=11)\n    \
                strategy.entry(\"A\", strategy.long, qty=17)\n    \
                strategy.exit(\"x\", stop=10)";
    let mut bars = vec![[15.0; 4]; 7];
    bars[5][2] = 5.0;
    let session = run_with("pyramiding=10", body, &bars);
    assert_eq!(closed(&session, 7)[&0], "5 7 11 17");
}

#[test]
fn an_exit_counts_from_the_opening_of_an_entry_it_was_called_before() {
    // Everything is called on one bar, `A` 3 first. All levels are the same in the end.
    for (calls, expected) in [
        // The short's stop stands before the exit has anything to close.
        (
            "strategy.exit('x', stop=9)\n    strategy.entry('S', strategy.short, qty=1, stop=9)",
            "3>S",
        ),
        // Of several exits the first called goes first, changed since or not.
        (
            "strategy.exit('y', qty=1, stop=4)\n    strategy.exit('x', qty=2, stop=9)\n    \
             strategy.exit('y', qty=1, stop=9)",
            "1>y 2>x",
        ),
        (
            "strategy.exit('y', qty=1, stop=9)\n    strategy.exit('x', qty=2, stop=9)",
            "1>y 2>x",
        ),
    ] {
        let body = format!(
            "if bar_index == 0\n    strategy.entry('A', strategy.long, qty=3)\n    {calls}"
        );
        let mut bars = vec![[15.0; 4]; 5];
        bars[3][2] = 5.0;
        let session = run_with("pyramiding=10", &body, &bars);
        let trades = session.working.broker.closed_trades.iter();
        let closed: Vec<String> = trades
            .map(|trade| format!("{}>{}", trade.quantity, trade.exit_id))
            .collect();
        assert_eq!(closed.join(" "), expected, "{calls}");
    }
}
