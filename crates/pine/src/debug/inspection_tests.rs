//! What a stopped script shows: variables by scope, the caller's view of shadowed names, containers,
//! series history, stale handles and watches, and that none of it changes the script.

use std::sync::{Arc, Mutex};

use crate::fixtures;
use crate::fixtures::run_script;
use crate::tests::bench::{self};

use super::inspect::{InspectError, Page};
use super::tests::{Probe, bars, runtime_with, with_header};
use super::*;

type Rows = Vec<(Group, String, String)>;
type Rows2 = (Vec<String>, Vec<String>);
type Marks = Vec<(String, bool)>;

/// What a stop looked like through the view, for every frame, innermost first.
#[derive(Clone, Debug, Default)]
struct Captured {
    frames: Vec<(String, Rows)>,
}

fn rows(groups: &[VariableGroup]) -> Rows {
    groups
        .iter()
        .flat_map(|group| {
            group
                .variables
                .iter()
                .map(|variable| (group.group, variable.name.clone(), variable.value.clone()))
        })
        .collect()
}

fn value_of(rows: &Rows, name: &str) -> Option<String> {
    rows.iter()
        .find(|(_, row, _)| row == name)
        .map(|(_, _, value)| value.clone())
}

fn group_of(rows: &Rows, name: &str) -> Option<Group> {
    rows.iter()
        .find(|(_, row, _)| row == name)
        .map(|(group, _, _)| *group)
}

fn capture_all() -> (Probe, Arc<Mutex<Vec<Captured>>>) {
    let captured: Arc<Mutex<Vec<Captured>>> = Arc::default();
    let sink = Arc::clone(&captured);
    let probe: Probe = Box::new(move |_, view| {
        let frames = view
            .stack()
            .into_iter()
            .map(|frame| (frame.label.clone(), rows(&view.variables(frame.index))))
            .collect();
        sink.lock().unwrap().push(Captured { frames });
    });
    (probe, captured)
}

fn at_lines(
    body: &str,
    count: usize,
    lines: &[usize],
    probe: Probe,
) -> crate::runtime::session::Session {
    let source = with_header(body);
    let specs = lines
        .iter()
        .enumerate()
        .map(|(index, line)| BreakpointSpec::line(index as u64 + 1, *line))
        .collect();
    let (runtime, _) = runtime_with(
        &source,
        specs,
        false,
        &[],
        DebugControl::default(),
        Some(probe),
    );
    run_script(&source, &bars(count), false, |session| {
        session.attach_debugger(runtime);
    })
}

/// A function reads a global; line 3 is the first line of the body.
const GROUPS: &str = "length = 3
var total = 0.0
total += close
double(x) =>
    twice = x * 2
    twice + 1
result = double(close)
plot(result)
";

#[test]
fn a_variable_the_session_adds_for_a_lazy_history_is_not_shown() {
    let (probe, captured) = capture_all();
    // Line 5 is `plot(x)`, after the statement whose call the session ran ahead of it.
    at_lines(
        "cond = bar_index % 2 == 0\nx = cond ? ta.sma(close, 3)[1] : na\nplot(x)\n",
        4,
        &[5],
        probe,
    );
    let captured = captured.lock().unwrap();
    assert!(!captured.is_empty());
    for stop in captured.iter() {
        for (_, rows) in &stop.frames {
            assert!(rows.iter().any(|(_, name, _)| name == "x"));
            assert!(
                rows.iter().all(|(_, name, _)| !name.starts_with('\u{1}')),
                "{rows:?}"
            );
        }
    }
}

#[test]
fn a_var_first_declared_on_a_later_call_shows_the_value_it_counts_from() {
    // The block runs from bar 2. Line 8 is `r := n`, after `n += 1`.
    let (probe, captured) = capture_all();
    at_lines(
        "f() =>\n    r = 0\n    if bar_index >= 2\n        var int n = 10\n        n += 1\n        r := n\n    r\nplot(f())\n",
        4,
        &[8],
        probe,
    );
    let seen: Vec<Option<String>> = captured
        .lock()
        .unwrap()
        .iter()
        .map(|stop| value_of(&stop.frames[0].1, "n"))
        .collect();
    assert_eq!(seen, [Some("11".to_owned()), Some("12".to_owned())]);
}

#[test]
fn a_pair_loop_name_of_an_outer_variable_shows_that_variable() {
    // Line 6 is `total += level`: `level` there is the global, whatever the loop's array holds.
    let (probe, captured) = capture_all();
    at_lines(
        "level = 100.0\ntotal = 0.0\nfor [i, level] in array.from(1.0)\n    total += level\nplot(total)\n",
        1,
        &[6],
        probe,
    );
    let captured = captured.lock().unwrap();
    let rows = &captured[0].frames[0].1;
    assert_eq!(value_of(rows, "level"), Some("100".to_owned()), "{rows:?}");
    assert_eq!(value_of(rows, "i"), Some("0".to_owned()), "{rows:?}");
    assert!(rows.iter().all(|row| row.1 != "_"), "{rows:?}");
}

#[test]
fn variables_are_grouped_by_scope_with_their_current_values() {
    let (probe, captured) = capture_all();
    // Line 8 is `twice + 1`, inside the function, on the third bar.
    let breakpoint = vec![BreakpointSpec {
        hit: HitRule::Equals(3),
        ..BreakpointSpec::line(1, 8)
    }];
    let source = with_header(GROUPS);
    let (runtime, _) = runtime_with(
        &source,
        breakpoint,
        false,
        &[],
        DebugControl::default(),
        Some(probe),
    );
    run_script(&source, &bars(5), false, |session| {
        session.attach_debugger(runtime)
    });

    let captured = captured.lock().unwrap();
    assert_eq!(captured.len(), 1);
    let frames = &captured[0].frames;
    assert_eq!(
        frames
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>(),
        ["double()", "Main Script"]
    );

    let inside = &frames[0].1;
    assert_eq!(group_of(inside, "x"), Some(Group::Local));
    assert_eq!(value_of(inside, "x").as_deref(), Some("103"));
    assert_eq!(group_of(inside, "twice"), Some(Group::Local));
    assert_eq!(value_of(inside, "twice").as_deref(), Some("206"));
    // A function sees the names declared before it, assigned on this bar.
    assert_eq!(group_of(inside, "length"), Some(Group::Global));
    assert_eq!(value_of(inside, "length").as_deref(), Some("3"));
    assert_eq!(group_of(inside, "total"), Some(Group::Persistent));
    assert_eq!(value_of(inside, "total").as_deref(), Some("306"));
    assert_eq!(group_of(inside, "close"), Some(Group::BuiltIn));
    assert_eq!(value_of(inside, "close").as_deref(), Some("103"));
    assert_eq!(value_of(inside, "bar_index").as_deref(), Some("2"));
    // `result` is declared after the function, and is not visible from inside it.
    assert_eq!(value_of(inside, "result"), None);
    assert!(
        !inside
            .iter()
            .any(|(_, _, value)| value.contains("not yet assigned")),
        "{inside:?}"
    );

    let caller = &frames[1].1;
    assert_eq!(
        group_of(caller, "x"),
        None,
        "a parameter is not the caller's"
    );
    assert_eq!(value_of(caller, "total").as_deref(), Some("306"));
    assert_eq!(value_of(caller, "twice"), None);
}

#[test]
fn a_caller_frame_shows_its_own_value_of_a_name_the_callee_shadows() {
    let body = "x = 5.0
f(x) =>
    x * 2
y = f(10.0)
plot(y)
";
    let (probe, captured) = capture_all();
    at_lines(body, 1, &[5], probe);
    let captured = captured.lock().unwrap();
    let frames = &captured[0].frames;
    assert_eq!(
        value_of(&frames[0].1, "x").as_deref(),
        Some("10"),
        "the callee's parameter"
    );
    assert_eq!(
        value_of(&frames[1].1, "x").as_deref(),
        Some("5"),
        "the caller's own x"
    );
}

#[test]
fn a_callee_shows_the_global_and_its_caller_its_own_local_of_that_name() {
    let body = "len = 1.0
g() =>
    len * 2
f() =>
    len = 50.0
    g() + len
y = f()
plot(y)
";
    let (probe, captured) = capture_all();
    at_lines(body, 1, &[5], probe);
    let captured = captured.lock().unwrap();
    let frames = &captured[0].frames;
    assert_eq!(
        value_of(&frames[0].1, "len").as_deref(),
        Some("1"),
        "g reads the global"
    );
    assert_eq!(
        value_of(&frames[1].1, "len").as_deref(),
        Some("50"),
        "f's own len"
    );
    assert_eq!(
        value_of(&frames[2].1, "len").as_deref(),
        Some("1"),
        "the script's len"
    );
}

#[test]
fn an_if_blocks_names_are_visible_inside_it_and_gone_after_it() {
    let body = "x = 0.0
if close > open
    inner = 1.0
    x := inner + 1
plot(x)
";
    let (probe, captured) = capture_all();
    at_lines(body, 1, &[6, 7], probe);
    let captured = captured.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let inside = &captured[0].frames[0].1;
    assert_eq!(group_of(inside, "inner"), Some(Group::Local));
    assert_eq!(value_of(inside, "inner").as_deref(), Some("1"));
    assert_eq!(group_of(inside, "x"), Some(Group::Global));
    let after = &captured[1].frames[0].1;
    assert_eq!(
        value_of(after, "inner"),
        None,
        "the interpreter's table still holds it"
    );
    assert_eq!(value_of(after, "x").as_deref(), Some("2"));
}

#[test]
fn what_the_script_stores_in_containers_can_be_expanded_lazily() {
    let body = "var arr = array.new_float(0)
var counts = map.new<string, float>()
var grid = matrix.new<float>(2, 3, 0.0)
type Pos
    float entry
    bool active
pos = Pos.new(125.5, true)
array.push(arr, close)
array.push(arr, open)
map.put(counts, \"last\", close)
matrix.set(grid, 1, 2, close)
plot(array.size(arr))
";
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let groups = view.variables(frame);
        let find = |name: &str| {
            groups
                .iter()
                .flat_map(|group| &group.variables)
                .find(|variable| variable.name == name)
                .cloned()
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let mut out = sink.lock().unwrap();

        let arr = find("arr");
        out.push(format!("arr: {} / {}", arr.type_name, arr.value));
        let page = view.expand(arr.expand.as_ref().unwrap(), 0, 10).unwrap();
        out.push(format!(
            "arr total {}: {:?}",
            page.total,
            page.items
                .iter()
                .map(|v| (v.name.clone(), v.value.clone()))
                .collect::<Vec<_>>()
        ));

        let counts = find("counts");
        out.push(format!("counts: {} / {}", counts.type_name, counts.value));
        let page = view.expand(counts.expand.as_ref().unwrap(), 0, 10).unwrap();
        out.push(format!(
            "counts entries: {:?}",
            page.items
                .iter()
                .map(|v| (v.name.clone(), v.value.clone()))
                .collect::<Vec<_>>()
        ));

        let grid = find("grid");
        out.push(format!("grid: {} / {}", grid.type_name, grid.value));
        let rows = view.expand(grid.expand.as_ref().unwrap(), 0, 10).unwrap();
        out.push(format!("grid rows: {}", rows.total));
        let row = view
            .expand(rows.items[1].expand.as_ref().unwrap(), 0, 10)
            .unwrap();
        out.push(format!(
            "grid row 1: {:?}",
            row.items
                .iter()
                .map(|v| v.value.clone())
                .collect::<Vec<_>>()
        ));

        let pos = find("pos");
        out.push(format!("pos: {} / {}", pos.type_name, pos.value));
        let page = view.expand(pos.expand.as_ref().unwrap(), 0, 10).unwrap();
        out.push(format!(
            "pos fields: {:?}",
            page.items
                .iter()
                .map(|v| (v.name.clone(), v.value.clone(), v.type_name.clone()))
                .collect::<Vec<_>>()
        ));
    });
    at_lines(body, 1, &[14], probe);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0], "arr: array<float> / size 2");
    assert_eq!(
        seen[1],
        "arr total 2: [(\"[0]\", \"101\"), (\"[1]\", \"100\")]"
    );
    assert_eq!(seen[2], "counts: map<string, float> / size 1");
    assert_eq!(seen[3], "counts entries: [(\"\\\"last\\\"\", \"101\")]");
    assert_eq!(seen[4], "grid: matrix<float> / 2 × 3");
    assert_eq!(seen[5], "grid rows: 2");
    assert_eq!(seen[6], "grid row 1: [\"0\", \"0\", \"101\"]");
    assert!(
        seen[7].starts_with("pos: Pos / { active: true, entry: 125.5 }"),
        "{}",
        seen[7]
    );
    assert_eq!(
        seen[8],
        "pos fields: [(\"active\", \"true\", \"bool\"), (\"entry\", \"125.5\", \"float\")]"
    );
}

#[test]
fn a_large_collection_is_read_a_page_at_a_time() {
    let body = "var big = array.new_float(1000, 1.0)
plot(array.size(big))
";
    let seen: Arc<Mutex<Vec<(usize, usize, usize)>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let big = view
            .variables(frame)
            .into_iter()
            .flat_map(|group| group.variables)
            .find(|variable| variable.name == "big")
            .unwrap();
        let reference = big.expand.unwrap();
        let first = view.expand(&reference, 0, 50).unwrap();
        let last = view.expand(&reference, 990, 50).unwrap();
        let greedy = view.expand(&reference, 0, 100_000).unwrap();
        sink.lock()
            .unwrap()
            .push((first.items.len(), last.items.len(), greedy.items.len()));
        assert_eq!(first.total, 1000);
        assert_eq!(last.items[0].name, "[990]");
    });
    at_lines(body, 1, &[4], probe);
    assert_eq!(*seen.lock().unwrap(), vec![(50, 10, PAGE_LIMIT)]);
}

#[test]
fn a_series_expands_to_the_bars_it_took_earlier_values_on() {
    let body = "gap = close + bar_index
plot(gap + close)
";
    let seen: Arc<Mutex<Vec<Rows2>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |stop, view| {
        if stop.bar_index != 3 {
            return;
        }
        let frame = view.stack()[0].index;
        let groups = view.variables(frame);
        let find = |name: &str| {
            groups
                .iter()
                .flat_map(|group| &group.variables)
                .find(|variable| variable.name == name)
                .cloned()
                .unwrap()
        };
        let close = view
            .expand(find("close").expand.as_ref().unwrap(), 0, 4)
            .unwrap();
        let gap = view
            .expand(find("gap").expand.as_ref().unwrap(), 0, 3)
            .unwrap();
        let text = |page: &Page| {
            page.items
                .iter()
                .map(|item| format!("{}={}", item.name, item.value))
                .collect::<Vec<_>>()
        };
        sink.lock().unwrap().push((text(&close), text(&gap)));
        assert_eq!(close.total, 4, "the current value and three earlier bars");
    });
    at_lines(body, 5, &[4], probe);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0].0, ["[0]=104", "[1]=103", "[2]=102", "[3]=101"]);
    assert_eq!(seen[0].1, ["[0]=107", "[1]=105", "[2]=103"]);
}

#[test]
fn an_input_has_no_history_and_a_constant_series_says_so_once() {
    let body = "length = input.int(3, \"Length\")
konst = 5.0
plot(length + konst + close)
";
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |stop, view| {
        if stop.bar_index != 3 {
            return;
        }
        let frame = view.stack()[0].index;
        let groups = view.variables(frame);
        let find = |name: &str| {
            groups
                .iter()
                .flat_map(|group| &group.variables)
                .find(|variable| variable.name == name)
                .cloned()
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let mut out = sink.lock().unwrap();
        out.push(format!(
            "length expandable: {}",
            find("length").expand.is_some()
        ));
        let konst = view
            .expand(find("konst").expand.as_ref().unwrap(), 0, 10)
            .unwrap();
        out.push(format!(
            "konst: {} rows {:?}",
            konst.total,
            konst
                .items
                .iter()
                .map(|v| (
                    v.name.clone(),
                    v.value.clone(),
                    v.age.clone().unwrap_or_default()
                ))
                .collect::<Vec<_>>()
        ));
        let close = view
            .expand(find("close").expand.as_ref().unwrap(), 0, 10)
            .unwrap();
        out.push(format!(
            "close ages: {:?}",
            close
                .items
                .iter()
                .map(|v| v.age.clone().unwrap_or_default())
                .collect::<Vec<_>>()
        ));
        out.push(format!("close type kept: {}", close.items[1].type_name));
    });
    at_lines(body, 5, &[5], probe);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0], "length expandable: false");
    assert_eq!(
        seen[1],
        "konst: 2 rows [(\"[0]\", \"5\", \"this bar\"), (\"[1…3]\", \"same value\", \"3 bars ago\")]"
    );
    assert_eq!(
        seen[2],
        "close ages: [\"this bar\", \"1 bar ago\", \"2 bars ago\", \"3 bars ago\"]"
    );
    assert_eq!(seen[3], "close type kept: float");
}

#[test]
fn a_series_keeps_its_history_when_a_blocks_input_shares_its_name() {
    let expandable: Arc<Mutex<Marks>> = Arc::default();
    let sink = Arc::clone(&expandable);
    let probe: Probe = Box::new(move |_, view| {
        *sink.lock().unwrap() = view
            .variables(0)
            .iter()
            .flat_map(|group| group.variables.iter())
            .map(|variable| (variable.name.clone(), variable.expand.is_some()))
            .collect();
    });
    at_lines(
        "level = close\n\
         if close > 0\n    level = input.int(3, \"Level\")\n    plot(level)\n\
         plot(level[1])\n",
        8,
        &[7],
        probe,
    );
    let expandable = expandable.lock().unwrap();
    assert!(
        expandable.contains(&("level".to_owned(), true)),
        "{expandable:?}"
    );
}

#[test]
fn a_reference_from_an_earlier_stop_is_stale_once_the_script_has_moved_on() {
    let body = "var arr = array.new_float(0)
array.push(arr, close)
plot(array.size(arr))
";
    let kept: Arc<Mutex<Option<ValueRef>>> = Arc::default();
    let outcomes: Arc<Mutex<Vec<Result<usize, InspectError>>>> = Arc::default();
    let (keep, results) = (Arc::clone(&kept), Arc::clone(&outcomes));
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let fresh = view
            .variables(frame)
            .into_iter()
            .flat_map(|group| group.variables)
            .find(|variable| variable.name == "arr")
            .and_then(|variable| variable.expand)
            .unwrap();
        let mut kept = keep.lock().unwrap();
        if let Some(old) = kept.as_ref() {
            results
                .lock()
                .unwrap()
                .push(view.expand(old, 0, 10).map(|page| page.total));
        }
        results
            .lock()
            .unwrap()
            .push(view.expand(&fresh, 0, 10).map(|page| page.total));
        *kept = Some(fresh);
    });
    at_lines(body, 2, &[5], probe);
    assert_eq!(
        *outcomes.lock().unwrap(),
        vec![Ok(1), Err(InspectError::Stale), Ok(2)]
    );
}

#[test]
fn what_changed_since_the_last_inspected_stop_is_marked() {
    let body = "level = 5.0
moving = close
plot(moving + level)
";
    let marks: Arc<Mutex<Vec<Marks>>> = Arc::default();
    let sink = Arc::clone(&marks);
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let changed = view
            .variables(frame)
            .into_iter()
            .flat_map(|group| group.variables)
            .filter(|variable| ["level", "moving", "close"].contains(&variable.name.as_str()))
            .map(|variable| (variable.name, variable.changed))
            .collect();
        sink.lock().unwrap().push(changed);
    });
    at_lines(body, 3, &[5], probe);
    let marks = marks.lock().unwrap();
    // `moving` is not in scope on the first line of its own statement, so look from the plot.
    assert!(
        marks[0].iter().all(|(_, changed)| !changed),
        "nothing to compare with yet"
    );
    let second: std::collections::HashMap<_, _> = marks[1].iter().cloned().collect();
    assert!(!second["level"]);
    assert!(second["moving"]);
    assert!(second["close"]);
}

#[test]
fn the_bar_context_describes_the_bar_the_script_is_on() {
    let seen: Arc<Mutex<Vec<BarContext>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |_, view| sink.lock().unwrap().push(view.bar()));
    at_lines("plot(close)\n", 3, &[3], probe);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[2].bar_index, 2);
    assert_eq!(seen[2].time_ms, 120_000);
    assert_eq!((seen[2].open, seen[2].close), (102.0, 103.0));
    assert!(seen[2].historical && seen[2].confirmed);
}

// MARK: Watches

fn watches(
    body: &str,
    count: usize,
    line: usize,
    frame_from_top: usize,
    texts: &[&str],
) -> Vec<String> {
    let results: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&results);
    let texts: Vec<String> = texts.iter().map(|text| (*text).to_owned()).collect();
    let probe: Probe = Box::new(move |stop, view| {
        if stop.bar_index + 1 != count as i64 {
            return;
        }
        let frame = view.stack()[frame_from_top].index;
        for text in &texts {
            let line = match parse_expression(text) {
                Err(error) => format!("{text} => refused: {error}"),
                Ok(expression) => match view.watch(frame, &expression) {
                    Watched::Value(value) => {
                        format!("{text} => {} ({})", value.value, value.type_name)
                    }
                    Watched::Error(error) => format!("{text} => error: {error}"),
                },
            };
            sink.lock().unwrap().push(line);
        }
    });
    at_lines(body, count, &[line], probe);
    results.lock().unwrap().clone()
}

#[test]
fn watch_expressions_see_the_stopped_scripts_names_with_pine_semantics() {
    let body = "var arr = array.new_float(0)
array.push(arr, close)
signal = close > open
plot(close)
";
    let results = watches(
        body,
        4,
        6,
        0,
        &[
            "close - open",
            "close[1]",
            "close[10]",
            "nz(close[10], -1)",
            "bar_index * 2",
            "signal ? \"up\" : \"down\"",
            "arr.get(0) + array.size(arr)",
            "na(close[10])",
            "str.tostring(close, \"#.0\")",
            "undefined_name + 1",
            "ta.sma(close, 3)",
            "plot(close)",
        ],
    );
    assert_eq!(results[0], "close - open => 1 (float)");
    assert_eq!(results[1], "close[1] => 103 (float)");
    assert_eq!(results[2], "close[10] => na (na)");
    assert_eq!(results[3], "nz(close[10], -1) => -1 (int)");
    assert_eq!(results[4], "bar_index * 2 => 6 (int)");
    assert_eq!(results[5], "signal ? \"up\" : \"down\" => \"up\" (string)");
    assert_eq!(results[6], "arr.get(0) + array.size(arr) => 105 (float)");
    assert_eq!(results[7], "na(close[10]) => true (bool)");
    assert_eq!(
        results[8],
        "str.tostring(close, \"#.0\") => \"104.0\" (string)"
    );
    assert!(
        results[9].starts_with("undefined_name + 1 => error:"),
        "{}",
        results[9]
    );
    assert!(
        results[10].contains("refused") && results[10].contains("keeps state"),
        "{}",
        results[10]
    );
    assert!(
        results[11].contains("refused") && results[11].contains("draws"),
        "{}",
        results[11]
    );
}

#[test]
fn a_watch_in_an_outer_frame_reads_that_frames_names() {
    let body = "x = 5.0
f(x) =>
    x * 2
y = f(10.0)
plot(y)
";
    let inner = watches(body, 1, 5, 0, &["x", "x * 3"]);
    let outer = watches(body, 1, 5, 1, &["x", "x * 3"]);
    assert_eq!(inner, ["x => 10 (float)", "x * 3 => 30 (float)"]);
    assert_eq!(outer, ["x => 5 (float)", "x * 3 => 15 (float)"]);
}

#[test]
fn a_watch_and_the_variables_name_a_local_that_hides_a_global_by_its_own_name() {
    // The block's `u` is a variable of its own in the interpreter (`u#…`); the script and the
    // debugger call it `u`, and inside the block `u` is that one.
    let body = "u = -99.0
if bar_index > 0
    u = bar_index * 10.0
    plot(u)
";
    let results = watches(body, 3, 6, 0, &["u", "u * 2", "u[1]"]);
    assert_eq!(results[0], "u => 20 (float)");
    assert_eq!(results[1], "u * 2 => 40 (float)");
    assert_eq!(results[2], "u[1] => 10 (float)");

    let (probe, captured) = capture_all();
    at_lines(body, 3, &[6], probe);
    let captured = captured.lock().unwrap();
    let rows = &captured.last().expect("a stop").frames[0].1;
    let named_u: Vec<_> = rows.iter().filter(|(_, name, _)| name == "u").collect();
    assert_eq!(named_u.len(), 1, "{rows:?}");
    assert_eq!(named_u[0].2, "20");
    assert!(
        rows.iter().all(|(_, name, _)| !name.contains('#')),
        "{rows:?}"
    );
}

#[test]
fn a_frame_names_a_method_called_on_a_renamed_local_as_written() {
    // `b` in `f` hides the global `b`; the stack says `b.area()`, not the interpreter's `b#…`.
    let body = "type B
    float v = 1.0
method area(B self) =>
    self.v
b = B.new()
f() =>
    b = B.new()
    b.area()
r = f()
";
    let (probe, captured) = capture_all();
    // Line 6 is `self.v`, inside the method.
    at_lines(body, 1, &[6], probe);
    let captured = captured.lock().unwrap();
    let labels: Vec<&String> = captured
        .iter()
        .flat_map(|stop| stop.frames.iter().map(|(label, _)| label))
        .collect();
    assert!(
        labels.iter().any(|label| *label == "b.area()"),
        "{labels:?}"
    );
    assert!(
        labels.iter().all(|label| !label.contains('#')),
        "{labels:?}"
    );
}

/// A function whose locals hide the globals of their names; line 9 is `x`, inside it.
const HIDING_NAMESPACE: &str = "math = 1.0
levels = array.new_float(2)
f() =>
    math = -2.0
    levels = array.new_float(3)
    x = math * 1
    x
r = f()
";

#[test]
fn a_watch_calls_a_builtin_by_its_written_name_on_a_renamed_local() {
    // `math` is the local -2 here (held as `math#…`): `math.abs(math)` is the builtin applied to it,
    // and `levels.size()` is the local array's own method.
    let results = watches(
        HIDING_NAMESPACE,
        1,
        9,
        0,
        &["math.abs(math)", "levels.size()", "math * 3"],
    );
    assert_eq!(results[0], "math.abs(math) => 2 (float)");
    assert_eq!(results[1], "levels.size() => 3 (int)");
    assert_eq!(results[2], "math * 3 => -6 (float)");
}

#[test]
fn a_watch_that_returns_a_collection_can_be_expanded() {
    let body = "var arr = array.new_float(0)
array.push(arr, close)
array.push(arr, open)
plot(array.size(arr))
";
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let expression = parse_expression("arr").unwrap();
        let Watched::Value(value) = view.watch(frame, &expression) else {
            panic!("arr evaluates");
        };
        let page = view.expand(value.expand.as_ref().unwrap(), 0, 10).unwrap();
        sink.lock().unwrap().push(format!(
            "{} {:?}",
            value.type_name,
            page.items
                .iter()
                .map(|v| v.value.clone())
                .collect::<Vec<_>>()
        ));
    });
    at_lines(body, 1, &[6], probe);
    assert_eq!(
        *seen.lock().unwrap(),
        vec!["array<float> [\"101\", \"100\"]"]
    );
}

#[test]
fn a_watch_that_would_allocate_is_refused_and_leaves_no_trace() {
    let body = "var arr = array.new_float(0)
array.push(arr, close)
plot(array.size(arr))
";
    let results = watches(
        body,
        2,
        5,
        0,
        &["str.split(\"a,b\", \",\")", "array.size(arr)"],
    );
    assert!(
        results[0].contains("error") || results[0].contains("refused"),
        "{}",
        results[0]
    );
    assert_eq!(results[1], "array.size(arr) => 2 (int)");
}

#[test]
fn a_watch_shows_what_a_collection_held_on_an_earlier_bar() {
    // Line 9 is the first `plot`.
    let body = "var va = array.new_int(0)
va.push(bar_index)
var unread = array.new_int(0)
unread.push(bar_index)
own = array.from(bar_index)
past = va[1]
plot(va.size())
";
    let results = watches(
        body,
        4,
        9,
        0,
        &[
            "va[1]",
            "va[1].last()",
            "va[2].size()",
            "va[9]",
            "own[1].get(0)",
            "unread[1]",
            "unread",
        ],
    );
    assert_eq!(results[0], "va[1] => size 3 (array<int>)");
    assert_eq!(results[1], "va[1].last() => 2 (int)");
    assert_eq!(results[2], "va[2].size() => 2 (int)");
    assert_eq!(results[3], "va[9] => na (na)");
    // An array made anew on each bar is not the one of the bar before.
    assert_eq!(results[4], "own[1].get(0) => 2 (int)");
    assert!(
        results[5].contains("reads no earlier value of unread"),
        "{}",
        results[5]
    );
    assert_eq!(results[6], "unread => size 4 (array<int>)");
}

#[test]
fn a_refused_watch_names_a_block_local_as_the_script_does() {
    // Line 8 is `plot`, inside the block whose `unread` shadows the script's.
    let body = "unread = 1
if bar_index >= 0
    var unread = array.new_int(0)
    unread.push(bar_index)
    kept = unread.size()
    plot_me = kept
plot(unread)
";
    let results = watches(body, 4, 8, 0, &["unread[1]"]);
    assert!(
        results[0].contains("reads no earlier value of unread,"),
        "{}",
        results[0]
    );
}

#[test]
fn a_functions_local_is_looked_back_at_in_its_own_series() {
    // Line 9 is `p.size() + before + unread`. The script has a `count` and an `unread` of its own.
    let body = "var count = array.new_int(0)
count.push(100 + bar_index)
unread = bar_index * 1000
f() =>
    var count = array.new_int(0)
    count.push(bar_index)
    p = count[1]
    before = na(p) ? 0 : p.size()
    unread = before + 1
    before + unread
past = count[1]
plot(f() + nz(unread[1]) + (na(past) ? 0 : past.size()))
";
    let texts = &["count[1].size()", "count[1].last()", "unread[1]"];
    let inside = watches(body, 5, 12, 0, texts);
    assert_eq!(inside[0], "count[1].size() => 4 (int)");
    assert_eq!(inside[1], "count[1].last() => 3 (int)");
    assert!(
        inside[2].contains("reads no earlier value of unread"),
        "{}",
        inside[2]
    );
    let outside = watches(body, 5, 12, 1, texts);
    assert_eq!(outside[1], "count[1].last() => 103 (int)");
    assert_eq!(outside[2], "unread[1] => 3000 (int)");
}

// MARK: Debugging changes nothing

fn observed(session: &crate::runtime::session::Session) -> String {
    format!("{:?}", session.output())
}

/// Reads what collections held, makes new ones after each read, and writes to what it kept.
const PAST_COLLECTIONS: &str = "//@version=6
indicator(\"T\")
var va = array.new_int()
va.push(bar_index)
if va.size() > 5
    va.shift()
var m = map.new<int, int>()
m.put(bar_index % 7, bar_index)
var g = matrix.new<int>(1, 2, 0)
g.set(0, 0, bar_index)
var unread = array.new_int()
unread.push(bar_index)
back(array<int> a) =>
    a[1]
fresh = array.new_int()
fresh.push(1)
p = va[1]
other = array.new_int()
other.push(2)
var array<int> kept = na
if bar_index > 2
    kept.push(9)
if bar_index > 1
    kept := va[2]
q = p
for i = 0 to 1
    q := back(va)
plot(bar_index > 0 ? p.sum() + 100 * q.sum() + fresh.sum() + other.sum() : 0)
plot(bar_index > 1 ? kept.sum() + m[1].size() + g[1].get(0, 0) : 0)
";

/// One script of the "inspecting changes no output" check. Each script is its own test so the
/// suite runs them in parallel instead of one long serial loop.
fn inspecting_and_evaluating_changes_no_output(which: usize) {
    let data = fixtures::bars(80, fixtures::MINUTE_MS);
    let scripts = [
        ("simple", bench::SIMPLE.to_owned(), false),
        ("containers", bench::CONTAINERS.to_owned(), false),
        ("functions", bench::NESTED_FUNCTIONS.to_owned(), false),
        ("strategy", bench::STRATEGY.to_owned(), false),
        ("history", bench::LONG_HISTORY.to_owned(), false),
        ("straight", bench::straight_line(30), false),
        ("past collections", PAST_COLLECTIONS.to_owned(), false),
    ];
    let texts = [
        "close - open",
        "close[1] + close[2]",
        "bar_index % 3 == 0",
        "nz(open[50]) + volume",
        "math.max(high, low)",
        "fast",
        "slow",
        "signal",
        "v3",
        "v29",
        "arr.size()",
        "a",
        "b",
        "x",
        "y",
        "total",
        "ta.sma(close, 3)",
        "undefined_thing",
        "va[1].size()",
        "va[2]",
        "m[1].get(1)",
        "g[1].rows()",
        "unread[1]",
    ];
    {
        let (name, source, security) = scripts.into_iter().nth(which).unwrap();
        let plain = observed(&run_script(&source, &data, security, |_| {}));
        let probe: Probe = Box::new(move |_, view| {
            for frame in view.stack() {
                let groups = view.variables(frame.index);
                for variable in groups.iter().flat_map(|group| &group.variables) {
                    if let Some(reference) = &variable.expand {
                        let _ = view.expand(reference, 0, 50);
                    }
                }
                for text in texts {
                    if let Ok(expression) = parse_expression(text) {
                        let _ = view.watch(frame.index, &expression);
                    }
                }
            }
        });
        let (runtime, seen) = runtime_with(
            &source,
            Vec::new(),
            true,
            &[Resume::Into; 200_000],
            DebugControl::default(),
            Some(probe),
        );
        let debugged = observed(&run_script(&source, &data, security, |session| {
            session.attach_debugger(runtime);
        }));
        assert_eq!(plain, debugged, "{name}");
        assert!(!seen.lock().unwrap().is_empty(), "{name} never stopped");
    }
}

macro_rules! inspection_changes_no_output {
    ($($test:ident => $index:expr),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                inspecting_and_evaluating_changes_no_output($index);
            }
        )*
    };
}

inspection_changes_no_output! {
    inspecting_a_simple_script_changes_no_output => 0,
    inspecting_containers_changes_no_output => 1,
    inspecting_nested_functions_changes_no_output => 2,
    inspecting_a_strategy_changes_no_output => 3,
    inspecting_a_long_history_changes_no_output => 4,
    inspecting_straight_line_code_changes_no_output => 5,
    inspecting_past_collections_changes_no_output => 6,
}

#[test]
fn evaluating_a_watch_leaves_the_interpreters_state_exactly_as_it_was() {
    let source = with_header(
        "var arr = array.new_float(0)\narray.push(arr, close)\nx = close[1]\npast = arr[1]\nplot(x + array.size(arr))\n",
    );
    let mut session = run_script(&source, &bars(10), false, |_| {});
    let before = format!("{:?}", session.working);
    let context = crate::runtime::types::RuntimeContext::new(
        bars(1).remove(0),
        crate::runtime::types::BarFlags::default(),
    );
    for text in [
        "close[1] + 1",
        "arr.get(0)",
        "array.size(arr) * 2",
        "nz(x[3])",
        "arr[1]",
        "arr[2].size()",
        "undefined + 1",
    ] {
        let expression = parse_expression(text).unwrap();
        let _ = super::evaluate::evaluate(
            &mut session,
            &super::SourceMap::default(),
            &[],
            0,
            &context,
            &expression,
        );
    }
    assert_eq!(format!("{:?}", session.working), before);
}

#[test]
fn a_call_s_result_has_a_series_to_open_and_an_input_has_none() {
    let expandable: Arc<Mutex<Marks>> = Arc::default();
    let sink = Arc::clone(&expandable);
    let probe: Probe = Box::new(move |_, view| {
        *sink.lock().unwrap() = view
            .variables(0)
            .iter()
            .flat_map(|group| group.variables.iter())
            .map(|variable| (variable.name.clone(), variable.expand.is_some()))
            .collect();
    });
    at_lines(
        "length = input.int(3, \"Length\")\n\
         average = ta.sma(close, length)\n\
         plot(average[1] + length[1])\n",
        8,
        &[5],
        probe,
    );
    let expandable = expandable.lock().unwrap();
    assert!(
        expandable.contains(&("average".to_owned(), true)),
        "{expandable:?}"
    );
    assert!(
        expandable.contains(&("length".to_owned(), false)),
        "{expandable:?}"
    );
}

#[test]
fn a_source_input_is_a_series_and_keeps_its_history() {
    let expandable: Arc<Mutex<Marks>> = Arc::default();
    let sink = Arc::clone(&expandable);
    let probe: Probe = Box::new(move |_, view| {
        *sink.lock().unwrap() = view
            .variables(0)
            .iter()
            .flat_map(|group| group.variables.iter())
            .map(|variable| (variable.name.clone(), variable.expand.is_some()))
            .collect();
    });
    at_lines(
        "outer = input.source(close, \"Outer\")\n\
         if close > 0\n    price = input.source(close, \"Price\")\n    plot(price[1])\n\
         plot(outer[1])\n",
        8,
        &[6],
        probe,
    );
    let expandable = expandable.lock().unwrap();
    for name in ["outer", "price"] {
        assert!(
            expandable.contains(&(name.to_owned(), true)),
            "{name}: {expandable:?}"
        );
    }
}

/// A slice is shown as the elements it covers, also once a write has gone through to its array.
#[test]
fn a_slice_shows_and_expands_the_elements_it_covers() {
    let body = "var arr = array.from(1.0, 2.0, 3.0, 4.0)
var part = arr.slice(1, 3)
part.set(0, close)
plot(array.size(arr))
";
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&seen);
    let probe: Probe = Box::new(move |_, view| {
        let frame = view.stack()[0].index;
        let part = view
            .variables(frame)
            .into_iter()
            .flat_map(|group| group.variables)
            .find(|variable| variable.name == "part")
            .unwrap();
        let shown = |value: &str, page: Page| {
            let items: Vec<String> = page.items.iter().map(|v| v.value.clone()).collect();
            format!("{value} {items:?}")
        };
        let page = view.expand(part.expand.as_ref().unwrap(), 0, 10).unwrap();
        sink.lock().unwrap().push(shown(&part.value, page));
        let expression = parse_expression("part").unwrap();
        let Watched::Value(watched) = view.watch(frame, &expression) else {
            panic!("part evaluates");
        };
        let page = view
            .expand(watched.expand.as_ref().unwrap(), 1, 10)
            .unwrap();
        sink.lock().unwrap().push(shown(&watched.type_name, page));
    });
    at_lines(body, 1, &[6], probe);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            "size 2 [\"101\", \"3\"]".to_owned(),
            "array<float> [\"3\"]".to_owned(),
        ]
    );
}
