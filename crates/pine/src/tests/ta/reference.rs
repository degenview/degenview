//! A `ta.*` built-in against the formula TradingView documents for it, written out in Pine from the
//! definition. Each test plots both and compares them bar by bar (the same bars, `na` where the
//! other is `na`), on a random walk, so a built-in that drifts from its definition fails here.

use crate::fixtures::{bars, run_script};
use crate::tests::varip::live_bar;

/// The plotted series of `source`, one `Vec` per `plot`, over `count` one-minute bars.
pub(in crate::tests) fn plots(source: &str, count: usize) -> Vec<Vec<Option<f64>>> {
    let data = bars(count, 60_000);
    let session = run_script(source, &data, false, |_| {});
    session
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect()
}

/// Asserts two series agree: both `na` on the same bars, and within `tolerance` elsewhere.
pub(super) fn assert_same(label: &str, built_in: &[Option<f64>], reference: &[Option<f64>]) {
    assert_eq!(built_in.len(), reference.len(), "{label}: length");
    for (bar, (a, b)) in built_in.iter().zip(reference).enumerate() {
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!(
                (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0),
                "{label}: bar {bar}: built-in {a} against reference {b}"
            ),
            _ => panic!("{label}: bar {bar}: built-in {a:?} against reference {b:?}"),
        }
    }
}

fn first_value(series: &[Option<f64>]) -> Option<usize> {
    series.iter().position(Option::is_some)
}

#[test]
fn macd_follows_its_lengths() {
    let plotted = plots(
        "//@version=6
indicator(\"Macd\")
[line, signal, hist] = ta.macd(close, 5, 35, 5)
fast = ta.ema(close, 5)
slow = ta.ema(close, 35)
reference = fast - slow
plot(line)
plot(signal)
plot(hist)
plot(reference)
plot(ta.ema(reference, 5))
plot(reference - ta.ema(reference, 5))
",
        1_500,
    );
    assert_same("line", &plotted[0], &plotted[3]);
    assert_same("signal", &plotted[1], &plotted[4]);
    assert_same("histogram", &plotted[2], &plotted[5]);
    // The slow EMA seeds on its 35th value; the signal on the fifth value of the line.
    assert_eq!(first_value(&plotted[0]), Some(34));
    assert_eq!(first_value(&plotted[1]), Some(38));
}

#[test]
fn macd_with_the_default_lengths_matches_the_ema_composition() {
    let plotted = plots(
        "//@version=6
indicator(\"Macd\")
[line, signal, hist] = ta.macd(close, 12, 26, 9)
plot(line)
plot(ta.ema(close, 12) - ta.ema(close, 26))
plot(signal)
plot(ta.ema(ta.ema(close, 12) - ta.ema(close, 26), 9))
",
        800,
    );
    assert_same("line", &plotted[0], &plotted[1]);
    assert_same("signal", &plotted[2], &plotted[3]);
}

/// TradingView's printed reference for `ta.supertrend`, as a function the script calls.
const SUPERTREND_REFERENCE: &str = "
f_supertrend(float factor, simple int atrPeriod) =>
    src = hl2
    atr = ta.atr(atrPeriod)
    upperBand = src + factor * atr
    lowerBand = src - factor * atr
    prevLowerBand = nz(lowerBand[1])
    prevUpperBand = nz(upperBand[1])
    lowerBand := lowerBand > prevLowerBand or close[1] < prevLowerBand ? lowerBand : prevLowerBand
    upperBand := upperBand < prevUpperBand or close[1] > prevUpperBand ? upperBand : prevUpperBand
    int direction = na
    float superTrend = na
    prevSuperTrend = superTrend[1]
    if na(atr[1])
        direction := 1
    else if prevSuperTrend == prevUpperBand
        direction := close > upperBand ? -1 : 1
    else
        direction := close < lowerBand ? 1 : -1
    superTrend := direction == -1 ? lowerBand : upperBand
    [superTrend, direction]
";

#[test]
fn supertrend_equals_the_reference_code_from_the_first_bar() {
    let source = format!(
        "//@version=6
indicator(\"Supertrend\", overlay = true)
{SUPERTREND_REFERENCE}
[line, direction] = ta.supertrend(3, 10)
[expected, expectedDirection] = f_supertrend(3, 10)
plot(line)
plot(expected)
plot(direction)
plot(expectedDirection)
"
    );
    let plotted = plots(&source, 2_000);
    assert_same("line", &plotted[0], &plotted[1]);
    assert_same("direction", &plotted[2], &plotted[3]);
    assert_eq!(
        plotted[0][0],
        Some(0.0),
        "the first bar is 0 on TradingView"
    );
    assert!(plotted[0][1].is_none());
    assert_eq!(first_value(&plotted[0][1..]), Some(8), "real from bar 9");
}

#[test]
fn supertrend_works_inside_a_request() {
    let source = format!(
        "//@version=6
indicator(\"Supertrend\", overlay = true)
{SUPERTREND_REFERENCE}
[line, direction] = request.security(syminfo.tickerid, \"5\", ta.supertrend(3, 10))
[expected, expectedDirection] = request.security(syminfo.tickerid, \"5\", f_supertrend(3, 10))
plot(line)
plot(expected)
plot(direction)
plot(expectedDirection)
"
    );
    let data = bars(1_500, 60_000);
    let session = run_script(&source, &data, true, |_| {});
    let plotted: Vec<Vec<Option<f64>>> = session
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect();
    assert_same("line", &plotted[0], &plotted[1]);
    assert_same("direction", &plotted[2], &plotted[3]);
    assert!(plotted[0].iter().flatten().count() > 100);
}

#[test]
fn named_arguments_of_supertrend_and_sar_bind_by_name() {
    let plotted = plots(
        "//@version=6
indicator(\"Named\", overlay = true)
[line, direction] = ta.supertrend(3, 10)
[swapped, swappedDirection] = ta.supertrend(atrPeriod = 10, factor = 3)
[named, namedDirection] = ta.supertrend(factor = 3, atrPeriod = 10)
plot(line)
plot(swapped)
plot(named)
plot(direction)
plot(swappedDirection)
plot(namedDirection)
plot(ta.sar(0.02, 0.03, 0.3))
plot(ta.sar(max = 0.3, inc = 0.03, start = 0.02))
plot(ta.sar())
plot(ta.sar(0.02, 0.02, 0.2))
",
        2_000,
    );
    assert_same("supertrend, reordered", &plotted[0], &plotted[1]);
    assert_same("supertrend, named in order", &plotted[0], &plotted[2]);
    assert_same("direction, reordered", &plotted[3], &plotted[4]);
    assert_same("direction, named in order", &plotted[3], &plotted[5]);
    assert_same("sar, reordered", &plotted[6], &plotted[7]);
    assert_same("sar defaults", &plotted[8], &plotted[9]);
}

#[test]
fn the_vwap_variable_equals_vwap_of_hlc3_and_can_be_read_more_than_once() {
    let plotted = plots(
        "//@version=6
indicator(\"Vwap\", overlay = true)
plot(ta.vwap)
plot(ta.vwap(hlc3))
plot(ta.vwap + 0)
plot(ta.vwap[1])
plot(ta.vwap(hlc3)[1])
",
        3_000,
    );
    assert_same("variable", &plotted[0], &plotted[1]);
    assert_same("second read", &plotted[0], &plotted[2]);
    assert_same("history", &plotted[3], &plotted[4]);
    assert!(plotted[0].iter().flatten().count() > 2_900);
}

#[test]
fn a_vwap_variable_read_only_now_and_then_still_covers_every_bar() {
    let plotted = plots(
        "//@version=6
indicator(\"Vwap\", overlay = true)
every = ta.vwap(hlc3)
sometimes = bar_index % 7 == 6 or bar_index == 9
plot(sometimes ? ta.vwap : na)
plot(sometimes ? every : na)
late = bar_index == 40
plot(late ? ta.vwap : na)
plot(late ? every : na)
",
        400,
    );
    assert_same("every seventh bar", &plotted[0], &plotted[1]);
    assert_same("first read on bar 40", &plotted[2], &plotted[3]);
    assert!(plotted[0].iter().flatten().count() > 50);
}

#[test]
fn the_vwap_variable_works_where_a_script_may_put_it() {
    // Alone in the script (nothing else reads hlc3 or the function): against a run of the function.
    let alone = plots(
        "//@version=6
indicator(\"Alone\", overlay = true)
plot(bar_index % 5 == 4 ? ta.vwap : na)
plot(ta.vwap)
",
        600,
    );
    let reference = plots(
        "//@version=6
indicator(\"Reference\", overlay = true)
v = ta.vwap(hlc3)
plot(bar_index % 5 == 4 ? v : na)
plot(v)
",
        600,
    );
    assert_same("sparse alone", &alone[0], &reference[0]);
    assert_same("every bar alone", &alone[1], &reference[1]);
    // TradingView: a value from bar 0 (the bar's own hlc3), never na while it warms up.
    assert!(alone[1][0].is_some());

    // Through a user function, a variable declaration, history and a higher timeframe.
    let plotted = plots(
        "//@version=6
indicator(\"Places\", overlay = true)
f() => ta.vwap
var float kept = na
kept := ta.vwap
v = ta.vwap(hlc3)
plot(f())
plot(v)
plot(kept)
plot(v)
plot(ta.vwap[3])
plot(v[3])
plot(request.security(syminfo.tickerid, \"5\", ta.vwap))
plot(request.security(syminfo.tickerid, \"5\", ta.vwap(hlc3)))
plot(math.max(ta.vwap, close) - math.max(v, close))
plot(0.0)
",
        1_500,
    );
    assert_same("user function", &plotted[0], &plotted[1]);
    assert_same("var declaration", &plotted[2], &plotted[3]);
    assert_same("history", &plotted[4], &plotted[5]);
    assert_same("security", &plotted[6], &plotted[7]);
    assert_same("operand", &plotted[8], &plotted[9]);
}

#[test]
fn the_cumulative_variables_keep_a_state_each() {
    // Read together, every variable must give what it gives alone: they share one table of
    // states, so a slot taken by two of them would show up here.
    let alone = |variable: &str| {
        plots(
            &format!("//@version=6\nindicator(\"One\")\nplot({variable})\n"),
            800,
        )
        .remove(0)
    };
    let names = crate::builtins::ta::extra::VARIABLES.map(|variable| variable.name);
    let together = plots(
        &format!(
            "//@version=6\nindicator(\"All\")\n{}",
            names
                .iter()
                .map(|name| format!("plot({name})\n"))
                .collect::<String>()
        ),
        800,
    );
    for (name, plotted) in names.iter().zip(&together) {
        assert_same(name, plotted, &alone(name));
    }
}

#[test]
fn stdev_and_variance_honour_biased() {
    let plotted = plots(
        "//@version=6
indicator(\"Dispersion\")
n = 20
sampleVariance = ta.variance(close, n) * n / (n - 1)
plot(ta.variance(close, n, false))
plot(sampleVariance)
plot(ta.stdev(close, n, false))
plot(math.sqrt(sampleVariance))
plot(ta.stdev(close, n))
plot(ta.stdev(close, n, true))
plot(ta.variance(close, 1, false))
",
        600,
    );
    assert_same("variance", &plotted[0], &plotted[1]);
    assert_same("stdev", &plotted[2], &plotted[3]);
    assert_same("stdev is biased by default", &plotted[4], &plotted[5]);
    assert!(
        plotted[6].iter().all(Option::is_none),
        "one value has no sample variance"
    );
}

#[test]
fn bbw_is_the_band_width_in_percent() {
    let plotted = plots(
        "//@version=6
indicator(\"Bbw\")
[basis, upper, lower] = ta.bb(close, 20, 2)
plot(ta.bbw(close, 20, 2))
plot((upper - lower) / basis * 100)
",
        600,
    );
    assert_same("bbw", &plotted[0], &plotted[1]);
}

#[test]
fn iii_is_the_intensity_of_each_bar_not_a_running_total() {
    let plotted = plots(
        "//@version=6
indicator(\"Iii\")
plot(ta.iii)
plot(high == low ? na : ((2 * close - high - low) / (high - low)) * volume)
",
        600,
    );
    assert_same("iii", &plotted[0], &plotted[1]);
}

#[test]
fn obv_pvt_and_cum_start_on_the_second_bar_like_their_reference_code() {
    let plotted = plots(
        "//@version=6
indicator(\"Cumulative\")
plot(ta.obv)
plot(ta.cum(math.sign(ta.change(close)) * volume))
plot(ta.pvt)
plot(ta.cum((ta.change(close) / close[1]) * volume))
plot(ta.cum(bar_index < 3 ? na : 1))
",
        600,
    );
    assert_same("obv", &plotted[0], &plotted[1]);
    assert_same("pvt", &plotted[2], &plotted[3]);
    assert_eq!(first_value(&plotted[0]), Some(1));
    assert_eq!(first_value(&plotted[2]), Some(1));
    assert_eq!(plotted[4][2], None, "cum of a leading na is na");
    assert_eq!(plotted[4][3], Some(1.0));
}

#[test]
fn stdev_and_variance_take_named_and_positional_arguments_alike() {
    let plotted = plots(
        "//@version=6
indicator(\"Named dispersion\")
plot(ta.stdev(close, 20, false))
plot(ta.stdev(source = close, length = 20, biased = false))
plot(ta.stdev(length = 20, source = close, biased = false))
plot(ta.variance(close, 20))
plot(ta.variance(close, length = 20))
plot(ta.variance(close, 20, true))
plot(ta.variance(close, biased = true, length = 20))
",
        600,
    );
    assert_same("stdev named", &plotted[0], &plotted[1]);
    assert_same("stdev reordered", &plotted[0], &plotted[2]);
    assert_same("variance mixed", &plotted[3], &plotted[4]);
    assert_same("variance explicit biased", &plotted[3], &plotted[5]);
    assert_same("variance named biased", &plotted[3], &plotted[6]);
}

#[test]
fn the_volume_variables_follow_a_live_bar_like_their_formulas() {
    // The bar being drawn is recomputed on every tick and folded for good only when it closes: the
    // variable must give what the formula written out in Pine gives at each of the four stages
    // (the history, the live bar's first tick, a changed tick and its close).
    let seen = live_bar(
        "plot(ta.obv)
plot(ta.cum(math.sign(ta.change(close)) * volume))
plot(ta.pvt)
plot(ta.cum(ta.change(close) / close[1] * volume))
plot(ta.accdist)
plot(ta.cum(close == high and close == low or high == low ? 0.0 : (2 * close - low - high) / (high - low) * volume))
plot(ta.iii)
plot((2 * close - high - low) / (high - low) * volume)
plot(ta.wvad)
plot((close - open) / (high - low) * volume)",
    );
    assert_eq!(seen.len(), 4);
    for (stage, plotted) in seen.iter().enumerate() {
        for (name, pair) in ["obv", "pvt", "accdist", "iii", "wvad"]
            .iter()
            .zip(plotted.chunks(2))
        {
            assert!(
                (pair[0] - pair[1]).abs() <= 1e-9 * pair[0].abs().max(pair[1].abs()).max(1.0),
                "stage {stage}: {name} {} against its formula {}",
                pair[0],
                pair[1]
            );
        }
    }
    // The changed tick moved the close, so a total that depends on its size moved with it, and the
    // close kept that value.
    assert_ne!(seen[1][2], seen[2][2], "pvt follows the changed tick");
    assert_eq!(
        seen[2], seen[3],
        "the close folds what the last tick showed"
    );
}

#[test]
fn stdev_and_variance_over_a_window_of_one() {
    let plotted = plots(
        "//@version=6
indicator(\"One\")
plot(ta.stdev(close, 1))
plot(ta.variance(close, 1))
plot(ta.stdev(close, 1, false))
plot(ta.variance(close, 1, false))
plot(ta.stdev(close, 2, false))
",
        50,
    );
    assert!(
        plotted[0].iter().all(|v| *v == Some(0.0)),
        "population of one is 0"
    );
    assert!(plotted[1].iter().all(|v| *v == Some(0.0)));
    assert!(
        plotted[2].iter().all(Option::is_none),
        "no sample figure of one value"
    );
    assert!(plotted[3].iter().all(Option::is_none));
    assert_eq!(
        first_value(&plotted[4]),
        Some(1),
        "a sample needs two values"
    );
}

#[test]
fn stdev_and_variance_with_a_length_that_is_not_a_window_are_na() {
    let plotted = plots(
        "//@version=6
indicator(\"None\")
plot(ta.stdev(close, 0))
plot(ta.stdev(close, -3, false))
plot(ta.variance(close, 0, false))
plot(ta.variance(close, -1))
",
        50,
    );
    for series in &plotted {
        assert!(series.iter().all(Option::is_none));
    }
}

#[test]
fn the_sample_figure_is_the_population_one_scaled_wherever_the_window_is_complete() {
    // A source with gaps: both are na on the same bars (a window with a missing value), and the
    // ratio is the same wherever they have a value.
    let plotted = plots(
        "//@version=6
indicator(\"Gaps\")
source = bar_index % 17 == 3 ? na : close
n = 10
plot(ta.stdev(source, n, false))
plot(ta.stdev(source, n) * math.sqrt(n / (n - 1.0)))
plot(ta.variance(source, n, false))
plot(ta.variance(source, n) * n / (n - 1.0))
",
        400,
    );
    assert_same("stdev", &plotted[0], &plotted[1]);
    assert_same("variance", &plotted[2], &plotted[3]);
    assert!(plotted[0].iter().flatten().count() > 50);
    assert!(plotted[0].iter().any(Option::is_none));
}

#[test]
fn stdev_and_variance_work_where_a_script_may_put_them() {
    let plotted = plots(
        "//@version=6
indicator(\"Places\", overlay = true)
f(x) => ta.stdev(x, 20, false)
g(x, n) => ta.variance(x, n, false)
s = ta.stdev(close, 20, false)
v = ta.variance(close, 20, false)
plot(f(close))
plot(s)
plot(g(close, 20))
plot(v)
plot(ta.stdev(close, 20, false)[3])
plot(s[3])
plot(ta.stdev(close[2], 20, false))
plot(s[2])
plot(bar_index % 2 == 0 ? ta.stdev(close, 20, false)[1] : na)
plot(bar_index % 2 == 0 ? s[1] : na)
plot(bar_index % 3 == 0 ? ta.variance(close, 20, false)[1] : na)
plot(bar_index % 3 == 0 ? v[1] : na)
plot(ta.stdev(source = close, length = 20, biased = false))
plot(ta.stdev(length = 20, source = close, biased = false))
",
        600,
    );
    assert_same("user function", &plotted[0], &plotted[1]);
    assert_same("two arguments of a function", &plotted[2], &plotted[3]);
    assert_same("history", &plotted[4], &plotted[5]);
    assert_same("history of the source", &plotted[6], &plotted[7]);
    assert_same("run ahead of a ternary arm", &plotted[8], &plotted[9]);
    assert_same(
        "variance run ahead of a ternary arm",
        &plotted[10],
        &plotted[11],
    );
    assert_same("named arguments", &plotted[12], &plotted[1]);
    assert_same("reordered arguments", &plotted[13], &plotted[1]);
}

#[test]
fn stdev_with_biased_false_works_inside_a_request() {
    let data = bars(1_500, 60_000);
    let session = run_script(
        "//@version=6
indicator(\"Request\", overlay = true)
a = request.security(syminfo.tickerid, \"5\", ta.stdev(close, 20, false))
b = request.security(syminfo.tickerid, \"5\", ta.stdev(close, 20) * math.sqrt(20 / 19.0))
plot(a)
plot(b)
",
        &data,
        true,
        |_| {},
    );
    let plotted: Vec<Vec<Option<f64>>> = session
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect();
    assert_same("request", &plotted[0], &plotted[1]);
    assert!(plotted[0].iter().flatten().count() > 100);
}

/// TradingView's definition of `ta.tr(handle_na)`, as a function the script calls.
const TRUE_RANGE_REFERENCE: &str = "
f_tr(bool handleNa) =>
    na(close[1]) ? (handleNa ? high - low : na) : math.max(high - low, math.abs(high - close[1]), math.abs(low - close[1]))
";

#[test]
fn true_range_is_na_on_the_first_bar_unless_na_is_handled() {
    let source = format!(
        "//@version=6
indicator(\"True range\")
{TRUE_RANGE_REFERENCE}
plot(ta.tr)
plot(ta.tr(false))
plot(ta.tr(true))
plot(ta.tr(handle_na = true))
plot(ta.tr(bar_index == 0))
plot(f_tr(false))
plot(f_tr(true))
plot(f_tr(bar_index == 0))
"
    );
    let plotted = plots(&source, 600);
    assert_same("variable", &plotted[0], &plotted[5]);
    assert_same("handle_na = false", &plotted[1], &plotted[5]);
    assert_same("handle_na = true", &plotted[2], &plotted[6]);
    assert_same("handle_na named", &plotted[3], &plotted[6]);
    assert_same("handle_na computed", &plotted[4], &plotted[7]);
    assert_eq!(first_value(&plotted[0]), Some(1));
    assert_eq!(first_value(&plotted[2]), Some(0));
}

#[test]
fn atr_and_supertrend_keep_the_first_bars_range() {
    let plotted = plots(
        "//@version=6
indicator(\"Atr\")
plot(ta.atr(14))
plot(ta.rma(ta.tr(true), 14))
",
        600,
    );
    assert_same("atr", &plotted[0], &plotted[1]);
    assert_eq!(first_value(&plotted[0]), Some(13));
}

#[test]
fn keltner_channels_start_on_the_bar_after_their_length_like_the_reference_code() {
    let plotted = plots(
        "//@version=6
indicator(\"Keltner\", overlay = true)
[basis, upper, lower] = ta.kc(close, 20, 1.5, true)
[highLowBasis, highLowUpper, highLowLower] = ta.kc(close, 20, 1.5, false)
average = ta.ema(close, 20)
smoothed = ta.ema(ta.tr, 20)
plot(basis)
plot(upper)
plot(lower)
plot(ta.kcw(close, 20, 1.5, true))
plot(average)
plot(average + 1.5 * smoothed)
plot(average - 1.5 * smoothed)
plot(3 * smoothed / average)
plot(highLowUpper)
",
        800,
    );
    assert_same("basis", &plotted[0], &plotted[4]);
    assert_same("upper", &plotted[1], &plotted[5]);
    assert_same("lower", &plotted[2], &plotted[6]);
    assert_same("width", &plotted[3], &plotted[7]);
    assert_eq!(first_value(&plotted[1]), Some(20), "TradingView: bar 20");
    assert_eq!(
        first_value(&plotted[0]),
        Some(19),
        "the basis is the average itself, a bar before the bands"
    );
    assert_eq!(
        first_value(&plotted[8]),
        Some(19),
        "the high-low form has no first-bar gap"
    );
}

#[test]
fn a_conditional_call_measures_true_range_against_the_charts_previous_close() {
    let plotted = plots(
        "//@version=6
indicator(\"Conditional\")
sometimes = bar_index % 3 == 1
plot(sometimes ? ta.atr(1) : na)
plot(sometimes ? ta.tr(true) : na)
plot(sometimes ? ta.kcw(close, 1, 1, true) : na)
plot(sometimes ? 2 * ta.tr / close : na)
",
        600,
    );
    assert_same("atr", &plotted[0], &plotted[1]);
    assert_same("kcw", &plotted[2], &plotted[3]);
    assert!(plotted[0].iter().flatten().count() > 150);
}

/// The reference code for `ta.dmi`, written out from its definition: the directional movement
/// and the true range smoothed with `ta.rma`, ADX as the smoothed directional index.
const DMI_REFERENCE: &str = "
f_dmi(int len, int smoothing) =>
    up = ta.change(high)
    down = -ta.change(low)
    plusMove = na(up) ? na : (up > down and up > 0 ? up : 0)
    minusMove = na(down) ? na : (down > up and down > 0 ? down : 0)
    trueRange = ta.rma(ta.tr, len)
    plus = 100 * ta.rma(plusMove, len) / trueRange
    minus = 100 * ta.rma(minusMove, len) / trueRange
    total = plus + minus
    adx = 100 * ta.rma(math.abs(plus - minus) / (total == 0 ? 1 : total), smoothing)
    [plus, minus, adx]
";

#[test]
fn dmi_equals_the_reference_code_from_its_first_bar() {
    let source = format!(
        "//@version=6
indicator(\"Dmi\")
{DMI_REFERENCE}
[plus, minus, adx] = ta.dmi(14, 9)
[wantedPlus, wantedMinus, wantedAdx] = f_dmi(14, 9)
plot(plus)
plot(wantedPlus)
plot(minus)
plot(wantedMinus)
plot(adx)
plot(wantedAdx)
"
    );
    let plotted = plots(&source, 1_000);
    assert_same("plus", &plotted[0], &plotted[1]);
    assert_same("minus", &plotted[2], &plotted[3]);
    assert_same("adx", &plotted[4], &plotted[5]);
    assert_eq!(first_value(&plotted[0]), Some(14), "TR starts on bar 1");
    assert_eq!(first_value(&plotted[4]), Some(22));
}

#[test]
fn dmi_shares_no_state_with_the_calls_around_it() {
    // The smoothing states used to sit under `site * 16 + n`, which a later call site could hit.
    let lengths: Vec<usize> = (3..43).collect();
    let mut source = String::from(
        "//@version=6
indicator(\"Neighbours\")
[plus, minus, adx] = ta.dmi(14, 14)
plot(plus)
",
    );
    for length in &lengths {
        source.push_str(&format!("plot(ta.sma(close, {length}))\n"));
    }
    let count = 500;
    let plotted = plots(&source, count);
    let closes: Vec<f64> = bars(count, 60_000).iter().map(|bar| bar.close).collect();
    for (offset, length) in lengths.iter().enumerate() {
        let expected: Vec<Option<f64>> = (0..count)
            .map(|bar| {
                (bar + 1 >= *length)
                    .then(|| closes[bar + 1 - length..=bar].iter().sum::<f64>() / *length as f64)
            })
            .collect();
        assert_same(&format!("sma({length})"), &plotted[offset + 1], &expected);
    }
}

/// The first nine bars of BINANCE:BTCUSDT 5m as TradingView draws them (2026-11-02), and what its
/// `ta.tr`, `ta.atr`, `ta.supertrend`, `ta.kc`, `ta.kcw` and `ta.dmi` logged on them (to three
/// decimals; `None` is `na`).
#[test]
fn the_true_range_family_matches_tradingview_on_its_first_bars() {
    use degenview_market_core::Kline;
    let ohlc: [(f64, f64, f64, f64); 9] = [
        (78354.01, 78523.0, 78354.01, 78454.97),
        (78454.98, 78472.58, 78266.0, 78279.93),
        (78279.94, 78284.01, 78161.49, 78161.49),
        (78161.5, 78223.96, 78044.11, 78055.42),
        (78055.42, 78095.72, 78051.16, 78080.76),
        (78080.77, 78198.01, 78080.76, 78198.01),
        (78198.01, 78214.37, 78054.0, 78059.61),
        (78059.61, 78100.98, 78044.24, 78098.02),
        (78098.02, 78129.33, 78080.0, 78120.01),
    ];
    let data: Vec<Kline> = ohlc
        .iter()
        .enumerate()
        .map(|(i, &(open, high, low, close))| Kline {
            open_time: 1_000_000 + i as i64 * 300_000,
            close_time: 1_000_000 + (i as i64 + 1) * 300_000,
            open,
            high,
            low,
            close,
            volume: 100.0,
        })
        .collect();
    let source = "//@version=6
indicator(\"p670\", overlay = true)
trN = ta.tr
trT = ta.tr(true)
trF = ta.tr(false)
atr3 = ta.atr(3)
[st, dir] = ta.supertrend(2, 3)
[kcm, kcu, kcl] = ta.kc(close, 3, 1.5)
kcw3 = ta.kcw(close, 3, 1.5)
[pdi, mdi, adx] = ta.dmi(3, 3)
plot(trN)
plot(trT)
plot(trF)
plot(atr3)
plot(st)
plot(dir)
plot(kcm)
plot(kcu)
plot(kcl)
plot(kcw3)
plot(pdi)
plot(mdi)
plot(adx)
";
    let session = crate::fixtures::run_script(source, &data, false, |_| {});
    let n = f64::NAN;
    let tradingview: [(&str, [f64; 9]); 13] = [
        (
            "tr",
            [
                n, 206.58, 122.52, 179.85, 44.56, 117.25, 160.37, 56.74, 49.33,
            ],
        ),
        (
            "tr(true)",
            [
                168.99, 206.58, 122.52, 179.85, 44.56, 117.25, 160.37, 56.74, 49.33,
            ],
        ),
        (
            "tr(false)",
            [
                n, 206.58, 122.52, 179.85, 44.56, 117.25, 160.37, 56.74, 49.33,
            ],
        ),
        (
            "atr",
            [
                n, n, 166.03, 170.637, 128.611, 124.824, 136.673, 110.028, 89.796,
            ],
        ),
        (
            "supertrend",
            [
                0.0, n, 78554.81, 78475.308, 78330.662, 78330.662, 78330.662, 78292.667, 78284.256,
            ],
        ),
        ("direction", [1.0; 9]),
        (
            "kc basis",
            [
                n, n, 78298.797, 78177.108, 78128.934, 78163.472, 78111.541, 78104.781, 78112.395,
            ],
        ),
        (
            "kc upper",
            [
                n, n, n, 78431.583, 78289.592, 78331.738, 78315.952, 78249.541, 78221.773,
            ],
        ),
        (
            "kc lower",
            [
                n, n, n, 77922.633, 77968.277, 77995.206, 77907.13, 77960.02, 78003.018,
            ],
        ),
        ("kcw", [n, n, n, 0.007, 0.004, 0.004, 0.005, 0.004, 0.003]),
        ("plus", [n, n, n, 0.0, 0.0, 27.412, 16.667, 13.797, 21.806]),
        (
            "minus",
            [n, n, n, 60.89, 53.822, 36.91, 28.983, 26.954, 22.011],
        ),
        ("adx", [n, n, n, n, n, 71.589, 56.719, 48.574, 32.539]),
    ];
    let output = session.output();
    for ((name, wanted), plot) in tradingview.iter().zip(&output.plots) {
        for (bar, (&wanted, got)) in wanted.iter().zip(&plot.values).enumerate() {
            match got {
                None => assert!(wanted.is_nan(), "{name}, bar {bar}: na against {wanted}"),
                Some(got) => assert!(
                    (got - wanted).abs() <= 6e-4,
                    "{name}, bar {bar}: {got} against TradingView's {wanted}"
                ),
            }
        }
    }
}

#[test]
fn the_true_range_family_follows_a_live_bar_like_its_reference_code() {
    // The live bar is recomputed on every tick against the chart's close[1], and folded into the
    // averages only when it closes: each built-in must give what the formula written out in Pine
    // gives at the history, the first tick, a changed tick and the close.
    let source = format!(
        "{TRUE_RANGE_REFERENCE}{SUPERTREND_REFERENCE}{DMI_REFERENCE}
plot(ta.tr)
plot(f_tr(false))
plot(ta.tr(true))
plot(f_tr(true))
plot(ta.atr(2))
plot(ta.rma(f_tr(true), 2))
[basis, upper, lower] = ta.kc(close, 2, 1.5)
plot(basis)
plot(ta.ema(close, 2))
plot(upper)
plot(ta.ema(close, 2) + 1.5 * ta.ema(f_tr(false), 2))
plot(lower)
plot(ta.ema(close, 2) - 1.5 * ta.ema(f_tr(false), 2))
[line, direction] = ta.supertrend(2, 2)
[wantedLine, wantedDirection] = f_supertrend(2, 2)
plot(line)
plot(wantedLine)
plot(direction)
plot(wantedDirection)
[plus, minus, adx] = ta.dmi(2, 2)
[wantedPlus, wantedMinus, wantedAdx] = f_dmi(2, 2)
plot(plus)
plot(wantedPlus)
plot(minus)
plot(wantedMinus)"
    );
    let seen = live_bar(&source);
    assert_eq!(seen.len(), 4);
    let names = [
        "tr",
        "tr(true)",
        "atr",
        "kc basis",
        "kc upper",
        "kc lower",
        "supertrend",
        "direction",
        "plus",
        "minus",
    ];
    for (stage, plotted) in seen.iter().enumerate() {
        for (name, pair) in names.iter().zip(plotted.chunks(2)) {
            assert!(
                (pair[0] - pair[1]).abs() <= 1e-9 * pair[0].abs().max(pair[1].abs()).max(1.0),
                "stage {stage}: {name} {} against its formula {}",
                pair[0],
                pair[1]
            );
        }
    }
    // The changed tick moved the close, so an average of it moved too, and the close kept what the
    // last tick showed.
    assert_ne!(
        seen[1][6], seen[2][6],
        "the kc basis follows the changed tick"
    );
    assert_eq!(
        seen[2], seen[3],
        "the close folds what the last tick showed"
    );
}

#[test]
fn the_true_range_family_gives_the_same_values_on_a_shorter_chart() {
    // Replay runs the script on the bars so far: what it shows on a bar cannot depend on the
    // bars after it.
    let source = "//@version=6
indicator(\"Prefix\", overlay = true)
[line, direction] = ta.supertrend(3, 10)
[basis, upper, lower] = ta.kc(close, 10, 1.5)
[plus, minus, adx] = ta.dmi(14, 9)
plot(ta.tr)
plot(ta.atr(14))
plot(line)
plot(direction)
plot(basis)
plot(upper)
plot(lower)
plot(ta.kcw(close, 10, 1.5))
plot(plus)
plot(minus)
plot(adx)
";
    let whole = plots(source, 400);
    for count in [1, 2, 3, 15, 16, 120] {
        let part = plots(source, count);
        for (index, (whole, part)) in whole.iter().zip(&part).enumerate() {
            assert_same(
                &format!("plot {index} over {count} bars"),
                &whole[..count],
                part,
            );
        }
    }
}

/// The first eighty bars of BINANCE:BTCUSDT 5m (2026-11-02) with the default lengths, as TradingView's
/// Pine logs print them (`tests/data/tradingview-true-range-family.log`): `A` lines carry the bar and
/// what `ta.tr`, `ta.atr(14)`, `ta.supertrend(3, 10)`, `ta.kc(close, 20, 1.5)` and `ta.dmi(14, 9)`
/// gave on it; `B` lines what the same calls gave inside `if bar_index % 3 == 1`.
#[test]
fn the_true_range_family_matches_tradingview_over_eighty_bars() {
    use degenview_market_core::Kline;
    let text = include_str!("../data/tradingview-true-range-family.log");
    let parse = |t: &str| -> f64 {
        if t == "NaN" {
            f64::NAN
        } else {
            t.parse().unwrap()
        }
    };
    let mut data = Vec::new();
    let mut a_rows: Vec<Vec<f64>> = Vec::new();
    let mut b_rows: Vec<Vec<f64>> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts[0].starts_with('A') {
            let i = data.len() as i64;
            data.push(Kline {
                open_time: 1_000_000 + i * 300_000,
                close_time: 1_000_000 + (i + 1) * 300_000,
                open: parse(parts[1]),
                high: parse(parts[2]),
                low: parse(parts[3]),
                close: parse(parts[4]),
                volume: 100.0,
            });
            a_rows.push(parts[6..].iter().map(|t| parse(t)).collect());
        } else {
            b_rows.push(parts[1..].iter().map(|t| parse(t)).collect());
        }
    }
    let source = "//@version=6
indicator(\"p670b\", overlay = true)
[st, dir] = ta.supertrend(3, 10)
[kcm, kcu, kcl] = ta.kc(close, 20, 1.5)
[pdi, mdi, adx] = ta.dmi(14, 9)
atr14 = ta.atr(14)
trN = ta.tr
sometimes = bar_index % 3 == 1
float gAtr = na
float gSt = na
float gKcu = na
float gKcm = na
float gPdi = na
float gMdi = na
float gAdx = na
if sometimes
    gAtr := ta.atr(14)
    [s2, d2] = ta.supertrend(3, 10)
    gSt := s2
    [k1, k2, k3] = ta.kc(close, 20, 1.5)
    gKcm := k1
    gKcu := k2
    [p2, m2, a2] = ta.dmi(14, 9)
    gPdi := p2
    gMdi := m2
    gAdx := a2
plot(trN)
plot(atr14)
plot(st)
plot(dir)
plot(kcm)
plot(kcu)
plot(kcl)
plot(pdi)
plot(mdi)
plot(adx)
plot(gAtr)
plot(gSt)
plot(gKcm)
plot(gKcu)
plot(gPdi)
plot(gMdi)
plot(gAdx)
";
    let session = crate::fixtures::run_script(source, &data, false, |_| {});
    let output = session.output();
    let a_names = [
        "tr", "atr", "st", "dir", "kcm", "kcu", "kcl", "pdi", "mdi", "adx",
    ];
    let b_names = ["gAtr", "gSt", "gKcm", "gKcu", "gPdi", "gMdi", "gAdx"];
    let mut mismatches = Vec::new();
    for (bar, (a, b)) in a_rows.iter().zip(&b_rows).enumerate() {
        let wanted: Vec<f64> = a.iter().chain(b).copied().collect();
        let names: Vec<&str> = a_names.iter().chain(&b_names).copied().collect();
        for (k, name) in names.iter().enumerate() {
            let got = output.plots[k].values[bar];
            let w = wanted[k];
            let ok = match got {
                None => w.is_nan(),
                Some(g) => (g - w).abs() <= 1e-6 * w.abs().max(1.0),
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {got:?} against TradingView's {w}"
                ));
            }
        }
    }
    assert_eq!(data.len(), 80);
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn the_true_range_family_inside_a_request_measures_the_requested_bars() {
    // The previous close is the requested series' own, not the chart's: each built-in must give
    // what the reference code written out inside the same request gives.
    use crate::fixtures::{bars, run_script};
    let source = format!(
        "//@version=6
indicator(\"Requested\", overlay = true)
{TRUE_RANGE_REFERENCE}{SUPERTREND_REFERENCE}{DMI_REFERENCE}
[kcBasis, kcUpper, kcLower] = request.security(syminfo.tickerid, \"5\", ta.kc(close, 20, 1.5))
[wantedPlus, wantedMinus, wantedAdx] = request.security(syminfo.tickerid, \"5\", f_dmi(14, 9))
[builtPlus, builtMinus, builtAdx] = request.security(syminfo.tickerid, \"5\", ta.dmi(14, 9))
[wantedLine, wantedDirection] = request.security(syminfo.tickerid, \"5\", f_supertrend(3, 10))
[builtLine, builtDirection] = request.security(syminfo.tickerid, \"5\", ta.supertrend(3, 10))
plot(request.security(syminfo.tickerid, \"5\", ta.tr))
plot(request.security(syminfo.tickerid, \"5\", f_tr(false)))
plot(request.security(syminfo.tickerid, \"5\", ta.atr(14)))
plot(request.security(syminfo.tickerid, \"5\", ta.rma(f_tr(true), 14)))
plot(kcBasis)
plot(request.security(syminfo.tickerid, \"5\", ta.ema(close, 20)))
plot(kcUpper)
plot(request.security(syminfo.tickerid, \"5\", ta.ema(close, 20) + 1.5 * ta.ema(f_tr(false), 20)))
plot(kcLower)
plot(request.security(syminfo.tickerid, \"5\", ta.ema(close, 20) - 1.5 * ta.ema(f_tr(false), 20)))
plot(builtPlus)
plot(wantedPlus)
plot(builtMinus)
plot(wantedMinus)
plot(builtAdx)
plot(wantedAdx)
plot(builtLine)
plot(wantedLine)
plot(builtDirection)
plot(wantedDirection)
"
    );
    let minutes = bars(900, 60_000);
    let plotted: Vec<Vec<Option<f64>>> = run_script(&source, &minutes, true, |_| {})
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect();
    let names = [
        "tr",
        "atr",
        "kc basis",
        "kc upper",
        "kc lower",
        "plus",
        "minus",
        "adx",
        "supertrend",
        "direction",
    ];
    for (name, pair) in names.iter().zip(plotted.chunks(2)) {
        assert_same(name, &pair[0], &pair[1]);
    }
    assert!(plotted[0].iter().any(Option::is_some), "the request ran");
}

/// The first two hundred bars of BINANCE:BTCUSDT 5m (2026-11-02) and what TradingView's Pine logs
/// print for the inputs the default-length probe did not use (`tests/data/tradingview-true-range-
/// inputs.log`): `A` lines are the bars, `C` lines the values on a bar (every one of the first forty,
/// then every tenth): `ta.tr`, `ta.atr(14)`, `ta.kc(close, 10, 2, false)` and `ta.kcw` of it,
/// `ta.kc(close, 20, 1.5, true)`, `ta.dmi(7, 20)`, `ta.dmi(14, 9)` and `ta.supertrend(3, 10)`.
#[test]
fn the_true_range_family_matches_tradingview_with_other_inputs_and_deeper_history() {
    use degenview_market_core::Kline;
    let text = include_str!("../data/tradingview-true-range-inputs.log");
    let parse = |t: &str| -> f64 {
        if t == "NaN" {
            f64::NAN
        } else {
            t.parse().expect("a number")
        }
    };
    let mut data = Vec::new();
    let mut rows: Vec<(usize, Vec<f64>)> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let bar: usize = parts[0][1..].parse().expect("a bar");
        if parts[0].starts_with('A') {
            let index = data.len() as i64;
            data.push(Kline {
                open_time: 1_000_000 + index * 300_000,
                close_time: 1_000_000 + (index + 1) * 300_000,
                open: parse(parts[1]),
                high: parse(parts[2]),
                low: parse(parts[3]),
                close: parse(parts[4]),
                volume: 100.0,
            });
        } else {
            rows.push((bar, parts[1..].iter().map(|t| parse(t)).collect()));
        }
    }
    let source = "//@version=6
indicator(\"Inputs\", overlay = true)
[kb, ku, kl] = ta.kc(close, 10, 2.0, false)
kw = ta.kcw(close, 10, 2.0, false)
[k2b, k2u, k2l] = ta.kc(close, 20, 1.5, true)
[p7, m7, a7] = ta.dmi(7, 20)
[p14, m14, a14] = ta.dmi(14, 9)
[st, dir] = ta.supertrend(3, 10)
plot(ta.tr)
plot(ta.atr(14))
plot(kb)
plot(ku)
plot(kl)
plot(kw)
plot(k2b)
plot(k2u)
plot(k2l)
plot(p7)
plot(m7)
plot(a7)
plot(p14)
plot(m14)
plot(a14)
plot(st)
plot(dir)
";
    let names = [
        "tr",
        "atr",
        "kc basis, high-low",
        "kc upper, high-low",
        "kc lower, high-low",
        "kcw, high-low",
        "kc basis",
        "kc upper",
        "kc lower",
        "plus(7, 20)",
        "minus(7, 20)",
        "adx(7, 20)",
        "plus",
        "minus",
        "adx",
        "supertrend",
        "direction",
    ];
    let session = crate::fixtures::run_script(source, &data, false, |_| {});
    let output = session.output();
    assert_eq!(data.len(), 200);
    assert_eq!(rows.len(), 56);
    let mut mismatches = Vec::new();
    for (bar, wanted) in &rows {
        for ((name, wanted), plot) in names.iter().zip(wanted).zip(&output.plots) {
            let ok = match plot.values[*bar] {
                None => wanted.is_nan(),
                // TradingView prints eight decimals.
                Some(got) => (got - wanted).abs() <= 1e-9 * wanted.abs().max(1.0) + 6e-9,
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {:?} against TradingView's {wanted}",
                    plot.values[*bar]
                ));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn the_true_range_family_follows_its_reference_code_over_flat_bars_and_gaps() {
    // Bars with no range at all (a halted market) and bars that open far from the last close: the
    // range is zero or all gap, so the averages and the directional index divide by little.
    use crate::fixtures::{bars, run_script};
    let mut data = bars(400, 60_000);
    for index in 1..data.len() {
        let before = data[index - 1].close;
        if index % 7 == 0 {
            let bar = &mut data[index];
            (bar.open, bar.high, bar.low, bar.close) = (before, before, before, before);
        } else if index % 11 == 0 {
            let bar = &mut data[index];
            let shift = before * 1.04 - bar.open;
            bar.open += shift;
            bar.high += shift;
            bar.low += shift;
            bar.close += shift;
        }
    }
    let source = format!(
        "//@version=6
indicator(\"Flat and gapped\", overlay = true)
{TRUE_RANGE_REFERENCE}{SUPERTREND_REFERENCE}{DMI_REFERENCE}
[plus, minus, adx] = ta.dmi(10, 5)
[wantedPlus, wantedMinus, wantedAdx] = f_dmi(10, 5)
[line, direction] = ta.supertrend(2, 7)
[wantedLine, wantedDirection] = f_supertrend(2, 7)
[basis, upper, lower] = ta.kc(close, 8, 1.5)
plot(ta.tr)
plot(f_tr(false))
plot(ta.atr(7))
plot(ta.rma(f_tr(true), 7))
plot(plus)
plot(wantedPlus)
plot(minus)
plot(wantedMinus)
plot(adx)
plot(wantedAdx)
plot(line)
plot(wantedLine)
plot(direction)
plot(wantedDirection)
plot(upper)
plot(ta.ema(close, 8) + 1.5 * ta.ema(f_tr(false), 8))
plot(lower)
plot(ta.ema(close, 8) - 1.5 * ta.ema(f_tr(false), 8))
plot(ta.kcw(close, 8, 1.5))
plot(3 * ta.ema(f_tr(false), 8) / ta.ema(close, 8))
"
    );
    let plotted: Vec<Vec<Option<f64>>> = run_script(&source, &data, false, |_| {})
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect();
    let names = [
        "tr",
        "atr",
        "plus",
        "minus",
        "adx",
        "supertrend",
        "direction",
        "kc upper",
        "kc lower",
        "kcw",
    ];
    for (name, pair) in names.iter().zip(plotted.chunks(2)) {
        assert_same(name, &pair[0], &pair[1]);
    }
    assert!(
        plotted[8].iter().flatten().count() > 300,
        "the directional index ran through the flat bars"
    );
}

/// A close with a hole every 37th bar, the first included.
const HOLEY: &str = "src = bar_index % 37 == 0 ? na : close";

/// An exponential average written out from its definition for a source with holes: a hole gives
/// no value and leaves the state alone, the average starts as the mean of the first `length`
/// values that exist. `alpha` is `2 / (length + 1)` for an EMA and `1 / length` for an RMA.
fn skipping_average(name: &str, length: u32, alpha: &str) -> String {
    format!(
        "var float {name}Total = 0.0
var int {name}Seen = 0
var float {name}Last = na
float {name} = na
if not na(src)
    if na({name}Last)
        {name}Total += src
        {name}Seen += 1
        if {name}Seen == {length}
            {name}Last := {name}Total / {length}
            {name} := {name}Last
    else
        {name}Last := {alpha} * src + (1 - {alpha}) * {name}Last
        {name} := {name}Last
"
    )
}

#[test]
fn ema_and_rma_skip_a_missing_bar_and_keep_their_state() {
    let source = format!(
        "//@version=6
indicator(\"Skipping averages\")
{HOLEY}
{}{}plot(ta.ema(src, 20))
plot(ema)
plot(ta.rma(src, 14))
plot(rma)
",
        skipping_average("ema", 20, "(2.0 / 21)"),
        skipping_average("rma", 14, "(1.0 / 14)"),
    );
    let plotted = plots(&source, 900);
    assert_same("ema", &plotted[0], &plotted[1]);
    assert_same("rma", &plotted[2], &plotted[3]);
    assert_eq!(
        first_value(&plotted[0]),
        Some(20),
        "the 20th value that exists"
    );
    assert_eq!(plotted[0][37], None, "na on the na bar");
    assert!(plotted[0][38].is_some(), "and back on the next one");
    assert!(plotted[0].iter().flatten().count() > 800);
}

#[test]
fn the_averages_of_keltner_and_tsi_skip_a_missing_bar_too() {
    let source = format!(
        "//@version=6
indicator(\"Skipping legs\")
{HOLEY}
{}[basis, upper, lower] = ta.kc(src, 20, 1.5, false)
plot(basis)
plot(na(ema) or na(upper) ? na : ema)
plot(ta.tsi(src, 5, 13))
",
        skipping_average("ema", 20, "(2.0 / 21)"),
    );
    let plotted = plots(&source, 900);
    assert_same("kc basis", &plotted[0], &plotted[1]);
    assert_eq!(plotted[2][37], None, "tsi has no value on the na bar");
    assert!(plotted[2][60].is_some(), "and recovers after it");
}

#[test]
fn rsi_is_na_while_the_change_is_na_and_keeps_its_averages() {
    let source = format!(
        "//@version=6
indicator(\"Rsi\")
{HOLEY}
up = math.max(src - src[1], 0)
down = math.max(src[1] - src, 0)
{}{}
rs = upAverage / downAverage
plot(ta.rsi(src, 14))
plot(downAverage == 0 ? 100.0 : 100 - 100 / (1 + rs))
",
        // The same two skipping averages, named for the gain and the loss.
        skipping_average("upAverage", 14, "(1.0 / 14)").replace("src", "up"),
        skipping_average("downAverage", 14, "(1.0 / 14)").replace("src", "down"),
    );
    let plotted = plots(&source, 900);
    assert_same("rsi", &plotted[0], &plotted[1]);
    assert_eq!(plotted[0][37], None, "the na bar");
    assert_eq!(plotted[0][38], None, "the bar after it, whose change is na");
    assert!(plotted[0][39].is_some());
}

/// The last `length` values of a source with holes that exist, kept in an array.
const KEPT: &str = "var float[] kept = array.new_float()
if not na(src)
    kept.push(src)
    if kept.size() > 20
        kept.shift()
bool full = kept.size() == 20
";

#[test]
fn window_statistics_skip_a_missing_bar_and_hold_their_value() {
    let source = format!(
        "//@version=6
indicator(\"Windows\")
{HOLEY}
{KEPT}[basis, upper, lower] = ta.bb(src, 20, 2)
plot(ta.stdev(src, 20))
plot(full ? array.stdev(kept, true) : na)
plot(ta.variance(src, 20, false))
plot(full ? array.variance(kept, false) : na)
plot(ta.median(src, 20))
plot(full ? array.median(kept) : na)
plot(ta.range(src, 20))
plot(full ? array.max(kept) - array.min(kept) : na)
plot(math.sum(src, 20))
plot(full ? array.sum(kept) : na)
plot(upper)
plot(full ? array.avg(kept) + 2 * array.stdev(kept, true) : na)
plot(ta.bbw(src, 20, 2))
plot(full ? 4 * array.stdev(kept, true) / array.avg(kept) * 100 : na)
",
    );
    let plotted = plots(&source, 900);
    for (label, index) in [
        ("stdev", 0),
        ("variance", 2),
        ("median", 4),
        ("range", 6),
        ("sum", 8),
        ("bb upper", 10),
        ("bbw", 12),
    ] {
        assert_same(label, &plotted[index], &plotted[index + 1]);
        assert!(plotted[index][37].is_some(), "{label}: held on the na bar");
        assert_eq!(plotted[index][37], plotted[index][36], "{label}: held");
    }
}

#[test]
fn wma_is_na_on_the_missing_bar_and_fills_its_slot_afterwards() {
    let source = format!(
        "//@version=6
indicator(\"Wma\")
{HOLEY}
var float lastGood = na
var float[] slots = array.new_float()
slots.push(na(src) ? lastGood : src)
if slots.size() > 20
    slots.shift()
lastGood := na(src) ? lastGood : src
float weighted = 0.0
for index = 0 to slots.size() - 1
    weighted += (index + 1) * slots.get(index)
plot(ta.wma(src, 20))
plot(na(src) or slots.size() < 20 ? na : weighted / 210)
",
    );
    let plotted = plots(&source, 900);
    assert_same("wma", &plotted[0], &plotted[1]);
    assert_eq!(plotted[0][37], None);
    assert!(plotted[0][38].is_some(), "the slot is filled, not a gap");
}

#[test]
fn dev_stays_strict_like_on_tradingview() {
    let source = format!(
        "//@version=6
indicator(\"Dev\")
{HOLEY}
plot(ta.dev(src, 20))
plot(ta.barssince(na(src)))
"
    );
    let plotted = plots(&source, 400);
    for (bar, (dev, since)) in plotted[0].iter().zip(&plotted[1]).enumerate().skip(20) {
        let since = since.expect("a hole exists from bar 0");
        assert_eq!(
            dev.is_none(),
            since < 20.0,
            "bar {bar}: a hole {since} bars back"
        );
    }
}

/// A number as TradingView's logs print it: `NaN` is `na`.
fn logged_number(text: &str) -> f64 {
    if text == "NaN" {
        f64::NAN
    } else {
        text.parse().expect("a number")
    }
}

/// The `A` lines of a TradingView log as bars (open, high, low, close, volume), five minutes apart.
pub(super) fn logged_bars(text: &str) -> Vec<degenview_market_core::Kline> {
    text.lines()
        .filter(|line| line.starts_with('A'))
        .enumerate()
        .map(|(index, line)| {
            let parts: Vec<f64> = line.split_whitespace().skip(1).map(logged_number).collect();
            degenview_market_core::Kline {
                open_time: 1_000_000 + index as i64 * 300_000,
                close_time: 1_000_000 + (index as i64 + 1) * 300_000,
                open: parts[0],
                high: parts[1],
                low: parts[2],
                close: parts[3],
                volume: parts[4],
            }
        })
        .collect()
}

/// The lines of a TradingView log that start with `tag`: the bar and its values.
pub(super) fn logged_rows(text: &str, tag: char) -> Vec<(usize, Vec<f64>)> {
    text.lines()
        .filter(|line| line.starts_with(tag))
        .map(|line| {
            let mut parts = line.split_whitespace();
            let bar = parts.next().expect("a bar")[1..].parse().expect("a bar");
            (bar, parts.map(logged_number).collect())
        })
        .collect()
}

/// Runs `source` over `data` and compares plot `i` with value `i` of every logged row, to the eight
/// decimals TradingView prints. `columns` names the plots.
pub(super) fn assert_matches_log(
    source: &str,
    data: &[degenview_market_core::Kline],
    columns: &[(&str, &str)],
    rows: &[(usize, Vec<f64>)],
) {
    let session = crate::fixtures::run_script(source, data, false, |_| {});
    let output = session.output();
    assert_eq!(output.plots.len(), columns.len());
    let mut mismatches = Vec::new();
    for (bar, wanted) in rows {
        assert!(wanted.len() >= columns.len(), "bar {bar}: a short row");
        for (((name, _), wanted), plot) in columns.iter().zip(wanted).zip(&output.plots) {
            let ok = match plot.values[*bar] {
                None => wanted.is_nan(),
                Some(got) => (got - wanted).abs() <= 1e-8 * wanted.abs().max(1.0) + 6e-9,
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {:?} against TradingView's {wanted}",
                    plot.values[*bar]
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} values differ, first: {:#?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
}

/// TradingView's own output (BINANCE:BTCUSDT 5m, the first 120 bars from 2026-11-02 00:00) for a
/// source with a missing value every 37th bar, the first included: `src = bar_index % 37 == 0 ? na :
/// close`. `A` lines are the bars (open, high, low, close, volume), `C` lines the 42 results the
/// probe logged on each, in the order of `MISSING_BAR_COLUMNS`; `NaN` is `na`. All 42 match on all
/// 120 bars.
#[test]
fn a_missing_source_bar_gives_what_tradingview_gives() {
    let text = include_str!("../data/tradingview-missing-bars.log");
    let mut source = String::from("//@version=6\nindicator(\"Missing\", overlay = true)\n");
    source.push_str("src = bar_index % 37 == 0 ? na : close\n");
    source.push_str("[bbm, bbu, bbl] = ta.bb(src, 20, 2)\n");
    source.push_str("[ml, ms, mh] = ta.macd(src, 12, 26, 9)\n");
    source.push_str("[kcb, kcu, kcl] = ta.kc(src, 20, 1.5, true)\n");
    for (_, code) in &MISSING_BAR_COLUMNS {
        source.push_str(&format!("plot({code})\n"));
    }
    assert_matches_log(
        &source,
        &logged_bars(text),
        &MISSING_BAR_COLUMNS,
        &logged_rows(text, 'C'),
    );
}

/// What the probe logged on each bar, in order: the column's name and the Pine that draws it.
const MISSING_BAR_COLUMNS: [(&str, &str); 42] = [
    ("ta.ema(10)", "ta.ema(src, 10)"),
    ("ta.rma(10)", "ta.rma(src, 10)"),
    ("ta.rsi(14)", "ta.rsi(src, 14)"),
    ("ta.stdev(20)", "ta.stdev(src, 20)"),
    ("ta.variance(20)", "ta.variance(src, 20)"),
    ("ta.median(20)", "ta.median(src, 20)"),
    ("ta.range(20)", "ta.range(src, 20)"),
    ("math.sum(20)", "math.sum(src, 20)"),
    ("ta.wma(10)", "ta.wma(src, 10)"),
    ("ta.dev(20)", "ta.dev(src, 20)"),
    ("ta.bb upper", "bbu"),
    ("ta.bbw(20, 2)", "ta.bbw(src, 20, 2)"),
    ("ta.macd line", "ml"),
    ("ta.macd signal", "ms"),
    ("ta.macd histogram", "mh"),
    ("ta.kc basis", "kcb"),
    ("ta.kc upper", "kcu"),
    ("ta.tsi(5, 13)", "ta.tsi(src, 5, 13)"),
    ("ta.cmo(10)", "ta.cmo(src, 10)"),
    ("ta.cci(20)", "ta.cci(src, 20)"),
    ("ta.hma(9)", "ta.hma(src, 9)"),
    ("ta.cog(10)", "ta.cog(src, 10)"),
    ("ta.correlation(10)", "ta.correlation(src, open, 10)"),
    ("ta.mfi(14)", "ta.mfi(src, 14)"),
    ("ta.vwma(10)", "ta.vwma(src, 10)"),
    ("ta.wpr(14)", "ta.wpr(14)"),
    ("ta.highestbars(10)", "ta.highestbars(src, 10)"),
    ("ta.lowestbars(10)", "ta.lowestbars(src, 10)"),
    ("ta.rising(3)", "ta.rising(src, 3) ? 1 : 0"),
    ("ta.falling(3)", "ta.falling(src, 3) ? 1 : 0"),
    ("ta.mode(10)", "ta.mode(src, 10)"),
    ("ta.percentrank(10)", "ta.percentrank(src, 10)"),
    ("ta.linreg(10, 0)", "ta.linreg(src, 10, 0)"),
    ("ta.mom(5)", "ta.mom(src, 5)"),
    ("ta.roc(5)", "ta.roc(src, 5)"),
    ("ta.change", "ta.change(src)"),
    ("ta.sma(10)", "ta.sma(src, 10)"),
    ("ta.highest(10)", "ta.highest(src, 10)"),
    ("ta.lowest(10)", "ta.lowest(src, 10)"),
    ("ta.swma", "ta.swma(src)"),
    ("ta.alma(9, 0.85, 6)", "ta.alma(src, 9, 0.85, 6)"),
    ("ta.cum", "ta.cum(src)"),
];

#[test]
fn an_average_over_a_missing_bar_follows_a_live_bar_like_its_reference_code() {
    // Bar 1 has no source value. The live bar is recomputed on every tick from the averages as the
    // history left them and folded in only when it closes: `ta.ema` and `ta.rma` must give what the
    // formula written out in Pine gives at the history, the first tick, a changed tick and the close.
    let source = "src = bar_index == 1 ? na : close
f_average(x, length, alpha) =>
    var float seedSum = 0.0
    var int seen = 0
    var float prior = na
    float result = na
    if not na(x)
        if not na(prior)
            result := alpha * x + (1.0 - alpha) * prior
            prior := result
        else
            seedSum += x
            seen += 1
            if seen == length
                result := seedSum / length
                prior := result
    result
plot(ta.ema(src, 2))
plot(f_average(src, 2, 2.0 / 3.0))
plot(ta.rma(src, 2))
plot(f_average(src, 2, 0.5))";
    let seen = live_bar(source);
    assert_eq!(seen.len(), 4);
    for (stage, plotted) in seen.iter().enumerate() {
        for (name, pair) in ["ta.ema", "ta.rma"].iter().zip(plotted.chunks(2)) {
            assert!(
                (pair[0] - pair[1]).abs() <= 1e-9 * pair[0].abs().max(1.0),
                "stage {stage}: {name} {} against its formula {}",
                pair[0],
                pair[1]
            );
        }
    }
    assert_ne!(seen[1][0], seen[2][0], "the changed tick moved the average");
    assert_eq!(
        seen[2], seen[3],
        "the close folds what the last tick showed"
    );
}

/// A close with four holes in a row (bars 10 to 13 of every 40).
const HOLE_RUNS: &str = "src = bar_index % 40 >= 10 and bar_index % 40 < 14 ? na : close";

#[test]
fn a_run_of_missing_bars_is_skipped_like_a_single_one() {
    // The averages keep their state through the run, and each window statistic is taken over the
    // last values that exist and holds its value on every missing bar. Checked against the
    // definitions written out in Pine; TradingView was measured on single holes only.
    let source = format!(
        "//@version=6
indicator(\"Hole runs\")
{HOLE_RUNS}
{}{}var float[] valid = array.new_float()
if not na(src)
    valid.push(src)
    if valid.size() > 20
        valid.shift()
var float lastGood = na
var float[] slots = array.new_float()
slots.push(na(src) ? lastGood : src)
if slots.size() > 10
    slots.shift()
lastGood := na(src) ? lastGood : src
float weighted = 0.0
for index = 0 to slots.size() - 1
    weighted += (index + 1) * slots.get(index)
bool full = valid.size() == 20
plot(ta.ema(src, 20))
plot(ema)
plot(ta.rma(src, 14))
plot(rma)
plot(ta.stdev(src, 20))
plot(full ? valid.stdev() : na)
plot(ta.variance(src, 20))
plot(full ? valid.variance() : na)
plot(ta.median(src, 20))
plot(full ? valid.median() : na)
plot(ta.range(src, 20))
plot(full ? valid.range() : na)
plot(math.sum(src, 20))
plot(full ? valid.sum() : na)
plot(ta.wma(src, 10))
plot(na(src) or slots.size() < 10 ? na : weighted / 55)
",
        skipping_average("ema", 20, "(2.0 / 21)"),
        skipping_average("rma", 14, "(1.0 / 14)"),
    );
    let plotted = plots(&source, 400);
    for (index, name) in [
        "ema", "rma", "stdev", "variance", "median", "range", "sum", "wma",
    ]
    .iter()
    .enumerate()
    {
        assert_same(name, &plotted[index * 2], &plotted[index * 2 + 1]);
    }
    // The statistics hold their value through the whole run; the average and the wma are na on it.
    assert_eq!(
        plotted[4][49], plotted[4][50],
        "stdev holds on a missing bar"
    );
    assert_eq!(plotted[4][52], plotted[4][49], "and through the run");
    assert!(plotted[4][53].is_some());
    assert_eq!(plotted[0][51], None, "the average is na on a missing bar");
    assert!(plotted[0][54].is_some(), "and back after the run");
    assert_eq!(plotted[14][51], None);
    assert!(
        plotted[14][54].is_some(),
        "the wma recovers on the bar after"
    );
}

/// TradingView's output for four missing bars in a row (bars 10 to 13 of every 40) on the same 100
/// bars as above: `src = bar_index % 40 >= 10 and bar_index % 40 < 14 ? na : close`. `D` lines hold
/// the 18 results of the functions this change rewrote.
#[test]
fn a_run_of_missing_bars_gives_what_tradingview_gives() {
    let data = logged_bars(include_str!("../data/tradingview-missing-bars.log"));
    let rows = logged_rows(
        include_str!("../data/tradingview-missing-bar-runs.log"),
        'D',
    );
    assert_eq!(rows.len(), 100);
    let columns = [
        ("ta.ema(10)", "ta.ema(src, 10)"),
        ("ta.rma(10)", "ta.rma(src, 10)"),
        ("ta.rsi(14)", "ta.rsi(src, 14)"),
        ("ta.stdev(20)", "ta.stdev(src, 20)"),
        ("ta.variance(20)", "ta.variance(src, 20)"),
        ("ta.median(20)", "ta.median(src, 20)"),
        ("ta.range(20)", "ta.range(src, 20)"),
        ("math.sum(20)", "math.sum(src, 20)"),
        ("ta.wma(10)", "ta.wma(src, 10)"),
        ("ta.dev(20)", "ta.dev(src, 20)"),
        ("ta.bb upper", "bbu"),
        ("ta.bbw(20, 2)", "ta.bbw(src, 20, 2)"),
        ("ta.macd line", "ml"),
        ("ta.macd signal", "ms"),
        ("ta.macd histogram", "mh"),
        ("ta.kc basis", "kcb"),
        ("ta.kc upper", "kcu"),
        ("ta.tsi(5, 13)", "ta.tsi(src, 5, 13)"),
    ];
    let mut source = String::from("//@version=6\nindicator(\"Runs\", overlay = true)\n");
    source.push_str("src = bar_index % 40 >= 10 and bar_index % 40 < 14 ? na : close\n");
    source.push_str("[bbm, bbu, bbl] = ta.bb(src, 20, 2)\n");
    source.push_str("[ml, ms, mh] = ta.macd(src, 12, 26, 9)\n");
    source.push_str("[kcb, kcu, kcl] = ta.kc(src, 20, 1.5, true)\n");
    for (_, code) in &columns {
        source.push_str(&format!("plot({code})\n"));
    }
    assert_matches_log(&source, &data[..100], &columns, &rows);
}

/// Gaps a single hole cannot show (BINANCE:BTCUSDT 1h, bars 0-99, 2026-12-03): `P` lines read a
/// source missing on its first twelve bars and again on bars 40-51, `Q` lines one that exists on two
/// bars in seven. Windows of length 5, longer than either has values to spare, so a window reaches
/// far back. `A` lines are the bars.
#[test]
fn windows_over_long_and_sparse_gaps_give_what_tradingview_gives() {
    let text = include_str!("../data/tradingview-missing-bar-windows.log");
    let data = logged_bars(text);
    assert_eq!(data.len(), 100);
    let patterns = [
        (
            'P',
            "bar_index < 12 or (bar_index >= 40 and bar_index < 52)",
        ),
        ('Q', "not (bar_index % 7 == 3 or bar_index % 7 == 4)"),
    ];
    for (tag, missing) in patterns {
        let columns: Vec<(&str, &str)> = GAP_WINDOW_COLUMNS.to_vec();
        let mut source = format!(
            "//@version=6\nindicator(\"Gaps\")\nsrc = {missing} ? na : close\n\
             sh = {missing} ? na : high\nsl = {missing} ? na : low\n"
        );
        for (_, code) in &columns {
            source.push_str(&format!("plot({code})\n"));
        }
        let rows = logged_rows(text, tag);
        assert_eq!(rows.len(), 100);
        assert_matches_log(&source, &data, &columns, &rows);
    }
}

const GAP_WINDOW_COLUMNS: [(&str, &str); 16] = [
    ("ta.highest", "ta.highest(src, 5)"),
    ("ta.lowest", "ta.lowest(src, 5)"),
    ("ta.highestbars", "ta.highestbars(src, 5)"),
    ("ta.lowestbars", "ta.lowestbars(src, 5)"),
    ("ta.cmo", "ta.cmo(src, 5)"),
    ("ta.hma", "ta.hma(src, 9)"),
    ("ta.mfi", "ta.mfi(src, 5)"),
    ("ta.mode", "ta.mode(src, 5)"),
    ("ta.vwma", "ta.vwma(src, 5)"),
    ("ta.stoch of src", "ta.stoch(src, high, low, 5)"),
    ("ta.stoch of close", "ta.stoch(close, sh, sl, 5)"),
    ("ta.percentrank", "ta.percentrank(src, 5)"),
    ("ta.correlation", "ta.correlation(src, open, 5)"),
    ("ta.rising", "ta.rising(src, 2) ? 1 : 0"),
    ("ta.falling", "ta.falling(src, 2) ? 1 : 0"),
    ("ta.cum", "ta.cum(src)"),
];

/// A log whose rows are `close volume <values> time`, one per bar, as bars and rows.
fn timed_log(text: &str) -> (Vec<degenview_market_core::Kline>, Vec<(usize, Vec<f64>)>) {
    let mut data = Vec::new();
    let mut rows = Vec::new();
    for (bar, line) in text.lines().enumerate() {
        let mut parts: Vec<f64> = line.split_whitespace().skip(1).map(logged_number).collect();
        let open_time = parts.pop().expect("a time") as i64;
        let (close, volume) = (parts[0], parts[1]);
        data.push(degenview_market_core::Kline {
            open_time,
            close_time: open_time + 3_600_000 - 1,
            open: close,
            high: close,
            low: close,
            close,
            volume,
        });
        rows.push((bar, parts.split_off(2)));
    }
    (data, rows)
}

/// `ta.wma` waits for `length` values to exist before its first, which a sparse source shows, and a
/// `ta.vwap` given an anchor is `na` until the anchor is first true, bands included
/// (BINANCE:BTCUSDT 1h, bars 0-59). Without an anchor it restarts each day and is never `na`.
#[test]
fn the_first_wma_and_anchored_vwap_values_match_tradingview() {
    let (data, rows) = timed_log(include_str!("../data/tradingview-wma-vwap-start.log"));
    assert_eq!(rows.len(), 60);
    let columns = [
        ("wma(q, 3)", "ta.wma(q, 3)"),
        ("wma(q, 4)", "ta.wma(q, 4)"),
        ("wma(q, 9)", "ta.wma(q, 9)"),
        ("wma(p, 4)", "ta.wma(p, 4)"),
        ("wma(r, 6)", "ta.wma(r, 6)"),
        ("anchored vwap", "v1"),
        ("upper band", "u1"),
        ("lower band", "l1"),
        ("repeating anchor", "ta.vwap(close, bar_index % 25 == 12)"),
        ("no anchor", "ta.vwap(close)"),
    ];
    let mut source = String::from(
        "//@version=6\nindicator(\"Start\")\n\
         p = bar_index < 12 or (bar_index >= 40 and bar_index < 52) ? na : close\n\
         q = bar_index % 7 == 3 or bar_index % 7 == 4 ? close : na\n\
         r = bar_index % 4 == 0 ? na : close\n\
         [v1, u1, l1] = ta.vwap(close, bar_index == 20, 1)\n",
    );
    for (_, code) in &columns {
        source.push_str(&format!("plot({code})\n"));
    }
    assert_matches_log(&source, &data, &columns, &rows);
}

/// A missing source leaves `ta.vwap` `na` until the next anchor, with or without one passed
/// (BINANCE:BTCUSDT 1h, bars 0-49): it is not replaced by the close.
#[test]
fn a_missing_source_leaves_vwap_na_until_the_next_anchor_like_tradingview() {
    let (data, rows) = timed_log(include_str!("../data/tradingview-vwap-missing-source.log"));
    assert_eq!(rows.len(), 50);
    let columns = [
        ("daily", "ta.vwap(r)"),
        ("anchored", "b"),
        ("upper band", "bu"),
        ("lower band", "bl"),
        ("anchor on a hole", "ta.vwap(r, bar_index % 24 == 0)"),
        ("source and no anchor", "ta.vwap(source = close)"),
    ];
    let mut source = String::from(
        "//@version=6\nindicator(\"VWAP gaps\")\nr = bar_index % 4 == 0 ? na : close\n\
         [b, bu, bl] = ta.vwap(r, bar_index % 25 == 12, 1)\n",
    );
    for (_, code) in &columns {
        source.push_str(&format!("plot({code})\n"));
    }
    assert_matches_log(&source, &data, &columns, &rows);
}

/// Without a missing value the four averages of `ta.correlation` cover the same bars, and it is
/// Pearson's coefficient, prices and small returns alike.
#[test]
fn correlation_without_a_hole_is_pearsons_coefficient() {
    let plotted = plots(
        "//@version=6
indicator(\"Correlation\")
pearson(x, y, length) =>
    float result = na
    if bar_index >= length
        float mx = 0.0
        float my = 0.0
        for i = 0 to length - 1
            mx += x[i] / length
            my += y[i] / length
        float xy = 0.0
        float xx = 0.0
        float yy = 0.0
        for i = 0 to length - 1
            xy += (x[i] - mx) * (y[i] - my)
            xx += (x[i] - mx) * (x[i] - mx)
            yy += (y[i] - my) * (y[i] - my)
        result := xy / math.sqrt(xx * yy)
    result
a = close / close[1] - 1
b = open / open[1] - 1
float prices = ta.correlation(close, open, 20)
float returns = ta.correlation(a, b, 20)
plot(bar_index >= 20 ? prices : na)
plot(pearson(close, open, 20))
plot(bar_index >= 20 ? returns : na)
plot(pearson(a, b, 20))",
        300,
    );
    assert_same("prices", &plotted[0], &plotted[1]);
    assert_same("returns", &plotted[2], &plotted[3]);
}

/// Large prices a cent apart: the coefficient of a series with itself is 1, and with a series that
/// does not move it is 0. Terms that are zero when the windows cover the same bars must stay zero, not
/// become rounding errors times the prices.
#[test]
fn correlation_keeps_its_precision_on_large_prices_close_together() {
    let plotted = plots(
        "//@version=6
indicator(\"Correlation\")
x = bar_index % 3 == 0 ? 1000000.00 : 1000000.01
plot(ta.correlation(x, x, 3))
plot(ta.correlation(x, -x, 3))
plot(ta.correlation(x, 1000000.1, 3))",
        12,
    );
    let columns = plotted[0].iter().zip(&plotted[1]).zip(&plotted[2]);
    for (bar, ((itself, mirrored), flat)) in columns.enumerate().skip(2) {
        assert!((itself.unwrap() - 1.0).abs() < 1e-6, "{bar}: {itself:?}");
        assert!(
            (mirrored.unwrap() + 1.0).abs() < 1e-6,
            "{bar}: {mirrored:?}"
        );
        assert_eq!(*flat, Some(0.0), "{bar}");
    }
}

/// A length may change from bar to bar: the whole window is then read at this bar's length, so the
/// call gives what one that had that length all along gives, also over missing values.
#[test]
fn hma_reads_its_whole_window_at_the_current_length() {
    for source in [
        "float(bar_index * bar_index)",
        "bar_index % 7 == 3 ? na : float(bar_index * bar_index)",
    ] {
        let script = format!(
            "//@version=6
indicator(\"Hma\")
x = {source}
length = bar_index < 12 ? 2 : bar_index < 24 ? 9 : 4
plot(ta.hma(x, length))
plot(ta.hma(x, 2))
plot(ta.hma(x, 9))
plot(ta.hma(x, 4))"
        );
        let plotted = plots(&script, 40);
        for (bar, changing) in plotted[0].iter().enumerate() {
            let constant = if bar < 12 {
                1
            } else if bar < 24 {
                2
            } else {
                3
            };
            assert_eq!(*changing, plotted[constant][bar], "{source} bar {bar}");
        }
    }
}

/// Calls made on some bars only (BINANCE:BTCUSDT 1h, bars 0-79): `P` lines every third bar over
/// the close, `Q` lines the same over a source missing every tenth bar, `R` lines over irregular
/// bars (two in seven, then every bar). Which windows are over the call's own evaluations and which
/// over chart bars shows only here.
#[test]
fn calls_made_on_some_bars_only_match_tradingview() {
    let text = include_str!("../data/tradingview-conditional-windows.log");
    let data = logged_bars(text);
    assert_eq!(data.len(), 80);
    let blocks = [
        ('P', "bar_index % 3 == 1", "close", 27),
        ('Q', "bar_index % 3 == 1", "g", 27),
        (
            'R',
            "bar_index % 7 == 3 or bar_index % 7 == 4 or bar_index > 40",
            "g",
            51,
        ),
    ];
    for (tag, condition, series, calls) in blocks {
        let mut source = String::from(
            "//@version=6\nindicator(\"Calls\")\ng = bar_index % 10 == 4 ? na : close\n",
        );
        for index in 0..CONDITIONAL_COLUMNS.len() {
            source.push_str(&format!("float v{index} = na\n"));
        }
        source.push_str(&format!("if {condition}\n"));
        for (index, (_, code)) in CONDITIONAL_COLUMNS.iter().enumerate() {
            let code = code.replace("SRC", series);
            source.push_str(&format!("    v{index} := {code}\n"));
        }
        for index in 0..CONDITIONAL_COLUMNS.len() {
            source.push_str(&format!("plot(v{index})\n"));
        }
        let rows = logged_rows(text, tag);
        assert_eq!(rows.len(), calls, "{tag}");
        assert_matches_log(&source, &data, &CONDITIONAL_COLUMNS, &rows);
    }
}

const CONDITIONAL_COLUMNS: [(&str, &str); 17] = [
    ("ta.highest", "ta.highest(SRC, 5)"),
    ("ta.lowest", "ta.lowest(SRC, 5)"),
    ("ta.highestbars", "ta.highestbars(SRC, 5)"),
    ("ta.lowestbars", "ta.lowestbars(SRC, 5)"),
    ("ta.stoch", "ta.stoch(SRC, high, low, 5)"),
    ("ta.percentrank", "ta.percentrank(SRC, 5)"),
    ("ta.rising", "ta.rising(SRC, 2) ? 1 : 0"),
    ("ta.falling", "ta.falling(SRC, 2) ? 1 : 0"),
    ("ta.cum", "ta.cum(SRC)"),
    ("ta.wma", "ta.wma(SRC, 4)"),
    ("ta.hma", "ta.hma(SRC, 4)"),
    ("ta.cmo", "ta.cmo(SRC, 5)"),
    ("ta.mfi", "ta.mfi(SRC, 5)"),
    ("ta.mode", "ta.mode(SRC, 5)"),
    ("ta.vwma", "ta.vwma(SRC, 5)"),
    ("ta.correlation", "ta.correlation(SRC, open, 5)"),
    ("ta.sma", "ta.sma(SRC, 5)"),
];

/// The functions that look back, called on some bars only (BINANCE:BTCUSDT 1h, bars 0-79, call
/// patterns as in `calls_made_on_some_bars_only_match_tradingview`): `P` every third bar over the
/// close, `Q` the same over a source missing every tenth bar, `R` irregular bars, and `U` the gappy
/// source on every bar. A column is compared where `LOOKBACK_COLUMNS` says TradingView and the
/// engine agree; the rest is described in `docs/pine-ta-parity.md`.
#[test]
fn calls_that_look_back_match_tradingview_on_some_bars_only() {
    let text = include_str!("../data/tradingview-conditional-lookbacks.log");
    let data = logged_bars(text);
    assert_eq!(data.len(), 80);
    let blocks = [
        ('P', Some("bar_index % 3 == 1"), "close", 27),
        ('Q', Some("bar_index % 3 == 1"), "g", 27),
        (
            'R',
            Some("bar_index % 7 == 3 or bar_index % 7 == 4 or bar_index > 40"),
            "g",
            51,
        ),
        ('U', None, "g", 80),
    ];
    for (tag, condition, series, calls) in blocks {
        let rows = logged_rows(text, tag);
        assert_eq!(rows.len(), calls, "{tag}");
        let compared: Vec<(usize, (&str, &str))> = LOOKBACK_COLUMNS
            .iter()
            .enumerate()
            .filter(|(_, (_, _, blocks))| blocks.contains(tag))
            .map(|(index, (name, code, _))| (index, (*name, *code)))
            .collect();
        let mut source = String::from(
            "//@version=6\nindicator(\"Lookbacks\")\ng = bar_index % 10 == 4 ? na : close\n",
        );
        for (index, _) in &compared {
            source.push_str(&format!("float v{index} = na\n"));
        }
        let indent = match condition {
            Some(condition) => {
                source.push_str(&format!("if {condition}\n"));
                "    "
            }
            None => "",
        };
        for (index, (_, code)) in &compared {
            let code = code.replace("SRC", series);
            source.push_str(&format!("{indent}v{index} := {code}\n"));
        }
        for (index, _) in &compared {
            source.push_str(&format!("plot(v{index})\n"));
        }
        let columns: Vec<(&str, &str)> = compared.iter().map(|(_, column)| *column).collect();
        let rows: Vec<(usize, Vec<f64>)> = rows
            .iter()
            .map(|(bar, values)| (*bar, compared.iter().map(|(i, _)| values[*i]).collect()))
            .collect();
        assert_matches_log(&source, &data, &columns, &rows);
    }
}

/// What the probe logged, in order, and the call patterns on which the engine matches each.
const LOOKBACK_COLUMNS: [(&str, &str, &str); 22] = [
    ("ta.dev", "ta.dev(SRC, 5)", "PQRU"),
    ("ta.linreg", "ta.linreg(SRC, 5, 0)", "PQRU"),
    ("ta.linreg offset 2", "ta.linreg(SRC, 5, 2)", "PQRU"),
    ("ta.alma", "ta.alma(SRC, 5, 0.85, 6)", "PQRU"),
    ("ta.swma", "ta.swma(SRC)", "PQRU"),
    ("ta.change", "ta.change(SRC)", "PQRU"),
    ("ta.change 3", "ta.change(SRC, 3)", "PQRU"),
    ("ta.mom", "ta.mom(SRC, 3)", "PQRU"),
    ("ta.roc", "ta.roc(SRC, 3)", "PQRU"),
    ("ta.cog", "ta.cog(SRC, 5)", "PQRU"),
    ("ta.rci", "ta.rci(SRC, 5)", "PQRU"),
    (
        "ta.percentile_nearest_rank",
        "ta.percentile_nearest_rank(SRC, 5, 50)",
        "PQRU",
    ),
    (
        "ta.percentile_linear_interpolation",
        "ta.percentile_linear_interpolation(SRC, 5, 40)",
        "PQRU",
    ),
    ("ta.pivothigh", "ta.pivothigh(SRC, 2, 2)", "PQRU"),
    ("ta.pivotlow", "ta.pivotlow(SRC, 2, 2)", "PQRU"),
    ("ta.sma", "ta.sma(SRC, 5)", "PQRU"),
    ("ta.wma", "ta.wma(SRC, 4)", "PQRU"),
    ("ta.crossover", "ta.crossover(SRC, open) ? 1 : 0", "PQRU"),
    ("ta.crossunder", "ta.crossunder(SRC, open) ? 1 : 0", "PQRU"),
    ("ta.barssince", "ta.barssince(SRC > open)", "PQRU"),
    ("ta.valuewhen", "ta.valuewhen(SRC > open, SRC, 1)", "PQRU"),
    ("ta.highest of high", "ta.highest(5)", "PQRU"),
];

/// A cross compares with the last evaluation where both series had a value, with or without an
/// `if`; `ta.cci` called under an `if` over a gappy source; and `ta.change` of a bool called on
/// some bars compares with the bar before (BINANCE:BTCUSDT 1h, bars 0-119).
#[test]
fn crosses_over_missing_values_match_tradingview() {
    let text = include_str!("../data/tradingview-cross-gaps.log");
    let mut data = Vec::new();
    let mut rows = Vec::new();
    for (bar, line) in text.lines().enumerate() {
        let parts: Vec<f64> = line.split_whitespace().skip(1).map(logged_number).collect();
        let (open, close) = (parts[0], parts[1]);
        data.push(degenview_market_core::Kline {
            open_time: 1_000_000 + bar as i64 * 3_600_000,
            close_time: 1_000_000 + (bar as i64 + 1) * 3_600_000,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            volume: 1.0,
        });
        rows.push((bar, parts[2..].to_vec()));
    }
    assert_eq!(rows.len(), 120);
    let columns = [
        ("crossover(close, t)", "a"),
        ("crossunder(close, t)", "b"),
        ("crossover(g, t)", "c"),
        ("crossunder(g, t)", "d"),
        ("conditional crossover", "e"),
        ("conditional crossunder", "h"),
        ("conditional cci", "i"),
        ("conditional change of a bool", "j"),
        ("conditional cross", "k"),
        ("irregular cci", "m"),
        ("irregular change of a bool", "n"),
    ];
    let mut source = String::from(
        "//@version=6
indicator(\"Crosses\")
g = bar_index % 10 == 4 ? na : close
t = bar_index % 10 == 7 ? na : open
a = ta.crossover(close, t) ? 1 : 0
b = ta.crossunder(close, t) ? 1 : 0
c = ta.crossover(g, t) ? 1 : 0
d = ta.crossunder(g, t) ? 1 : 0
float e = na
float h = na
float i = na
float j = na
float k = na
if bar_index % 3 == 1
    e := ta.crossover(g, t) ? 1 : 0
    h := ta.crossunder(g, t) ? 1 : 0
    i := ta.cci(g, 5)
    j := ta.change(close > open) ? 1 : 0
    k := ta.cross(g, t) ? 1 : 0
float m = na
float n = na
if bar_index % 7 == 3 or bar_index % 7 == 4 or bar_index > 40
    m := ta.cci(g, 5)
    n := ta.change(close > open) ? 1 : 0
",
    );
    for (_, code) in &columns {
        source.push_str(&format!("plot({code})\n"));
    }
    assert_matches_log(&source, &data, &columns, &rows);
}

/// Inside a request the bars are the requested series': the same script run on those candles gives
/// the same, for gappy sources and for calls made on some bars only.
#[test]
fn gappy_windows_inside_a_request_follow_the_requested_bars() {
    let body = |call: &str| {
        format!(
            "f() =>
    src = bar_index % 5 == 2 ? na : close
    float a = na
    float b = na
    float c = na
    float d = na
    float h = na
    float i = na
    if bar_index % 3 == 1
        a := ta.highestbars(src, 4)
        b := ta.wma(src, 3)
        c := ta.percentrank(src, 4)
        d := ta.cci(src, 3)
        h := ta.change(close, 2)
        i := ta.alma(close, 4, 0.85, 6)
    j = ta.crossover(src, open) ? 1 : 0
    e = ta.stoch(close, src, src, 4)
    g = ta.correlation(src, open, 4)
    [a, b, c, d, e, g, h, i, j]
[a, b, c, d, e, g, h, i, j] = {call}
plot(a)
plot(b)
plot(c)
plot(d)
plot(e)
plot(g)
plot(h)
plot(i)
plot(j)"
        )
    };
    let requested = format!(
        "//@version=6\nindicator(\"Request\")\n{}",
        body("request.security(syminfo.tickerid, \"60\", f(), lookahead = barmerge.lookahead_on)")
    );
    let direct = format!("//@version=6\nindicator(\"Direct\")\n{}", body("f()"));
    // On a chart of the requested interval each chart bar reads its own candle.
    let data = crate::fixtures::bars(120, 3_600_000);
    let through = crate::fixtures::run_script(&requested, &data, true, |_| {}).output();
    let plain = crate::fixtures::run_script(&direct, &data, false, |_| {}).output();
    for (index, (through, plain)) in through.plots.iter().zip(&plain.plots).enumerate() {
        let name = format!("plot {index}");
        assert!(plain.values.iter().flatten().count() > 5, "{name} ran");
        assert_same(&name, &through.values, &plain.values);
    }
}

/// Pivots, `ta.sar`, `ta.wpr` and pivot point levels under an `if` give the same inside a request
/// as on the requested candles themselves, as TradingView does on its own chart's timeframe.
#[test]
fn conditional_pivots_sar_wpr_and_levels_inside_a_request_follow_the_requested_bars() {
    let body = |call: &str| {
        format!(
            "f() =>
    src = bar_index % 5 == 2 ? na : high
    float a = na
    float b = na
    float c = na
    float d = na
    if bar_index < 40 or bar_index % 7 < 3
        a := ta.pivothigh(src, 1, 1)
        b := ta.sar(0.02, 0.02, 0.2)
        c := ta.wpr(4)
        d := array.get(ta.pivot_point_levels(\"Traditional\", bar_index % 12 == 4), 0)
    [a, b, c, d]
[a, b, c, d] = {call}
plot(a)
plot(b)
plot(c)
plot(d)"
        )
    };
    let requested = format!(
        "//@version=6\nindicator(\"Request\")\n{}",
        body("request.security(syminfo.tickerid, \"60\", f(), lookahead = barmerge.lookahead_on)")
    );
    let direct = format!("//@version=6\nindicator(\"Direct\")\n{}", body("f()"));
    let data = crate::fixtures::bars(120, 3_600_000);
    let through = crate::fixtures::run_script(&requested, &data, true, |_| {}).output();
    let plain = crate::fixtures::run_script(&direct, &data, false, |_| {}).output();
    for (index, (through, plain)) in through.plots.iter().zip(&plain.plots).enumerate() {
        let name = format!("plot {index}");
        assert!(plain.values.iter().flatten().count() > 3, "{name} ran");
        assert_same(&name, &through.values, &plain.values);
    }
}

/// A live bar whose source comes and goes between ticks: each tick must read as if it were the only
/// one, so what the series without missing values took from the tick before is taken back.
#[test]
fn a_live_bar_that_loses_and_regains_its_source_leaves_no_trace() {
    use crate::compiler::NoLibraries;

    use crate::runtime::execution::ExecutionController;

    let mut source = String::from(
        "//@version=6\nindicator(\"Ticks\")\nsrc = close > open ? close : na\n\
         sh = close > open ? high : na\n",
    );
    let columns = [
        "ta.sma(src, 3)",
        "ta.highest(src, 3)",
        "ta.highestbars(src, 3)",
        "ta.wma(src, 3)",
        "ta.hma(src, 4)",
        "ta.cmo(src, 3)",
        "ta.mfi(src, 3)",
        "ta.mode(src, 3)",
        "ta.vwma(src, 3)",
        "ta.stoch(close, sh, low, 3)",
        "ta.correlation(src, open, 3)",
        "ta.rising(src, 1) ? 1 : 0",
        "ta.cum(src)",
        "ta.vwap(src)",
        "ta.change(src, 2)",
        "ta.mom(src, 2)",
        "ta.alma(src, 3, 0.85, 6)",
        "ta.swma(src)",
        "ta.dev(src, 3)",
        "ta.cci(src, 3)",
        "ta.cog(src, 3)",
        "ta.percentrank(src, 3)",
        "ta.crossover(src, open) ? 1 : 0",
        "ta.pivothigh(src, 1, 1)",
        "ta.pivotlow(src, 2, 2)",
        "ta.sar(0.02, 0.02, 0.2)",
        "ta.wpr(3)",
    ];
    for code in columns {
        source.push_str(&format!("plot({code})\n"));
    }
    let mut candles = crate::fixtures::bars(41, 60_000);
    let live = candles.pop().expect("a live bar");
    let mut controller = ExecutionController::new(
        &source,
        Default::default(),
        crate::fixtures::symbol(),
        None,
        crate::fixtures::limits(),
        &NoLibraries,
        None,
        None,
    )
    .expect("valid script");
    controller.update(&candles, None, candles[39].close_time);
    for (tick, close) in [live.open * 1.01, live.open * 0.99, live.open * 1.02]
        .into_iter()
        .enumerate()
    {
        let mut snapshot = candles.clone();
        snapshot.push(degenview_market_core::Kline {
            close,
            high: close.max(live.open),
            low: close.min(live.open),
            ..live.clone()
        });
        let update = controller.update(&snapshot, None, live.open_time + 1_000 * tick as i64);
        assert!(update.error.is_none(), "{:?}", update.error);
        let fresh = crate::fixtures::run_script(&source, &snapshot, false, |_| {}).output();
        for ((name, ticked), fresh) in columns.iter().zip(&update.output.plots).zip(&fresh.plots) {
            assert_same(
                &format!("tick {tick}: {name}"),
                &ticked.values,
                &fresh.values,
            );
        }
    }
}

#[test]
fn what_a_missing_bar_gives_does_not_depend_on_the_bars_after_it() {
    // Replay runs the script on the bars so far: a bar must show the same value whether or not later
    // bars exist, holes included.
    let source = format!(
        "//@version=6
indicator(\"Prefix\", overlay = true)
{HOLEY}
[bbm, bbu, bbl] = ta.bb(src, 20, 2)
[ml, ms, mh] = ta.macd(src, 12, 26, 9)
[kcb, kcu, kcl] = ta.kc(src, 20, 1.5, true)
plot(ta.ema(src, 10))
plot(ta.rma(src, 10))
plot(ta.rsi(src, 14))
plot(ta.stdev(src, 20))
plot(ta.variance(src, 20))
plot(ta.median(src, 20))
plot(ta.range(src, 20))
plot(math.sum(src, 20))
plot(ta.wma(src, 10))
plot(ta.dev(src, 20))
plot(bbu)
plot(ta.bbw(src, 20, 2))
plot(ml)
plot(ms)
plot(mh)
plot(kcb)
plot(kcu)
plot(ta.tsi(src, 5, 13))
"
    );
    let whole = plots(&source, 300);
    // Counts that end on a hole (37, 74), just after one, and inside the first windows.
    for count in [1, 2, 10, 20, 37, 38, 74, 75, 150] {
        let part = plots(&source, count);
        for (index, (whole, part)) in whole.iter().zip(&part).enumerate() {
            assert_same(
                &format!("plot {index} over {count} bars"),
                &whole[..count],
                part,
            );
        }
    }
}

#[test]
fn odd_lengths_and_sources_give_na_or_the_obvious_value_and_never_stop_the_script() {
    let source = format!(
        "//@version=6
indicator(\"Odd\", overlay = true)
{HOLEY}
float none = na
float lastHole = barstate.islast ? na : close
plot(src)
plot(ta.ema(src, 1))
plot(ta.rma(src, 1))
plot(ta.stdev(src, 1))
plot(ta.wma(src, 1))
plot(ta.ema(src, 500))
plot(ta.stdev(src, 500))
plot(ta.rsi(src, 500))
plot(ta.ema(none, 5))
plot(ta.rsi(none, 14))
plot(ta.stdev(none, 5))
plot(ta.wma(none, 5))
plot(ta.median(none, 5))
plot(ta.ema(lastHole, 5))
plot(ta.stdev(lastHole, 5))
plot(ta.rsi(lastHole, 5))
plot(ta.ema(close, 5))
"
    );
    let plotted = plots(&source, 100);
    assert_eq!(plotted.len(), 17, "the script ran to the end");
    // Length 1: alpha is 1, so the average is the source; a window of one value has no spread.
    assert_same("ema(1)", &plotted[1], &plotted[0]);
    assert_same("rma(1)", &plotted[2], &plotted[0]);
    assert_same("wma(1)", &plotted[4], &plotted[0]);
    assert_eq!(plotted[3][0], None, "bar 0 is a hole");
    assert!(
        plotted[3][1..].iter().all(|value| *value == Some(0.0)),
        "stdev of one value"
    );
    // A length longer than the chart, or a source that never has a value: no value, no error.
    for index in [5, 6, 7, 8, 9, 10, 11, 12] {
        assert!(
            plotted[index].iter().all(Option::is_none),
            "plot {index} has no value"
        );
    }
    // A hole on the last bar only: the average is na there and was the ordinary one before it, the
    // statistic holds its value, rsi has no change.
    assert_same(
        "ema before the last bar",
        &plotted[13][..99],
        &plotted[16][..99],
    );
    assert_eq!(plotted[13][99], None);
    assert_eq!(plotted[14][99], plotted[14][98]);
    assert!(plotted[14][99].is_some());
    assert_eq!(plotted[15][99], None);
    assert!(plotted[15][98].is_some());
}

#[test]
fn averages_and_statistics_inside_a_request_skip_a_missing_bar_like_their_reference_code() {
    // The requested series has its own history and its own holes: each built-in must give what the
    // definition written out inside the same request gives.
    let source = "//@version=6
indicator(\"Requested\", overlay = true)
f_average(x, length, alpha) =>
    var float seedSum = 0.0
    var int seen = 0
    var float prior = na
    float result = na
    if not na(x)
        if not na(prior)
            result := alpha * x + (1.0 - alpha) * prior
            prior := result
        else
            seedSum += x
            seen += 1
            if seen == length
                result := seedSum / length
                prior := result
    result
f_stdev(x, length) =>
    var float[] valid = array.new_float()
    if not na(x)
        valid.push(x)
        if valid.size() > length
            valid.shift()
    valid.size() == length ? valid.stdev() : na
plot(request.security(syminfo.tickerid, \"5\", ta.ema(bar_index % 7 == 3 ? na : close, 20)))
plot(request.security(syminfo.tickerid, \"5\", f_average(bar_index % 7 == 3 ? na : close, 20, 2.0 / 21)))
plot(request.security(syminfo.tickerid, \"5\", ta.rma(bar_index % 7 == 3 ? na : close, 14)))
plot(request.security(syminfo.tickerid, \"5\", f_average(bar_index % 7 == 3 ? na : close, 14, 1.0 / 14)))
plot(request.security(syminfo.tickerid, \"5\", ta.stdev(bar_index % 7 == 3 ? na : close, 20)))
plot(request.security(syminfo.tickerid, \"5\", f_stdev(bar_index % 7 == 3 ? na : close, 20)))
";
    let minutes = bars(900, 60_000);
    let plotted: Vec<Vec<Option<f64>>> = run_script(source, &minutes, true, |_| {})
        .output()
        .plots
        .into_iter()
        .map(|plot| plot.values)
        .collect();
    for (name, pair) in ["ema", "rma", "stdev"].iter().zip(plotted.chunks(2)) {
        assert_same(name, &pair[0], &pair[1]);
    }
    assert!(plotted[0].iter().flatten().count() > 100, "the request ran");
}

/// TradingView's output when the functions are called only on every third bar (`if bar_index % 3 ==
/// 1`) over a source with a hole every tenth bar (`bar_index % 10 == 4`), on the same bars as above:
/// `E` lines hold what each gave on the bars it ran on (`tests/data/tradingview-missing-bars-
/// conditional.log`). Every column matches: `ta.wma` reads its window off the chart bars, where a
/// bar without a call holds the last value, and the others read the series of their own calls.
#[test]
fn conditional_calls_over_a_missing_bar_match_tradingview() {
    let data = logged_bars(include_str!("../data/tradingview-missing-bars.log"));
    let rows = logged_rows(
        include_str!("../data/tradingview-missing-bars-conditional.log"),
        'E',
    );
    assert_eq!(rows.len(), 33);
    let columns = [
        ("ta.ema(5)", "a1"),
        ("ta.rma(5)", "a2"),
        ("ta.rsi(5)", "a3"),
        ("ta.stdev(5)", "a4"),
        ("ta.variance(5)", "a5"),
        ("ta.median(5)", "a6"),
        ("ta.range(5)", "a7"),
        ("math.sum(5)", "a8"),
        ("ta.wma(5)", "a9"),
        ("ta.bb upper", "bu"),
        ("ta.macd line", "ml"),
        ("ta.macd signal", "ms"),
        ("ta.tsi(2, 3)", "t1"),
    ];
    let mut source = String::from("//@version=6\nindicator(\"Conditional\", overlay = true)\n");
    source.push_str("src = bar_index % 10 == 4 ? na : close\n");
    for (_, name) in &columns {
        source.push_str(&format!("float {name} = na\n"));
    }
    source.push_str(
        "if bar_index % 3 == 1
    a1 := ta.ema(src, 5)
    a2 := ta.rma(src, 5)
    a3 := ta.rsi(src, 5)
    a4 := ta.stdev(src, 5)
    a5 := ta.variance(src, 5)
    a6 := ta.median(src, 5)
    a7 := ta.range(src, 5)
    a8 := math.sum(src, 5)
    a9 := ta.wma(src, 5)
    [bm, bbu, bl] = ta.bb(src, 5, 2)
    bu := bbu
    [line, signal, hist] = ta.macd(src, 3, 5, 2)
    ml := line
    ms := signal
    t1 := ta.tsi(src, 2, 3)
",
    );
    for (_, code) in &columns {
        source.push_str(&format!("plot({code})\n"));
    }
    let session = crate::fixtures::run_script(&source, &data[..100], false, |_| {});
    let output = session.output();
    let mut mismatches = Vec::new();
    for (bar, wanted) in &rows {
        for (((name, _), wanted), plot) in columns.iter().zip(wanted).zip(&output.plots) {
            let ok = match plot.values[*bar] {
                None => wanted.is_nan(),
                Some(got) => (got - wanted).abs() <= 1e-8 * wanted.abs().max(1.0) + 6e-9,
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {:?} against TradingView's {wanted}",
                    plot.values[*bar]
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} values differ, first: {:#?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
}

/// A source that stands still on bars 100 to 139 and is the close elsewhere.
const FLAT: &str = "flat = bar_index >= 100 and bar_index < 140 ? 1000.0 : close";

#[test]
fn cmo_is_na_when_nothing_moved_in_the_window() {
    let source = format!(
        "//@version=6
indicator(\"Cmo\")
{FLAT}
change = ta.change(flat)
up = math.max(change, 0)
down = -math.min(change, 0)
sumUp = math.sum(up, 14)
sumDown = math.sum(down, 14)
plot(ta.cmo(flat, 14))
plot(100 * (sumUp - sumDown) / (sumUp + sumDown))
"
    );
    let plotted = plots(&source, 300);
    assert_same("cmo", &plotted[0], &plotted[1]);
    // The change on bar 100 is the jump to the flat level; from bar 114 on, none of the last 14
    // changes moves until the jump back on bar 140.
    assert!(plotted[0][113].is_some());
    assert!(plotted[0][114..140].iter().all(Option::is_none));
    assert!(plotted[0][140].is_some());
}

#[test]
fn cci_keeps_its_previous_value_when_the_window_is_flat() {
    let source = format!(
        "//@version=6
indicator(\"Cci\")
{FLAT}
plot(ta.cci(flat, 20))
"
    );
    let plotted = plots(&source, 300);
    let held = plotted[0][118].expect("a value before the flat window");
    // Bars 120 to 139 hold 20 flat values: TradingView repeats the last real CCI.
    for (offset, value) in plotted[0][119..140].iter().enumerate() {
        assert_eq!(*value, Some(held), "bar {}", 119 + offset);
    }
    assert_ne!(plotted[0][140], Some(held));
}

#[test]
fn mfi_follows_the_reference_code_including_its_first_bar_and_one_sided_windows() {
    let source = format!(
        "//@version=6
indicator(\"Mfi\")
{FLAT}
pine_mfi(float src, int length) =>
    float upper = math.sum(volume * (ta.change(src) <= 0.0 ? 0.0 : src), length)
    float lower = math.sum(volume * (ta.change(src) >= 0.0 ? 0.0 : src), length)
    lower == 0 ? 100.0 : 100.0 - (100.0 / (1.0 + upper / lower))
plot(ta.mfi(hlc3, 14))
plot(pine_mfi(hlc3, 14))
plot(ta.mfi(flat, 14))
plot(pine_mfi(flat, 14))
plot(ta.mfi(hlc3 > 0 ? 50.0 : na, 5))
"
    );
    let plotted = plots(&source, 400);
    assert_same("hlc3", &plotted[0], &plotted[1]);
    assert_same("flat", &plotted[2], &plotted[3]);
    assert_eq!(
        first_value(&plotted[0]),
        Some(13),
        "a na change counts the source"
    );
    // A source that never moves has neither up nor down flow: 100.
    // (While the first bar is in the window it counts on both sides.)
    assert_eq!(plotted[4][4], Some(50.0));
    assert_eq!(plotted[4][5..], vec![Some(100.0); 395][..]);
    // Inside the flat stretch, once the window holds no move at all.
    assert_eq!(plotted[2][130], Some(100.0));
}

#[test]
fn stoch_repeats_the_previous_value_when_the_source_sits_on_a_flat_window() {
    let source = format!(
        "//@version=6
indicator(\"Stoch\")
{FLAT}
plot(ta.stoch(flat, flat, flat, 14))
plot(ta.stoch(close, flat, flat, 14))
plot(ta.stoch(close, high, low, 14))
plot(100 * (close - ta.lowest(low, 14)) / (ta.highest(high, 14) - ta.lowest(low, 14)))
"
    );
    let plotted = plots(&source, 300);
    // The source is the window's value: the previous raw %K, which was 100 (the flat level is
    // above every close), on every bar whose window holds nothing else.
    assert!(
        plotted[0][113..140]
            .iter()
            .all(|value| *value == Some(100.0))
    );
    // The source is elsewhere and the range is 0: na.
    assert!(plotted[1][113..140].iter().all(Option::is_none));
    assert_same("stoch", &plotted[2], &plotted[3]);
}

/// TradingView's linear interpolation: the 0-based position `p * n - 0.5` clamped to the window.
const PERCENTILE_REFERENCE: &str = "
f_percentile(float[] window, float percentage) =>
    sorted = window.copy()
    sorted.sort()
    n = sorted.size()
    position = math.max(0.0, math.min(n - 1.0, percentage / 100 * n - 0.5))
    below = int(math.floor(position))
    above = int(math.ceil(position))
    sorted.get(below) + (sorted.get(above) - sorted.get(below)) * (position - below)
";

#[test]
fn linear_percentiles_interpolate_at_p_times_n_minus_a_half_and_clamp() {
    let source = format!(
        "//@version=6
indicator(\"Percentile\")
{PERCENTILE_REFERENCE}
var float[] window = array.new_float()
window.push(close)
if window.size() > 20
    window.shift()
full = window.size() == 20
plot(ta.percentile_linear_interpolation(close, 20, 30))
plot(full ? f_percentile(window, 30) : na)
plot(full ? window.percentile_linear_interpolation(30) : na)
plot(ta.percentile_linear_interpolation(close, 20, 1))
plot(ta.lowest(close, 20))
plot(ta.percentile_linear_interpolation(close, 20, 99))
plot(ta.highest(close, 20))
plot(full ? window.percentile_linear_interpolation(1) : na)
plot(full ? window.percentile_linear_interpolation(99) : na)
plot(ta.percentile_linear_interpolation(close, 21, 30))
plot(ta.percentile_nearest_rank(close, 20, 30))
"
    );
    let plotted = plots(&source, 500);
    assert_same("ta", &plotted[0], &plotted[1]);
    assert_same("array", &plotted[2], &plotted[1]);
    assert_same("p = 1 is the lowest", &plotted[3], &plotted[4]);
    assert_same("p = 99 is the highest", &plotted[5], &plotted[6]);
    assert_same("array p = 1", &plotted[7], &plotted[4]);
    assert_same("array p = 99", &plotted[8], &plotted[6]);
    assert!(plotted[0].iter().flatten().count() > 400);
}

/// TradingView's own output (BINANCE:BTCUSDT 5m, the first 130 bars from 2026-11-02 00:00) for a
/// source that stands still on bars 40 to 79 and 100 to 105 (`flat`, 1000): `A` lines are the bars
/// (open, high, low, close, volume), `C` lines the 20 results the probe logged on each, in the order
/// of `FLAT_WINDOW_COLUMNS`; `NaN` is `na`. Every value matches on all 130 bars, except `ta.wvad`
/// on a bar without a range, which no bar of this data is (it is the formula's 0 / 0, unmeasured).
#[test]
fn flat_windows_give_what_tradingview_gives() {
    let text = include_str!("../data/tradingview-flat-windows.log");
    let data = logged_bars(text);
    let rows = logged_rows(text, 'C');
    let mut source = String::from("//@version=6\nindicator(\"Flat\", overlay = true)\n");
    source.push_str(
        "flat = (bar_index >= 40 and bar_index < 80) or (bar_index >= 100 and bar_index < 106) ? 1000.0 : close\n",
    );
    source
        .push_str("arr = array.new_float(0)\nfor i = 0 to 9\n    array.push(arr, nz(close[i]))\n");
    for (_, code) in FLAT_WINDOW_COLUMNS {
        source.push_str(&format!("plot({code})\n"));
    }
    let session = crate::fixtures::run_script(&source, &data, false, |_| {});
    let output = session.output();
    assert_eq!(output.plots.len(), FLAT_WINDOW_COLUMNS.len());
    assert_eq!(rows.len(), 130);
    let mut mismatches = Vec::new();
    for (bar, wanted) in &rows {
        for (((name, _), wanted), plot) in FLAT_WINDOW_COLUMNS.iter().zip(wanted).zip(&output.plots)
        {
            let ok = match plot.values[*bar] {
                None => wanted.is_nan(),
                // TradingView prints eight decimals.
                Some(got) => (got - wanted).abs() <= 1e-8 * wanted.abs().max(1.0) + 6e-9,
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {:?} against TradingView's {wanted}",
                    plot.values[*bar]
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} values differ, first: {:#?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
}

/// What the probe logged on each bar, in order: the column's name and the Pine that draws it.
const FLAT_WINDOW_COLUMNS: [(&str, &str); 20] = [
    ("ta.cmo(flat, 10)", "ta.cmo(flat, 10)"),
    ("ta.cci(flat, 20)", "ta.cci(flat, 20)"),
    ("ta.cci(flat, 5)", "ta.cci(flat, 5)"),
    ("ta.mfi(flat, 14)", "ta.mfi(flat, 14)"),
    ("ta.mfi(hlc3, 14)", "ta.mfi(hlc3, 14)"),
    (
        "ta.stoch(flat, flat, flat, 14)",
        "ta.stoch(flat, flat, flat, 14)",
    ),
    (
        "ta.stoch(close, flat, flat, 14)",
        "ta.stoch(close, flat, flat, 14)",
    ),
    (
        "ta.stoch(flat, high, low, 14)",
        "ta.stoch(flat, high, low, 14)",
    ),
    (
        "ta.stoch(close, high, low, 14)",
        "ta.stoch(close, high, low, 14)",
    ),
    (
        "linear p1 (10)",
        "ta.percentile_linear_interpolation(close, 10, 1)",
    ),
    (
        "linear p25 (10)",
        "ta.percentile_linear_interpolation(close, 10, 25)",
    ),
    (
        "linear p50 (10)",
        "ta.percentile_linear_interpolation(close, 10, 50)",
    ),
    (
        "linear p99 (10)",
        "ta.percentile_linear_interpolation(close, 10, 99)",
    ),
    (
        "linear p100 (10)",
        "ta.percentile_linear_interpolation(close, 10, 100)",
    ),
    (
        "linear p37 of flat (7)",
        "ta.percentile_linear_interpolation(flat, 7, 37)",
    ),
    (
        "nearest p37 (10)",
        "ta.percentile_nearest_rank(close, 10, 37)",
    ),
    (
        "array linear p25",
        "array.percentile_linear_interpolation(arr, 25)",
    ),
    (
        "array linear p1",
        "array.percentile_linear_interpolation(arr, 1)",
    ),
    (
        "array linear p99",
        "array.percentile_linear_interpolation(arr, 99)",
    ),
    ("ta.wvad", "ta.wvad"),
];

/// TradingView's own output for the same 130 bars as `flat_windows_give_what_tradingview_gives`
/// (its `A` lines are the bars), for the edges of the flat-window rules; `C` lines in the order of
/// `FLAT_EDGE_COLUMNS`. A stretch is near-flat where rounding in the mean could hide it: `ta.cci` of
/// 0.1 (length 3), 1/3 (7), 78454.97 (20) and 0.7 (5) held on bars 40-79; `ta.stoch` of a source
/// 5e-11, 1e-10 and 2e-10 off a window with no range is `na`, as is the one 5e-11 below (so the
/// source has to sit exactly on the window, not within the 1e-10 of Pine's `==`). The last five
/// columns are calls made on every third bar only, so each reads the series of its own calls.
#[test]
fn flat_window_edges_give_what_tradingview_gives() {
    let data = logged_bars(include_str!("../data/tradingview-flat-windows.log"));
    let rows = logged_rows(
        include_str!("../data/tradingview-flat-windows-edges.log"),
        'C',
    );
    let mut source = String::from("//@version=6\nindicator(\"Edges\", overlay = true)\n");
    source.push_str(
        "flat = (bar_index >= 40 and bar_index < 80) or (bar_index >= 100 and bar_index < 106) ? 1000.0 : close\n\
         inflat = bar_index >= 40 and bar_index < 80\n\
         nf(v) => inflat ? v : v * (1.0 + (close - 78000.0) / 100000.0)\n\
         fl = inflat ? 1000.0 : close\n\
         float k1 = na\nfloat k2 = na\nfloat k3 = na\nfloat k4 = na\nfloat k5 = na\n\
         if bar_index % 3 == 1\n    k1 := ta.cmo(flat, 5)\n    k2 := ta.cci(flat, 5)\n    \
         k3 := ta.mfi(flat, 5)\n    k4 := ta.stoch(flat, flat, flat, 5)\n    \
         k5 := ta.percentile_linear_interpolation(flat, 5, 40)\n",
    );
    for (_, code) in FLAT_EDGE_COLUMNS {
        source.push_str(&format!("plot({code})\n"));
    }
    let session = crate::fixtures::run_script(&source, &data, false, |_| {});
    let output = session.output();
    assert_eq!(output.plots.len(), FLAT_EDGE_COLUMNS.len());
    assert_eq!(rows.len(), 130);
    let mut mismatches = Vec::new();
    for (bar, wanted) in &rows {
        for (((name, _), wanted), plot) in FLAT_EDGE_COLUMNS.iter().zip(wanted).zip(&output.plots) {
            let ok = match plot.values[*bar] {
                None => wanted.is_nan(),
                Some(got) => (got - wanted).abs() <= 1e-8 * wanted.abs().max(1.0) + 6e-9,
            };
            if !ok {
                mismatches.push(format!(
                    "bar {bar} {name}: {:?} against TradingView's {wanted}",
                    plot.values[*bar]
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "{} values differ, first: {:#?}",
        mismatches.len(),
        &mismatches[..mismatches.len().min(8)]
    );
}

const FLAT_EDGE_COLUMNS: [(&str, &str); 13] = [
    ("ta.cci(0.1, 3)", "ta.cci(nf(0.1), 3)"),
    ("ta.cci(1/3, 7)", "ta.cci(nf(1.0 / 3.0), 7)"),
    ("ta.cci(78454.97, 20)", "ta.cci(nf(78454.97), 20)"),
    ("ta.cci(0.7, 5)", "ta.cci(nf(0.7), 5)"),
    ("stoch +5e-11", "ta.stoch(fl + 0.00000000005, fl, fl, 14)"),
    ("stoch +2e-10", "ta.stoch(fl + 0.0000000002, fl, fl, 14)"),
    ("stoch -5e-11", "ta.stoch(fl - 0.00000000005, fl, fl, 14)"),
    ("stoch +1e-10", "ta.stoch(fl + 0.0000000001, fl, fl, 14)"),
    ("conditional ta.cmo", "k1"),
    ("conditional ta.cci", "k2"),
    ("conditional ta.mfi", "k3"),
    ("conditional ta.stoch", "k4"),
    ("conditional linear percentile", "k5"),
];

/// The probe columns of the `untried` fixtures: `SRC` and `LEN` are filled in per block.
const PROBE_COLUMNS: [&str; 41] = [
    "ta.sma(SRC, LEN)",
    "ta.wma(SRC, LEN)",
    "ta.hma(SRC, LEN)",
    "ta.highest(SRC, LEN)",
    "ta.lowest(SRC, LEN)",
    "ta.highestbars(SRC, LEN)",
    "ta.lowestbars(SRC, LEN)",
    "ta.stoch(SRC, high, low, LEN)",
    "ta.percentrank(SRC, LEN)",
    "ta.rising(SRC, 2) ? 1 : 0",
    "ta.falling(SRC, 2) ? 1 : 0",
    "ta.cum(SRC)",
    "ta.cmo(SRC, LEN)",
    "ta.mfi(SRC, LEN)",
    "ta.mode(SRC, LEN)",
    "ta.vwma(SRC, LEN)",
    "ta.correlation(SRC, open, LEN)",
    "ta.dev(SRC, LEN)",
    "ta.alma(SRC, LEN, 0.85, 6)",
    "ta.swma(SRC)",
    "ta.change(SRC)",
    "ta.change(SRC, LEN)",
    "ta.mom(SRC, LEN)",
    "ta.roc(SRC, LEN)",
    "ta.cog(SRC, LEN)",
    "ta.crossover(SRC, open) ? 1 : 0",
    "ta.crossunder(SRC, open) ? 1 : 0",
    "ta.barssince(SRC > open)",
    "ta.valuewhen(SRC > open, SRC, 1)",
    "ta.cci(SRC, LEN)",
    "ta.pivothigh(SRC, 2, 2)",
    "ta.pivotlow(SRC, 2, 2)",
    "ta.percentile_nearest_rank(SRC, LEN, 50)",
    "ta.percentile_linear_interpolation(SRC, LEN, 40)",
    "ta.ema(SRC, LEN)",
    "ta.rsi(SRC, LEN)",
    "ta.stdev(SRC, LEN)",
    "ta.median(SRC, LEN)",
    "ta.range(SRC, LEN)",
    "math.sum(SRC, LEN)",
    "ta.linreg(SRC, LEN, 0)",
];

/// [`PROBE_COLUMNS`] that take a length which changes from call to call (`n`).
const VARYING_COLUMNS: [&str; 29] = [
    "ta.sma(close, n)",
    "ta.wma(close, n)",
    "ta.highest(close, n)",
    "ta.lowest(close, n)",
    "ta.highestbars(close, n)",
    "ta.lowestbars(close, n)",
    "ta.stoch(close, high, low, n)",
    "ta.percentrank(close, n)",
    "ta.rising(close, n) ? 1 : 0",
    "ta.falling(close, n) ? 1 : 0",
    "ta.cmo(close, n)",
    "ta.mfi(close, n)",
    "ta.vwma(close, n)",
    "ta.correlation(close, open, n)",
    "ta.dev(close, n)",
    "ta.alma(close, n, 0.85, 6)",
    "ta.change(close, n)",
    "ta.mom(close, n)",
    "ta.roc(close, n)",
    "ta.cog(close, n)",
    "ta.cci(close, n)",
    "ta.stdev(close, n)",
    "ta.median(close, n)",
    "ta.range(close, n)",
    "math.sum(close, n)",
    "ta.linreg(close, n, 0)",
    "ta.percentile_nearest_rank(close, n, 50)",
    "ta.mode(close, n)",
    "ta.variance(close, n)",
];

/// Functions with no source series of their own, or one fixed by the probe.
const OTHER_COLUMNS: [&str; 13] = [
    "ta.vwap(close, bar_index % 24 == 0)",
    "ta.wpr(5)",
    "ta.bbw(close, 5, 2)",
    "ta.max(close - open)",
    "ta.min(close - open)",
    "ta.sar(0.02, 0.02, 0.2)",
    "array.get(ta.pivot_point_levels(\"Traditional\", bar_index % 24 == 0), 0)",
    "array.get(ta.pivot_point_levels(\"Traditional\", bar_index % 24 == 0), 1)",
    "ta.atr(5)",
    "ta.tr(true)",
    "ta.tsi(close, 5, 13)",
    "ta.cum(volume)",
    "ta.vwap(hlc3, bar_index % 24 == 0)",
];

/// Runs `columns` under `if condition` over the fixture's bars and compares the rows tagged `tag`,
/// leaving out the columns named in `differ` (described in `docs/pine-ta-parity.md`).
fn assert_probe_matches(
    text: &str,
    tag: char,
    preamble: &str,
    condition: &str,
    columns: &[String],
    differ: &[&str],
) {
    let compared: Vec<usize> = (0..columns.len())
        .filter(|&index| !differ.iter().any(|name| columns[index].starts_with(name)))
        .collect();
    let mut source = format!("//@version=6\nindicator(\"Probe {tag}\")\n{preamble}\n");
    for index in &compared {
        source.push_str(&format!("float v{index} = na\n"));
    }
    source.push_str(&format!("if {condition}\n"));
    for &index in &compared {
        source.push_str(&format!("    v{index} := {}\n", columns[index]));
    }
    for index in &compared {
        source.push_str(&format!("plot(v{index})\n"));
    }
    let names: Vec<(&str, &str)> = compared
        .iter()
        .map(|&index| (columns[index].as_str(), ""))
        .collect();
    let rows: Vec<(usize, Vec<f64>)> = logged_rows(text, tag)
        .into_iter()
        .map(|(bar, values)| (bar, compared.iter().map(|&index| values[index]).collect()))
        .collect();
    assert!(!rows.is_empty(), "{tag}");
    assert_matches_log(&source, &logged_bars(text), &names, &rows);
}

fn probe_columns(series: &str, length: usize) -> Vec<String> {
    PROBE_COLUMNS
        .iter()
        .map(|column| {
            column
                .replace("SRC", series)
                .replace("LEN", &length.to_string())
        })
        .collect()
}

const PERCENTILE: &str = "ta.percentile_";

/// A call that starts late (bar 61), pauses for sixty bars and starts again (BINANCE:BTCUSDT 1h).
#[test]
fn a_late_and_paused_conditional_call_matches_tradingview() {
    assert_probe_matches(
        include_str!("../data/tradingview-conditional-late-start.log"),
        'L',
        "",
        "bar_index >= 60 and bar_index < 90 and bar_index % 3 == 1 \
         or bar_index >= 150 and bar_index < 185 and bar_index % 4 != 2",
        &probe_columns("close", 5),
        &[],
    );
}

/// BINANCE:BTCUSDT 1D: length 30 (`M`), a length that changes (`N`), a source missing six bars in
/// every twenty (`F`), and the functions without a source of their own on irregular bars (`E`) and
/// every third bar (`G`).
#[test]
fn long_changing_and_gappy_conditional_calls_match_tradingview() {
    let text = include_str!("../data/tradingview-conditional-untried.log");
    let third = "bar_index % 3 == 1";
    assert_probe_matches(
        text,
        'M',
        "",
        "bar_index % 3 == 1 and bar_index < 150 or bar_index >= 170",
        &probe_columns("close", 30),
        &[],
    );
    assert_probe_matches(
        text,
        'N',
        "n = 2 + bar_index % 5",
        third,
        &VARYING_COLUMNS.map(String::from),
        &[PERCENTILE],
    );
    assert_probe_matches(
        text,
        'F',
        "g = bar_index % 20 >= 7 and bar_index % 20 <= 12 ? na : close",
        third,
        &probe_columns("g", 5),
        &[],
    );
    let others = OTHER_COLUMNS.map(String::from);
    assert_probe_matches(
        text,
        'E',
        "",
        "bar_index % 7 == 3 or bar_index % 7 == 4 or bar_index > 120",
        &others,
        &[],
    );
    assert_probe_matches(text, 'G', "", third, &others, &[]);
}

/// A stock chart, whose bars have gaps in time (BATS:AAPL 1h): the chart bars the windows count
/// are bars, not hours (`O`).
#[test]
fn conditional_calls_on_a_stock_chart_match_tradingview() {
    let columns = [
        "ta.sma(close, 5)",
        "ta.wma(close, 5)",
        "ta.change(close, 2)",
        "ta.highest(high, 5)",
        "ta.highestbars(high, 5)",
        "ta.wpr(5)",
        "ta.pivothigh(high, 2, 2)",
        "ta.pivotlow(low, 2, 2)",
        "ta.sar(0.02, 0.02, 0.2)",
        "ta.percentrank(close, 5)",
        "ta.alma(close, 5, 0.85, 6)",
        "ta.crossover(close, open) ? 1 : 0",
        "array.get(ta.pivot_point_levels(\"Traditional\", bar_index % 12 == 4), 0)",
    ];
    assert_probe_matches(
        include_str!("../data/tradingview-conditional-stock.log"),
        'O',
        "",
        "bar_index < 30 or bar_index % 7 < 3",
        &columns.map(String::from),
        &[],
    );
}

/// Ties between pivots, `ta.sar` skipped on various bars, and the unconditional percentile with a
/// changing length (`H`).
#[test]
fn pivot_ties_and_skipped_sar_calls_match_tradingview() {
    let text = include_str!("../data/tradingview-conditional-untried.log");
    let source = "//@version=6
indicator(\"Ties\")
s = float((bar_index * 7 + int(bar_index / 3)) % 4)
plot(s)
plot(ta.pivothigh(s, 2, 2))
plot(ta.pivotlow(s, 2, 2))
plot(ta.pivothigh(s, 1, 1))
plot(ta.pivothigh(s, 3, 1))
plot(ta.pivothigh(s, 1, 3))
plot(ta.sar(0.02, 0.02, 0.2))
float a = na
float b = na
float c = na
float d = na
if bar_index < 40 or bar_index % 3 == 1
    a := ta.sar(0.02, 0.02, 0.2)
if bar_index != 50
    b := ta.sar(0.02, 0.02, 0.2)
if bar_index >= 1
    c := ta.sar(0.02, 0.02, 0.2)
if bar_index != 1
    d := ta.sar(0.02, 0.02, 0.2)
plot(a)
plot(b)
plot(c)
plot(d)
n = 2 + bar_index % 5
plot(ta.percentile_nearest_rank(close, n, 50))
";
    let names = [("", ""); 12];
    assert_matches_log(source, &logged_bars(text), &names, &logged_rows(text, 'H'));
}

/// Pivots over missing values, and called on the bars where the source exists: both give the
/// same (`I`).
#[test]
fn pivots_over_missing_values_and_skipped_bars_match_tradingview() {
    let text = include_str!("../data/tradingview-conditional-untried.log");
    let calls = [
        "ta.pivothigh(X, 2, 2)",
        "ta.pivotlow(X, 2, 2)",
        "ta.pivothigh(X, 1, 1)",
        "ta.pivotlow(X, 1, 1)",
        "ta.pivothigh(X, 3, 2)",
        "ta.pivotlow(X, 3, 2)",
    ];
    let mut source = String::from(
        "//@version=6
indicator(\"Holes\")
s = float((bar_index * 37) % 101) - 50
hole = bar_index % 7 == 2 or bar_index % 11 == 5 or bar_index % 13 == 6 or bar_index % 13 == 7
g = hole ? na : s
",
    );
    for call in calls {
        source.push_str(&format!("plot({})\n", call.replace('X', "g")));
    }
    for index in 0..calls.len() {
        source.push_str(&format!("float v{index} = na\n"));
    }
    source.push_str("if not hole\n");
    for (index, call) in calls.iter().enumerate() {
        source.push_str(&format!("    v{index} := {}\n", call.replace('X', "s")));
    }
    for index in 0..calls.len() {
        source.push_str(&format!("plot(v{index})\n"));
    }
    let names = [("", ""); 12];
    assert_matches_log(&source, &logged_bars(text), &names, &logged_rows(text, 'I'));
}

/// `ta.pivot_point_levels` called on some bars (`J`), from the second anchor on: at the first one
/// TradingView already gives Woodie levels, which the engine does not.
#[test]
fn conditional_pivot_point_levels_match_tradingview() {
    let text = include_str!("../data/tradingview-conditional-untried.log");
    let columns = [
        ("Traditional", 0, false),
        ("Traditional", 1, false),
        ("Traditional", 2, false),
        ("DM", 0, false),
        ("DM", 1, false),
        ("Woodie", 0, false),
        ("Camarilla", 1, false),
        ("Traditional", 0, true),
        ("Traditional", 1, true),
        ("Fibonacci", 1, false),
    ];
    let mut source = String::from(
        "//@version=6
indicator(\"Levels\")
a = bar_index % 12 == 0
called = bar_index % 5 == 2 or a or bar_index % 7 == 1 or bar_index >= 100
",
    );
    for index in 0..columns.len() {
        source.push_str(&format!("float v{index} = na\n"));
    }
    source.push_str("if called\n");
    for (index, (kind, level, developing)) in columns.iter().enumerate() {
        source.push_str(&format!(
            "    v{index} := array.get(ta.pivot_point_levels(\"{kind}\", a, {developing}), {level})\n"
        ));
    }
    for index in 0..columns.len() {
        source.push_str(&format!("plot(v{index})\n"));
    }
    let names = [("", ""); 10];
    let rows: Vec<(usize, Vec<f64>)> = logged_rows(text, 'J')
        .into_iter()
        .filter(|(bar, _)| *bar >= 12)
        .collect();
    assert_matches_log(&source, &logged_bars(text), &names, &rows);
}

/// Where the windows of `ta.rci` and `ta.linreg` begin, called on every bar (`U`) and from bar 1,
/// 2 and 6 on: `ta.rci` has its first value on bar `length`, and the bars before the first call
/// read 0.
#[test]
fn the_first_windows_of_rci_and_linreg_match_tradingview() {
    let text = include_str!("../data/tradingview-first-window.log");
    let run = |tag: char, start: usize, columns: &[&str]| {
        let mut source = String::from("//@version=6\nindicator(\"First windows\")\n");
        for index in 0..columns.len() {
            source.push_str(&format!("float v{index} = na\n"));
        }
        source.push_str(&format!("if bar_index >= {start}\n"));
        for (index, column) in columns.iter().enumerate() {
            source.push_str(&format!("    v{index} := {column}\n"));
        }
        for index in 0..columns.len() {
            source.push_str(&format!("plot(v{index})\n"));
        }
        let names: Vec<(&str, &str)> = columns.iter().map(|column| (*column, "")).collect();
        assert_matches_log(&source, &logged_bars(text), &names, &logged_rows(text, tag));
    };
    run(
        'U',
        0,
        &[
            "ta.rci(open, 4)",
            "ta.rci(open, 2)",
            "ta.rci(open, 7)",
            "ta.linreg(open, 4, 0)",
            "ta.linreg(open, 3 + bar_index % 3, 0)",
        ],
    );
    let both = ["ta.rci(open, 4)", "ta.linreg(open, 4, 0)"];
    run('V', 1, &both);
    run('W', 2, &both);
    run('X', 6, &[both[0], both[1], "ta.rci(open, 5)"]);
}

/// The history of an expression under an `if`: a bar that does not reach it holds its last value.
/// `K` is a `ta.linreg` whose length changes from call to call, from its second call on.
#[test]
fn the_history_of_an_expression_under_an_if_matches_tradingview() {
    let text = include_str!("../data/tradingview-expression-history.log");
    let irregular = "bar_index % 7 == 3 or bar_index % 7 == 4 or bar_index > 20";
    let blocks: [(char, &str, &[&str]); 4] = [
        (
            'H',
            "bar_index % 4 == 1",
            &["(x + 1)[1]", "(x * 2)[2]", "x[1]"],
        ),
        (
            'I',
            irregular,
            &["(x + 1)[1]", "(x * 2)[3]", "((x > 20)[1] ? 1 : 0)"],
        ),
        (
            'J',
            "true",
            &[
                "ta.linreg(nz(x) * bar_index % 13, 2 + bar_index % 4, 0)",
                "(bar_index > 9 ? x + 1 : na)[1]",
            ],
        ),
        (
            'K',
            irregular,
            &["ta.linreg(bar_index, 2 + bar_index % 3, 0)"],
        ),
    ];
    for (tag, condition, columns) in blocks {
        let mut source = String::from(
            "//@version=6
indicator(\"Expression history\")
x = bar_index % 5 == 0 ? na : float((bar_index * 7) % 17 + bar_index)
",
        );
        for (index, column) in columns.iter().enumerate() {
            source.push_str(&format!(
                "float v{index} = na\nif {condition}\n    v{index} := {column}\nplot(v{index})\n"
            ));
        }
        let names: Vec<(&str, &str)> = columns.iter().map(|column| (*column, "")).collect();
        assert_matches_log(&source, &logged_bars(text), &names, &logged_rows(text, tag));
    }
}

/// An offset that is 0 or `na` on this bar still records the expression for the bars after it.
#[test]
fn an_expression_is_recorded_whatever_offset_the_bar_reads() {
    let source = "//@version=6
indicator(\"Offsets\")
int offset = bar_index % 3 == 0 ? na : bar_index % 3 - 1
plot((close + 1)[offset])
plot(bar_index % 3 == 0 ? na : close[offset] + 1)
int previous = bar_index % 2
plot((close + 1)[previous])
plot(close[previous] + 1)
";
    let plotted = plots(source, 40);
    assert_same("with na", &plotted[0], &plotted[1]);
    assert_same("with 0", &plotted[2], &plotted[3]);
    assert!(plotted[2].iter().flatten().count() > 30);
}
