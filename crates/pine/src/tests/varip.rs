//! `varip` on a realtime bar: what survives the ticks that roll back, per call site, in an object's
//! field and behind a reference. Driven through `ExecutionController` like a chart does: a history,
//! then a live bar updated twice and closed.

use std::collections::HashMap;

use crate::compiler::{LibraryResolver, NoLibraries};
use crate::fixtures::{bars, limits, symbol};
use crate::runtime::execution::ExecutionController;
use degenview_market_core::Kline;

const HISTORY: usize = 3;

/// The last value of every plot after the history and after each of the live bar's three
/// executions: its first tick, a changed tick and its close.
pub(super) fn live_bar(source: &str) -> Vec<Vec<f64>> {
    live_bar_with(source, &NoLibraries)
}

/// `live_bar` for a script that imports libraries.
fn live_bar_with(source: &str, libraries: &dyn LibraryResolver) -> Vec<Vec<f64>> {
    live_bars(source, 1, libraries)
}

/// `live_bar` over `count` realtime bars, one after the other.
pub(super) fn live_bars(
    source: &str,
    count: usize,
    libraries: &dyn LibraryResolver,
) -> Vec<Vec<f64>> {
    live_candles(source, bars(HISTORY + count, 60_000), libraries)
}

/// `live_bars` over the chart's own `candles`: all but the first three run live.
pub(super) fn live_candles(
    source: &str,
    candles: Vec<Kline>,
    libraries: &dyn LibraryResolver,
) -> Vec<Vec<f64>> {
    live_run(source, candles, libraries).0
}

/// `live_candles`, with the controller as the run left it.
pub(super) fn live_run(
    source: &str,
    mut candles: Vec<Kline>,
    libraries: &dyn LibraryResolver,
) -> (Vec<Vec<f64>>, ExecutionController) {
    let source = format!("//@version=6\nindicator(\"T\")\n{source}");
    let lives = candles.split_off(HISTORY);
    let mut controller = ExecutionController::new(
        &source,
        HashMap::new(),
        symbol(),
        None,
        limits(),
        libraries,
        None,
        None,
    )
    .expect("valid script")
    // As the chart does: candles with gaps do not tell their own length.
    .with_timeframe(degenview_market_core::Timeframe::MINUTE_1);
    let last = |update: &crate::runtime::execution::ExecutionUpdate| -> Vec<f64> {
        assert!(update.error.is_none(), "{:?}", update.error);
        update
            .output
            .plots
            .iter()
            .map(|plot| plot.values.last().copied().flatten().expect("a value"))
            .collect()
    };
    let mut seen = vec![last(&controller.update(
        &candles,
        None,
        candles[HISTORY - 1].close_time,
    ))];
    let mut snapshot = candles;
    for live in lives {
        snapshot.push(live.clone());
        seen.push(last(&controller.update(
            &snapshot,
            None,
            live.open_time + 10_000,
        )));
        let mut changed = live.clone();
        changed.close *= 1.001;
        *snapshot.last_mut().expect("live bar") = changed;
        seen.push(last(&controller.update(
            &snapshot,
            None,
            live.open_time + 20_000,
        )));
        seen.push(last(&controller.update(&snapshot, None, live.close_time)));
    }
    (seen, controller)
}

#[test]
fn a_varip_local_in_a_function_counts_per_call_site_through_the_ticks() {
    let seen = live_bar(
        "count() =>\n    varip int n = 0\n    n += 1\n    n\n\
         plot(count())\n\
         plot(count() * 10)",
    );
    // Three bars, then the live bar's three executions: each site keeps its own count, and the
    // count is not rolled back between ticks.
    assert_eq!(
        seen,
        [
            vec![3.0, 30.0],
            vec![4.0, 40.0],
            vec![5.0, 50.0],
            vec![6.0, 60.0]
        ]
    );
}

#[test]
fn a_functions_block_first_run_on_the_live_bar_initializes_its_var_and_varip() {
    let seen = live_bar(
        "f() =>\n    r = 0\n    if bar_index == 3\n        var int n = 10\n        n += 1\n        r := n\n    r\n\
         g() =>\n    r = 0\n    if bar_index == 3\n        varip int n = 10\n        n += 1\n        r := n\n    r\n\
         plot(f())\n\
         plot(g())",
    );
    // The block does not run in the history. On the live bar `var` is rolled back to uninitialized
    // before each execution, `varip` keeps counting.
    assert_eq!(
        seen,
        [
            vec![0.0, 0.0],
            vec![11.0, 11.0],
            vec![11.0, 12.0],
            vec![11.0, 13.0]
        ]
    );
}

#[test]
fn a_var_and_a_varip_named_like_a_builtin_behave_as_any_other_on_ticks() {
    let seen = live_bar(
        "var second = 0\nsecond += 1\n\
         varip minute = 0\nminute += 1\n\
         plot(second)\nplot(minute)",
    );
    assert_eq!(
        seen,
        [
            vec![3.0, 3.0],
            vec![4.0, 4.0],
            vec![4.0, 5.0],
            vec![4.0, 6.0]
        ]
    );
}

#[test]
fn a_global_varip_and_a_function_local_of_the_same_name_stay_apart() {
    let seen = live_bar(
        "varip int n = 0\n\
         n += 1\n\
         f() =>\n    int n = 100\n    n += 1\n    n\n\
         plot(n)\n\
         plot(f())",
    );
    assert_eq!(
        seen,
        [
            vec![3.0, 101.0],
            vec![4.0, 101.0],
            vec![5.0, 101.0],
            vec![6.0, 101.0]
        ]
    );
}

#[test]
fn a_varip_field_keeps_its_value_through_the_ticks_and_the_other_fields_roll_back() {
    let seen = live_bar(
        "type Counter\n    varip int hits = 0\n    int per_bar = 0\n\
         var Counter c = Counter.new()\n\
         c.hits += 1\n\
         c.per_bar += 1\n\
         plot(c.hits)\n\
         plot(c.per_bar)",
    );
    assert_eq!(
        seen,
        [
            vec![3.0, 3.0],
            // `hits` goes on counting; `per_bar` restarts from the committed 3 on every tick.
            vec![4.0, 4.0],
            vec![5.0, 4.0],
            vec![6.0, 4.0]
        ]
    );
}

#[test]
fn a_varip_array_keeps_what_was_pushed_on_earlier_ticks() {
    let seen = live_bar(
        "varip array<int> a = array.new<int>()\n\
         array.push(a, bar_index)\n\
         plot(array.size(a))",
    );
    assert_eq!(seen, [vec![3.0], vec![4.0], vec![5.0], vec![6.0]]);
}

#[test]
fn an_array_that_is_not_varip_rolls_back_on_every_tick() {
    let seen = live_bar(
        "var array<int> a = array.new<int>()\n\
         array.push(a, bar_index)\n\
         plot(array.size(a))",
    );
    assert_eq!(seen, [vec![3.0], vec![4.0], vec![4.0], vec![4.0]]);
}

#[test]
fn an_array_made_on_a_tick_that_rolls_back_does_not_alias_a_later_one() {
    // Each tick makes a plain array too; the varip one must keep its own contents and not pick up
    // the plain array's handle.
    let seen = live_bar(
        "varip array<int> kept = array.new<int>()\n\
         array<int> scratch = array.new<int>()\n\
         array.push(scratch, 7)\n\
         array.push(scratch, 8)\n\
         array.push(kept, 1)\n\
         plot(array.size(kept))\n\
         plot(array.size(scratch))",
    );
    assert_eq!(
        seen,
        [
            vec![3.0, 2.0],
            vec![4.0, 2.0],
            vec![5.0, 2.0],
            vec![6.0, 2.0]
        ]
    );
}

#[test]
fn a_varip_field_of_an_imported_type_keeps_its_value_through_the_ticks() {
    struct Library;
    impl LibraryResolver for Library {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Mine/1").then(|| {
                "//@version=6\nlibrary(\"Mine\")\n\
                 export type Counter\n    varip int hits = 0\n    int per_bar = 0\n"
                    .to_owned()
            })
        }
    }
    let seen = live_bar_with(
        "import user/Mine/1 as mine\n\
         var c = mine.Counter.new()\n\
         c.hits += 1\n\
         c.per_bar += 1\n\
         plot(c.hits)\n\
         plot(c.per_bar)",
        &Library,
    );
    assert_eq!(
        seen,
        [
            vec![3.0, 3.0],
            vec![4.0, 4.0],
            vec![5.0, 4.0],
            vec![6.0, 4.0]
        ]
    );
}

#[test]
fn an_array_held_by_an_object_in_a_varip_array_keeps_what_was_pushed_on_earlier_ticks() {
    let seen = live_bar(
        "type Row\n    array<int> items\n\
         varip array<Row> outer = array.new<Row>()\n\
         if array.size(outer) == 0\n    array.push(outer, Row.new(array.new<int>()))\n\
         array.push(array.get(outer, 0).items, bar_index)\n\
         plot(array.size(array.get(outer, 0).items))",
    );
    assert_eq!(seen, [vec![3.0], vec![4.0], vec![5.0], vec![6.0]]);
}

#[test]
fn an_array_made_on_a_tick_and_held_by_an_object_in_a_varip_array_survives_the_rollback() {
    let seen = live_bar(
        "type Row\n    array<int> items\n\
         varip array<Row> outer = array.new<Row>()\n\
         if barstate.isrealtime and array.size(outer) == 0\n    array.push(outer, Row.new(array.new<int>()))\n\
         if array.size(outer) > 0\n    array.push(array.get(outer, 0).items, 1)\n\
         plot(array.size(outer))\n\
         plot(array.size(outer) > 0 ? array.size(array.get(outer, 0).items) : 0)",
    );
    assert_eq!(
        seen,
        [
            vec![0.0, 0.0],
            vec![1.0, 1.0],
            vec![1.0, 2.0],
            vec![1.0, 3.0]
        ]
    );
}

#[test]
fn an_array_held_by_a_varip_field_keeps_what_was_pushed_on_earlier_ticks() {
    let seen = live_bar(
        "type Box\n    varip array<int> items\n\
         var Box b = Box.new(array.new<int>())\n\
         array.push(b.items, bar_index)\n\
         plot(array.size(b.items))",
    );
    assert_eq!(seen, [vec![3.0], vec![4.0], vec![5.0], vec![6.0]]);
}

#[test]
fn varip_references_that_point_at_each_other_do_not_loop() {
    let seen = live_bar(
        "type Node\n    varip Node other = na\n    varip int hits = 0\n\
         var Node a = Node.new()\n\
         a.other := a\n\
         a.hits += 1\n\
         plot(a.other.hits)",
    );
    assert_eq!(seen, [vec![3.0], vec![4.0], vec![5.0], vec![6.0]]);
}

/// A type holding a count and an array, and a function that moves both, for the tests below.
const HELD: &str = "type H\n    array<int> items\n    int n = 0\n\
    h() => H.new(array.new_int(1, 0), 0)\n\
    bump(H x) =>\n    x.n += 1\n    x.items.set(0, x.items.get(0) + 1)\n";

/// Asserts that `x` goes on counting through the live bar's executions (3 bars, then 4, 5, 6).
fn assert_kept(seen: &[Vec<f64>], plot: usize) {
    let counts: Vec<f64> = seen.iter().map(|row| row[plot]).collect();
    assert_eq!(counts, [3.0, 4.0, 5.0, 6.0], "plot {plot} is kept");
}

/// Asserts that every execution of the live bar starts again from the confirmed 3.
fn assert_rolled_back(seen: &[Vec<f64>], plot: usize) {
    let counts: Vec<f64> = seen.iter().map(|row| row[plot]).collect();
    assert_eq!(counts, [3.0, 4.0, 4.0, 4.0], "plot {plot} rolls back");
}

/// TradingView (2026-12-02, #967): `varip` on a variable keeps which object it names, not what
/// the object's own fields hold, whatever the depth.
#[test]
fn the_plain_fields_of_an_object_a_varip_variable_holds_roll_back() {
    let seen = live_bar(&format!(
        "{HELD}type O\n    H inner\n    int n = 0\n\
         varip whole = h()\n\
         bump(whole)\n\
         varip other = h()\n\
         other.n += 1\n\
         varip o = O.new(h())\n\
         o.n += 1\n\
         bump(o.inner)\n\
         plot(whole.items.get(0))\nplot(whole.n)\nplot(other.n)\n\
         plot(o.n)\nplot(o.inner.n)\nplot(o.inner.items.get(0))"
    ));
    for plot in 0..6 {
        assert_rolled_back(&seen, plot);
    }
}

/// TradingView: an object in a `varip` array, map or matrix keeps everything, and so does what
/// hangs under it. A plain variable or a loop naming it changes nothing.
#[test]
fn an_object_in_a_varip_collection_keeps_its_fields() {
    let seen = live_bar(&format!(
        "{HELD}type O\n    H inner\n\
         varip rows = array.from(h())\n\
         named = rows.get(0)\n\
         bump(named)\n\
         varip walked = array.from(h())\n\
         for row in walked\n    bump(row)\n\
         varip byName = map.new<string, H>()\n\
         if not byName.contains(\"a\")\n    byName.put(\"a\", h())\n\
         bump(byName.get(\"a\"))\n\
         varip grid = matrix.new<H>(1, 1)\n\
         if na(grid.get(0, 0))\n    grid.set(0, 0, h())\n\
         bump(grid.get(0, 0))\n\
         varip nested = array.from(O.new(h()))\n\
         bump(nested.get(0).inner)\n\
         plot(rows.get(0).n)\nplot(rows.get(0).items.get(0))\n\
         plot(walked.get(0).n)\nplot(byName.get(\"a\").n)\n\
         plot(grid.get(0, 0).n)\nplot(nested.get(0).inner.items.get(0))"
    ));
    for plot in 0..6 {
        assert_kept(&seen, plot);
    }
}

/// TradingView (2026-12-03): an object that was put in a `varip` array stays kept while the script
/// writes it through the array, also when a `varip` variable (at its declaration or later) or a
/// `var` names it. Writing through such a name rolls it back there, which is not matched.
#[test]
fn a_name_given_to_a_varip_collections_object_does_not_roll_it_back() {
    let seen = live_bar(&format!(
        "{HELD}varip a = array.from(h())\n\
         varip atDeclaration = a.get(0)\n\
         varip b = array.from(h())\n\
         varip H later = na\n\
         if bar_index == 1\n    later := b.get(0)\n\
         varip c = array.from(h())\n\
         var H byVar = na\n\
         if bar_index == 1\n    byVar := c.get(0)\n\
         varip d = array.from(h())\n\
         var inArray = array.new<H>()\n\
         if bar_index == 1\n    inArray.push(d.get(0))\n\
         bump(a.get(0))\nbump(b.get(0))\nbump(c.get(0))\nbump(d.get(0))\n\
         plot(a.get(0).n)\nplot(b.get(0).n)\nplot(c.get(0).n)\nplot(d.get(0).n)"
    ));
    for plot in 0..4 {
        assert_kept(&seen, plot);
    }
}

/// TradingView: an object assigned to a `varip` variable after its declaration rolls back like one
/// the declaration made.
#[test]
fn an_object_a_varip_variable_is_given_later_rolls_back() {
    let seen = live_bar(&format!(
        "{HELD}varip H made = na\n\
         if bar_index == 0\n    made := h()\n\
         var source = h()\n\
         varip H taken = na\n\
         if bar_index == 0\n    taken := source\n\
         bump(made)\nbump(taken)\n\
         plot(made.n)\nplot(taken.items.get(0))"
    ));
    assert_rolled_back(&seen, 0);
    assert_rolled_back(&seen, 1);
}

/// TradingView: a `varip` field holding an object keeps which one, as a `varip` variable does.
#[test]
fn the_plain_fields_of_an_object_in_a_varip_field_roll_back() {
    let seen = live_bar(&format!(
        "{HELD}type B\n    varip H kept\n\
         var b = B.new(h())\n\
         bump(b.kept)\n\
         plot(b.kept.n)\nplot(b.kept.items.get(0))"
    ));
    assert_rolled_back(&seen, 0);
    assert_rolled_back(&seen, 1);
}

/// TradingView: a `chart.point` held by a `varip` variable keeps its fields; behind a plain field
/// of a `varip` object it rolls back with that field.
#[test]
fn a_chart_point_keeps_its_fields_only_where_varip_names_it() {
    let seen = live_bar(
        "type P\n    chart.point pt\n\
         varip named = chart.point.new(0, 0, 0.0)\n\
         named.price += 1\n\
         varip behind = P.new(chart.point.new(0, 0, 0.0))\n\
         behind.pt.price += 1\n\
         plot(named.price)\nplot(behind.pt.price)",
    );
    assert_kept(&seen, 0);
    assert_rolled_back(&seen, 1);
}

/// TradingView: an object made on a tick lives on through that bar's ticks, and rolls back like
/// any other once a bar has confirmed it.
#[test]
fn an_object_made_on_a_tick_keeps_its_fields_until_the_bar_confirms() {
    let seen = live_bar(&format!(
        "{HELD}varip H r = na\n\
         if barstate.isrealtime and na(r)\n    r := h()\n\
         if not na(r)\n    bump(r)\n\
         plot(na(r) ? 0 : r.n)\nplot(na(r) ? 0 : r.items.get(0))"
    ));
    assert_eq!(seen, [[0.0, 0.0], [1.0, 1.0], [2.0, 2.0], [3.0, 3.0]]);
}

/// TradingView (2026-12-03): what a `var` or `varip` slice writes into an array in a plain field
/// of a `varip` object is kept from tick to tick, also where the script reads the field's size.
/// A slice made anew on each execution rolls back with the object.
#[test]
fn a_lasting_slice_keeps_its_writes_into_a_varip_objects_field() {
    let seen = live_bar(&format!(
        "{HELD}varip a = h()\n\
         var byVar = a.items.slice(0, 1)\n\
         byVar.set(0, byVar.get(0) + 1)\n\
         varip b = h()\n\
         varip byVarip = b.items.slice(0, 1)\n\
         sized = b.items.size()\n\
         byVarip.set(0, byVarip.get(0) + 1)\n\
         varip c = h()\n\
         remade = c.items.slice(0, 1)\n\
         remade.set(0, remade.get(0) + 1)\n\
         plot(byVar.get(0))\nplot(byVarip.get(0))\nplot(remade.get(0))"
    ));
    assert_kept(&seen, 0);
    assert_kept(&seen, 1);
    assert_rolled_back(&seen, 2);
}

/// A lasting slice an object's field holds counts as one a variable names.
#[test]
fn a_lasting_slice_in_a_field_keeps_its_writes_too() {
    let seen = live_bar(&format!(
        "{HELD}type Window\n    array<int> view\n\
         varip a = h()\n\
         var window = Window.new(a.items.slice(0, 1))\n\
         window.view.set(0, window.view.get(0) + 1)\n\
         plot(window.view.get(0))"
    ));
    assert_kept(&seen, 0);
}

/// An object nothing holds any more is in the state until it is swept: its slice is not lasting.
#[test]
fn a_slice_an_earlier_executions_object_held_does_not_count() {
    let seen = live_bar(&format!(
        "{HELD}type Window\n    array<int> view\n\
         varip a = h()\n\
         window = Window.new(a.items.slice(0, 1))\n\
         window.view.set(0, window.view.get(0) + 1)\n\
         plot(window.view.get(0))"
    ));
    assert_rolled_back(&seen, 0);
}

/// A type an object made on a tick holds another by, for the tests of who held it first.
const HOLDERS: &str = "type W\n    H held\ntype L\n    array<int> items\ntype D\n    W inner\n";

/// Asserts what `plot` read after the history and after each execution of the live bars.
fn assert_reads(seen: &[Vec<f64>], plot: usize, expected: &[f64]) {
    let read: Vec<f64> = seen.iter().map(|row| row[plot]).collect();
    assert_eq!(read, expected, "plot {plot}");
}

/// TradingView (2026-12-03, #1027): an object a `var` held first rolls back, also where something
/// made on a tick and kept by `varip` holds it: another object, an array, or one two deep. Which
/// of the two the script writes through makes no difference.
#[test]
fn a_var_object_rolls_back_whatever_a_tick_puts_it_in() {
    let seen = live_bar(&format!(
        "{HELD}{HOLDERS}live = barstate.isrealtime\n\
         var a = h()\nvarip W wa = na\nif live and na(wa)\n    wa := W.new(a)\n\
         if live\n    bump(wa.held)\n\
         var b = h()\nvarip array<H> wb = na\nif live and na(wb)\n    wb := array.from(b)\n\
         if live\n    bump(wb.get(0))\n\
         var c = h()\nvarip D wc = na\nif live and na(wc)\n    wc := D.new(W.new(c))\n\
         if live\n    bump(wc.inner.held)\n\
         var d = h()\nvarip W wd = na\nif live and na(wd)\n    wd := W.new(d)\n\
         if live\n    bump(d)\n\
         plot(a.n)\nplot(a.items.get(0))\nplot(b.n)\nplot(c.n)\nplot(d.n)\n\
         plot(na(wd) ? 0 : wd.held.n)"
    ));
    for plot in 0..6 {
        assert_reads(&seen, plot, &[0.0, 1.0, 1.0, 1.0]);
    }
}

/// TradingView (#1027): so does one a `varip` variable named first.
#[test]
fn an_object_a_varip_variable_named_rolls_back_in_what_a_tick_made() {
    let seen = live_bar(&format!(
        "{HELD}{HOLDERS}varip a = h()\nvarip W wa = na\n\
         if barstate.isrealtime and na(wa)\n    wa := W.new(a)\n\
         if barstate.isrealtime\n    bump(wa.held)\n\
         plot(a.n)\nplot(a.items.get(0))"
    ));
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 1.0, 1.0, 1.0]);
    }
}

/// TradingView (#1027): and one a `var` array held, in a copy of that array a tick made. It stays
/// the `var`'s on the bars after, when the copy is no longer new.
#[test]
fn a_var_arrays_object_rolls_back_in_a_copy_a_tick_made() {
    let seen = live_bars(
        &format!(
            "{HELD}var v = array.from(h())\nvarip array<H> c = na\n\
             if barstate.isrealtime and na(c)\n    c := v.copy()\n\
             if barstate.isrealtime\n    bump(c.get(0))\n\
             plot(v.get(0).n)\nplot(v.get(0).items.get(0))"
        ),
        2,
        &NoLibraries,
    );
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    }
}

/// The same where the close, not a tick, puts the `var`'s object in a `varip` array: the bars
/// after see an object that was there before the array had it. Follows from the rule, not measured.
#[test]
fn a_var_object_put_in_a_varip_array_at_a_close_still_rolls_back() {
    let seen = live_bars(
        &format!(
            "{HELD}var a = h()\nvarip r = array.new<H>()\n\
             if barstate.isrealtime and barstate.isconfirmed and r.size() == 0\n    r.push(a)\n\
             if r.size() > 0\n    bump(r.get(0))\n\
             plot(a.n)\nplot(a.items.get(0))"
        ),
        2,
        &NoLibraries,
    );
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0]);
    }
}

/// TradingView (2026-12-27): an object a `varip` array held first is the `var`'s once a bar began
/// with only the `var` holding it, also when the array gets it back.
#[test]
fn an_object_only_a_var_held_for_a_bar_is_no_longer_the_varips() {
    let seen = live_bars(
        &format!(
            "{HELD}varip r = array.from(h())\nvar H aside = na\n\
             if barstate.isconfirmed and bar_index == 3\n    aside := r.pop()\n\
             if barstate.isconfirmed and bar_index == 4\n    r.push(aside)\n\
             if bar_index >= 5\n    bump(r.get(0))\n\
             plot(r.size() > 0 ? r.get(0).n : -1)"
        ),
        4,
        &NoLibraries,
    );
    let (empty, back) = ([0.0, 0.0, 0.0, -1.0], [-1.0, -1.0, 0.0]);
    let bumped = [1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
    assert_reads(&seen, 0, &[&empty[..], &back, &bumped].concat());
}

/// TradingView (2026-12-27): an object only a `var` slice leads to is the `var`'s as well, and an
/// unrelated `varip` slice of a `var` array does not make the array the `varip`'s.
#[test]
fn slices_do_not_change_who_held_a_thing_first() {
    let seen = live_bars(
        &format!(
            "{HELD}{HOLDERS}live = barstate.isrealtime\n\
             var s = array.from(h()).slice(0, 1)\nvarip array<H> ws = na\n\
             if live and na(ws)\n    ws := array.from(s.get(0))\n\
             if live\n    bump(ws.get(0))\n\
             var v = array.new_int(1, 0)\nvarip view = v.slice(0, 1)\nvarip L wv = na\n\
             if live and na(wv)\n    wv := L.new(v)\n\
             if live\n    wv.items.set(0, wv.items.get(0) + 1)\n\
             plot(s.get(0).n)\nplot(s.get(0).items.get(0))\nplot(v.get(0))\nplot(view.get(0))"
        ),
        2,
        &NoLibraries,
    );
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    }
    for plot in 2..4 {
        assert_reads(&seen, plot, &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
}

/// TradingView (2026-12-27): a `chart.point` a `var` held first rolls back for a `varip` variable
/// that names it as well.
#[test]
fn a_var_chart_point_rolls_back_once_varip_names_it_too() {
    let seen = live_bars(
        "var p = chart.point.new(0, 0, 1.0)\nvarip chart.point q = na\n\
         if barstate.isrealtime\n    q := p\n    q.price += 1\n\
         plot(p.price)\nplot(na(q) ? 1 : q.price)",
        2,
        &NoLibraries,
    );
    for plot in 0..2 {
        assert_reads(&seen, plot, &[1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0]);
    }
}

/// TradingView (2026-12-27): a `var` matrix a tick gives to a `varip` name comes apart from it, and
/// so does a `var` array a tick puts in a `varip` field.
#[test]
fn a_var_collection_comes_apart_from_a_varip_name_or_field() {
    let seen = live_bars(
        "type F\n    varip array<int> items\n\
         live = barstate.isrealtime\n\
         var mx = matrix.new<int>(1, 1, 0)\nvarip matrix<int> mz = na\n\
         if live and na(mz)\n    mz := mx\n\
         if live\n    mz.set(0, 0, mz.get(0, 0) + 1)\n\
         var b = array.new_int(1, 0)\nvar f = F.new(na)\n\
         if live and na(f.items)\n    f.items := b\n\
         if live\n    f.items.set(0, f.items.get(0) + 1)\n\
         plot(mx.get(0, 0))\nplot(b.get(0))\n\
         plot(na(mz) ? 0 : mz.get(0, 0))\nplot(na(f.items) ? 0 : f.items.get(0))",
        2,
        &NoLibraries,
    );
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
    for plot in 2..4 {
        assert_reads(&seen, plot, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    }
}

/// TradingView (#1027): a `var` array, or one in a field of a `var` object, that something made on
/// a tick holds directly comes apart from it: the first tick's write is seen, the later ones only
/// by the holder.
#[test]
fn a_var_array_comes_apart_from_what_a_tick_put_it_in() {
    let seen = live_bar(&format!(
        "{HELD}{HOLDERS}add(array<int> x) => x.set(0, x.get(0) + 1)\n\
         live = barstate.isrealtime\n\
         var v = array.new_int(1, 0)\nvarip L wv = na\nif live and na(wv)\n    wv := L.new(v)\n\
         if live\n    add(wv.items)\n\
         var o = h()\nvarip L wo = na\nif live and na(wo)\n    wo := L.new(o.items)\n\
         if live\n    add(wo.items)\n\
         plot(v.get(0))\nplot(o.items.get(0))\n\
         plot(na(wv) ? 0 : wv.items.get(0))\nplot(na(wo) ? 0 : wo.items.get(0))"
    ));
    for plot in 0..2 {
        assert_reads(&seen, plot, &[0.0, 1.0, 0.0, 0.0]);
    }
    for plot in 2..4 {
        assert_reads(&seen, plot, &[0.0, 1.0, 2.0, 3.0]);
    }
}

/// TradingView (#1027): an object a `varip` array held first stays kept wherever ticks put it: in
/// another object or array, in a copy of the array made once or on every tick, or moved out of it.
/// One a tick made is kept as well.
#[test]
fn an_object_a_varip_array_held_first_stays_kept() {
    let seen = live_bar(&format!(
        "{HELD}{HOLDERS}live = barstate.isrealtime\nvarip int ticks = 0\nif live\n    ticks += 1\n\
         varip a = array.from(h())\nvarip W wa = na\nif ticks == 1\n    wa := W.new(a.get(0))\n\
         if live\n    bump(wa.held)\n\
         varip b = array.from(h())\nvarip array<H> wb = na\n\
         if ticks == 1\n    wb := array.from(b.get(0))\n\
         if live\n    bump(wb.get(0))\n\
         varip c = array.from(h())\nif ticks == 1\n    c := c.copy()\n\
         if live\n    bump(c.get(0))\n\
         varip d = array.from(h())\nif live\n    d := d.copy()\n    bump(d.get(0))\n\
         varip e = array.from(h())\nvarip W we = na\n\
         if ticks == 1\n    we := W.new(e.get(0))\n    e.clear()\n\
         if live\n    bump(we.held)\n\
         varip W made = na\nif ticks == 1\n    made := W.new(h())\n\
         if live\n    bump(made.held)\n\
         plot(a.get(0).n)\nplot(b.get(0).n)\nplot(c.get(0).n)\nplot(d.get(0).n)\n\
         plot(na(we) ? 0 : we.held.n)\nplot(na(made) ? 0 : made.held.n)"
    ));
    for plot in 0..6 {
        assert_reads(&seen, plot, &[0.0, 1.0, 2.0, 3.0]);
    }
}

/// TradingView, `BINANCE:BTCUSDT` 1m, 27 December 2026, over two live bars of 9 and 45 ticks: what
/// decides on the first live bar decides on the next one too.
#[test]
fn who_held_a_thing_first_still_decides_on_the_next_bar() {
    let seen = live_bars(
        &format!(
            "{HELD}live = barstate.isrealtime\n\
         var v = array.from(h())\nvarip array<H> c = na\nif live and na(c)\n    c := v.copy()\n\
         var a = array.new_int(1, 0)\nvarip array<int> q = na\nif live and na(q)\n    q := a\n\
         var m = map.new<string, int>()\nvarip map<string, int> mq = na\n\
         if live and na(mq)\n    mq := m\n\
         var s = array.from(h()).slice(0, 1)\n\
         varip r1 = array.from(h())\nvar n1 = r1.get(0)\n\
         varip r2 = array.from(h())\nvar k2 = array.from(r2.get(0))\n\
         var H o = h()\nvarip array<H> w = na\nif live and na(w)\n    w := array.from(o)\n\
         if live\n    bump(c.get(0))\n    q.set(0, q.get(0) + 1)\n\
         \x20   mq.put(\"k\", (na(mq.get(\"k\")) ? 0 : mq.get(\"k\")) + 1)\n    bump(s.get(0))\n    bump(r1.get(0))\n\
         \x20   bump(r2.get(0))\n    bump(w.get(0))\n\
         plot(v.get(0).n)\nplot(s.get(0).n)\nplot(o.n)\n\
         plot(a.get(0))\nplot(nz(m.get(\"k\")))\n\
         plot(na(q) ? 0 : q.get(0))\nplot(na(mq) ? 0 : nz(mq.get(\"k\")))\n\
         plot(r1.get(0).n)\nplot(r2.get(0).n)\n\
         plot(v.get(0).items.get(0))\nplot(s.get(0).items.get(0))\nplot(o.items.get(0))"
        ),
        2,
        &NoLibraries,
    );
    // An object a `var` led to first: one write a bar counts, and its
    // array goes with it (measured for `o`).
    for plot in [0, 1, 2, 9, 10, 11] {
        assert_reads(&seen, plot, &[0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    }
    // A `var`'s own array and map, apart from what the ticks go on writing.
    for plot in 3..5 {
        assert_reads(&seen, plot, &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    }
    // Those, and an object that a `varip` array held first while a `var` names it unused.
    for plot in 5..9 {
        assert_reads(&seen, plot, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    }
}

#[test]
fn a_var_loop_filled_on_the_live_bar_is_rolled_back_with_the_tick() {
    // No pass finishes before the live bar. There the first tick fills both; `var` is rolled back
    // and filled again by each tick, `varip` keeps the first tick's value.
    let seen = live_bar(
        "var int tries = 0\n\
         var a = for i = 0 to 2\n    tries += 1\n    if bar_index < 3\n        break\n    close\n\
         varip b = for i = 0 to 2\n    if bar_index < 3\n        break\n    close\n\
         plot(nz(a))\nplot(tries)\nplot(nz(b))",
    );
    let live = bars(HISTORY + 1, 60_000)[HISTORY].close;
    let changed = live * 1.001;
    assert_eq!(
        seen,
        [
            vec![0.0, 3.0, 0.0],
            vec![live, 4.0, live],
            vec![changed, 4.0, live],
            vec![changed, 4.0, live]
        ]
    );
}

#[test]
fn a_librarys_own_request_of_a_bool_is_false_before_it_has_a_value() {
    struct Library;
    impl LibraryResolver for Library {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Mine/1").then(|| {
                "//@version=6\nlibrary(\"Mine\")\n\
                 export daily() =>\n    \
                 request.security(syminfo.tickerid, \"60\", close < 0)\n"
                    .to_owned()
            })
        }
    }
    let seen = live_bar_with(
        "import user/Mine/1 as mine\n\
         plot(str.tostring(mine.daily()) == \"false\" ? 1 : 0)",
        &Library,
    );
    assert_eq!(seen, vec![vec![1.0]; 4]);
}

#[test]
fn a_librarys_bool_and_var_loop_behave_as_the_scripts_do() {
    struct Library;
    impl LibraryResolver for Library {
        fn source_for_library(&self, path: &str) -> Option<String> {
            (path == "user/Mine/1").then(|| {
                "//@version=6\nlibrary(\"Mine\")\n\
                 export below(float x) =>\n    if x < 0\n        x > -1\n\
                 export first(int n) =>\n    var v = for i = 0 to n\n        bar_index * 10 + i\n    v\n"
                    .to_owned()
            })
        }
    }
    let seen = live_bar_with(
        "import user/Mine/1 as mine\n\
         plot(mine.below(close) == false ? 1 : 0)\n\
         plot(mine.first(3))",
        &Library,
    );
    assert_eq!(seen, vec![vec![1.0, 0.0]; 4]);
}
