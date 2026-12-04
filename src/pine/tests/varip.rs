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
    .with_timeframe_seconds(60.0);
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
