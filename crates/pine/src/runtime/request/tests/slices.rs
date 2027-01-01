//! The script variables an expression reads are computed on the requested series (`security_slice`).

use super::*;

fn last_plotted(source: &str) -> Option<f64> {
    let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
    let body = format!("//@version=6\nindicator(\"T\")\n{source}\nplot(x)");
    run(&body, eth_provider(), &chart).plots[0]
        .values
        .last()
        .copied()
        .flatten()
}

#[test]
fn a_script_variable_is_computed_on_the_requested_series() {
    // The chart's `doubled` is 6; ETHUSDT's is 240.
    assert_eq!(
        last_plotted("doubled = close * 2\nx = request.security(\"ETHUSDT\", \"1\", doubled)"),
        Some(240.0)
    );
}

#[test]
fn a_chain_of_variables_keeps_its_indicator_state_and_history() {
    // `ta.sma` runs over ETHUSDT's closes (110, 120), and `[1]` reads that series' previous bar.
    assert_eq!(
        last_plotted("mean = ta.sma(close, 2)\nx = request.security(\"ETHUSDT\", \"1\", mean)"),
        Some(115.0)
    );
    assert_eq!(
        last_plotted("doubled = close * 2\nx = request.security(\"ETHUSDT\", \"1\", doubled[1])"),
        Some(220.0)
    );
}

#[test]
fn a_reassigned_variable_and_a_function_that_reads_one_follow_the_series() {
    assert_eq!(
        last_plotted(
            "level = 0.0\nif close > 105\n    level := close\nx = request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
    assert_eq!(
        last_plotted(
            "factor = 2\nscaled() =>\n    close * factor\nx = request.security(\"ETHUSDT\", \"1\", scaled())"
        ),
        Some(240.0)
    );
}

#[test]
fn a_helper_reads_the_requested_global_after_its_unused_branch() {
    // Only the helper reads `level`; the request still computes it on ETHUSDT.
    assert_eq!(
        last_plotted(
            "level = close\nf() =>\n    if false\n        level = 1.0\n    level\nx = request.security(\"ETHUSDT\", \"1\", f())"
        ),
        Some(120.0)
    );
}

#[test]
fn a_function_reads_the_requested_global_its_unused_branch_declares_again() {
    // The expression reads `level` itself, so the request computes it on ETHUSDT; the helper's
    // branch-local `level` must not hide that value after the branch.
    assert_eq!(
        last_plotted(
            "level = close\nf() =>\n    if false\n        level = 1.0\n    level\nx = request.security(\"ETHUSDT\", \"1\", level > 0 ? f() : 0.0)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_function_in_a_request_inside_a_function_reads_the_global_not_the_callers_local() {
    // A request inside a function is not sliced: `len` is the chart's global, never `f`'s own.
    assert_eq!(
        last_plotted(
            "len = 1.0\ng() =>\n    len\nf() =>\n    len = 50.0\n    request.security(\"ETHUSDT\", \"1\", g())\nx = f()"
        ),
        Some(1.0)
    );
}

#[test]
fn code_after_the_request_is_not_part_of_what_it_computes() {
    // TradingView computes the variable as it stands where the request is written.
    assert_eq!(
        last_plotted(
            "value = close\nx = request.security(\"ETHUSDT\", \"1\", value)\nvalue := value * 2"
        ),
        Some(120.0)
    );
}

#[test]
fn a_collection_a_call_fills_is_filled_in_the_request_too() {
    let request = "x = request.security(\"ETHUSDT\", \"1\", ";
    // The array lives in the request's own state and gets one value per requested bar.
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\narray.push(samples, close)\n{request}array.size(samples))"
        )),
        Some(3.0)
    );
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\nsamples.push(close)\nn = samples.size()\n{request}n)"
        )),
        Some(3.0)
    );
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\narray.push(samples, close)\nfirst = array.get(samples, 0)\n{request}first)"
        )),
        Some(100.0),
        "no out-of-bounds read of an array nothing filled"
    );
}

#[test]
fn a_map_returns_objects_from_the_requested_series() {
    let script = r#"type Sample
    float price
makeMap() =>
    m = map.new<string, Sample>()
    map.put(m, "close", Sample.new(close))
    m
requested = request.security("ETHUSDT", "1", makeMap())
Sample result = map.get(requested, "close")
x = result.price"#;
    assert_eq!(last_plotted(script), Some(120.0));
}

#[test]
fn a_matrix_returns_objects_from_the_requested_series() {
    let script = r#"type Sample
    float price
makeMatrix() =>
    matrix.new<Sample>(1, 2, Sample.new(close))
requested = request.security("ETHUSDT", "1", makeMatrix())
Sample result = matrix.get(requested, 0, 1)
x = result.price"#;
    assert_eq!(last_plotted(script), Some(120.0));
}

#[test]
fn overloads_run_only_the_dependencies_of_the_one_called() {
    // `bad` is only read by the string overload, and fails where the chart does not run it
    // (ETHUSDT closes above 50, the chart below).
    assert_eq!(
        last_plotted(
            "arr = array.new_float()\nbad = close > 50 ? array.get(arr, 5) : 0.0\nf(float v) =>\n    v * 2\nf(string s) =>\n    str.tostring(bad)\nx = request.security(\"ETHUSDT\", \"1\", f(close))"
        ),
        Some(240.0)
    );
}

#[test]
fn a_function_that_only_reads_its_argument_is_not_replayed() {
    // `checked` fails on the requested series (ETHUSDT closes above 50) but not on the chart's.
    // It cannot change `level`, so the request has no business running it.
    assert_eq!(
        last_plotted(
            "id(a) =>\n    a\nchecked(v) =>\n    if v > 50\n        runtime.error(\"boom\")\n    v\nlevel = id(close)\nunused = checked(level)\nx = request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_collection_a_function_returned_is_still_filled() {
    assert_eq!(
        last_plotted(
            "makeArray() =>\n    array.new_float()\nvar samples = makeArray()\nsamples.push(close)\nn = samples.size()\nx = request.security(\"ETHUSDT\", \"1\", n)"
        ),
        Some(3.0)
    );
    assert_eq!(
        last_plotted(
            "makeArray() =>\n    array.new_float()\nfill(a) =>\n    a.push(close)\nvar samples = makeArray()\nfill(samples)\nn = array.size(samples)\nx = request.security(\"ETHUSDT\", \"1\", n)"
        ),
        Some(3.0),
        "a function that fills its parameter"
    );
}

#[test]
fn a_local_in_a_block_is_not_resolved_to_the_global_with_its_name() {
    // The request sees the `level` of the block it is written in.
    assert_eq!(
        last_plotted(
            "level = 10.0\nvar float x = na\nif close > 0\n    level = 20.0\n    x := request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(20.0)
    );
}

#[test]
fn a_read_only_overload_is_not_replayed_for_the_sake_of_a_mutating_one() {
    // `checked(float)` fails on the requested series; only `checked(array<float>)` changes
    // its parameter, and the call is the float one.
    assert_eq!(
        last_plotted(
            "checked(float v) =>\n    if v > 50\n        runtime.error(\"boom\")\n    v\nchecked(array<float> a) =>\n    array.push(a, 1.0)\n    1.0\nlevel = close\nunused = checked(level)\nx = request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_block_local_assignment_is_not_a_write_of_the_global() {
    // The block's own `level` is changed; the global is not, so the block stays out of the
    // request (it would raise the error on the requested series).
    assert_eq!(
        last_plotted(
            "level = close\nif close > 50\n    level = 5.0\n    level += 1\n    runtime.error(\"boom\")\nx = request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_collection_changed_through_an_alias_or_a_helper_is_filled() {
    let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\nalias = samples\nalias.push(close)\n{request}"
        )),
        Some(3.0),
        "through an alias"
    );
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\naddSample() =>\n    array.push(samples, close)\naddSample()\n{request}"
        )),
        Some(3.0),
        "a helper without arguments"
    );
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\naddSample() =>\n    array.push(samples, close)\nrecord() =>\n    addSample()\nrecord()\n{request}"
        )),
        Some(3.0),
        "a helper of a helper"
    );
}

#[test]
fn a_block_reading_its_own_variable_does_not_pull_in_the_global() {
    // The global `bad` fails on the requested series (ETHUSDT closes above 50); the block reads
    // its own `bad`, so the request has no business running the global one.
    assert_eq!(
        last_plotted(
            "arr = array.new_float()\nbad = close > 50 ? array.get(arr, 5) : 0.0\nlevel = close\nif close > 0\n    bad = close\n    level := bad\nx = request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_collection_changed_through_a_local_alias_is_filled() {
    let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\nif close > 0\n    alias = samples\n    alias.push(close)\n{request}"
        )),
        Some(3.0),
        "an alias a block makes"
    );
    assert_eq!(
        last_plotted(&format!(
            "var samples = array.new_float()\nfill(a) =>\n    alias = a\n    alias.push(close)\nfill(samples)\n{request}"
        )),
        Some(3.0),
        "an alias a helper makes of its parameter"
    );
}

#[test]
fn the_collection_of_a_builtin_is_found_by_label_or_position() {
    let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(samples))";
    for call in [
        "array.push(value = close, id = samples)",
        "array.push(samples, value = close)",
        "array.push(samples, close)",
    ] {
        assert_eq!(
            last_plotted(&format!(
                "var samples = array.new_float()\n{call}\n{request}"
            )),
            Some(3.0),
            "{call}"
        );
    }
}

/// A line that only runs, and fails, on the ETHUSDT series (its closes are above 50).
const FAILS_ON_ETH: &str = "bad = close > 50 ? array.get(array.new_float(), 5) : 0.0\n";

#[test]
fn blocks_alias_names_do_not_merge_in_the_request() {
    assert_eq!(
        last_plotted(
            "var samples = array.new_float()\nvar other = array.new_float()\nif close > 0\n    alias = samples\n    alias.push(close)\nif close > 50\n    alias = other\n    alias.push(array.get(other, 5))\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
        ),
        Some(3.0)
    );
}

#[test]
fn a_builtin_does_not_replay_the_script_function_of_its_name() {
    assert_eq!(
        last_plotted(&format!(
            "{FAILS_ON_ETH}sma(float src, int len) =>\n    src + bad\nx = request.security(\"ETHUSDT\", \"1\", ta.sma(close, 2))"
        )),
        Some(115.0)
    );
}

#[test]
fn a_read_only_query_is_not_replayed_in_the_request() {
    assert_eq!(
        last_plotted(
            "var samples = array.new_float()\narray.push(samples, close)\nunused = close > 50 ? array.get(array.new_float(), 1) + array.percentrank(samples, 0) : 0.0\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
        ),
        Some(3.0)
    );
}

#[test]
fn a_read_only_user_method_is_not_replayed_in_the_request() {
    assert_eq!(
        last_plotted(&format!(
            "{FAILS_ON_ETH}level = close\nmethod push(float this, float v) =>\n    v + bad\nr = level.push(1.0)\nx = request.security(\"ETHUSDT\", \"1\", level)"
        )),
        Some(120.0)
    );
}

#[test]
fn a_matrix_predicate_is_not_replayed_in_the_request() {
    assert_eq!(
        last_plotted(&format!(
            "{FAILS_ON_ETH}m = matrix.new<float>(2, 2, 0.0)\nunused = matrix.is_zero(m) ? bad : 0.0\nx = request.security(\"ETHUSDT\", \"1\", matrix.rows(m))"
        )),
        Some(2.0)
    );
}

#[test]
fn a_namespaced_builtin_does_not_replay_the_script_function_that_fills_a_global() {
    assert_eq!(
        last_plotted(&format!(
            "{FAILS_ON_ETH}var samples = array.new_float()\nsma(float src, int len) =>\n    array.push(samples, src)\n    src\nunused = bad + ta.sma(close, 2)\nx = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
        )),
        Some(0.0)
    );
}

#[test]
fn an_alias_reassigned_in_an_inner_block_is_filled_through_both_sources() {
    // On the chart (closes 1, 2, 3) `b` gets two values; on ETHUSDT (all above 1) three.
    assert_eq!(
        last_plotted(
            "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    alias = a\n    if close > 1\n        alias := b\n    alias.push(close)\nx = request.security(\"ETHUSDT\", \"1\", array.size(b))"
        ),
        Some(3.0)
    );
}

#[test]
fn a_global_a_callee_fills_is_not_the_callers_parameter_of_that_name() {
    // `fill` runs with its own lexical scope: it fills the global `samples`, not the `samples`
    // that `f` is handed (`other`). The chart does the same, so the request must too.
    let script = "var samples = array.new_float()\nvar other = array.new_float()\nfill() =>\n    array.push(samples, close)\n    1.0\nf(samples) =>\n    fill()\nf(other)\n";
    assert_eq!(
        last_plotted(&format!("{script}x = array.size(samples)")),
        Some(3.0),
        "on the chart"
    );
    assert_eq!(
        last_plotted(&format!(
            "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
        )),
        Some(3.0)
    );
    assert_eq!(
        last_plotted(&format!(
            "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(other))"
        )),
        Some(0.0),
        "`other` is never filled"
    );
}

#[test]
fn an_alias_an_expression_block_makes_is_followed() {
    // `alias := samples` sits in the block of `y = if …`; the push through `alias` fills
    // `samples`, on the chart (three bars) and in the request.
    let script = "var samples = array.new_float()\nvar alias = array.new_float()\ny = if close > 0\n    alias := samples\n    1.0\nelse\n    0.0\nalias.push(close)\n";
    assert_eq!(
        last_plotted(&format!("{script}x = array.size(samples)")),
        Some(3.0),
        "on the chart"
    );
    assert_eq!(
        last_plotted(&format!(
            "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(samples))"
        )),
        Some(3.0)
    );
}

#[test]
fn an_alias_made_after_the_mutation_does_not_make_the_request_replay_it() {
    // `a` and `b` are new on every bar. The chart fills and updates `a`; the request reads `b`
    // on 5m bars, where `a` is empty, so replaying `a.set(0, 7)` there would stop the script.
    // `a := b` comes after: it makes them one array only from there on.
    let head = "a = array.new_float()\nb = array.new_float()\nif close < 50\n    a.push(close)\na.set(0, 7.0)\n";
    let request = "x = request.security(\"ETHUSDT\", \"1\", array.size(b))";
    for copy in [
        "flag = if close > 0\n    a := b\n    1.0\nelse\n    0.0\n",
        "a := b\n",
    ] {
        assert_eq!(
            last_plotted(&format!("{head}{copy}{request}")),
            Some(0.0),
            "{copy}"
        );
    }
}

#[test]
fn a_var_alias_written_after_the_mutation_still_counts() {
    // `a` is persistent: the copy `a := b` at the end of one bar is what the next bar's
    // `a.push` fills, so the request must replay that push to see `b` filled: on the second and
    // third bar, as on the chart.
    let script = "var a = array.new_float()\nvar b = array.new_float()\na.push(close)\na := b\n";
    assert_eq!(
        last_plotted(&format!("{script}x = array.size(b)")),
        Some(2.0),
        "on the chart"
    );
    assert_eq!(
        last_plotted(&format!(
            "{script}x = request.security(\"ETHUSDT\", \"1\", array.size(b))"
        )),
        Some(2.0)
    );
}

#[test]
fn two_globals_copied_from_a_builtin_are_not_aliases() {
    // `a` and `b` both hold `close`, which is no object: filling one fills nothing, and what
    // the unreached branch does to `a` (it fails on ETHUSDT, whose closes are above 50) is not
    // a reason to replay it for the request that reads `b`.
    assert_eq!(
        last_plotted(
            "a = close\nb = close\nif close > 50\n    a.push(1.0)\nx = request.security(\"ETHUSDT\", \"1\", b)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_block_that_redeclares_a_name_keeps_what_it_assigned_before() {
    // `c0 := b` runs before the inner block's own `c0 = c0` and is the outer `c0`'s: while
    // `close > 1` the push below fills `b`, and `a` gets the other bars'. The chart's bars 2
    // and 3 qualify, and so do all of ETHUSDT's, so the request must fill `b` as well.
    let script = "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    c0 = a\n    if close > 1\n        c0 := b\n        c0 = c0\n    c0.push(close)\n";
    // The same through a sibling branch that declares a `c0` of its own.
    let sibling = "var a = array.new_float()\nvar b = array.new_float()\nif close > 0\n    c0 = a\n    if close > 1\n        c0 := b\n    else\n        c0 = array.new_float()\n    c0.push(close)\n";
    for script in [script, sibling] {
        for (read, on_chart, requested) in [("a", 1.0, 0.0), ("b", 2.0, 3.0)] {
            assert_eq!(
                last_plotted(&format!("{script}x = array.size({read})")),
                Some(on_chart),
                "{read} on the chart"
            );
            assert_eq!(
                last_plotted(&format!(
                    "{script}x = request.security(\"ETHUSDT\", \"1\", array.size({read}))"
                )),
                Some(requested),
                "{read} in the request"
            );
        }
    }
}

#[test]
fn a_write_in_the_block_of_the_request_before_it_follows_the_series() {
    assert_eq!(
        last_plotted(
            "level = 0.0\nx = 0.0\nif close > 0\n    level := close\n    x := request.security(\"ETHUSDT\", \"1\", level)"
        ),
        Some(120.0)
    );
}

#[test]
fn a_name_an_expression_statement_declares_is_read_as_declared() {
    assert_eq!(
        last_plotted(
            "level = close\nx = if close > 0\n    level = 20.0\n    request.security(\"ETHUSDT\", \"1\", level)\nelse\n    0.0"
        ),
        Some(20.0)
    );
}

#[test]
fn a_variable_is_computed_as_it_stands_where_it_is_read() {
    let request = "x = request.security(\"ETHUSDT\", \"1\", snapshot)";
    // The later `level` fails on the requested series (ETHUSDT closes above 50).
    assert_eq!(
        last_plotted(&format!(
            "arr = array.new_float()\nlevel = close\nsnapshot = level\nlevel := close > 50 ? array.get(arr, 5) : close\n{request}"
        )),
        Some(120.0)
    );
    // A `var` and a history read see what the previous bar wrote after them.
    assert_eq!(
        last_plotted(&format!(
            "var level = 0.0\nsnapshot = level\nlevel := close\n{request}"
        )),
        Some(110.0)
    );
    assert_eq!(
        last_plotted(&format!(
            "level = close\nsnapshot = level[1]\nlevel := level + 1\n{request}"
        )),
        Some(111.0)
    );
}
