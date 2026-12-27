//! An unconfirmed realtime tick is taken back before the next execution of its bar: whatever it did
//! to the state is gone, and the state is not copied to get that.

use crate::compiler::program::{BarEvent, BarPhase};
use crate::fixtures::{MINUTE_MS, bars, run_script};
use crate::runtime::session::Session;
use degenview_market_core::Kline;

/// Something in every part of the state: histories, `ta.*` sites, a local's history, every kind of
/// per-bar output, drawings, collections read and written, objects, a request and a `once`.
const INDICATOR: &str = "//@version=6
indicator(\"Rollback\", overlay = true)
type Bag
    array<float> values
    float total = 0.0
counted() =>
    var int n = 0
    n += 1
    twice = n * 2
    n + nz(twice[1])
var seen = array.new<float>()
var keyed = map.new<int, float>()
var grid = matrix.new<float>(1, 1, 0.0)
var quiet = array.new<float>(3, 1.0)
var bag = Bag.new(array.new<float>())
var status = table.new(position.top_right, 1, 1)
array.push(seen, close)
if array.size(seen) > 5
    array.shift(seen)
keyed.put(bar_index % 7, close)
grid.set(0, 0, grid.get(0, 0) + close)
bag.values.push(close)
if bag.values.size() > 4
    bag.values.shift()
bag.total += close
fresh = array.from(open, close)
table.new(position.bottom_left, 1, 1)
table.cell(status, 0, 0, str.tostring(close))
if bar_index % 5 == 0
    label.new(bar_index, high, str.tostring(close))
    line.new(bar_index, low, bar_index + 1, high)
[plus, minus, adx] = ta.dmi(3, 3)
p = plot(array.sum(seen) + keyed.size() + grid.get(0, 0) + bag.total + array.sum(fresh) + array.sum(quiet))
q = plot(counted() + ta.ema(close, 3) + ta.obv + ta.vwap + ta.sar(0.02, 0.02, 0.2) + nz(adx) + nz(close[2]))
fill(p, q, color = close > open ? color.green : na)
plot(request.security(syminfo.tickerid, \"5\", ta.sma(close, 3) + ta.cum(1)))
plotshape(close > open, text = \"u\")
plotchar(close < open, char = \"d\")
plotarrow(close - open)
plotcandle(open, high, low, close)
bgcolor(close > open ? color.green : color.red)
barcolor(close > open ? color.lime : na)
hline(100)
";

const STRATEGY: &str = "//@version=6
strategy(\"Rollback\", overlay = true, calc_on_every_tick = true, pyramiding = 3)
if close > open
    strategy.entry(\"L\" + str.tostring(bar_index % 3), strategy.long)
if close < open * 0.995
    strategy.close_all()
strategy.exit(\"X\", stop = close * 0.97, limit = close * 1.02)
plot(strategy.equity)
plot(strategy.closedtrades)
";

/// The scripts and how long their bars are. The strategy also runs on days, whose returns its report
/// measures.
const RUNS: [(&str, i64); 3] = [
    (INDICATOR, MINUTE_MS),
    (STRATEGY, MINUTE_MS),
    (STRATEGY, 24 * 60 * MINUTE_MS),
];

fn run(session: &mut Session, candle: &Kline, phase: BarPhase) {
    let _ = session.execute(
        BarEvent {
            candle: candle.clone(),
            phase,
        },
        true,
        None,
    );
}

/// A tick of `bar` that went somewhere the bar did not end up.
fn wandering(bar: &Kline, step: usize) -> Kline {
    let factor = 1.0 + (step % 5) as f64 * 0.013 - 0.026;
    Kline {
        high: bar.high * 1.05,
        low: bar.low * 0.95,
        close: bar.close * factor,
        volume: bar.volume * step as f64,
        ..bar.clone()
    }
}

/// Runs `bars` after a history of 60: `ticks` unconfirmed ticks of each bar, then its close.
fn live(source: &str, history: &[Kline], bars: &[Kline], ticks: usize) -> Session {
    let mut session = run_script(source, history, false, |_| {});
    for bar in bars {
        for step in 0..ticks {
            let phase = BarPhase::RealtimeTick { is_new: step == 0 };
            run(&mut session, &wandering(bar, step), phase);
        }
        run(
            &mut session,
            bar,
            BarPhase::RealtimeClose { is_new: ticks == 0 },
        );
    }
    session
}

#[test]
fn ticks_leave_nothing_behind_once_the_bar_closes() {
    for (source, step) in RUNS {
        let all = bars(90, step);
        let (history, later) = all.split_at(60);
        let ticked = live(source, history, later, 6);
        let closed = live(source, history, later, 0);
        assert_eq!(
            format!("{:?}", ticked.output()),
            format!("{:?}", closed.output())
        );
    }
}

#[test]
fn a_tick_starts_from_the_closed_bars_whatever_ticks_came_before() {
    for (source, step) in RUNS {
        let all = bars(61, step);
        let (bar, history) = all.split_last().expect("bars");
        let tick = BarPhase::RealtimeTick { is_new: false };
        let mut once = run_script(source, history, false, |_| {});
        run(&mut once, bar, tick);
        let mut often = run_script(source, history, false, |_| {});
        for step in 0..8 {
            run(&mut often, &wandering(bar, step), tick);
        }
        run(&mut often, bar, tick);
        assert_eq!(
            format!("{:?}", once.output()),
            format!("{:?}", often.output())
        );
    }
}

#[test]
fn a_tick_that_fails_leaves_the_closed_bars() {
    let source = "//@version=6
indicator(\"Fails\")
var seen = array.new<float>()
array.push(seen, close)
if barstate.isrealtime
    runtime.error(\"stop\")
plot(array.size(seen))
";
    let all = bars(21, MINUTE_MS);
    let (bar, history) = all.split_last().expect("bars");
    let mut session = run_script(source, history, false, |_| {});
    let before = format!("{:?}", session.output());
    run(&mut session, bar, BarPhase::RealtimeTick { is_new: true });
    assert!(session.is_halted());
    assert_eq!(format!("{:?}", session.output()), before);
}

/// The regression that matters for speed: a tick writes where the closed bars are, so none of the
/// per-bar series, nor a collection it only reads, moves to a new allocation.
#[test]
fn a_tick_copies_no_history() {
    let all = bars(2_001, MINUTE_MS);
    let (bar, history) = all.split_last().expect("bars");
    let source = "//@version=6
indicator(\"Still\")
var values = array.new<float>()
if barstate.ishistory
    array.push(values, close)
plot(array.get(values, 0) + ta.sma(close, 5))
";
    let mut session = run_script(source, history, false, |_| {});
    let tick = BarPhase::RealtimeTick { is_new: false };
    // The first tick may grow a vector that was full.
    run(&mut session, bar, tick);
    let places = |session: &Session| {
        let state = &session.working;
        let plot = state.plots.values().next().expect("plot");
        let ta = state.ta_states.values().next().expect("ta site");
        let array = state.arrays.values().next().expect("array");
        (
            state.histories["close"].as_ptr(),
            ta.inputs.as_ptr(),
            plot.values.as_ptr(),
            array.own().as_ptr(),
        )
    };
    let before = places(&session);
    for _ in 0..5 {
        run(&mut session, bar, tick);
    }
    assert_eq!(places(&session), before);
}

/// A table replaces the one at its position by deleting it; on a tick, that deletion is taken back
/// with the rest. The tick's volume picks what the script does.
#[test]
fn a_table_replaced_on_a_tick_is_back_on_the_next() {
    let source = "//@version=6
indicator(\"Tables\", overlay = true)
var kept = table.new(position.top_right, 1, 1)
var mover = table.new(position.top_left, 1, 1)
if barstate.isfirst
    table.cell(kept, 0, 0, \"kept\")
    table.cell(mover, 0, 0, \"mover\")
if volume == 111
    table.cell(table.new(position.top_right, 1, 1), 0, 0, \"new\")
if volume == 222
    table.set_position(mover, position.top_right)
var dead = table.new(position.bottom_left, 1, 1)
table.delete(dead)
if volume == 333
    table.set_position(dead, position.top_left)
";
    let held = |session: &Session| -> Vec<String> {
        assert!(!session.is_halted());
        let tables = session.output().tables;
        tables
            .iter()
            .map(|table| format!("{:?} {}", table.position, table.cells[0].text))
            .collect()
    };
    let all = bars(21, MINUTE_MS);
    let (bar, history) = all.split_last().expect("bars");
    let with_volume = |volume: f64| Kline {
        volume,
        ..bar.clone()
    };
    let mut session = run_script(source, history, false, |_| {});
    let before = ["TopRight kept", "TopLeft mover"];
    assert_eq!(held(&session), before);
    let tick = BarPhase::RealtimeTick { is_new: false };
    for (volume, during) in [
        (111.0, &["TopLeft mover", "TopRight new"][..]),
        (222.0, &["TopRight mover"][..]),
    ] {
        run(&mut session, &with_volume(volume), tick);
        assert_eq!(held(&session), during);
        run(&mut session, bar, tick);
        assert_eq!(held(&session), before);
    }
    // Where a deleted table was last put is taken back too: moving it there deletes again.
    for _ in 0..2 {
        run(&mut session, &with_volume(333.0), tick);
        assert_eq!(held(&session), ["TopRight kept"]);
        run(&mut session, bar, tick);
        assert_eq!(held(&session), before);
    }
    // What the closing execution does is kept.
    let close = BarPhase::RealtimeClose { is_new: false };
    run(&mut session, &with_volume(222.0), close);
    assert_eq!(held(&session), ["TopRight mover"]);
}

/// Who held an object first (`runtime::session::first_holders`) does not depend on how many
/// executions a bar had: here a live bar of its close alone puts a `var`'s object in a `varip`
/// array.
#[test]
fn a_var_object_given_to_varip_on_a_bar_without_ticks_rolls_back_on_the_next() {
    let source = "//@version=6
indicator(\"Holders\")
type H
    int n = 0
var a = H.new()
varip r = array.new<H>()
if barstate.isrealtime
    if r.size() == 0
        r.push(a)
    held = r.get(0)
    held.n += 1
plot(a.n)
";
    let all = bars(22, MINUTE_MS);
    let mut session = live(source, &all[..20], &all[20..21], 0);
    let read = |session: &Session| session.output().plots[0].values.last().copied().flatten();
    assert_eq!(read(&session), Some(1.0));
    for phase in [
        BarPhase::RealtimeTick { is_new: true },
        BarPhase::RealtimeTick { is_new: false },
        BarPhase::RealtimeClose { is_new: false },
    ] {
        run(&mut session, &all[21], phase);
        assert_eq!(read(&session), Some(2.0));
    }
}
