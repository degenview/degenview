//! An evaluation of a request's candle that does not commit it (read ahead with `lookahead_on`, or
//! still developing) is thrown away: whatever it did to the request's state is taken back.

use super::lookahead::{hourly, plot_values};
use crate::pine::tests::bench::run_script;

const BUCKET: usize = 4;

/// Functions that leave something behind in every part of a request's state.
const FUNCTIONS: &str = "type Bag
    array<float> values
    float total = 0.0
collections() =>
    var seen = array.new<float>()
    var keyed = map.new<int, float>()
    var grid = matrix.new<float>(1, 1, 0.0)
    var bag = Bag.new(array.new<float>())
    array.push(seen, close)
    keyed.put(array.size(seen), close)
    grid.set(0, 0, grid.get(0, 0) + close)
    bag.values.push(close)
    bag.total += close
    fresh = array.from(open, close)
    array.sum(seen) + keyed.size() * 1000 + grid.get(0, 0) + bag.total + bag.values.size() + array.sum(fresh)
counted() =>
    var int n = 0
    n += 1
    step = n * 2
    n + nz(step[1]) + nz(close[1])
indicators() =>
    [plus, minus, adx] = ta.dmi(3, 3)
    ta.ema(close, 3) + nz(ta.tsi(close, 2, 3)) + nz(adx) + ta.obv + ta.vwap + ta.cum(close) + ta.sar(0.02, 0.02, 0.2) + nz(ta.valuewhen(close > open, close, 1)) + ta.barssince(close > open)
nested() =>
    request.security(syminfo.tickerid, \"240\", ta.cum(close), lookahead = barmerge.lookahead_on) + ta.sma(close, 2)
";

/// What a bucket reads ahead is what the run that completes it computes: the same candle on the
/// same state. Anything an earlier throw-away evaluation left behind would show as a difference.
#[test]
fn a_candle_read_ahead_leaves_nothing_behind() {
    let chart = hourly(40);
    for expression in ["collections()", "counted()", "indicators()", "nested()"] {
        let source = format!(
            "//@version=6\nindicator(\"T\")\n{FUNCTIONS}\
             plot(request.security(syminfo.tickerid, \"240\", {expression}, lookahead = barmerge.lookahead_on), \"ahead\")\n\
             plot(request.security(syminfo.tickerid, \"240\", {expression}), \"closed\")\n"
        );
        let session = run_script(&source, &chart, false, |_| {});
        let ahead = plot_values(&session, "ahead");
        let closed = plot_values(&session, "closed");
        assert!(ahead.last().is_some_and(Option::is_some), "{expression}");
        for (index, value) in ahead.iter().enumerate() {
            let last = (index / BUCKET) * BUCKET + BUCKET - 1;
            assert_eq!(*value, closed[last], "{expression} on bar {index}");
        }
    }
}
