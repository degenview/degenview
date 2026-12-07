//! `varip` on a realtime bar: what survives the ticks that roll back, per call site, in an object's
//! field and behind a reference. Driven through `ExecutionController` like a chart does: a history,
//! then a live bar updated twice and closed.

use std::collections::HashMap;

use super::bench::{bars, limits, symbol};
use crate::pine::compiler::{LibraryResolver, NoLibraries};
use crate::pine::runtime::execution::ExecutionController;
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
    let last = |update: &crate::pine::runtime::execution::ExecutionUpdate| -> Vec<f64> {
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
