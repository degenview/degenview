use std::collections::HashMap;

use degenview_market_core::Kline;

use crate::compiler::program::{BarEvent, BarPhase, SymbolInfo};
use crate::compiler::{self, LibraryResolver};
use crate::fixtures::{MINUTE_MS, bars, run_script};
use crate::outputs::PlotOutput;
use crate::runtime::arrays::Array;
use crate::runtime::collection_history::LONGEST;
use crate::runtime::session::Session;
use crate::runtime::state::RuntimeState;
use crate::runtime::value::{RefKind, RuntimeValue};
use crate::syntax::token::Limits;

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
    // The snapshots of the last four bars, and what `a`, `one` and `three` name.
    assert_eq!(live, 7);
}

#[test]
fn a_history_read_at_a_computed_offset_keeps_every_bar() {
    let live = same_when_freed(
        "a = array.new_float(1, close)\n\
         first = a[bar_index]\n\
         plot(array.get(first, 0))",
    );
    // A snapshot of every bar, and what `a` and `first` name.
    assert_eq!(live, 302);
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
         type Held\n    array<float> values\n\
         var array<Node> chain = array.new<Node>()\n\
         head = Node.new(close, na)\n\
         if array.size(chain) > 0\n    head.next := array.get(chain, array.size(chain) - 1)\n\
         if bar_index % 7 == 0\n    array.push(chain, head)\n\
         var map<string, Held> byName = map.new<string, Held>()\n\
         map.put(byName, str.tostring(bar_index % 3), Held.new(array.from(close)))\n\
         tail = na(head.next) ? head : head.next\n\
         plot(tail.price + array.get(map.get(byName, \"0\").values, 0))",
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

/// `line.all[n]` is the list as a confirmed bar left it: a tick that is rolled back leaves no line
/// in it, a line deleted since stays in it, and the lists older than the script reads are freed.
#[test]
fn a_drawing_list_history_over_live_ticks_is_what_confirmed_bars_left() {
    let session = same_when_freed_live(
        "l = line.new(bar_index, close, bar_index + 1, close)\n\
         line.delete(l[2])\n\
         prev = line.all[1]\n\
         plot(na(prev) ? na : line.all[1].size())\n\
         two = line.all[2]\n\
         plot(na(two) ? na : two.size())\n\
         plot(na(prev) ? na : line.get_x1(prev.first()))",
    );
    // Every bar ends with two lines; its list holds the older one, deleted on the bar after.
    let plotted = plots(&session);
    let last = |plot: usize| plotted[plot].values.last().copied().flatten();
    assert_eq!(last(0), Some(2.0));
    assert_eq!(last(1), Some(2.0));
    assert_eq!(last(2), None);
    assert!(collections(&session) < 8, "{}", collections(&session));
}

/// Loads a history and then runs each further bar as a chart receives it: a first tick, a changed
/// tick and its close. Returns the plots after every execution and the session as it ends.
fn live_ticks(body: &str, collect: Collect) -> (Vec<Vec<PlotOutput>>, Session) {
    const HISTORY: usize = 40;
    let data = bars(HISTORY + 60, MINUTE_MS);
    let mut session = run(body, &data[..HISTORY], collect);
    let mut seen = vec![plots(&session)];
    for bar in &data[HISTORY..] {
        let mut changed = bar.clone();
        changed.close *= 1.001;
        for (candle, phase) in [
            (bar.clone(), BarPhase::RealtimeTick { is_new: true }),
            (changed.clone(), BarPhase::RealtimeTick { is_new: false }),
            (changed, BarPhase::RealtimeClose { is_new: false }),
        ] {
            session
                .execute(BarEvent { candle, phase }, true, None)
                .expect("the tick runs");
            seen.push(plots(&session));
        }
    }
    (seen, session)
}

/// `same_when_freed` over live ticks: every execution's plots, rolled-back ones included. Returns
/// the session that freed.
fn same_when_freed_live(body: &str) -> Session {
    let (kept, all) = live_ticks(body, Collect::Never);
    let (freed, session) = live_ticks(body, Collect::EveryTime);
    let (all, left) = (collections(&all), collections(&session));
    for (execution, (kept, freed)) in kept.iter().zip(&freed).enumerate() {
        assert_eq!(kept, freed, "execution {execution}: {body}");
    }
    assert_eq!(kept.len(), freed.len());
    assert!(left < all, "nothing was freed ({left} of {all}): {body}");
    session
}

#[test]
fn varip_collections_survive_live_ticks() {
    // Grown on every tick, replaced on every tick, and reached only through other collections.
    same_when_freed_live(
        "type Held\n    array<float> values\n\
         varip array<float> grown = array.new_float()\n\
         array.push(grown, close)\n\
         varip array<float> replaced = array.from(0.0)\n\
         replaced := array.from(close, array.get(replaced, 0))\n\
         varip map<string, Held> byName = map.new<string, Held>()\n\
         map.put(byName, \"last\", Held.new(array.from(close, high)))\n\
         dropped = array.from(open)\n\
         plot(array.sum(grown))\n\
         plot(array.sum(replaced))\n\
         plot(array.sum(map.get(byName, \"last\").values) + array.get(dropped, 0))",
    );
    // A `varip` field of an object kept in a `var`, and of one made anew on every execution.
    same_when_freed_live(
        "type Ticks\n    varip array<float> seen\n    array<float> closed\n\
         var Ticks held = Ticks.new(array.new_float(), array.new_float())\n\
         array.push(held.seen, close)\n\
         array.push(held.closed, close)\n\
         fresh = Ticks.new(array.from(high), array.from(low))\n\
         plot(array.sum(held.seen))\n\
         plot(array.sum(held.closed) + array.sum(fresh.seen) + array.sum(fresh.closed))",
    );
    // Objects a `varip` variable names (left to the rollback, their `varip` fields aside) beside
    // one a `varip` array holds (kept whole).
    same_when_freed_live(
        "type Held\n    array<float> values\n    varip array<float> seen\n\
         varip Held named = Held.new(array.from(close), array.from(high))\n\
         array.push(named.values, close)\n\
         array.push(named.seen, close)\n\
         varip kept = array.from(Held.new(array.from(low), array.from(open)))\n\
         array.push(array.get(kept, 0).values, close)\n\
         dropped = array.from(open)\n\
         plot(array.sum(named.values) + array.sum(named.seen))\n\
         plot(array.sum(array.get(kept, 0).values) + array.get(dropped, 0))",
    );
    // Slices over an object `varip` names, held by an object made anew on every execution: the
    // ones earlier executions made must not count, swept or not.
    same_when_freed_live(
        "type Held\n    array<float> values\n\
         type Window\n    array<float> view\n\
         varip Held named = Held.new(array.from(0.0))\n\
         window = Window.new(named.values.slice(0, 1))\n\
         array.set(window.view, 0, array.get(window.view, 0) + close)\n\
         plot(array.get(window.view, 0))",
    );
    // A `varip` local of a function, one per call site.
    same_when_freed_live(
        "count(x) =>\n    varip array<float> n = array.new_float()\n    array.push(n, x)\n    \
         scratch = array.from(x)\n    array.sum(n) + array.get(scratch, 0)\n\
         plot(count(close))\n\
         if bar_index % 3 == 0\n    plot(count(high))",
    );
}

#[test]
fn rolled_back_ticks_leave_collections_and_their_histories_as_they_were() {
    same_when_freed_live(
        "var array<float> closes = array.new_float()\n\
         array.push(closes, close)\n\
         a = array.from(close)\n\
         older = a[3]\n\
         snapshot = array.copy(closes)\n\
         before = snapshot[1]\n\
         plot(array.sum(closes))\n\
         plot(na(older) ? 0 : array.get(older, 0))\n\
         plot(na(before) ? 0 : array.size(before))",
    );
    same_when_freed_live(
        "last(x) =>\n    held = array.new_float(1, x)\n    old = held[2]\n    \
         na(old) ? 0.0 : array.get(old, 0)\n\
         make(x) => array.new_float(1, x)\n\
         e = make(close)[2]\n\
         v = ta.valuewhen(bar_index % 7 == 0, array.from(high), 1)\n\
         plot(last(close) + (na(e) ? 0 : array.get(e, 0)) + (na(v) ? 0 : array.get(v, 0)))",
    );
}

#[test]
fn request_collections_survive_live_ticks() {
    same_when_freed_live(
        "held() =>\n    var a = array.new_float()\n    array.push(a, close)\n    \
         b = array.from(close, open)\n    old = b[1]\n    \
         array.sum(a) + (na(old) ? 0 : array.sum(old))\n\
         made = request.security(syminfo.tickerid, \"5\", array.new_float(3, close))\n\
         plot(request.security(syminfo.tickerid, \"5\", held()))\n\
         plot(na(made) ? 0 : array.sum(made))",
    );
}

/// The elements every array of the state holds.
fn elements(session: &Session) -> usize {
    session
        .working
        .arrays
        .values()
        .map(|array| array.own().len())
        .sum()
}

#[test]
fn a_library_constant_that_holds_a_collection_is_not_lost() {
    struct Library;
    impl LibraryResolver for Library {
        fn source_for_library(&self, _: &str) -> Option<String> {
            Some(
                "//@version=6\nlibrary(\"Mine\")\n\
                 export const pair = [array.from(1.0), 2]\n\
                 export first() =>\n    [values, count] = pair\n    array.get(values, 0) + count\n"
                    .to_owned(),
            )
        }
    }
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nimport user/Mine/1 as mine\nplot(mine.first())\n",
        Limits::default(),
        &Library,
    );
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        None,
        None,
    );
    session.reclaim.collect_every_time();
    session
        .evaluate(&bars(100, MINUTE_MS))
        .expect("script runs");
    assert_eq!(plots(&session)[0].values.last(), Some(&Some(3.0)));
}

#[test]
fn a_computed_history_does_not_widen_what_another_one_keeps() {
    let live = same_when_freed(
        "makeArray() => array.from(close)\n\
         before = makeArray()[1]\n\
         first = (open + close)[bar_index]\n\
         plot(first + (na(before) ? 0 : array.get(before, 0)))",
    );
    assert!(live <= 3, "{live}");
}

#[test]
fn what_a_script_lets_go_of_is_freed_though_it_makes_nothing_new() {
    let session = run(
        "type Big\n    array<float> values\n\
         var array<Big> held = array.new<Big>()\n\
         if bar_index == 0\n    for i = 0 to 79\n        \
         array.push(held, Big.new(array.new_float(5000, 1.0)))\n\
         if bar_index == 1\n    array.clear(held)\n\
         plot(array.size(held))",
        &bars(300, MINUTE_MS),
        Collect::WhenDue,
    );
    // The emptied array is all that is left.
    assert_eq!(collections(&session), 1);
}

#[test]
fn what_a_live_script_lets_go_of_is_freed_after_quiet_bars() {
    let data = bars(500, MINUTE_MS);
    // The last bar of the loaded history still holds everything; the next one lets it go.
    let mut session = run(
        "type Held\n    array<float> values\n\
         var array<Held> held = array.new<Held>()\n\
         if bar_index == 0\n    for i = 0 to 7\n        \
         array.push(held, Held.new(array.new_float(5000, 1.0)))\n\
         if bar_index == 40\n    array.clear(held)\n\
         plot(array.size(held))",
        &data[..40],
        Collect::WhenDue,
    );
    assert_eq!(collections(&session), 17);
    for bar in &data[40..] {
        let event = BarEvent {
            candle: bar.clone(),
            phase: BarPhase::RealtimeClose { is_new: true },
        };
        session.execute(event, true, None).expect("the bar runs");
    }
    assert_eq!(collections(&session), 1);
}

/// The most elements the collections of the chart hold after any of `data`, each a bar that closes
/// on a live chart, and what the sweeps walked. Those that share their elements count too.
fn live_garbage(body: &str, data: &[Kline]) -> (usize, usize) {
    let mut session = run(body, &data[..2], Collect::WhenDue);
    let mut most = 0;
    for bar in &data[2..] {
        let event = BarEvent {
            candle: bar.clone(),
            phase: BarPhase::RealtimeClose { is_new: true },
        };
        session.execute(event, true, None).expect("the bar runs");
        let state = &session.working;
        let maps: usize = state.maps.values().map(|map| map.count()).sum();
        let matrices: usize = state.matrices.values().map(|matrix| matrix.count()).sum();
        most = most.max(elements(&session) + maps + matrices);
    }
    (most, session.reclaim.walked)
}

/// What a read of a history gives out shares its elements until it is written to, on a later bar.
/// Then it has some of its own, which are garbage once the script lets go of it.
#[test]
fn a_past_collection_weighs_its_elements_once_it_is_written_to() {
    let data = bars(300, MINUTE_MS);
    let kinds = [
        (
            "array<float>",
            "array.new_float(4000, 0.0)",
            "kept.set(0, close)",
        ),
        (
            "matrix<float>",
            "matrix.new<float>(40, 100, 0.0)",
            "kept.set(0, 0, close)",
        ),
        (
            "map<int, float>",
            "map.new<int, float>()",
            "kept.put(0, close)",
        ),
    ];
    for (kind, new, write) in kinds {
        let fill = if kind.starts_with("map") {
            "if bar_index == 0\n    for i = 0 to 3999\n        a.put(i, 0.0)\n"
        } else {
            ""
        };
        let start = format!("var a = {new}\n{fill}");
        let (_, walked) = live_garbage(&format!("{start}p = a[1]\nplot(na(p) ? 0 : 1)"), &data);
        assert!(
            walked < 100_000,
            "{kind}: {walked} walked for a list that never changes"
        );
        let keeps = format!(
            "{start}var {kind} kept = na\nif not na(kept)\n    {write}\nkept := a[1]\n\
             plot(na(kept) ? 0 : 1)"
        );
        let (most, _) = live_garbage(&keeps, &data);
        assert!(most < 100_000, "{kind}: {most} elements held");
    }
}

#[test]
fn bigger_collections_than_before_are_freed_as_soon() {
    let session = run(
        "a = array.new_float(bar_index < 16 ? 1 : 5000, close)\nplot(array.get(a, 0))",
        &bars(300, MINUTE_MS),
        Collect::WhenDue,
    );
    assert!(elements(&session) < 60_000, "{}", elements(&session));
}

#[test]
fn walking_long_histories_costs_no_more_than_what_is_made() {
    const BARS: usize = 16_000;
    const MADE: usize = 1_000;
    // Sixteen series that name one array on every bar and are read as far back as one is kept. A
    // sweep that came at a fixed interval would walk four times as much as this bound.
    let mut body = "var held = array.from(1.0)\n".to_owned();
    for i in 0..16 {
        body += &format!("alias{i} = held\nfirst{i} = alias{i}[math.min(bar_index, {LONGEST})]\n");
    }
    body += &format!("made = array.new_float({MADE}, close)\nplot(array.get(made, 0))");
    let session = run(&body, &bars(BARS, MINUTE_MS), Collect::WhenDue);
    let walked = session.reclaim.walked;
    assert!(walked < 2 * BARS * MADE, "{walked}");
}

/// Expressions that keep collections on their own series, `var` ones grown and replaced, new ones
/// and their history, with a request nested inside, whose candles the outer one completes while it is only trying its
/// own developing candle.
const NESTED_REQUESTS: &str = "inner() =>\n    var s = array.new_float()\n    \
     var total = array.from(0.0)\n    total := array.from(array.get(total, 0) + close)\n    \
     array.push(s, close)\n    t = array.from(high)\n    p = t[1]\n    \
     array.sum(s) + (na(p) ? 0 : array.get(p, 0)) + array.get(total, 0)\n\
     outer() =>\n    var k = array.new_float()\n    \
     v = nz(request.security(syminfo.tickerid, \"15\", inner()))\n    array.push(k, v)\n    \
     made = array.from(v, close)\n    before = made[1]\n    \
     array.sum(k) + (na(before) ? 0 : array.sum(before))\n\
     plot(request.security(syminfo.tickerid, \"5\", outer()))\n\
     plot(request.security(syminfo.tickerid, \"5\", outer(), lookahead = barmerge.lookahead_on))\n\
     plot(request.security(\"BINANCE:ETHUSDT\", \"5\", outer()))\n\
     a = request.security(syminfo.tickerid, \"5\", array.new_float(3, close), \
     lookahead = barmerge.lookahead_on)\n\
     plot(na(a) ? 0 : array.sum(a))";

#[test]
fn nested_and_looking_ahead_requests_keep_what_a_rewind_brings_back() {
    same_when_freed(NESTED_REQUESTS);
    let session = same_when_freed_live(NESTED_REQUESTS);
    assert!(
        session.reclaim.left_checkpointed > 0,
        "no request committed inside a throw-away evaluation, so this proves nothing"
    );
}

#[test]
fn a_checkpointed_state_keeps_what_its_checkpoint_holds_aside() {
    let mut session = run("plot(close)", &bars(1, MINUTE_MS), Collect::EveryTime);
    let array = RuntimeValue::Ref(RefKind::Array, 1);
    let mut state = RuntimeState {
        next_reference: 1,
        ..RuntimeState::default()
    };
    state
        .arrays
        .insert(1, Array::from(vec![RuntimeValue::Int(7)]));
    state.variables.insert("a".to_owned(), array.clone());
    // An evaluation that will be thrown away, and one nested inside it, let go of the array.
    state.checkpoint();
    state.checkpoint();
    state.variables.insert("a".to_owned(), RuntimeValue::Na);
    session.reclaim.collect(&mut state);
    assert_eq!(state.arrays.len(), 1, "swept under a checkpoint");
    assert!(state.rewind());
    assert!(state.rewind());
    assert_eq!(state.variables["a"], array);
    assert_eq!(state.arrays[&1].own(), [RuntimeValue::Int(7)]);
    // With no checkpoint left, the same state is swept.
    state.variables.insert("a".to_owned(), RuntimeValue::Na);
    session.reclaim.collect(&mut state);
    assert!(state.arrays.is_empty());
}

#[test]
fn a_requests_state_stays_small_over_live_bars() {
    let data = bars(900, MINUTE_MS);
    let mut session = run(
        "made() =>\n    a = array.new_float(500, close)\n    array.get(a, 0)\n\
         plot(request.security(syminfo.tickerid, \"1\", made()))\n\
         plot(request.security(syminfo.tickerid, \"5\", made()))",
        &data[..300],
        Collect::WhenDue,
    );
    for bar in &data[300..] {
        let event = BarEvent {
            candle: bar.clone(),
            phase: BarPhase::RealtimeClose { is_new: true },
        };
        session.execute(event, true, None).expect("the bar runs");
    }
    let sites = &session.working.securities;
    assert_eq!(sites.len(), 2);
    for site in sites.values() {
        let left = site.state.arrays.len();
        assert!(left < 200, "{left} arrays left in a request's state");
    }
}

#[test]
fn a_debugging_session_keeps_what_any_history_names() {
    let data = bars(100, MINUTE_MS);
    let session = run_script(
        "//@version=6\nindicator(\"T\")\na = array.from(close)\nplot(array.get(a, 0) + array.sum(array.from(open, close)))\n",
        &data,
        false,
        |session| {
            session.reclaim.collect_every_time();
            session.reclaim.keep_all_histories();
        },
    );
    // The program reads no earlier `a`, but the debugger can. Nothing can show the other array.
    assert_eq!(collections(&session), 100);
}

/// What is kept of a history follows the offsets that are the same on every bar, not only those
/// written as a number.
#[test]
fn an_input_offset_keeps_no_more_than_it_reads() {
    let kept = |body: &str| {
        let body = format!("n = input.int(10)\nvar a = array.new_int()\na.push(bar_index)\n{body}");
        collections(&run(&body, &bars(1_000, MINUTE_MS), Collect::EveryTime))
    };
    let read = |offset: &str| kept(&format!("p = a[{offset}]\nplot(na(p) ? 0 : p.size())"));
    // The array, the last bar's snapshot and one for each bar back it can read, and the copy the
    // last bar read.
    assert_eq!(read("n"), 1 + 11 + 1);
    assert_eq!(read("n - 1"), 1 + 10 + 1);
    assert_eq!(read("2 * n + 1"), 1 + 22 + 1);
    assert_eq!(read("bar_index % 2 + n"), 1 + 1_000 + 1);
    // Another value from the tenth bar on.
    let assigned = kept("if bar_index == 10\n    n := 500\np = a[n]\nplot(na(p) ? 0 : p.size())");
    assert_eq!(assigned, 1 + 1_000 + 1);
    // A parameter or a local that shares the input's name is another variable.
    for body in [
        "back(array<int> x, int n) => x[n]\np = back(a, bar_index % 50)",
        "p = a\nif bar_index % 2 == 0\n    int n = bar_index % 50\n    p := a[n]",
    ] {
        let kept = same_when_freed(&format!(
            "n = input.int(1)\nvar a = array.new_int()\na.push(bar_index)\n{body}\nplot(na(p) ? 0 : p.size())"
        ));
        assert!(kept > 300, "{body}: {kept}");
    }
}

#[test]
fn an_input_offset_follows_the_value_the_input_is_given() {
    let source = "//@version=6\nindicator(\"T\")\nn = input.int(3)\nvar a = array.new_int()\na.push(bar_index)\n\
                  p = a[n]\nplot(na(p) ? 0 : p.size())\n";
    let program =
        crate::compiler::compile(source, Default::default(), &crate::compiler::NoLibraries);
    let id = program.input_schema.inputs[0].id.clone();
    let data = bars(200, MINUTE_MS);
    let mut session = run_script(source, &data, false, |session| {
        session.reclaim.collect_every_time();
    });
    let last = |session: &Session| *plots(session)[0].values.last().unwrap();
    assert_eq!(last(&session), Some(197.0));
    session.reset(Some(
        [(id, crate::compiler::program::InputValue::Int(50))].into(),
    ));
    for bar in &data {
        let event = crate::compiler::program::BarEvent {
            candle: bar.clone(),
            phase: crate::compiler::program::BarPhase::Historical,
        };
        session.execute(event, true, None).expect("the bar runs");
    }
    assert_eq!(last(&session), Some(150.0));
}

/// A deleted table is kept only while a handle could ask something of it. Moving `first` deletes the
/// table at the target only while its entry is there, so a lost one would show in the plot.
#[test]
fn deleted_tables_do_not_accumulate() {
    let body = "var table first = table.new(position.top_left, 2, 1)\n\
                t = table.new(position.top_left, 1, 1)\n\
                table.clear(first, 1, 0)\n\
                table.clear(t[1], 0, 0)\n\
                other = table.new(position.top_right, 1, 1)\n\
                table.set_position(first, bar_index % 2 == 0 ? position.top_right : position.top_left)\n\
                plot(array.size(table.all))";
    let data = bars(300, MINUTE_MS);
    let kept = run(body, &data, Collect::Never);
    let freed = run(body, &data, Collect::EveryTime);
    assert_eq!(plots(&kept), plots(&freed));
    assert!(kept.working.deleted_tables.len() > 300);
    // `first`, and the last bar's `t` (the move on its odd bar index deletes it) and `t[1]`.
    assert_eq!(freed.working.deleted_tables.len(), 3);
}
