//! Release-mode benchmarks for the Pine engine. Every test here is `#[ignore]`: run them with
//! `tools/pine-bench.sh` (which builds two commits and interleaves their runs) or directly:
//!
//! ```text
//! cargo test --release --lib pine::bench_tests -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Each workload prints one machine-readable line:
//! `BENCH <name> median_ns=… min_ns=… max_ns=… checksum=… allocs=… bytes=… peak=…`.
//! The checksum hashes what the script computed (plots, trades), so two builds that print different
//! checksums for a workload did not run the same program and their timings are not comparable.
//! Allocation columns are zero unless the `alloc-count` feature is on.
//!
//! `PINE_BENCH_REPS` (default 15) sets the timed repetitions per workload, `PINE_BENCH_ONLY` is a
//! comma-separated list of workload names to run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

use crate::alloc_count;
use crate::pine::compiler::program::{BarEvent, BarPhase, SymbolInfo, VisualOutput};
use crate::pine::compiler::{self, NoLibraries};
use crate::pine::runtime::execution::ExecutionController;
use crate::pine::runtime::session::Session;
use crate::pine::runtime::support::{SecurityDataProvider, SecurityKey};
use crate::pine::syntax::token::Limits;
use degenview_market_core::Kline;

const START_MS: i64 = 1_700_000_000_000;
pub(crate) const MINUTE_MS: i64 = 60_000;

/// A fixed-seed random walk, so every build runs the same data.
pub(crate) fn bars(count: usize, spacing_ms: i64) -> Vec<Kline> {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut close = 100.0;
    (0..count)
        .map(|index| {
            let open = close;
            close = (open * (1.0 + (next() - 0.5) * 0.04)).max(1.0);
            Kline {
                open_time: START_MS + index as i64 * spacing_ms,
                close_time: START_MS + (index as i64 + 1) * spacing_ms,
                open,
                high: open.max(close) * (1.0 + next() * 0.01),
                low: open.min(close) * (1.0 - next() * 0.01),
                close,
                volume: 100.0 + next() * 900.0,
            }
        })
        .collect()
}

/// Serves the requested symbol as a walk at the requested interval.
struct WalkData {
    start_ms: i64,
    end_ms: i64,
}

impl SecurityDataProvider for WalkData {
    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        let interval_ms = (key.interval * 1000.0) as i64;
        if interval_ms <= 0 {
            return None;
        }
        let count = ((self.end_ms - self.start_ms) / interval_ms + 2) as usize;
        let mut walk = bars(count, interval_ms);
        for bar in &mut walk {
            bar.open_time -= START_MS - self.start_ms;
            bar.close_time -= START_MS - self.start_ms;
        }
        Some(walk)
    }
}

pub(crate) fn limits() -> Limits {
    Limits {
        deadline_seconds: 600.0,
        ..Limits::default()
    }
}

pub(crate) fn symbol() -> SymbolInfo {
    SymbolInfo {
        ticker: "BTCUSDT".to_owned(),
        ticker_id: "BINANCE:BTCUSDT".to_owned(),
        currency: "USD".to_owned(),
        kind: "crypto".to_owned(),
        ..SymbolInfo::default()
    }
}

fn mix(hash: &mut u64, bits: u64) {
    *hash ^= bits;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
}

pub(crate) fn checksum(output: &VisualOutput) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for plot in &output.plots {
        for value in &plot.values {
            mix(&mut hash, value.map_or(u64::MAX, f64::to_bits));
        }
    }
    if let Some(report) = &output.strategy {
        mix(&mut hash, report.trades.len() as u64);
        mix(&mut hash, report.open_trades.len() as u64);
    }
    mix(&mut hash, output.bar_count as u64);
    hash
}

fn compile(source: &str) -> crate::pine::compiler::program::CompiledProgram {
    let program = compiler::compile(source, limits(), &NoLibraries);
    assert!(program.is_valid(), "{:?}", program.diagnostics);
    program
}

/// Runs `source` over `bars` on a session that `configure` may adjust first (a test attaches a
/// debugger there), and returns the session so its output can be read.
pub(crate) fn run_script(
    source: &str,
    bars: &[Kline],
    security: bool,
    configure: impl FnOnce(&mut Session),
) -> Session {
    let provider = security.then(|| {
        Box::new(WalkData {
            start_ms: bars[0].open_time,
            end_ms: bars[bars.len() - 1].close_time,
        }) as Box<dyn SecurityDataProvider>
    });
    let mut session = Session::new(
        compile(source),
        HashMap::new(),
        limits(),
        Some(0.01),
        symbol(),
        provider,
        None,
    );
    configure(&mut session);
    session.evaluate(bars).expect("script runs");
    session
}

fn evaluate(source: &str, bars: &[Kline], security: bool) -> u64 {
    checksum(&run_script(source, bars, security, |_| {}).output())
}

/// A big array made and dropped on every bar: memory that nothing can reach any more.
const DROPPED_ARRAYS: &str = "//@version=6
indicator(\"Dropped arrays\")
a = array.new_float(500, close)
plot(array.get(a, 0))
";

/// Many small objects, maps and nested arrays made and dropped on every bar, the previous bar's
/// read through `[1]`.
const DROPPED_OBJECTS: &str = "//@version=6
indicator(\"Dropped objects\")
type Level
    float price
    array<float> samples
level = Level.new(close, array.from(open, high, low))
seen = map.new<string, Level>()
map.put(seen, \"now\", level)
before = seen[1]
plot(na(before) ? close : map.get(before, \"now\").price + array.sum(level.samples))
";

/// A request that returns a collection, made anew for every candle of the requested series.
const SECURITY_ARRAY: &str = "//@version=6
indicator(\"Security array\")
a = request.security(syminfo.tickerid, \"60\", array.new_float(500, close))
plot(na(a) ? na : array.get(a, 0))
";

/// One array named on every bar by series that are read any number of bars back, beside one made
/// and dropped on every bar: what a sweep walks grows with the history.
fn aliased_history() -> String {
    let mut source =
        "//@version=6\nindicator(\"Aliased history\")\nvar held = array.from(1.0)\n".to_owned();
    for i in 0..16 {
        source += &format!("alias{i} = held\nfirst{i} = alias{i}[bar_index]\n");
    }
    source + "made = array.new_float(100, close)\nplot(array.get(made, 0))\n"
}

pub(crate) const SIMPLE: &str = "//@version=6
indicator(\"Simple\")
fast = ta.ema(close, 9)
slow = ta.ema(close, 21)
signal = fast > slow
plot(fast)
plot(slow)
plot(signal ? 1 : 0)
";

/// A long straight-line script: statements dominate, so the per-statement cost shows.
pub(crate) fn straight_line(statements: usize) -> String {
    let mut source = String::from("//@version=6\nindicator(\"Straight\")\nv0 = close\n");
    for index in 1..statements {
        source.push_str(&format!(
            "v{index} = v{} * 1.0001 + {}.5\n",
            index - 1,
            index % 7
        ));
    }
    source.push_str(&format!("plot(v{})\n", statements - 1));
    source
}

/// One block with many distinct locals, none hiding anything: what declaring in a block costs per
/// declaration as the block grows.
pub(crate) fn wide_block(locals: usize) -> String {
    let mut source =
        String::from("//@version=6\nindicator(\"Wide block\")\ntotal = 0.0\nif bar_index >= 0\n");
    for index in 0..locals {
        source.push_str(&format!("    w{index} = close + {index}\n"));
    }
    source.push_str(&format!("    total := w0 + w{}\nplot(total)\n", locals - 1));
    source
}

pub(crate) const MANY_TA: &str = "//@version=6
indicator(\"Many ta\")
a = ta.sma(close, 20)
b = ta.ema(close, 12)
c = ta.rsi(close, 14)
d = ta.stdev(close, 20)
e = ta.highest(high, 10)
f = ta.lowest(low, 10)
g = ta.change(close, 3)
h = ta.rma(close, 14)
i = ta.wma(close, 10)
j = ta.crossover(a, b)
k = ta.sma(a - b, 5)
l = ta.ema(c, 9)
plot(a + b + c + d + e + f + g + h + i + k + l + (j ? 1 : 0))
";

pub(crate) const LONG_HISTORY: &str = "//@version=6
indicator(\"History\")
s = close - close[1]
t = ta.sma(s, 50)
u = nz(t[100]) + nz(close[500])
plot(u)
";

/// Twelve `math.*` calls per bar: the end of the dispatch chain `many_ta` never reaches.
pub(crate) const MANY_MATH: &str = "//@version=6
indicator(\"Many math\")
a = math.max(close, open)
b = math.min(high, low)
c = math.abs(close - open)
d = math.sqrt(high)
e = math.log(close)
f = math.exp(c / 100)
g = math.floor(close)
h = math.ceil(open)
i = math.round(high)
j = math.pow(close, 2) / close
k = math.sign(close - open)
l = math.avg(a, b, c)
plot(a + b + c + d + e + f + g + h + i + j + k + l)
";

/// Quotients with a zero divisor on most bars, the way an RSI-style ratio or a guarded division
/// meets one: what the arithmetic costs when a result is an infinity or has no value.
pub(crate) const DIVISION_BY_ZERO_QUOTIENTS: &str = "//@version=6
indicator(\"Division by zero quotients\")
zero = close - close
up = bar_index % 3 == 0 ? 0.0 : math.max(close - open, 0)
down = bar_index % 2 == 0 ? 0.0 : math.max(open - close, 0)
ratio = 100 - 100 / (1 + up / down)
reciprocal = 1 / (close / zero)
empty = zero / zero
bounded = math.max(close / zero, 5)
plot(ratio + nz(reciprocal) + nz(empty) + nz(bounded, 1))
";

/// Many blocks per bar, some declaring a name of their own (one that hides an outer variable, one
/// that does not exist outside) and most not: what a block costs to enter and leave.
pub(crate) const BLOCKS: &str = "//@version=6
indicator(\"Blocks\")
float total = 0.0
float level = close
for i = 0 to 15
    float step = i * 0.5
    if step > 4.0
        total += step
    else
        total -= 0.25
    for j = 0 to 2
        total += j * 0.1
    if close > open
        float level = high - low
        total += level
    else
        total += 0.5
    switch i % 3
        0 => total += 1.0
        1 =>
            float k = step * 2
            total += k
        => total += 2.0
plot(total + level)
";

/// Hot `for` loops: counters that hide a global (`i`, `k`, `v`), ones that hide nothing (`j`) and a
/// `for ... in`: what entering and leaving a loop costs per counter.
pub(crate) const COUNTERS: &str = "//@version=6
indicator(\"Counters\")
i = 3
k = 1
v = 0.5
var values = array.new_float(0)
if array.size(values) < 40
    array.push(values, close)
float total = 0.0
for i = 0 to 40
    for j = 0 to 3
        total += j * 0.1
for [k, v] in values
    total += k * v
for n = 0 to 40
    total += n
plot(total + i + k + v)
";

/// Six `str.*` calls per bar.
pub(crate) const MANY_STR: &str = "//@version=6
indicator(\"Many str\")
quote = str.tostring(close)
n = str.length(quote)
up = str.upper(quote)
has = str.contains(up, \"1\") ? 1 : 0
swapped = str.replace_all(quote, \".\", \",\")
tail = str.substring(quote, 0, 1)
plot(n + has + str.length(swapped) + str.length(tail))
";

/// Plots, a fill, shapes and (every 50th bar) drawings: the visual and drawing families sit at the
/// far end of the dispatch chain.
pub(crate) const PLOTS_AND_DRAWINGS: &str = "//@version=6
indicator(\"Plots and drawings\", overlay = true)
plot(close, \"close\")
plot(open, \"open\")
plot(high, \"high\")
plot(low, \"low\")
hline(0)
plotshape(close > open, \"up\", shape.triangleup)
bgcolor(close > open ? color.new(color.green, 90) : na)
if bar_index % 50 == 0
    line.new(bar_index, close, bar_index + 5, close)
    label.new(bar_index, high, str.tostring(close))
";

pub(crate) const CONTAINERS: &str = "//@version=6
indicator(\"Containers\")
var arr = array.new_float(0)
var counts = map.new<string, float>()
var grid = matrix.new<float>(3, 3, 0.0)
array.push(arr, close)
if array.size(arr) > 50
    array.shift(arr)
total = 0.0
for i = 0 to array.size(arr) - 1
    total += array.get(arr, i)
map.put(counts, \"last\", close)
matrix.set(grid, 1, 1, close)
plot(total / array.size(arr) + map.get(counts, \"last\") + matrix.get(grid, 1, 1))
";

/// The accumulate-into-a-bucket idiom: three map calls per iteration, fifty buckets per bar.
pub(crate) const MAP_COUNTING: &str = "//@version=6
indicator(\"Map counting\")
var m = map.new<int, float>()
per = close / 50.0
for b = 0 to 49
    map.put(m, b, (map.contains(m, b) ? map.get(m, b) : 0.0) + per)
plot(map.get(m, 7))
";

/// `MAP_COUNTING` with string keys, which also pays for cloning the key.
pub(crate) const MAP_COUNTING_STRINGS: &str = "//@version=6
indicator(\"Map counting, string keys\")
var m = map.new<string, float>()
per = close / 50.0
for b = 0 to 49
    key = \"bucket\" + str.tostring(b)
    map.put(m, key, (map.contains(m, key) ? map.get(m, key) : 0.0) + per)
plot(map.get(m, \"bucket7\"))
";

pub(crate) const NESTED_FUNCTIONS: &str = "//@version=6
indicator(\"Functions\")
leaf(x) =>
    y = x * 2
    y + 1
mid(x) =>
    a = leaf(x)
    b = leaf(a)
    a + b
top(x) =>
    mid(x) + mid(x + 1)
v = top(close)
plot(v)
";

// Each `USER_METHODS*` script computes what its `USER_FUNCTIONS*` twin does, so the pairs measure
// the cost of the method call syntax: their checksums must be equal.
pub(crate) const USER_FUNCTIONS: &str = "//@version=6
indicator(\"Functions\")
scale(float x, float k) => x * k
change(float v) => v - v[1]
smooth(float x) => ta.sma(x, 5)
a = scale(close, 2.0)
b = change(close)
c = scale(change(open), 0.5)
d = smooth(close)
plot(a + b + c + d)
";

pub(crate) const USER_METHODS: &str = "//@version=6
indicator(\"Methods\")
method scale(float x, float k) => x * k
method change(float v) => v - v[1]
method smooth(float x) => ta.sma(x, 5)
a = close.scale(2.0)
b = close.change()
c = open.change().scale(0.5)
d = close.smooth()
plot(a + b + c + d)
";

pub(crate) const USER_FUNCTIONS_ARRAY: &str = "//@version=6
indicator(\"Functions on arrays\")
spread(array<float> v) => v.max() - v.min()
keep(array<float> v, float x, int n) =>
    v.push(x)
    if v.size() > n
        v.shift()
    v
var array<float> window = array.new_float()
plot(spread(keep(window, close, 20)))
";

pub(crate) const USER_METHODS_ARRAY: &str = "//@version=6
indicator(\"Methods on arrays\")
method spread(array<float> v) => v.max() - v.min()
method keep(array<float> v, float x, int n) =>
    v.push(x)
    if v.size() > n
        v.shift()
    v
var array<float> window = array.new_float()
plot(window.keep(close, 20).spread())
";

pub(crate) const USER_FUNCTIONS_UDT: &str = "//@version=6
indicator(\"Functions on objects\")
type Acc
    float total = 0.0
    int count = 0
add(Acc this, float x) =>
    this.total += x
    this.count += 1
    this
mean(Acc this) => this.total / this.count
var Acc acc = Acc.new()
plot(mean(add(acc, close)))
";

pub(crate) const USER_METHODS_UDT: &str = "//@version=6
indicator(\"Methods on objects\")
type Acc
    float total = 0.0
    int count = 0
method add(Acc this, float x) =>
    this.total += x
    this.count += 1
    this
method mean(Acc this) => this.total / this.count
var Acc acc = Acc.new()
plot(acc.add(close).mean())
";

pub(crate) const SECURITY: &str = "//@version=6
indicator(\"Security\")
htf = request.security(syminfo.tickerid, \"5\", ta.sma(close, 10))
plot(htf)
";

/// `SECURITY` reading the higher-timeframe bar before it closes, the way TradingView's
/// `lookahead_on` does.
pub(crate) const SECURITY_READ_AHEAD: &str = "//@version=6
indicator(\"Security lookahead\")
htf = request.security(syminfo.tickerid, \"5\", ta.sma(close, 10), lookahead = barmerge.lookahead_on)
plot(htf)
";

pub(crate) const STRATEGY: &str = "//@version=6
strategy(\"Cross\", overlay = true)
fast = ta.sma(close, 10)
slow = ta.sma(close, 30)
if ta.crossover(fast, slow)
    strategy.entry(\"L\", strategy.long)
if ta.crossunder(fast, slow)
    strategy.close(\"L\")
plot(fast)
";

/// An entry and an exit placed on the same bar with no position guard, as many scripts do.
pub(crate) const STRATEGY_ENTRY_EXIT: &str = "//@version=6
strategy(\"EntryExit\", overlay = true)
fast = ta.sma(close, 10)
slow = ta.sma(close, 30)
if ta.crossover(fast, slow) or ta.crossunder(fast, slow)
    strategy.entry(\"L\", strategy.long)
strategy.exit(\"X\", \"L\", stop = close * 0.98, limit = close * 1.03)
plot(fast)
";

/// `STRATEGY` re-run on every realtime tick, so each tick rolls back and replays the broker.
pub(crate) const STRATEGY_TICKS: &str = "//@version=6
strategy(\"Ticks\", overlay = true, calc_on_every_tick = true)
fast = ta.sma(close, 10)
slow = ta.sma(close, 30)
if ta.crossover(fast, slow)
    strategy.entry(\"L\", strategy.long)
if ta.crossunder(fast, slow)
    strategy.close(\"L\")
plot(fast)
";

/// A `varip` local in a function called from three sites.
pub(crate) const VARIP_SITES: &str = "//@version=6
indicator(\"VaripSites\")
count() =>
    varip int n = 0
    n += 1
    n
a = count()
b = count()
c = count()
plot(a)
plot(b)
plot(c)
";

/// Objects named by `varip` beside ones a `varip` array holds: each tick works out
/// which of them roll back, beside a `var` array that grows a zone per bar. The plot hides the
/// count, which climbs from one timed run to the next.
pub(crate) const VARIP_OBJECTS: &str = "//@version=6
indicator(\"VaripObjects\")
type Zone
    float top
    int hits = 0
var zones = array.new<Zone>()
varip seen = array.new<Zone>()
varip named = Zone.new(0)
zones.push(Zone.new(close))
if seen.size() == 0
    seen.push(Zone.new(close))
named.hits += 1
touched = seen.get(0)
touched.hits += 1
plot(zones.size())
plot(touched.hits > 0 ? 1 : 0)
";

/// `VARIP_OBJECTS` with an object `varip` names that holds an array: the tick capture also looks
/// for slices over it, and finds none.
pub(crate) const VARIP_FIELD_ARRAY: &str = "//@version=6
indicator(\"VaripFieldArray\")
type Zone
    float top
    int hits = 0
type Book
    array<float> levels
var zones = array.new<Zone>()
varip book = Book.new(array.new_float(1, 0))
zones.push(Zone.new(close))
book.levels.set(0, close)
plot(zones.size())
";

/// `VARIP_FIELD_ARRAY` with a slice over that array, which has to be found among what the
/// variables reach.
pub(crate) const VARIP_FIELD_SLICE: &str = "//@version=6
indicator(\"VaripFieldSlice\")
type Zone
    float top
    int hits = 0
type Book
    array<float> levels
var zones = array.new<Zone>()
varip book = Book.new(array.new_float(1, 0))
var view = book.levels.slice(0, 1)
zones.push(Zone.new(close))
view.set(0, close)
plot(zones.size())
";

/// History reads of built-in variables, which are not plain series.
pub(crate) const BUILTIN_HISTORY: &str = "//@version=6
indicator(\"BuiltinHistory\")
a = hlcc4[1]
b = ta.tr[1]
c = barstate.isfirst[1] ? 1.0 : 0.0
d = dayofweek[1]
e = na(timeframe.period[10]) ? 0.0 : 1.0
f = hlcc4 - hlcc4[2]
plot(a)
plot(b)
plot(c)
plot(d)
plot(e)
plot(f)
";

/// Moving averages and oscillators the other workloads leave out: `ta.macd` with its own lengths,
/// `ta.hma`, `ta.mfi`, `ta.obv` and `ta.vwap(...)`. A change to one of them shows up here.
pub(crate) const SLOW_INDICATORS: &str = "//@version=6
indicator(\"SlowIndicators\")
[line, signal, hist] = ta.macd(close, 5, 35, 5)
plot(line)
plot(signal)
plot(hist)
plot(ta.hma(close, 21))
plot(ta.mfi(hlc3, 14))
plot(ta.obv)
plot(ta.vwap(hlc3))
plot(ta.cum(ta.change(close)))
";

/// `ta.supertrend` as the tuple TradingView returns.
pub(crate) const SUPERTREND: &str = "//@version=6
indicator(\"Supertrend\", overlay = true)
[line, direction] = ta.supertrend(3, 10)
plot(line)
plot(direction)
";

/// The `ta.vwap` variable, read every bar and once more through its history, and the same two reads
/// of `ta.vwap(hlc3)`: the variable costs about what the function does.
pub(crate) const VWAP_VARIABLE: &str = "//@version=6
indicator(\"VwapVariable\", overlay = true)
plot(ta.vwap)
plot(ta.vwap[1])
";

pub(crate) const VWAP_FUNCTION: &str = "//@version=6
indicator(\"VwapFunction\", overlay = true)
v = ta.vwap(hlc3)
plot(v)
plot(v[1])
";

/// `request.security` with `lookahead_on`, with and without the `[1]` idiom.
pub(crate) const SECURITY_LOOKAHEAD: &str = "//@version=6
indicator(\"SecurityLookahead\")
ahead = request.security(syminfo.tickerid, \"5\", close, lookahead = barmerge.lookahead_on)
safe = request.security(syminfo.tickerid, \"5\", close[1], lookahead = barmerge.lookahead_on)
gapped = request.security(syminfo.tickerid, \"5\", close, barmerge.gaps_on, barmerge.lookahead_on)
plot(ahead)
plot(safe)
plot(gapped)
";

/// `SECURITY_READ_AHEAD` whose expression makes an array every time it runs, which the request's
/// state keeps: what a throw-away evaluation must not copy.
pub(crate) const SECURITY_READ_AHEAD_ARRAYS: &str = "//@version=6
indicator(\"Security lookahead arrays\")
spread() => array.avg(array.from(open, high, low, close))
htf = request.security(syminfo.tickerid, \"5\", spread(), lookahead = barmerge.lookahead_on)
plot(htf)
";

/// Divisions by zero, which TradingView keeps as infinity inside a formula.
pub(crate) const DIVISION_BY_ZERO: &str = "//@version=6
indicator(\"DivisionByZero\")
zero = close - close
ratio = close / zero
plot(100 - 100 / (1 + ratio))
plot(math.max(ratio, 5))
plot(na(ratio) ? 1 : 0)
plot(close == close + 1e-10 ? 1 : 0)
";

/// A script that stops itself part-way through the history.
pub(crate) const HALTING: &str = "//@version=6
indicator(\"Halting\")
if bar_index == 1500
    runtime.error(\"stop\")
plot(close)
";

/// Many globals of which only one is ever read back with `[]`.
pub(crate) fn index_only_vars(count: usize) -> String {
    let mut source = String::from("//@version=6\nindicator(\"IndexOnly\")\n");
    for index in 0..count {
        source.push_str(&format!("v{index} = close * 1.00{index} + {index}\n"));
    }
    source.push_str("plot(v1[1] + v2)\n");
    source
}

/// Several indicators executing at once, as a chart with scripts and an alert subscription does.
fn simultaneous(data: &[Kline]) -> u64 {
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| evaluate(SIMPLE, data, false)))
            .collect();
        workers.into_iter().fold(0u64, |sum, worker| {
            sum.wrapping_add(worker.join().expect("worker"))
        })
    })
}

/// A rebuild over history, then live ticks and closes through the controller's incremental path.
fn realtime(history: usize, steps: usize) -> u64 {
    realtime_script(SIMPLE, history, steps)
}

/// `realtime` for any script (a strategy's ticks roll the broker back and replay it).
fn realtime_script(script: &str, history: usize, steps: usize) -> u64 {
    let mut candles = bars(history + steps + 1, MINUTE_MS);
    let future = candles.split_off(history);
    let mut controller = ExecutionController::new(
        script,
        HashMap::new(),
        symbol(),
        None,
        limits(),
        &NoLibraries,
        None,
        None,
    )
    .expect("valid script");
    let mut last = controller.update(&candles, None, candles[history - 1].close_time);
    for (step, next) in future.iter().enumerate().take(steps) {
        let open = START_MS + (history + step) as i64 * MINUTE_MS;
        let mut bar = next.clone();
        let mut snapshot = candles.clone();
        snapshot.push(bar.clone());
        controller.update(&snapshot, None, open + 10_000);
        bar.close *= 1.001;
        *snapshot.last_mut().expect("live bar") = bar.clone();
        controller.update(&snapshot, None, open + 20_000);
        last = controller.update(&snapshot, None, open + MINUTE_MS);
        candles.push(bar);
    }
    checksum(&last.output)
}

/// Ticks of one live bar after a long history, the session already loaded: what a tick costs must
/// not depend on how much history there is. The two lengths of each pair should take the same time.
fn ticks_after(script: &'static str, history: usize, ticks: usize) -> Box<dyn Fn() -> u64> {
    let mut candles = bars(history + 1, MINUTE_MS);
    let live = candles.pop().expect("live bar");
    let session = RefCell::new(run_script(script, &candles, false, |_| {}));
    Box::new(move || {
        let mut session = session.borrow_mut();
        for tick in 0..ticks {
            let mut candle = live.clone();
            candle.close *= 1.0 + (tick % 7) as f64 * 0.001;
            session
                .execute(
                    BarEvent {
                        candle,
                        phase: BarPhase::RealtimeTick { is_new: tick == 0 },
                    },
                    true,
                    None,
                )
                .expect("tick");
        }
        // The newest values only: building the whole output grows with the history by design.
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for plot in session.working.plots.values() {
            mix(&mut hash, plot.values.len() as u64);
            mix(
                &mut hash,
                plot.values
                    .last()
                    .copied()
                    .flatten()
                    .map_or(u64::MAX, f64::to_bits),
            );
        }
        hash
    })
}

/// A script that fails part-way through the history while the controller keeps being fed closed
/// bars: what a chart does after a runtime error.
fn halted(history: usize, steps: usize) -> u64 {
    let candles = bars(history + steps, MINUTE_MS);
    let mut controller = ExecutionController::new(
        HALTING,
        HashMap::new(),
        symbol(),
        None,
        limits(),
        &NoLibraries,
        None,
        None,
    )
    .expect("valid script");
    let mut last = controller.update(&candles[..history], None, candles[history - 1].close_time);
    for count in history + 1..=history + steps {
        last = controller.update(&candles[..count], None, candles[count - 1].close_time);
    }
    checksum(&last.output) ^ u64::from(last.error.is_some())
}

// MARK: Debug mode
//
// These exist only where the debugger does, so a baseline build without it has none of them and
// `tools/pine-bench.sh` leaves them out of the comparison. Compare each with its plain twin in the
// same run: `debug_attached_*` against `simple_indicator` and `straight_line_800`, the stepping ones
// against `plain_*`.

use crate::pine::debug::{
    BreakpointSpec, DebugControl, DebugOptions, DebugRuntime, Debugger, Resume, SourceMap, Stop,
    StopView, parse_expression,
};

/// A debugger that is never asked anything: nothing stops.
struct Idle;

impl Debugger for Idle {
    fn stopped(&mut self, _: &Stop, _: &mut StopView<'_>) -> Resume {
        Resume::Continue
    }
}

/// Steps into every statement and looks at everything a person would at each stop.
struct Walker;

impl Debugger for Walker {
    fn stopped(&mut self, _: &Stop, view: &mut StopView<'_>) -> Resume {
        let frame = view.stack().first().map_or(0, |frame| frame.index);
        for group in view.variables(frame) {
            std::hint::black_box(&group);
        }
        if let Ok(expression) = parse_expression("close - open") {
            std::hint::black_box(view.watch(frame, &expression));
        }
        Resume::Into
    }
}

fn debugged(
    source: &str,
    bars: &[Kline],
    breakpoints: Vec<BreakpointSpec>,
    debugger: Box<dyn Debugger>,
    stop_on_entry: bool,
) -> u64 {
    let program = compile(source);
    let map = std::sync::Arc::new(SourceMap::build(&program.statements));
    let runtime = DebugRuntime::new(
        map,
        debugger,
        DebugControl::default(),
        DebugOptions {
            stop_on_entry,
            breakpoints,
        },
    );
    checksum(
        &run_script(source, bars, false, |session| {
            session.attach_debugger(runtime)
        })
        .output(),
    )
}

// MARK: Profile mode
//
// These exist only where the profiler does. Compare each with its plain twin in the same run:
// `profiled_*` against `simple_indicator`, `straight_line_800`, `nested_functions` and `loops`.

use crate::pine::profile::{MonotonicClock, ProfileRuntime, RegionTable};

/// Nested loops over an array: many statements per bar, most of them tiny.
pub(crate) const LOOPS: &str = "//@version=6
indicator(\"Loops\")
var values = array.new_float(0)
if array.size(values) < 200
    array.push(values, close)
total = 0.0
for i = 0 to array.size(values) - 1
    v = array.get(values, i)
    for j = 0 to 3
        total += v * j
plot(total)
";

fn profiled(source: &str, bars: &[Kline]) -> u64 {
    checksum(
        &run_script(source, bars, false, |session| {
            let table = std::sync::Arc::new(RegionTable::build(&session.program));
            session.attach_profiler(ProfileRuntime::with_clock(
                table,
                Box::new(MonotonicClock::new()),
            ));
        })
        .output(),
    )
}

struct Workload {
    name: &'static str,
    run: Box<dyn Fn() -> u64>,
}

fn workloads() -> Vec<Workload> {
    let minute = bars(5_000, MINUTE_MS);
    let long = bars(20_000, MINUTE_MS);
    let straight = straight_line(800);
    let mut list = Vec::new();
    let mut add = |name: &'static str, run: Box<dyn Fn() -> u64>| list.push(Workload { name, run });
    {
        let data = minute.clone();
        add(
            "simple_indicator",
            Box::new(move || evaluate(SIMPLE, &data, false)),
        );
    }
    {
        let data = bars(800, MINUTE_MS);
        add(
            "straight_line_800",
            Box::new(move || evaluate(&straight, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add("many_ta", Box::new(move || evaluate(MANY_TA, &data, false)));
    }
    for (name, script) in [
        ("user_functions", USER_FUNCTIONS),
        ("user_methods", USER_METHODS),
        ("user_functions_array", USER_FUNCTIONS_ARRAY),
        ("user_methods_array", USER_METHODS_ARRAY),
        ("user_functions_udt", USER_FUNCTIONS_UDT),
        ("user_methods_udt", USER_METHODS_UDT),
    ] {
        let data = minute.clone();
        add(name, Box::new(move || evaluate(script, &data, false)));
    }
    {
        let data = long.clone();
        add(
            "long_history",
            Box::new(move || evaluate(LONG_HISTORY, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "many_math",
            Box::new(move || evaluate(MANY_MATH, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "division_by_zero_quotients",
            Box::new(move || evaluate(DIVISION_BY_ZERO_QUOTIENTS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add("blocks", Box::new(move || evaluate(BLOCKS, &data, false)));
    }
    {
        let data = minute.clone();
        add(
            "counters",
            Box::new(move || evaluate(COUNTERS, &data, false)),
        );
    }
    {
        let data = bars(800, MINUTE_MS);
        let source = wide_block(300);
        add(
            "wide_block",
            Box::new(move || evaluate(&source, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "many_str",
            Box::new(move || evaluate(MANY_STR, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "plots_and_drawings",
            Box::new(move || evaluate(PLOTS_AND_DRAWINGS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "containers",
            Box::new(move || evaluate(CONTAINERS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "map_counting",
            Box::new(move || evaluate(MAP_COUNTING, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "map_counting_strings",
            Box::new(move || evaluate(MAP_COUNTING_STRINGS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "nested_functions",
            Box::new(move || evaluate(NESTED_FUNCTIONS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "security",
            Box::new(move || evaluate(SECURITY, &data, true)),
        );
    }
    {
        let data = long.clone();
        let source = aliased_history();
        add(
            "aliased_history",
            Box::new(move || evaluate(&source, &data, false)),
        );
    }
    for (name, script, security) in [
        ("dropped_arrays", DROPPED_ARRAYS, false),
        ("dropped_objects", DROPPED_OBJECTS, false),
        ("security_array", SECURITY_ARRAY, true),
    ] {
        let data = long.clone();
        add(name, Box::new(move || evaluate(script, &data, security)));
    }
    {
        let data = minute.clone();
        add(
            "security_read_ahead",
            Box::new(move || evaluate(SECURITY_READ_AHEAD, &data, true)),
        );
    }
    // Four times the bars of `security_read_ahead`: a run that is linear in the chart takes four
    // times as long, one that copies its history on every bucket sixteen.
    {
        let data = long.clone();
        add(
            "security_read_ahead_long",
            Box::new(move || evaluate(SECURITY_READ_AHEAD, &data, true)),
        );
    }
    {
        let data = long.clone();
        add(
            "security_read_ahead_arrays",
            Box::new(move || evaluate(SECURITY_READ_AHEAD_ARRAYS, &data, true)),
        );
    }
    {
        let data = minute.clone();
        add(
            "strategy",
            Box::new(move || evaluate(STRATEGY, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add("simultaneous_x4", Box::new(move || simultaneous(&data)));
    }
    add("realtime_ticks", Box::new(|| realtime(2_000, 300)));
    add(
        "realtime_strategy_ticks",
        Box::new(|| realtime_script(STRATEGY_TICKS, 2_000, 300)),
    );
    for (name, script, history) in [
        ("ticks_after_5000", SIMPLE, 5_000),
        ("ticks_after_20000", SIMPLE, 20_000),
        ("strategy_ticks_after_5000", STRATEGY_TICKS, 5_000),
        ("strategy_ticks_after_20000", STRATEGY_TICKS, 20_000),
        ("drawing_ticks_after_20000", PLOTS_AND_DRAWINGS, 20_000),
        ("varip_object_ticks_after_500", VARIP_OBJECTS, 500),
        ("varip_object_ticks_after_10000", VARIP_OBJECTS, 10_000),
        (
            "varip_field_array_ticks_after_10000",
            VARIP_FIELD_ARRAY,
            10_000,
        ),
        (
            "varip_field_slice_ticks_after_10000",
            VARIP_FIELD_SLICE,
            10_000,
        ),
    ] {
        add(name, ticks_after(script, history, 200));
    }
    add("error_halt", Box::new(|| halted(2_000, 300)));
    {
        let data = minute.clone();
        add(
            "strategy_entry_exit_same_bar",
            Box::new(move || evaluate(STRATEGY_ENTRY_EXIT, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "varip_sites",
            Box::new(move || evaluate(VARIP_SITES, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "slow_indicators",
            Box::new(move || evaluate(SLOW_INDICATORS, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "supertrend",
            Box::new(move || evaluate(SUPERTREND, &data, false)),
        );
    }
    for (name, script) in [
        ("vwap_variable", VWAP_VARIABLE),
        ("vwap_function", VWAP_FUNCTION),
    ] {
        let data = minute.clone();
        add(name, Box::new(move || evaluate(script, &data, false)));
    }
    {
        let data = minute.clone();
        add(
            "security_lookahead",
            Box::new(move || evaluate(SECURITY_LOOKAHEAD, &data, true)),
        );
    }
    {
        let data = minute.clone();
        add(
            "division_by_zero",
            Box::new(move || evaluate(DIVISION_BY_ZERO, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "builtin_history_reads",
            Box::new(move || evaluate(BUILTIN_HISTORY, &data, false)),
        );
    }
    {
        let data = minute.clone();
        let source = index_only_vars(150);
        add(
            "index_only_vars",
            Box::new(move || evaluate(&source, &data, false)),
        );
    }
    {
        let data = minute.clone();
        add(
            "debug_attached_simple",
            Box::new(move || debugged(SIMPLE, &data, Vec::new(), Box::new(Idle), false)),
        );
    }
    {
        // A breakpoint whose condition is evaluated at every pass and never holds.
        let data = minute.clone();
        let mut spec = BreakpointSpec::line(1, 6);
        spec.condition = Some("close < 0".to_owned());
        add(
            "debug_breakpoint_miss_simple",
            Box::new(move || debugged(SIMPLE, &data, vec![spec.clone()], Box::new(Idle), false)),
        );
    }
    {
        let data = bars(800, MINUTE_MS);
        let source = straight_line(800);
        add(
            "debug_attached_straight_800",
            Box::new(move || debugged(&source, &data, Vec::new(), Box::new(Idle), false)),
        );
    }
    {
        let data = bars(150, MINUTE_MS);
        let twin = data.clone();
        add(
            "plain_simple_150",
            Box::new(move || evaluate(SIMPLE, &twin, false)),
        );
        add(
            "debug_stepping_simple_150",
            Box::new(move || debugged(SIMPLE, &data, Vec::new(), Box::new(Walker), true)),
        );
    }
    {
        let data = bars(150, MINUTE_MS);
        let twin = data.clone();
        add(
            "plain_functions_150",
            Box::new(move || evaluate(NESTED_FUNCTIONS, &twin, false)),
        );
        add(
            "debug_stepping_functions_150",
            Box::new(move || debugged(NESTED_FUNCTIONS, &data, Vec::new(), Box::new(Walker), true)),
        );
    }
    {
        let data = minute.clone();
        let twin = minute.clone();
        add("loops", Box::new(move || evaluate(LOOPS, &twin, false)));
        add("profiled_loops", Box::new(move || profiled(LOOPS, &data)));
    }
    {
        let data = minute.clone();
        add("profiled_simple", Box::new(move || profiled(SIMPLE, &data)));
    }
    {
        let data = bars(800, MINUTE_MS);
        let source = straight_line(800);
        add(
            "profiled_straight_800",
            Box::new(move || profiled(&source, &data)),
        );
    }
    {
        let data = minute.clone();
        add(
            "profiled_functions",
            Box::new(move || profiled(NESTED_FUNCTIONS, &data)),
        );
    }
    {
        let program = compile(&straight_line(800));
        add(
            "region_table_800",
            Box::new(move || RegionTable::build(&program).len() as u64),
        );
    }
    {
        let program = compile(&straight_line(800));
        add(
            "source_map_800",
            Box::new(move || SourceMap::build(&program.statements).len() as u64),
        );
    }
    {
        let source = straight_line(800);
        add(
            "compile_800",
            Box::new(move || {
                let program = compile(&source);
                program.statements.len() as u64
            }),
        );
    }
    list
}

fn percentile(sorted: &[u128], numerator: usize) -> u128 {
    sorted[(sorted.len() - 1) * numerator / 100]
}

#[test]
#[ignore = "benchmark: run with tools/pine-bench.sh"]
fn bench_workloads() {
    let repetitions: usize = std::env::var("PINE_BENCH_REPS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(15);
    let only: Option<Vec<String>> = std::env::var("PINE_BENCH_ONLY")
        .ok()
        .map(|value| value.split(',').map(str::to_owned).collect());
    for workload in workloads() {
        if only
            .as_ref()
            .is_some_and(|names| !names.iter().any(|name| name == workload.name))
        {
            continue;
        }
        // One untimed run warms caches and measures allocations, which do not vary run to run.
        alloc_count::reset_peak();
        let before = alloc_count::snapshot();
        let checksum = (workload.run)();
        let after = alloc_count::snapshot();
        let mut times: Vec<u128> = (0..repetitions)
            .map(|_| {
                let started = Instant::now();
                let again = (workload.run)();
                let elapsed = started.elapsed().as_nanos();
                assert_eq!(again, checksum, "{} is not deterministic", workload.name);
                elapsed
            })
            .collect();
        times.sort_unstable();
        println!(
            "BENCH {} median_ns={} min_ns={} max_ns={} checksum={checksum:016x} allocs={} bytes={} peak={}",
            workload.name,
            percentile(&times, 50),
            times[0],
            times[times.len() - 1],
            after.allocations - before.allocations,
            after.bytes - before.bytes,
            after.peak,
        );
    }
}

/// What building a session costs on a large script, and the part of it that renames the declarations
/// that share a name (`syntax::rename`, one `resolve` over the tree).
#[test]
#[ignore = "benchmark: cargo test --release --lib session_build_cost -- --ignored --nocapture"]
fn session_build_cost() {
    use crate::pine::compiler::symbol_catalog::is_variable;
    use crate::pine::syntax::rename;

    fn median(mut times: Vec<u128>) -> u128 {
        times.sort_unstable();
        times[times.len() / 2]
    }
    for (name, source) in [
        ("straight_line_5000", straight_line(5_000)),
        ("wide_block_2000", wide_block(2_000)),
        ("blocks", BLOCKS.to_owned()),
    ] {
        let program = compile(&source);
        let build = median(
            (0..9)
                .map(|_| {
                    let program = program.clone();
                    let started = Instant::now();
                    let session = Session::new(
                        program,
                        HashMap::new(),
                        limits(),
                        None,
                        symbol(),
                        None,
                        None,
                    );
                    let elapsed = started.elapsed().as_nanos();
                    drop(session);
                    elapsed
                })
                .collect(),
        );
        let renaming = median(
            (0..9)
                .map(|_| {
                    let mut statements = program.statements.clone();
                    let started = Instant::now();
                    rename::plan(
                        &statements,
                        &is_variable,
                        &crate::pine::runtime::call_binding::is_builtin_call,
                        rename::Program::Script,
                    )
                    .apply(&mut statements);
                    started.elapsed().as_nanos()
                })
                .collect(),
        );
        println!("BUILD {name} session_new_ns={build} renaming_ns={renaming}");
    }
}
