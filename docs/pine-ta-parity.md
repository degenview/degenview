# `ta.*` against TradingView: what is checked and what still differs

Two groups are covered: the true-range family and the functions that meet a missing (`na`) source
bar ([below](#a-missing-source-bar)).

The true-range family (`ta.tr`, `ta.atr`, `ta.kc`, `ta.kcw`, `ta.dmi`, `ta.supertrend`) was brought to
TradingView's output in the PR that added this file. This page records what was compared, how, the
differences that are left, and how to measure more. Read it before changing one of these built-ins or
before fixing a difference below.

## What the engine does

- One definition of the true range: `ta::true_range_checked(bar, previous_close, handle_na)`
  (`crates/pine/src/builtins/ta/mod.rs`). `na` on a bar with no previous close unless `handle_na`.
  `ta.tr`, `ta.tr(handle_na)`, `ta.kc`, `ta.kcw` and `ta.dmi` seed from the `na` form; `ta.atr` and
  `ta.supertrend` use `high - low` on bar 0 (TradingView's reference code calls `ta.tr(true)`).
- The previous close is the chart's `close[1]` (`market_values::previous_close`), never a per-call-site
  copy, so a call under an `if` measures against the right bar.
- `ta.dmi` keeps its four smoothed series in its own `State::dmi`. It still takes the previous high
  and low from the previous *call*: TradingView does the same (a conditional `ta.dmi` matches, see below).
- The Keltner basis is the moving average on its own (first value one bar before the bands).

## Compared with TradingView (BINANCE:BTCUSDT 5m, bars from 2026-11-02 00:00)

Every comparison uses TradingView's own Pine logs of the same bars; the log is the fixture, so the
test needs no network.

| Test | Fixture | Covers |
| --- | --- | --- |
| `the_true_range_family_matches_tradingview_on_its_first_bars` | inline | bars 0-8, short lengths: `tr`, `tr(true/false)`, `atr(3)`, `supertrend(2, 3)`, `kc(3)`, `kcw`, `dmi(3, 3)` |
| `the_true_range_family_matches_tradingview_over_eighty_bars` | `crates/pine/src/tests/data/tradingview-true-range-family.log` | default lengths over 80 bars, and the same calls under `if bar_index % 3 == 1` (all of them match) |
| `the_true_range_family_matches_tradingview_with_other_inputs_and_deeper_history` | `crates/pine/src/tests/data/tradingview-true-range-inputs.log` | 200 bars: `kc(.., false)` and its `kcw`, `dmi(7, 20)`, the defaults out to bar 199 |

Also checked, against the Pine reference code written in the same script rather than TradingView:
a live bar at its four stages (`the_true_range_family_follows_a_live_bar_like_its_reference_code`),
replay-style shorter charts, `request.security`
(`the_true_range_family_inside_a_request_measures_the_requested_bars`), and flat bars and gaps
(`the_true_range_family_follows_its_reference_code_over_flat_bars_and_gaps`).

## Differences that are left

1. **`ta.supertrend` keeps the factor of its first call.** A factor that changes later, from bar to bar
   or from run to run of a loop, changes nothing: TradingView does the same
   (`supertrend_keeps_the_factor_of_its_first_call`). Its direction is 1 up to chart bar
   `atrPeriod - 1`, whatever the call's own ATR has, and the line before the first call reads 0.
   That is what a call under an `if` shows (the `gSt` column of the 80-bar fixture).
2. **`ta.sar` is not the true-range family's model.** Its previous bars are chart bars holding the
   last call's high, low and close, and it starts on bar 1 only
   ([below](#calls-made-on-some-bars-only)).
3. **Flat bars and gaps were not in the probe chart** (no `high == low` bar, no open far from the last
   close in 200 bars of BTCUSDT 5m), so those are checked against reference code only. A thin market
   (a halted stock, a small pair) or a stock chart across the overnight gap would show them.
4. **Higher-timeframe bars in the unit-test harness.** In a 1-minute chart with a `"5"` request, the
   harness's walk provider showed each requested close from the minute after the previous one, not the
   minute the requested bar closes. Not investigated; the harness provider is synthetic. Check with real
   data and TradingView before treating it as an engine bug (see
   `the_true_range_family_inside_a_request_measures_the_requested_bars`, which avoids the question by
   comparing with reference code inside the same request).

## Loose ends in the code (not bugs)

- `market_values::previous_close(&self.working)` is read at nine call sites and passed down as a
  parameter (`evaluate_price`, `evaluate_supertrend`, `evaluate_atr`, `evaluate_dmi`, `keltner`). A single
  per-bar context carrying it would be tidier.
- `true_range` (falls back to `high - low`) and `true_range_checked(.., handle_na = true)` say the same
  thing; only `ta.atr` uses the first.

## How to measure TradingView again

The built-in browser is signed in to TradingView (free plan: no custom intervals).

1. Write a probe that `log.info`s one line per bar (`"A" + bar_index + " " + open + ...` for the data,
   `"C" + bar_index + " " + values` for results). Use `str.tostring(x, "#.########")` so `na` prints `NaN`.
2. Paste it into the Pine editor with a `ClipboardEvent('paste')` after a real click and `cmd+a`, click
   "Update on chart" twice, then open the editor's "..." menu, "Pine logs".
3. The logs list is virtualised: scroll its container in steps of about 250 px and collect the lines from
   the DOM into a `Map` keyed by `A<n>` / `C<n>` until none is missing. A fetch or image beacon to
   `localhost` is blocked by the page's content-security policy, so the data has to come out through the
   tool result (check it with a rolling checksum on both sides).
4. Save the bars and results as a fixture under `crates/pine/src/tests/data/`, load it with `include_str!`, run
   the script over the bars with `run_script`, and compare with the print precision (eight decimals).

## A missing source bar

What a `na` source value does differs by function. All of it is measured on TradingView, and every
logged value matches:

| Test | Fixture (`crates/pine/src/tests/data/`) | Data |
| --- | --- | --- |
| `a_missing_source_bar_gives_what_tradingview_gives` | `tradingview-missing-bars.log` | BINANCE:BTCUSDT 5m, 120 bars from 2026-11-02, `src = bar_index % 37 == 0 ? na : close`, 42 columns |
| `a_run_of_missing_bars_gives_what_tradingview_gives` | `tradingview-missing-bar-runs.log` | the same bars, four holes in a row, 18 columns |
| `windows_over_long_and_sparse_gaps_give_what_tradingview_gives` | `tradingview-missing-bar-windows.log` | BINANCE:BTCUSDT 1h, bars 0-99: twelve missing bars at the start and again mid-chart, and a source that exists on two bars in seven |
| `the_first_wma_and_anchored_vwap_values_match_tradingview` | `tradingview-wma-vwap-start.log` | BINANCE:BTCUSDT 1h, bars 0-59 |
| `a_missing_source_leaves_vwap_na_until_the_next_anchor_like_tradingview` | `tradingview-vwap-missing-source.log` | BINANCE:BTCUSDT 1h, bars 0-49 |
| `small_windows_over_ties_and_gaps_match_tradingview` (`ta/windows.rs`) | `tradingview-stress.log` | BINANCE:BTCUSDT 1D, small integers with ties, negatives and gaps, lengths 1-8, on every bar and on irregular bars |
| `windows_over_missing_values_follow_their_rules_over_long_histories` (`ta/windows.rs`) | `ta-window-rules.pine` | `highest`, `lowest`, their `bars` forms, `percentrank`, `rising`, `falling` against a Pine version of their rules; also run on TradingView over 2500 bars without a difference (2026-12-03) |

| Function | Over a missing value |
| --- | --- |
| `ta.ema`, `ta.rma`, `ta.macd`, the legs of `ta.kc`, `ta.tsi`, `ta.rsi` | `na` there, the average untouched; it starts as the mean of the first `length` values that exist |
| `ta.sma`, `ta.stdev`, `ta.variance`, `ta.median`, `ta.range`, `math.sum`, `ta.bb`, `ta.bbw`, `ta.mode` | the last `length` values that exist |
| `ta.wma` | `na` there and until `length` values exist; a later window holds the last value before the hole in its slot |
| `ta.hma` | `ta.wma` composed as the reference code writes it |
| `ta.highest`, `ta.lowest`, `ta.highestbars`, `ta.lowestbars` | from bar `length - 1`, the last `length` values that exist, or as many as there are; offsets count chart bars, so they can pass `length` |
| `ta.stoch` | the two extremes as above; a missing source or extreme, like `0 / 0`, keeps the previous value |
| `ta.cmo` | the reference code: a missing change adds 0 to the up sum (the last `length` bars) and is skipped by the down sum (the last `length` changes) |
| `ta.mfi` | the last `length` flows that exist |
| `ta.vwma` | `sma(source * volume) / sma(volume)`: only the first skips, so they cover different bars |
| `ta.correlation` | `(sma(x*y) - sma(x)*sma(y)) / (stdev(x)*stdev(y))`, each over its own last `length` values |
| `ta.percentrank` | the previous `length` bars; a missing one is not at or below, a missing current value gives 0 |
| `ta.rising`, `ta.falling` | a run of steps in one direction; a step into or out of a hole neither counts nor breaks it |
| `ta.cum` | `na` there, the total carries on |
| `ta.vwap` | `na` until the next anchor |
| `ta.dev`, `ta.cci`, `ta.cog` | strict: `na` until `length` bars without a hole |

`ta.alma`, `ta.linreg` and `ta.swma` are strict here too and are columns of the 120-bar fixture.
Pivots have their own rule ([below](#pivots)).

**The percentiles** keep the window as a sorted list and never sort it again. The new value goes in
before the first one greater than it, then the first one equal to the value that leaves goes out. No
comparison with `na` is true, so an `na` goes in at the end and later values go in around it. The
result is `na` when the place it reads holds one.

**`ta.rci`** writes nothing for a missing value and gives its last result again.

Functions that skip holes read a series that keeps only the values that exist (`ta::Sample`,
`State::keep`), so a window costs its length however far apart the values are.

Also checked against Pine reference code rather than TradingView: a run of four holes, a live bar
(`a_live_bar_that_loses_and_regains_its_source_leaves_no_trace`), prefix stability (a bar shows the
same value on a shorter chart), `request.security` over a source with holes, odd lengths (1, longer
than the chart) and a source that never has a value, and a real window on live BTC weekly bars
(`ta.ema`, `ta.rma`, `ta.stdev` equal their definitions over 264 bars with 8 holes).

**`ta.correlation` where a series does not move over its window** is 0 when the numerator is 0 as
well, which it is while the four windows cover the same bars, and `na` otherwise
(`tradingview-stress.log` and an in-TradingView count over 578 bars). One difference is left: on a
flat stretch of one large price series against another, TradingView's numerator can be a rounding
error instead of 0, giving `na` on some bars where the engine gives 0.

**`ta.vwap(source, anchor)` is `na` until the first `anchor == true`**, bands included. A call
without an anchor restarts each UTC day and has a value from the first bar.

## Calls made on some bars only

A call under an `if` sees two kinds of window, and which one depends on the function. Measured on
TradingView.

| Test | Fixture (`crates/pine/src/tests/data/`) | Calls |
| --- | --- | --- |
| `calls_made_on_some_bars_only_match_tradingview` | `tradingview-conditional-windows.log` | BINANCE:BTCUSDT 1h, 80 bars: every third bar, the same over a gappy source, and irregular bars; 17 functions |
| `calls_that_look_back_match_tradingview_on_some_bars_only` | `tradingview-conditional-lookbacks.log` | the same bars and patterns, and the gappy source on every bar; 22 columns |
| `calls_under_if_follow_their_rules_over_long_histories` | `ta-conditional-rules.pine` | each look-back built-in against a Pine version of its rule: irregular, sparse, data-dependent, late and every-bar calls, a plain source and one with ties and holes; also run inside TradingView with no difference |
| `crosses_over_missing_values_match_tradingview` | `tradingview-cross-gaps.log` | BINANCE:BTCUSDT 1h, 120 bars: crosses over gappy series, conditional `cci` and `change` of a bool |
| `conditional_calls_over_a_missing_bar_match_tradingview` | `tradingview-missing-bars-conditional.log` | BINANCE:BTCUSDT 5m, every third bar over a source with holes, 13 columns |
| `a_late_and_paused_conditional_call_matches_tradingview` | `tradingview-conditional-late-start.log` | BINANCE:BTCUSDT 1h: a first call on bar 61, a pause of sixty bars; the 41 probe columns |
| `long_changing_and_gappy_conditional_calls_match_tradingview` | `tradingview-conditional-untried.log` | BINANCE:BTCUSDT 1D: length 30, a changing length, six missing bars in twenty, and `vwap`, `wpr`, `bbw`, `max`, `min`, `sar`, `pivot_point_levels`, `atr`, `tr`, `tsi` |
| `pivot_ties_and_skipped_sar_calls_match_tradingview`, `pivots_over_missing_values_and_skipped_bars_match_tradingview`, `conditional_pivot_point_levels_match_tradingview` | the same file | pivot ties and holes, `sar` skipped on various bars, pivot point levels |
| `conditional_calls_on_a_stock_chart_match_tradingview` | `tradingview-conditional-stock.log` | BATS:AAPL 1h, session gaps included, 13 columns |
| `flat_window_edges_give_what_tradingview_gives` | `tradingview-flat-windows-edges.log` | the same bars, `cmo`, `cci`, `mfi`, `stoch`, percentile over flat stretches |

| Window | Functions |
| --- | --- |
| The call's own evaluations | `ta.sma`, `ta.ema`, `ta.rma`, `ta.rsi`, `ta.stdev`, `ta.variance`, `ta.median`, `ta.range`, `math.sum`, `ta.bb`, `ta.macd`, `ta.tsi`, `ta.cum`, `ta.cmo`, `ta.mfi`, `ta.mode`, `ta.vwma`, `ta.correlation`, `ta.rising`, `ta.falling`, both percentiles, `ta.barssince`, `ta.valuewhen`, `ta.cross`, `ta.crossover`, `ta.crossunder`, the values of `ta.highest`, `ta.lowest` and the legs of `ta.stoch`, the mean of `ta.dev` and `ta.cci`, the sum under `ta.cog` |
| Chart bars, a bar without a call holding the last call's value | `ta.wma` (and so `ta.hma`), `ta.alma`, `ta.swma`, `ta.change`, `ta.mom`, `ta.roc`, `ta.percentrank`, the previous bars of `ta.sar`, the deviation of `ta.dev` and `ta.cci`, the weighted sum of `ta.cog` |
| Counted in chart bars | the offsets of `ta.highestbars` and `ta.lowestbars`, the warm-up of those, `ta.highest`, `ta.lowest`, `ta.stoch` and `ta.wpr` (a value from bar `length - 1`, however few calls ran), and of `ta.percentrank` (from bar `length`) |

`ta::State::advance` places each evaluation on its chart bar.

**`ta.linreg` and `ta.rci`** keep `length + 1` slots that start at 0 and give a bar the slot
`bar_index % (length + 1)` (`State::ring_window`). A bar without a call leaves its slot as it was, so
the window shows 0 there, or the value of a bar `length + 1` (or a multiple) earlier. `ta.rci` has no
value before chart bar `length`. A `ta.linreg` whose length is a series reads chart bars instead, a
bar without a call holding the last call's value. The engine takes a length for a series from the
first time it changes.

**The history of an expression** (`(x + 1)[1]`) under an `if`: a bar that does not reach the
expression holds its last value (`the_history_of_an_expression_under_an_if_matches_tradingview`).

**Also compared inside TradingView, not kept as fixtures** (2026-12-03): a call in a ternary, a
`switch` arm, a user function called from a branch, the right side of `and` and a `while` inside the
branch each give what a plain `if` gives (8 functions); a function with its calls under `if` gives
the same inside a same-timeframe `request.security` (11 functions); and on a live 1-minute bar whose
condition flipped 127 times in 191 ticks, `ta.sma`, `ta.change` and `ta.highest` under the `if` only
kept what the closing tick did.

### Pivots

`ta.pivothigh` and `ta.pivotlow` look at the last `left + right + 1` values that **exist**. A missing
source value and a bar without a call are both no value. The pivot is the value on the chart bar
`right` bars back, if it has one, none of the values before it is beyond it, and every value after it
is strictly short of it. Without holes that is the usual window with ties counting on the left only;
with holes after the bar the window reaches further back than `left`, and a tie there counts like any
other before it. The warm-up counts chart bars: from bar `left + right` on, a pivot needs no `left`
values before it (a first call late in the chart can already be one).

**`ta.sar` under an `if`** reads `close[1]`, `high[1..2]` and `low[1..2]` from chart bars holding the
last call's values, and starts on bar 1 only: a call not made on bars 0 and 1 is `na` for good.

**`ta.pivot_point_levels` under an `if`** takes a period's open, high and low from the bars the call
ran on, and its close from the chart's bar before the anchor. An anchor on the very first call has no
period to close: the levels use that bar's own open, high and low with the previous chart close. On
the chart's first bar there is no previous close, so only Woodie, which needs none, has levels (all six
types measured).

**Crosses and holes, with or without an `if`:** `ta.cross`, `ta.crossover` and `ta.crossunder`
compare with the last evaluation where **both** series had a value, so a cross over a hole is still
seen. `ta.cross` also passes over ties: it is true when the source is on the other side than the last
time the two differed. Leaving a tie is a `ta.crossover` or `ta.crossunder` but not by itself a
`ta.cross`.

### Differences that are left

- **`ta.linreg` under an `if` with a series length that has not changed yet.** TradingView goes by the
  type of the argument (`int(4 + bar_index * 0)` reads chart bars, `4` the slots), the engine by
  whether the length has changed. Without an `if` both agree.
- **`ta.hma` in a loop, on its first bars.** With a run that ended on a missing value among them,
  TradingView has its first value one bar later than the engine (3 of 48 runs).
- **`ta.percentile_nearest_rank` with a length that changes between calls, under an `if`.** Without
  an `if` it matches; under one no window rule found fits all bars. The percentiles with a changing
  length were measured for the nearest rank only.

## Calls a loop makes several times on one bar

Tests in `crates/pine/src/tests/ta/loops.rs`, probed 2026-12-25 on BINANCE:BTCUSDT, 1D and 1m. The logs
hold every run: `tradingview-loops.log` (`L` runs one to three times on every bar, `G` also over a source
with holes and on no run at all on every fourth bar, as do the other two), `tradingview-loops-gaps.log`
(38 other columns) and `tradingview-loops-lengths.log` (lengths and factors that change from run to
run).

A bar has one entry in the call's history. Each run starts from what the bars before left, and the
last run is what the bar keeps. `State::begin` takes the run before back. The functions that differ
are listed in `rerun` (`builtins/ta/mod.rs`):

| Functions | A further run on the same bar |
| --- | --- |
| `ta.valuewhen`, `ta.rising`, `ta.falling`, both percentiles | follows the run before, as if it had a bar of its own |
| `fixnan`, `ta.median`, `ta.mode`, `ta.range` | with a value: replaces the newest value the function holds, also when that came on an earlier bar because this bar's runs before had none. Without one: does nothing |
| `ta.max`, `ta.min` | goes back to the figure before the newest one, with or without a value |
| `ta.highest`, `ta.lowest`, their `bars` forms, `ta.wma`, `ta.hma`, `ta.stoch`, `ta.rci`, `ta.pivothigh`, `ta.pivotlow` | without a value: leaves the bar what the run before gave it |
| `ta.supertrend` | gives what the first run of the bar gave, as the factor is fixed |
| all others | takes the place of the run before, also without a value |

A history read in a function the loop calls (`v[1]`) means the bar before for every run, not the run
before.

## Windows where the price does not move

Test `flat_windows_give_what_tradingview_gives`, log `crates/pine/src/tests/data/tradingview-flat-windows.log`
(BINANCE:BTCUSDT 5m, the first 130 bars from 2026-11-02 00:00, checksum-verified): a source that stands
still on bars 40 to 79 and 100 to 105 (`flat`, 1000) and is the close elsewhere. 20 columns match on all
130 bars:

- `ta.cmo` is `na` when nothing moved in the window; `ta.cci` repeats its previous value (lengths 5 and
  20, so windows that are flat and windows that only hold the jump are both covered), and gives 0 where
  there is no previous value, as on a flat first window or at length 1 (all of whose windows are flat).
- `ta.mfi` is 100 whenever the down flow is 0, and its first value is on bar `length - 1`.
- `ta.stoch` on a window with no range: the previous raw %K when the source sits on its value, `na`
  otherwise (`flat, flat, flat` and `close, flat, flat`), and the normal formula with a range.
- `ta.percentile_linear_interpolation` and `array.percentile_linear_interpolation`: p = 1, 25, 50, 99,
  100, a flat window and the array form; `ta.percentile_nearest_rank` as a control.

**Not measured: `ta.wvad` on a bar without a range** (0 / 0, `na` here). The data has no bar with
`high == low`; the column is in the fixture, so it covers every normal bar. A thin market would show
it.

**`ta.cci`'s flat test** is "all values in the window are equal" (`==`). Measured on near-flat
sources where the mean of equal values is not the value (0.1 with length 3, 1/3 with 7, 78454.97 with
20, 0.7 with 5; `tradingview-flat-windows-edges.log`): TradingView repeats the previous value on all of
them, as the engine does.

**`ta.stoch` on a window with no range tests exactly** (`source == highest`): a source 5e-11, 1e-10
or 2e-10 above, or 5e-11 below, the flat window is `na` on TradingView, so not within Pine's 1e-10.
