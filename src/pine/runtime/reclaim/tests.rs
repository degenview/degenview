use degenview_market_core::Kline;

use crate::pine::outputs::PlotOutput;
use crate::pine::runtime::session::Session;
use crate::pine::tests::bench::{MINUTE_MS, bars, run_script};

#[derive(Clone, Copy)]
enum Collect {
    Never,
    WhenDue,
    EveryTime,
}

fn run(body: &str, data: &[Kline], collect: Collect) -> Session {
    let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
    run_script(
        &source,
        data,
        body.contains("request."),
        |session| match collect {
            Collect::Never => session.reclaim.keep_everything(),
            Collect::WhenDue => {}
            Collect::EveryTime => session.reclaim.collect_every_time(),
        },
    )
}

fn plots(session: &Session) -> Vec<PlotOutput> {
    session.output().plots
}

fn collections(session: &Session) -> usize {
    let state = &session.working;
    state.arrays.len() + state.maps.len() + state.matrices.len() + state.instances.len()
}

/// Runs `body` keeping everything and freeing after every bar, and returns how many collections the
/// second run ends with. What the script computes must not differ.
fn same_when_freed(body: &str) -> usize {
    let data = bars(300, MINUTE_MS);
    let kept = run(body, &data, Collect::Never);
    let freed = run(body, &data, Collect::EveryTime);
    assert_eq!(plots(&kept), plots(&freed), "{body}");
    assert!(
        plots(&freed)
            .iter()
            .any(|plot| plot.values.iter().any(Option::is_some)),
        "the script plots nothing, so it proves nothing: {body}"
    );
    collections(&freed)
}

#[test]
fn dropped_collections_do_not_accumulate() {
    let body = "a = array.new_float(500, close)\nplot(array.get(a, 0))";
    let short = run(body, &bars(1_000, MINUTE_MS), Collect::WhenDue);
    let long = run(body, &bars(4_000, MINUTE_MS), Collect::WhenDue);
    assert!(collections(&short) < 200, "{}", collections(&short));
    assert!(collections(&long) < 200, "{}", collections(&long));
}

#[test]
fn every_kind_of_dropped_collection_is_freed() {
    let live = same_when_freed(
        "type Level\n    float price\n    array<float> samples\n\
         level = Level.new(close, array.from(open, close))\n\
         seen = map.new<string, Level>()\n\
         map.put(seen, \"now\", level)\n\
         grid = matrix.new<float>(2, 2, high)\n\
         plot(map.get(seen, \"now\").price + array.sum(level.samples) + matrix.get(grid, 1, 1))",
    );
    // The last bar's object, the array inside it, the map and the matrix.
    assert_eq!(live, 4);
}

#[test]
fn a_history_keeps_what_it_can_still_be_read_for() {
    let live = same_when_freed(
        "a = array.new_float(1, close)\n\
         one = a[1]\n\
         three = a[3]\n\
         plot(na(one) ? 0 : array.get(one, 0))\n\
         plot(na(three) ? 0 : array.get(three, 0))",
    );
    assert!(live <= 4, "{live}");
}

#[test]
fn a_history_read_at_a_computed_offset_keeps_every_bar() {
    let live = same_when_freed(
        "a = array.new_float(1, close)\n\
         first = a[bar_index]\n\
         plot(array.get(first, 0))",
    );
    assert_eq!(live, 300);
}

#[test]
fn the_histories_of_expressions_and_function_locals_are_traced() {
    same_when_freed(
        "make(x) => array.new_float(1, x)\n\
         before = make(close)[2]\n\
         plot(na(before) ? 0 : array.get(before, 0))",
    );
    same_when_freed(
        "last(x) =>\n    held = array.new_float(1, x)\n    old = held[2]\n    \
         na(old) ? 0.0 : array.get(old, 0)\n\
         plot(last(close))\nif bar_index % 3 == 0\n    plot(last(high))",
    );
    same_when_freed(
        "pair() => [array.from(open), array.from(close)]\n\
         [o, c] = pair()\n\
         older = o[5]\n\
         plot(array.get(c, 0) + (na(older) ? 0 : array.get(older, 0)))",
    );
}

#[test]
fn collections_reached_through_other_collections_survive() {
    same_when_freed(
        "type Node\n    float price\n    Node next\n\
         var array<Node> chain = array.new<Node>()\n\
         head = Node.new(close, na)\n\
         if array.size(chain) > 0\n    head.next := array.get(chain, array.size(chain) - 1)\n\
         if bar_index % 7 == 0\n    array.push(chain, head)\n\
         var map<string, array<float>> byName = map.new<string, array<float>>()\n\
         map.put(byName, str.tostring(bar_index % 3), array.from(close))\n\
         tail = na(head.next) ? head : head.next\n\
         plot(tail.price + array.get(map.get(byName, \"0\"), 0))",
    );
}

#[test]
fn values_a_function_keeps_between_calls_survive() {
    same_when_freed(
        "keep(x) =>\n    var held = array.new_float()\n    array.push(held, x)\n    \
         array.sum(held)\n\
         plot(keep(close))\nif bar_index % 5 == 0\n    plot(keep(open))",
    );
    same_when_freed(
        "a = array.from(close)\n\
         held = ta.valuewhen(bar_index % 11 == 0, a, 1)\n\
         plot(na(held) ? 0 : array.get(held, 0))",
    );
}

#[test]
fn request_results_and_the_variables_a_request_replays_survive() {
    // The result is a collection, made on the requested series and handed to the chart.
    same_when_freed(
        "a = request.security(syminfo.tickerid, \"5\", array.new_float(3, close))\n\
         plot(na(a) ? 0 : array.sum(a))",
    );
    // A call that skips bars replays them, computing its array on the requested series.
    same_when_freed(
        "levels = array.from(close)\n\
         var float seen = 0.0\n\
         if bar_index % 17 == 0\n    \
         seen := request.security(syminfo.tickerid, \"5\", array.get(levels, 0))\n\
         plot(seen)",
    );
    // The request's own state holds collections across its candles.
    same_when_freed(
        "held() =>\n    var a = array.new_float()\n    array.push(a, close)\n    \
         b = array.from(close, open)\n    old = b[1]\n    \
         array.sum(a) + (na(old) ? 0 : array.sum(old))\n\
         plot(request.security(syminfo.tickerid, \"5\", held()))",
    );
}

#[test]
fn a_debugging_session_keeps_everything() {
    let data = bars(100, MINUTE_MS);
    let session = run_script(
        "//@version=6\nindicator(\"T\")\na = array.from(close)\nplot(array.get(a, 0))\n",
        &data,
        false,
        |session| {
            session.reclaim.collect_every_time();
            session.reclaim.keep_everything();
        },
    );
    assert_eq!(collections(&session), 100);
}
