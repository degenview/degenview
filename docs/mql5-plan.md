# MQL5 support — implementation plan (stages 0–8)

Status: proposed plan, 2026-12-23. Worktree `../DegenView-mql5`, branch `feat/mql5-support`, based on
`origin/main` (`df81d7406`). This document is the execution plan for running MetaTrader's MQL5
indicators inside DegenView. Stage 0 turns sections 1–9 into `docs/design.md` in the new repository
`degenview/mql`; this copy stays here as the working plan and is updated when scope changes.

## 1. Goal, scope and non-goals

**Goal.** Run user-authored MQL5 custom indicators on DegenView charts, with the same values and
drawings MetaTrader 5 produces, in a clean-room, sandboxed engine written in Rust.

- Stages 0–2: a pure, fuzz-safe MQL5 front end (preprocessor, lexer, parser, scopes, type checker,
  constant folding) in a new public repository `degenview/mql`, crate `degenview-mql`.
- Stages 3–4: a bounded interpreter with MQL5 runtime semantics, indicator host (`OnCalculate`,
  buffers, `DRAW_*`, built-in indicator handles, series access).
- Stage 5: chart objects and app integration (scripts, editor, inputs, legend, logs, alerts, MCP,
  iCloud sync, docs, changelog, translations).
- Stage 6: the MT5 oracle harness and corpus finish.
- Stage 7: hardening (performance, limits, fuzzing, soak, gaps).
- Stage 8, separate effort and needs a fresh go-ahead: Expert Advisors (`OnTick`, trading against
  the paper broker) and MQL4 compatibility.

**Non-goals for the first release.** Live trading or any broker account access from scripts;
network, file system, DLL/EX5 import, resource embedding, `SendMail`/`SendFTP`/notifications,
timers/events beyond what stage 5 ships (initially `OnTimer`/`OnChartEvent` are host-driven or
warned), MQL4, debugger/profiler for MQL, metaeditor-equivalent `#project` builds.

**Never silent.** Every construct that is recognised but unsupported fails with a named diagnostic
at compile time (preferred) or run time, or, for visual properties only, emits an `MQL7xxx` warning
and the documented fallback. Nothing is dropped without a diagnostic.

## 2. What exists to build on (from the codebase survey)

The Pine engine is the shape to copy, not a code base to reuse for language semantics:

| Piece | Where | Reuse |
| --- | --- | --- |
| Pure engine crate pattern | `crates/pine/` (`degenview-pine`) | Copy crate conventions: pure deps, `publish = false` (until/unless published), `#![deny(...)]`, colocated tests |
| `syntax::scopes` | `crates/pine/src/syntax/scopes.rs` | Model for span-keyed bindings and slots (MQL5 needs its own resolver; no Pine scoping rules) |
| Rewind/checkpoint | `crates/pine/src/runtime/rewind/` | Pattern for incremental live-tick rollback; MQL5 runtime starts simpler (recompute current bar) |
| Input schema | `degenview_pine::compiler::program::{InputSchema, InputDefinition, InputValue}` + `pine_studio::inputs` | Reuse the schema/UI by adapting MQL5 `input`/`input group` declarations into it |
| Output rendering | `crates/pine/src/outputs/visuals.rs`, `drawings/`, `ui/pine/chart_render.rs`, `ui/pine/geometry.rs` | Map MQL5 buffers/plots/objects into `VisualOutput` (or a shared neutral model — decide in stage 5) |
| Chart run host | `src/host/pine/chart/` (`ChartRuns`, `ChartFrame`, `Series`, `worker`, `BarMap`) | Mirror as `host::mql::chart` running on `work_queue::SCRIPTS` |
| Script storage & sync | `src/store/scripts/`, `sync/record/{scripts,project}`, `host/sync/scripts.rs` (`ScriptSink`) | Extend with a language per script, `.mq5` files, MQL compile record; keep script ids/file model |
| Studio UI | `src/pine_studio/` (editor, drawer Problems/Logs/Inputs, picker, preview) | Generalise by language; symbol catalogue from `degenview-mql` for highlighting/completion (never compile in the completion path) |
| Chart legend / settings popover | `src/model/chart/legend.rs`, `ui/chart/settings/`, `ui/pine/settings_popover.rs` | Reuse rows and popover patterns; MQL parameters come from declared inputs |
| Alerts | `model/alert/pine.rs`, `host/pine/subscription/`, `host/alert/pine_worker.rs` | Generalise subscription to `language`; MQL indicators' `Alert()` evaluated by same worker |
| MCP | `src/mcp/pine/`, `src/host/mcp/pine.rs` | Add MQL through a sibling domain or language-tagged pine tools; keep app-thread rules |
| Tests & pictures | `src/layout_tests.rs`, `gallery_of_*`, `DEGENVIEW_DATA_DIR` / scratch HOME | New crate listed in layout tables; screenshots by window id on release build with scratch data |
| Toast, logs pane, docs/changelog | `workspace/pine/logs/`, `changes/README.md`, `degenview/docs` | Reuse Logs pane with MQL print lines; `changes/<slug>.json` in stage 5 |

**Pine-specific, not reusable:** `crates/pine/src/{syntax,check,compiler,runtime,builtins,strategy}`,
`Session`, `CompiledProgram`, `request.security` slicing, `ta.*`, `strategy.*` broker (usable only as
a design reference for stage 8), debugger/profiler hooks.

**Constraints.** Pure market crates: no egui, no I/O, no network, no words for a person; workspace
layering enforced by `layout_tests.rs`. `degenview-mql` has the same purity requirement plus its own
stronger lint gate (section 3.2).

## 3. Repository and crate shape

### 3.1 New repository `degenview/mql` (public)

Match `degenview/brokers`/`degenview/mt5-bridge` conventions:

- `LICENSE` GPL-3.0-only; `README.md` (supported subset, known differences, how to run the oracle,
  corpus numbers); `AGENTS.md` or `CONTRIBUTING.md` with the rules below.
- `.github/workflows/ci.yml` and `supply-chain.yml`: `permissions: contents: read`,
  `persist-credentials: false`, every `uses:` pinned to a commit with a `# vN` comment,
  `RUST_TOOLCHAIN` pinned, matrix macOS/Ubuntu/Windows, `--locked` everywhere, fmt + clippy
  (`-D warnings --all-targets --all-features`), tests, `cargo deny check --all-features`.
  Status 2026-12-23: repository created at <https://github.com/degenview/mql> (local
  `/Users/nico/Developer/degenview-mql`), stage 0 commit pushed to `main`, CI and supply-chain
  workflows pass.
- `deny.toml`: same crates.io-only policy, six release targets, advisories v2 `yanked = "deny"`,
  wildcard ban, OpenSSL/`native-tls` ban, permissive + GPL-3.0-only allow-list. Dependencies:
  `serde`, `serde_json` (tests/fixtures), `thiserror` only unless a real need is argued; no egui, no
  network, no async runtime.
- Crate `degenview-mql` initially `publish = false`, version `0.0.0`; the app integrates it as a
  workspace path crate (see 3.4) or a crates.io pin.
- `bin/compare`: dev-only compare tool (takes MT5 CSVs and our output, prints diffs) —
  `degenview-mql-compare`, not shipped.
- `oracle/`: original `.mq5` helpers (ExportBars, DumpBuffers, DumpObjects, PlotStyle, Shot) and
  fixtures. `corpus/`: original scripts, one per rule/builtin. `docs/design.md`,
  `docs/known-differences.md`. Never copy MetaQuotes docs, example code, or `.mqh` sources.

### 3.2 Crate `degenview-mql`

```text
src/
  lib.rs        parse / check / compile / Program / Diagnostic / Severity / Span
  limits.rs     Limits (instructions, memory, deadline, recursion, string/array caps)
  source/       SourceFile, SourceMap (#include/#define expansions), FileResolver trait
  preprocess/   macro expansion, conditional compilation, #include, #property, refusals
  syntax/       lexer, tokens, Pratt/recursive-descent parser, arena AST, error recovery,
                pretty-printer, symbol catalogue
  scope/        resolve pass -> Bindings keyed by SourceSpan; LocalId/slots; shadowing records
  check/        type checker, implicit conversions, overload resolution, templates, const/ref,
                class layout, inheritance/virtual resolution, enums, constant folding
  lower/        checked AST -> compact executable IR (slots, not names)
  runtime/      values, numeric conversions/overflow, arrays/strings/structs/classes, calls,
                builtins, error state (_LastError), diagnostics, execution loop, limits
  builtins/     math, string, convert, array, datetime, common, series, indicator, object, chart
  outputs/      neutral model: plots/buffers, objects, alerts, print logs, chart metadata
  host.rs       Host trait + OutputSink
```

**API sketch.**

```rust
pub fn parse(source: &str, files: &dyn FileResolver, limits: &Limits) -> ParsedFile;
pub fn check(parsed: &ParsedFile, program_kind: ProgramKind) -> CheckedProgram; // + Diagnostics
pub fn compile(source: &str, cfg: &CompileConfig, files: &dyn FileResolver) -> CompiledProgram;
// CompiledProgram: diagnostics, metadata (#property, inputs, buffers/plots, handler signatures),
// symbol catalogue, IR. Program::start(&mut self, host) -> Instance; Instance::on_init(),
// on_calculate(&dyn Host, ...), on_deinit(reason) -> OutputBatch + Diagnostics.
```

**Host boundary.**

```rust
pub trait Host {
    fn symbol(&self) -> SymbolInfo;          // name, digits, point, tick size, contract size, path
    fn timeframe(&self) -> Timeframe;        // minutes/period seconds + id
    fn clock_ms(&self) -> i64;               // chart/terminal clock, deterministic in tests
    fn bars(&self, symbol: &str, tf: Timeframe) -> usize;
    fn copy_rates(&self, symbol: &str, tf: Timeframe, start: CopyStart, count: usize,
                  out: &mut [MqlRates]) -> CopyResult;
    fn copy_series(&self, ...);              // time/open/high/low/close/tick_volume/real_volume/spread
    fn indicator_buffer(&self, handle: IndicatorHandle, buffer: usize, ..., out: &mut [f64]);
    fn bars_calculated(&self, handle: IndicatorHandle) -> i32;
    fn request_indicator(&mut self, spec: IndicatorSpec) -> Result<IndicatorHandle, u32>;
    fn output(&mut self, batch: OutputBatch);
}
```

The trait is split in two: `SeriesHost` (read-only bars/symbol/clock) and `OutputSink` (batches).
The app owns scheduling, indicator handle cache (`iCustom` and built-in `i*` instances) and input
values; the crate never reads a file, a clock or a network.

### 3.3 Diagnostics and severity

- `Severity::{Error, Warning, Info, Hint}` (TradingView-style, display in Problems).
- Stable codes: `MQL1xxx` lexical/preprocessor source syntax, `MQL2xxx` syntax/grammar,
  `MQL3xxx` semantic/type/compile, `MQL4xxx` runtime, `MQL7xxx` unsupported-feature
  warning/refusal, `MQL9xxx` internal. Every diagnostic has code, severity, span (file, line,
  column, end), message, optional notes/help. `MQL9xxx` must be unreachable without a bug; tests
  assert none escape.
- Compatibility goal: for the conformance corpus, match MetaEditor's error/warning *kind*,
  line/column and message class (not literal wording). Differences documented in
  `docs/design.md`.

### 3.4 Integration into DegenView-rust (supply chain decision gate)

`AGENTS.md` forbids git dependencies and `[patch]`/vendoring for shipped code. Two allowed paths:

1. **Workspace path crate during development** (`crates/mql`, `publish = false`), listed in
   `layout_tests.rs`, copied/synced from `degenview/mql`; move out once the API is stable.
2. **Publish to crates.io** (`degenview-mql = "=x.y.z"` pinned exactly like `degenview-brokers`)
   and remove the workspace copy.

**Ask the user once at the end of stage 1, with a recommendation.** User decision 2026-12-23:
do **not** publish to crates.io until the end (stages 1–7 done); create the local repository
`degenview/mql` first. Recommendation for integration during development: a workspace path crate
`crates/mql` (`publish = false`, copied/synced from `degenview/mql`, listed in
`layout_tests.rs`), then publish `degenview-mql` to crates.io and pin it exactly like
`degenview-brokers` only at the end. Never run `cargo publish` without explicit approval.

## 4. Language subset matrix

Legend: **S** supported from the stage named; **R** refused with a named diagnostic; **W**
accepted with warning/fallback; **L** later (stage 8).

| Area | Feature | Status |
| --- | --- | --- |
| Program | Custom indicator (`.mq5`), `OnInit`, `OnCalculate` (both forms), `OnDeinit` | S4 |
| Program | `OnTimer`, `OnChartEvent`, `EventSetTimer*`, `EventChartCustom` | S4/S5, host-driven; otherwise W |
| Program | Expert Advisor (`OnTick`, trading) | L (S8), R before with `MQL3xxx` |
| Program | MQL4 syntax | L (S8), R with `MQL3xxx` |
| Preprocessor | `//`, `/* */` comments | S1 |
| Preprocessor | `#define` object + function macros, `##`, `\` continuations, `#undef` | S1 |
| Preprocessor | `#ifdef`, `#ifndef`, `#else`, `#endif`, predefined macros (`__MQL5__`, etc.) | S1 |
| Preprocessor | `#include` with virtual resolver + source maps | S1 |
| Preprocessor | `#property` (indicator/chart/general/version/description) | S1 parse, S4 semantics |
| Preprocessor | `#import` (DLL/EX5) | R `MQL7001` compile |
| Preprocessor | `#resource` | R `MQL7005` compile |
| Preprocessor | `#pragma` / unknown directives | R `MQL100x`/`MQL7xxx` (measure MT5 first) |
| Types | `bool`, `char`, `uchar`, `short`, `ushort`, `int`, `uint`, `long`, `ulong`, `float`, `double` | S1–S3 |
| Types | `string` (Unicode; internals measured), `datetime`, `color`, `enum`, `struct`, `class` | S1–S3 |
| Types | Static/dynamic arrays (up to 4D), series flag, `&` references, `const` | S1–S3 |
| Types | Typedef function pointers | S1–S3 |
| Types | Class inheritance, `virtual`/`override`/`final`, `this`, `new`/`delete`, factories | S1–S3 |
| Types | Operator overloading (`operator@` allowed list), copy ctor | S2/S3 (measure edge cases) |
| Types | Class templates | R unless MT5 accepts one (compiler error 359 contradicts docs; measure) |
| Types | Function templates (≤8 template params) | S1–S3 |
| Declarations | `static`, `const`, `input`, `input group`, `sinput`, `extern` legacy | S1–S3 |
| Declarations | Namespaces, `::` qualification, global scope | S1–S3 |
| Declarations | Default parameters (trailing), overloading (exact → class → base → free) | S1–S2 |
| Statements | `if`/`else`, `switch`, `for`, `while`, `do..while`, `break`, `continue`, `return`, blocks | S1–S3 |
| Expressions | Arithmetic, comparison, logical, bitwise, ternary, casts, assignment ops, `++`/`--`, `[]`, `.`, `::`, `.` calls | S1–S3 |
| Literals | Decimal/hex/binary ints, floats, strings/escapes/concatenation, chars, `D'…'`, `C'…'`, `NULL` | S1–S3 |
| Sandbox | File functions (`File*`), `WebRequest`, `Socket*`, `SendMail`, `SendFTP`, `SendNotification` | R `MQL7002`/`7003` compile (or runtime if reached dynamically) |
| Sandbox | DLL/EX5 calls, resources, process/system operations, `Sleep`/`MessageBox`/`PlaySound` | R `MQL7001`/`MQL7004`/`MQL7005` |
| Sandbox | Chart operations outside allow-list, `SymbolSelect` (side effects) | W/R per function in stage 5 |
| Indicators | Buffers, plots, styles, properties, `EMPTY_VALUE`, levels | S4 |
| Indicators | Built-in `i*` handles, `iCustom`, `CopyBuffer`, `BarsCalculated`, `IndicatorRelease` | S4 |
| Objects | `Object*` subset mapping to DegenView drawings; unsupported `OBJPROP_*`/`OBJ_*` | S5 (W `MQL7xxx` for non-visual/cosmetic) |
| Trading | `OrderSend`, `CTrade`, positions, terminal trade state | L (S8), R `MQL3xxx` in indicator mode |

### 4.1 Builtin glossary by stage

**Stage 3 — core runtime groups**

- Math: `MathAbs`, `MathArccos`, `MathArcsin`, `MathArctan`, `MathCeil`, `MathCos`, `MathExp`,
  `MathFloor`, `MathLog`, `MathLog10`, `MathMax`, `MathMin`, `MathMod`, `MathPow`, `MathRand`,
  `MathRound`, `MathSin`, `MathSqrt`, `MathSrand`, `MathTan`, `MathIsValidNumber` (plus constants
  `M_PI`, `DBL_EPSILON`, `FLT_EPSILON`, etc.).
- String: `StringLen`, `StringSubstr`, `StringFind`, `StringReplace`, `StringSplit`,
  `StringFormat`, `StringConcatenate`, `StringTrimLeft`, `StringTrimRight`, `StringToLower`,
  `StringToUpper`, `StringGetCharacter`, `StringSetCharacter`, `StringBufferLen`, `StringFill`,
  `StringReserve`, `StringInit`, `StringCompare`; measured string object methods are `Length`,
  `Substr`, `Find`, `Replace`, `Split`, `TrimLeft`, `TrimRight`, `Init`, `Fill`, `Reserve`,
  `Compare` (unsupported guesses `Len`/`ToLower`/`Trim`/`Double`/... were removed; array `.Size()`
  exists).
- Conversion: `DoubleToString`, `NormalizeDouble`, `IntegerToString`, `StringToInteger`,
  `StringToDouble`, `CharToString`, `StringToCharArray`, `CharArrayToString`, `ShortToString`,
  `ShortArrayToString`, `StringToShortArray`, `ColorToString`, `StringToColor`, `EnumToString`,
  `TimeToString`, `StringToTime`, `TimeToStruct`, `StructToTime`, `ColorToARGB`, `ColorToPRGB`.
- Array: `ArrayResize`, `ArraySize`, `ArrayRange`, `ArrayGetAsSeries`, `ArraySetAsSeries`,
  `ArrayIsSeries`, `ArrayIsDynamic`, `ArrayInitialize`, `ArrayFill`, `ArrayCopy`, `ArraySort`,
  `ArrayBsearch`, `ArrayMaximum`, `ArrayMinimum`, `ArrayInsert`, `ArrayRemove`, `ArrayReverse`,
  `ArraySwap`, `ArrayFree`.
- Date/time: `TimeCurrent`, `TimeLocal`, `TimeGMT`, `TimeTradeServer`, `TimeDay`, `TimeDayOfWeek`,
  `TimeHour`, `TimeMinute`, `TimeMonth`, `TimeSeconds`, `TimeYear`, `TimeDayOfYear` (host clock;
  deterministic in tests).
- Common/error: `Print`, `PrintFormat`, `Comment`, `Alert`, `GetLastError`, `ResetLastError`,
  `SetUserError`, `GetTickCount`, `GetTickCount64`, `GetMicrosecondCount`, `IsStopped`,
  `UninitializeReason`, `TerminalInfoInteger/Double/String` (allow-listed properties only),
  `MQLInfoInteger/String` (allow-listed), predefined `_LastError`, `_RandomSeed`, `_StopFlag`,
  `_UninitReason`, `_IsX64`.

**Stage 4 — indicator host**

- Buffers/plots: `SetIndexBuffer`, `ArraySetAsSeries`, `PlotIndexSetInteger/Double/String`,
  `PlotIndexGetInteger/Double/String`, `IndicatorSetInteger/Double/String`, `IndicatorParameters`,
  `IndicatorCreate` (only if needed), `IndicatorRelease`, `CopyBuffer`, `BarsCalculated`.
- Series: `Bars`, `SeriesInfoInteger`, `CopyRates`, `CopyTime`, `CopyOpen`, `CopyHigh`, `CopyLow`,
  `CopyClose`, `CopyTickVolume`, `CopyRealVolume`, `CopySpread`, `CopySeries`, `iTime`, `iOpen`,
  `iHigh`, `iLow`, `iClose`, `iTickVolume`, `iRealVolume`, `iVolume`, `iSpread`, `iBars`,
  `iBarShift`, `iHighest`, `iLowest`.
- Built-in indicators: `iMA`, `iRSI`, `iATR`, `iMACD`, `iBands`, `iStochastic`, `iADX`, `iCCI`,
  `iStdDev`, `iMomentum`, `iOBV`, `iVolumes`, `iSAR`, `iCustom` (others added from corpus
  frequency; each MT5-measured).
- Symbol/timeframe: `Symbol`, `Period`, `Digits`, `Point`, `SymbolInfoDouble`, `SymbolInfoInteger`,
  `SymbolInfoString`, `SymbolInfoTick` (chart symbol and requested symbols from host), predefined
  `_Symbol`, `_Period`, `_Digits`, `_Point`, `_Bars`, `_AppliedTo`.
- Events: `OnInit`, `OnCalculate` (both signatures), `OnDeinit`, `OnTimer`, `OnChartEvent`,
  `EventSetTimer`, `EventSetMillisecondTimer`, `EventKillTimer`, `EventChartCustom` (host-driven;
  chart events supported where the app can supply them).

**Stage 5 — chart objects and app**

- Objects: `ObjectCreate`, `ObjectDelete`, `ObjectFind`, `ObjectName`, `ObjectsTotal`, `ObjectMove`,
  `ObjectSetInteger/Double/String`, `ObjectGetInteger/Double/String`, `ObjectGetTimeByValue`,
  `ObjectGetValueByTime`, `ObjectsDeleteAll`, `ChartRedraw`, `ChartID`, `ChartWindowFind`,
  `ChartGetInteger/Double/String` (allow-listed), `ChartSetInteger/Double/String` (allow-listed
  writes that map to view settings, otherwise W).
- `ENUM_OBJECT` mapped: `OBJ_HLINE`, `OBJ_VLINE`, `OBJ_TREND`, `OBJ_RECTANGLE`, `OBJ_TEXT`,
  `OBJ_LABEL`, `OBJ_ARROW_UP`, `OBJ_ARROW_DOWN`, `OBJ_ARROW`/`OBJ_ARROW_BUY`/`OBJ_ARROW_SELL`,
  `OBJ_FIBO`, `OBJ_CHANNEL`, `OBJ_TRIANGLE`, `OBJ_ELLIPSE`; `OBJ_BITMAP_LABEL` and others either
  mapped or refused with `MQL7xxx` (decided by measured user value in stage 5).
- All other `OBJPROP_*` and `OBJ_*` values that cannot be represented: named `MQL7xxx` warning at
  compile/run time, never silently ignored.

**Stage 8 (separate go-ahead):** Expert Advisor event model, `OrderSend`/`MqlTradeRequest`,
`CTrade`, `PositionSelect`, account/terminal trade info, tester fill model; MQL4 legacy functions.

### 4.2 Refused features and their diagnostics

The crate's diagnostic catalogue allocates fixed codes (examples, final numbers fixed in stage 1):

| Refusal | Where | Code family |
| --- | --- | --- |
| `#import`, DLL/EX5 calls | compile | `MQL70xx` error |
| File I/O (`FileOpen` etc.), common folders | compile/run | `MQL70xx` error |
| Network (`WebRequest`, `Socket*`), mail/FTP/notifications | compile/run | `MQL70xx` error |
| `#resource`, resource functions | compile | `MQL70xx` error |
| Sleep/blocking/message/polling calls | compile/run | `MQL70xx` error |
| Trading functions in indicator mode | compile | `MQL3xxx` error |
| Unimplemented builtin known to MT5 | compile | `MQL7xxx` error naming it |
| Unknown identifier/builtin | compile | `MQL3xxx` error with suggestion |
| Unsupported object type/property | compile/run | `MQL7xxx` warning (drawing omitted/fallback) |

## 5. Execution model (stage 4 core)

- **Instance lifecycle.** Compile → `OnInit()` once (buffers bound via `SetIndexBuffer`, plot
  properties set, handles created). Nonzero return / `INIT_FAILED` unloads the indicator with
  `REASON_INITFAILED`; diagnostics surfaced in Problems/legend. On removal/change:
  `OnDeinit(reason)` with `REASON_*` codes, `_UninitReason`, `UninitializeReason()`.
- **OnCalculate.** Two forms, one per script: full OHLCV arrays, or `rates_total, prev_calculated,
  begin, const double &price[]` with `_AppliedTo` telling the applied price/indicator. First call
  `prev_calculated = 0`. The return value is the next call's `prev_calculated`; returning 0 means
  full recompute next time and nothing shown in DataWindow. A return of `rates_total` is the normal
  watermark. Host treats any value below `rates_total` conservatively (re-feeds from there);
  exact MT5 behaviour for other values is measured (section 11).
- **Incremental recalculation.** New bar → `prev_calculated` from last return; live tick → last
  bar is recomputed (script typically starts at `prev_calculated - 1`). History rewrite/gap fill/
  symbol/timeframe change/input change → `prev_calculated = 0`, full pass. `IsStopped()` checks
  cancellation; host cancellation also stops the interpreter at instruction/deadline checks.
- **Buffers and series indexing.** `SetIndexBuffer(index, array, ENUM_INDEXBUFFER_TYPE)`:
  `INDICATOR_DATA`, `INDICATOR_COLOR_INDEX`, `INDICATOR_CALCULATIONS`. Buffers are 1-D dynamic
  double arrays sized by the host to `rates_total` and not resizable by the script. Binding resets
  a series flag; `ArraySetAsSeries()` changes indexing mode. Input `price[]`/rates arrays are not
  guaranteed series-indexed: scripts call `ArraySetAsSeries` explicitly. `Copy*` targets are filled
  oldest-at-start in memory regardless of the target's indexing flag; index 0 of a series array is
  the newest bar. These rules and each `DRAW_*` buffer order are measured in stage 4.
- **Built-in indicators and iCustom.** Handles are owned by the host runtime with reference
  counting and a cache keyed by `(symbol, period, type, params)`; `INVALID_HANDLE` plus
  `_LastError` on failure; `BarsCalculated` and `CopyBuffer` reflect whether the instance has
  computed. `iCustom` resolves only indicators available in the app/host (saved MQL scripts and
  bundled ones), never arbitrary paths; applied price / handle as trailing argument. Indicators
  requested from indicators run as child host jobs on the same deterministic series.
- **Values and errors.** Numeric conversions follow measured MT5 rules (truncation, wrapping,
  float/double precision); `_LastError`/`GetLastError`/`ResetLastError`/`SetUserError` state is part
  of the runtime and snapshot. Every builtin's success and failure returns are tested; a script
  ignoring failure sees the same value as MT5 (never a Rust abort).
- **Determinism and bounds.** Fixed `Limits`: source size, token/AST counts, instructions per call,
  memory/array/string caps, call depth/recursion, wall-clock deadline (like Pine `Limits`), with
  clear `MQL4xxx` diagnostics on hit. No per-bar allocation in the hot loop (stage 7 benchmark
  against equivalent Pine); incremental work linear in new bars.
- **No panics.** Crate lint gate for non-test code: `#![deny(unused_must_use,
  clippy::let_underscore_must_use, clippy::unwrap_used, clippy::expect_used, clippy::panic,
  clippy::indexing_slicing)]` (+ `unsafe_code = "forbid"`); `#[must_use]` on every result that
  matters; fuzzing at every layer (stage 1, 6, 7).

## 6. Output model

Neutral types in `degenview_mql::outputs` (no egui, no DegenView types):

- **Chart metadata**: overlay vs separate window (`indicator_chart_window`/`separate_window`),
  min/max/fixed levels, height, digits, short name, plot/level styling.
- **Plots**: index, `PLOT_DRAW_TYPE`, buffers consumed (data + color-index), colors (solid or
  colour table), width/style, shift, draw-begin, arrow code/shift, empty value, label(s),
  show-data; per-bar values, gaps (`NONE` / empty), color indices.
- **Objects**: name, `ENUM_OBJECT`, anchors (time/price or screen xy), properties, z-order,
  redraw generation. The host delivers drawable objects; app maps to DegenView drawings.
- **Events**: `Alert()` lines, `Print`/`PrintFormat` log lines (with bar/timestamp), `Comment()`
  chart comments, `PrintFormat` formatting matching MT5.

`DRAW_*` buffer consumption (documented; order measured on MT5 in stage 4):

| DRAW type | Data buffers | Color buffers |
| --- | --- | --- |
| `DRAW_NONE`, `DRAW_LINE`, `DRAW_SECTION`, `DRAW_HISTOGRAM`, `DRAW_ARROW` | 1 | 0 |
| `DRAW_HISTOGRAM2`, `DRAW_ZIGZAG`, `DRAW_FILLING` | 2 | 0 |
| `DRAW_BARS`, `DRAW_CANDLES` | 4 | 0 |
| Colored 1-data variants (`DRAW_COLOR_LINE/SECTION/HISTOGRAM/ARROW`) | 1 | 1 |
| `DRAW_COLOR_HISTOGRAM2`, `DRAW_COLOR_ZIGZAG` | 2 | 1 |
| `DRAW_COLOR_BARS`, `DRAW_COLOR_CANDLES` | 4 | 1 |

**Mapping decision (stage 5, before UI work).** Preferred: a thin adapter in DegenView converts
MQL outputs into the existing `degenview_pine::outputs::VisualOutput`/drawings so that chart
rendering, panes, legend, snapshots, `BarMap`/`Rebase`, style overrides, export and MCP all keep
one path. If `DRAW_COLOR_*`/`DRAW_FILLING`/`DRAW_CANDLES`/`DRAW_ZIGZAG` or MQL object semantics
cannot be expressed without contorting Pine types, extract/move the shared neutral visual types
out of `degenview-pine` into a small shared crate (or define them in `degenview-mql` and make the
app convert both engines' outputs into renderer-neutral layers) — state the reason in the stage 5
PR. Do not fork `chart_render.rs`.

## 7. App integration (stage 5)

- **Scripts and storage.** Scripts get a language (`Pine` | `Mql5`), derived from/stored with the
  file extension (`.pine`, `.mq5`; `.mqh` includes resolved from the script's include folder or
  the virtual resolver). `ScriptStore` saves `.mq5` files, compiles through `degenview-mql`
  (separate `COMPILER_VERSION`, e.g. `mql-local-1`), records diagnostics/type (indicator; EAs
  refused until stage 8). Import/export, rename, duplicate, revisions and drafts work unchanged.
- **iCloud Sync.** `ScriptSnapshot`/validation/project record carry language (backward compatible
  default Pine); `ScriptSink` unchanged. `.mqh` include files: sync only if stored as library
  scripts; until then includes resolve from saved MQL scripts. Local-only prefs unchanged.
- **Studio.** One Studio for both languages (Pine Studio generalised, or named neutrally in UI as
  today): language badge/filter in picker and script list, highlighting, completion/signature help
  from `degenview_mql`'s symbol catalogue (token-based, never compiling on the keystroke path),
  Problems tab from MQL diagnostics, Inputs drawer driven by declared `input`/`input group`
  (`InputSchema` adapter — reuse `pine_studio::inputs`), Logs tab for `Print`/`Alert` output,
  settings popover for inputs/plot styles, preview/indicator-picker cards and batch runs.
- **Chart.** Indicator instances carry language; `host::mql::chart::ChartRuns` runs MQL instances
  beside `host::pine::chart::ChartRuns`; legend rows from declared inputs; plot panes and separate
  windows follow existing pane handling; draw order/behind/overlay rules as Pine; settings popover
  from MQL parameters; MQL indicator alerts (`Alert()`) can be saved as alerts through the existing
  alert UI/subscription worker (language-tagged) or explicitly marked unsupported in the stage 5
  PR if the worker cannot evaluate MQL yet — decide after engine prototype, document either way.
- **MCP.** MQL scripts/instances exposed through the same shapes/tools (list/get/compile/update/
  create/save scripts, inputs, chart instances, styles, logs). Either language-tag the existing
  pine domain commands or add an `mql` domain following `docs/agent-guides/mcp.md`; keep
  app-thread command routing, revision checks, permissions and confirmation rules.
- **Debugger/profiler.** Implemented for MQL5 (engine 0.1.10; 0.1.11 fixes the built-in struct id collision): the engine adds `debug` and
  `profile` modules (source map, breakpoint compile/conditions/logpoints/hit rules, stepping,
  inspection/expansion/watches/evaluation, runtime-error stops and logs; statement/function/loop/
  branch region profiling and reports) and the Studio drives both Pine and MQL5 through neutral
  debug/profiler models. MQL5 hides Pine-specific bar-stop/step-bar controls and bar context; the
  profiler reports indeterminate progress for the single `OnCalculate` pass. Documented in
  `docs/mql.md` and the user docs.
- **UI/text rules.** All new text via `tr!`/`tr_n!`/`tr_c!`, translated in every
  `assets/locales/*.po`, `.pot` updated, pseudo-locale (`DEGENVIEW_LOCALE=en-XA`) screen check, no
  blue, flat style, fitted menus. Never translate MQL source, error text/messages from scripts,
  symbols or script names. Run the app in a scratch HOME (`DEGENVIEW_DATA_DIR`, cache, no
  keychain), never on the real store; screenshots by window id only.
- **Docs, changelog, AGENTS.md.** `docs/mql.md` developer guide here + row in `AGENTS.md`'s table;
  user docs PR on `degenview/docs` with screenshots (mark unreleased features with the docs repo's
  convention); `changes/<slug>.json` entry (rank ~9, `new`) in the stage 5 PR; `tools/changelog.sh
  check`. Design doc + known differences live in `degenview/mql`.

## 8. Oracle harness and corpus (stages 0–1 start, finish stage 6)

**Windows VM facts (checked 2026-12-23).** UTM Windows VM running at `192.168.64.7`, ssh
`nico@192.168.64.7` with `~/.ssh/kali_ed25519`; SSH commands chain with `&` (not `;`); GUI work uses
the scheduled-task PowerShell agent recipe tallied in memory (`vm-gui-driving-recipes.md`).
Coordinate through `C:\dv\VM-LOCK.txt` (write `session | what | start`, wait if <90 min old,
delete after), work only in `C:\dv\mql\` / `C:\Users\nico\mql\`, never touch another session's
files, avoid reserved Windows names. Disk free is ~4 GB: MetaEditor/MT5 data must be kept lean; do
not build DegenView there. No real broker credentials; demo account only; never enter real
credentials anywhere.

**MT5 setup.** Install MetaTrader 5 + MetaEditor (free), record builds/version. Write original
helpers in `degenview/mql/oracle/`:

| Helper | Purpose |
| --- | --- |
| `ExportBars.mq5` | `CopyRates` window for symbol/timeframe → CSV (time, OHLC, tick/real volume, spread) loaded into DegenView via custom data source (`docs/custom-data.md`) so both run on identical candles |
| `DumpBuffers.mq5` | `iCustom` an indicator, `CopyBuffer` every buffer → CSV (bar time, buffer index, value, `EMPTY_VALUE` marked) |
| `DumpObjects.mq5` | `ObjectsTotal`/`ObjectName`, every `OBJPROP_*` + anchor time/price → CSV |
| `PlotStyle.mq5` | `PlotIndexGet*`/`IndicatorParameters` dump to confirm `#property`/`PlotIndexSet*` results (verify helpers on reference first) |
| `Shot.mq5` | `ChartScreenShot` at fixed chart size/symbol/timeframe/scale/window |

**Compare tool (`degenview/mql` dev binary).** Reads MT5 CSVs and our run output over the same bars;
reports buffer diffs (stated tolerance, `EMPTY_VALUE` vs gap), objects (type, anchors, properties,
z-order), plot styles. Mismatch fixed at the cause or listed in `docs/known-differences.md` with
measured MT5 behaviour, date, build, symbol and timeframe.

**Compile conformance.** `metaeditor64.exe /compile:"<file>" /include:"<MQL5 dir>" /log:"<log>"`
(verify `/s`, `/log` forms, encoding and exit codes on the installed build). Corpus run diffs
MetaEditor diagnostics (kind, line, column, message class) against ours; MetaEditor version
recorded. `metaeditor /compile /s` accepts the compile-clean corpus with no false errors.

**Fixtures.** Keep MT5-measured expected values as fixtures in `degenview/mql` (CSV + script + MT5
build number) so CI regression-runs without MT5. Pair screenshots for every output kind: same
symbol/bars/size/scale in MT5 and DegenView, compared by eye and data dump; store in PRs/docs.
Record measurement date per rule.

**Corpus.**

- **Own corpus** (checked in, original code): one small script per language rule and per builtin
  (success and failure returns), plus realistic indicators (MA, oscillators, bands, pivots,
  zigzag, custom drawings, multi-buffer colour indicators). Each has MT5-measured expectations.
- **Community corpus** (never checked in; never copied into any repo): cached folder outside git
  (e.g. `tools/mql-corpus/` cache, path via `MQL_CORPUS_DIR` for worktrees — document that a
  worktree without it proves little), fetch script, licence check before downloading anything,
  index recording source + licence. Report: parse pass rate, check pass rate, run pass rate,
  failure histogram by diagnostic code and missing builtin; drive implementation by frequency.

**Fuzzing/property tests.** Lexer, preprocessor, parser, checker and interpreter never panic
(cargo-fuzz/proptest); parse–print–parse round trip; `OnCalculate` full recompute equals
incremental (bar-by-bar and one pass); recalculation after a history gap equals a fresh run.

## 9. Stages and exit criteria

Each stage is its own stacked PR (or its own repo PR for `degenview/mql`), with tests, docs and
exit criteria; do not start the next stage until the previous exit holds. Labels + assign to the
user, turn on Auto-fix, watch CI (`gh pr checks --watch`), never merge until the user says so, never
cut releases.

**Stage 0 — research and design (this document's source). — DONE 2026-12-23**
Local repo `/Users/nico/Developer/degenview-mql`, pushed to public `degenview/mql` (`main`,
commits `813f79e` + `2adb94a`): GPL-3.0-only LICENSE, README, AGENTS.md, SECURITY.md,
`docs/design.md` (the reference design), `docs/known-differences.md`, `oracle/` and `corpus/`
READMEs, `Cargo.toml`/`src/lib.rs` with the lint gate, `deny.toml`, pinned CI and supply-chain
workflows (CI matrix green on macOS/Linux/Windows; cargo-deny and zizmor green). `docs/design.md`
covers language subset matrix, execution model, series/buffer rules, output model, error-code
model, limits, builtin glossary by stage, sandbox refusals and the measured-gap list.
`Cargo.toml` has `publish = false`; nothing published to crates.io.

**Stage 1 — front end. — DONE 2026-12-23, merged (degenview/mql PR #1, merged `19bfb06`).**
Implemented in `/Users/nico/Developer/degenview-mql`: preprocessor (`#define` object/function/`##`,
`#undef`, `#ifdef`/`#ifndef`/`#else`/`#endif`, `#include` via resolver + source maps, `#property`,
refusals for `#import`/`#resource`/`#pragma` and measured `#if` rejection), lexer, parser with
arena AST/spans/recovery, pretty printer, symbol catalogue, 22 preprocessor + 10 lexer + 9 parser
+ 3 round-trip + 5 fuzz tests; MetaEditor 5.0.0.6416 harness (`oracle/metaeditor-conformance.sh`)
with 23/23 syntax accept/reject agreement. PR CI runs Linux only for now (macOS/Windows removed
per user; to add back at the end). Auto-fix tool not available in this session. Packaging decision
recorded: no crates.io publish until the end.

**Stage 2 — scopes and types. — DONE 2026-12-23, merged (degenview/mql PR #2, merged `92da18d`).**
Implemented `src/scope/mod.rs` (span-keyed bindings, local slots, lexical scopes, class/this,
namespaces, enum members, measured shadowing warnings), `src/check/{table,types,builtins,const_eval,checker}.rs`
(declaration collection, overload resolution incl. templates with explicit/deduced args, string↔number
implicit conversions with warnings, const/references, class access/operators, function pointers,
arrays/initializers, enum constants, constant folding, struct layouts), 17 checker + updated fuzz
tests; semantic conformance corpus (6 semantic-valid, 19 semantic-invalid) and MetaEditor
5.0.0.6416 48/48 accept/reject agreement, first-error line agreement on semantic errors and
warning-line agreement on semantic-valid scripts. Measured findings (`#if`, `0x` warning 36,
class templates accepted despite docs, `Point` collides with built-in, warnings 62/64/93/94, error
198/203/246/256/etc.) recorded in `docs/design.md` §12 and `docs/known-differences.md`. PR CI
Linux-only. Exit criteria met; merged at the user's request.

**Stage 3 — interpreter core and common builtins. — IMPLEMENTED AND MT5-ORACLE VERIFIED 2026-12-23, PR #3 (`stage-3-interpreter`, all CI checks green).**
`src/lower/mod.rs` binds calls/fields to slots/built-in ids; `src/runtime/{value,host,interpreter,builtins}.rs`
implements values, arrays (static vs dynamic, series flag, element defaults), structs, class object handles
with `new`/`delete`/alive checks, function pointers, references, globals/statics, constructors/member
initializer lists, operator overloads, virtual dispatch, limits (`MQL4008`/`MQL4009`), `MQL4001`–`MQL4011`
runtime errors, `_LastError`, outputs and the stage 3 math/string/conversion/array/date-time/common built-ins.
Ran original runtime probes on the logged-in MetaTrader 5 build 6416 terminal on the Windows VM
(`oracle/probes/*.mq5`, `oracle/measurements/probe*.txt`, `journal_print_lines.txt`) and fixed measured
differences: `DoubleToString` half-away/scientific formats, default `Print` thresholds, `PrintFormat` printf
specs, `NormalizeDouble` tolerance, saturating `StringToInteger`/hex/`nan`/`inf` `StringToDouble`, mutating
string built-ins and real string methods, full 140 named colours/`ColorToString`/`StringToColor`, static vs
dynamic array semantics (`ArrayResize` 4007/4011, `ArraySetAsSeries`, `ArrayCopy`, `ArrayBsearch`, `.Size()`),
`TimeToString` flag semantics/`StringToTime` common forms, `StringCompare` ordering, `MathSqrt(-1)` `-nan`, and
removed nonexistent builtins (`TimeDay*`/`TimeYear*`, `PlotIndexGet*`). New `tests/oracle_runtime.rs` pins
measured values; `tests/checker.rs` guards removed names/methods; 91 tests total green, clippy clean. Remaining
approximations are documented in `docs/known-differences.md` (16-decimal `DoubleToString` CRT last digit,
extreme `NormalizeDouble` digits, `StringBufferLen` allocator capacity, odd partial `StringToTime`/`StringToColor`,
unmeasured array ops/terminal runtime error codes, literal-receiver lvalue gap for three methods, stage 4/5
timezones). Confidence 90%.

**Stage 4 — indicator host. — IMPLEMENTED AND ORACLE-VERIFIED 2026-12-23, merged (degenview/mql PR #4, merge `020c112`).**
`src/indicator.rs` extracts `#property indicator_*` metadata; `runtime::host` exposes `Bar`/symbol
data; `runtime::indicator` holds mutable metadata, buffer bindings and handles; `Interpreter`
implements `run_on_init`/`run_on_calculate` (10-array full and 4-arg single-series `OnCalculate`,
buffer resize/zero-fill and oldest-first snapshots)/`run_on_deinit`, dynamic predefined
variables, buffers/plots/indicator property builtins, series/symbol/copy access and initial
built-in handles (`iMA`/`iRSI`/`iATR`/`iMACD`/`iBands`/`iStochastic`/`iADX`/`iCCI`/`iStdDev`/
`iMomentum`/`iOBV`/`iVolumes`/`iSAR`, `CopyBuffer`, `BarsCalculated`, `IndicatorRelease`).
Oracle Stage 4 constants/modes probe corrected period/INDICATOR/PLOT/DRAW/INIT/MODE values and
removed nonexistent constants. `tests/indicator.rs` covers `corpus/valid/indicator_average.mq5`
metadata/buffer values, series/symbol builtins, MA/RSI handles, `OnTimer`/`OnChartEvent` and
event queue, buffer resize protection, original `SmaSample.mq5` buffer fixtures matched against
real MT5 runs on EURUSD H1 (200 bars) and GBPUSD H4 (150 bars), nested `iCustom` execution from
host-supplied source, and a built-in handle fixture against MT5 EURUSD H1 (MA SMA/EMA/SMMA/LWMA,
RSI, ATR, StdDev, Momentum, CCI, Bands, MACD, Stochastic, ADX, OBV, Volumes). Measured fixes:
ATR uses SMA, Bands argument order `(period, shift, deviation, price)`, Stochastic smooths
numerator/denominator separately, ADX uses EMA of `DM/TR` ratios. `CopySeries` reports named
`MQL4007`; `iSAR` standard algorithm unpinned. 99 tests green, PR #4 CI green and merged.

**Stage 4 (remaining original scope):**
`#property indicator_*` metadata, `input`/`input group`, `SetIndexBuffer` with every
`ENUM_INDEXBUFFER_TYPE`, `PlotIndexSet*/PlotIndexGet*`, `IndicatorSet*`, `DRAW_*` types with buffer
counts, `PLOT_*` properties, `EMPTY_VALUE`, `OnCalculate` both forms, incremental recalculation,
`prev_calculated` semantics, first-call/new-bar/live-tick behaviour, `iCustom`. Built-in handles
(`iMA`, `iRSI`, `iATR`, `iMACD`, `iBands`, `iStochastic`, `iADX`, `iCCI`, `iStdDev`, `iMomentum`,
`iOBV`, `iVolumes`, `iSAR`, …, `CopyBuffer`, `BarsCalculated`, `IndicatorRelease`), reusing Pine
`ta` code only if it matches MT5 numbers; where it differs implement MT5's algorithm and note it.
Series access (`CopyRates`, `CopyTime`, `CopyHigh…`, `iHigh`, `iClose`, `iBars`, `iTime`,
`iBarShift`, `SeriesInfoInteger`, `Bars`, `SymbolInfo*`). Exit: compare tool shows buffer values
equal to MT5 within MT5's own printed float tolerance for an own-original corpus of indicators on
several symbols and timeframes.

**Stage 5 — chart objects and app integration. — CRATE CORE IMPLEMENTED 2026-12-23, merged (degenview/mql PR #5, merge `e31ff20`); app integration implemented on `feat/mql5-support` and published engine 0.1.3.**
`runtime::chart` (`ChartObject`/`ChartState`) and `Interpreter::chart_objects()`/`chart_state()`
implement the neutral object model; builtins cover `ObjectCreate/Delete/Find/Name/ObjectsTotal/
ObjectsDeleteAll/Move/Set*/Get*`, `ObjectGetTimeByValue`/`ObjectGetValueByTime`, `ChartID`,
`ChartRedraw`, `ChartWindowFind`, `ChartGet/SetInteger/Double/String`; `RuntimeOutput` adds
`ChartRedraw`, `ChartObjectChanged`, `ChartObjectDeleted`. `tests/chart_objects.rs` covers
lifecycle, duplicates/invalid names, property modifiers, anchor/interpolation, deletion filters,
chart properties and named `MQL7xxx` warnings with neutral fallback for unmapped object
types/properties; 103 tests green, draft PR CI green. **App exit status:** neutral-output mapping,
app/store/Studio/editor/MCP/iCloud integration, changelog, translations and docs page/screenshot
are done; saved MQL5 `Alert()` alerts are supported, MQL5 `.mqh` library scripts are stored, scanned,
synced and resolved as includes, and paired MT5 screenshots were not recorded.

**Stage 5 app integration verification (2026-12-23):** origin/main merged into `feat/mql5-support` (`ed89f13d4`), app-side `iCustom` added (`9a3ebf6e0`, runs a saved indicator snapshot from the script catalog), MQL5 Studio gallery screenshot test added (`b0377ac6e`); full app library suite passed (`9780 passed, 247 ignored`), root and engine clippy clean, i18n/layout/sync/MCP tests passed, changelog check passed. `degenview-mql` 0.1.0 was published to crates.io from signed tag `v0.1.0` (`85fcbe1`), `cargo deny check` passed for the engine, and the temporary `crates/mql` copy was removed; DegenView now pins `degenview-mql = "=0.1.0"` and the app library suite passed `9782 passed, 247 ignored` with clippy/fmt clean. Engine community corpus automation now writes parse/check/lower/run rates and error-code histograms via `MQL_CORPUS_DIR` + `MQL_CORPUS_REPORT`; app tests cover 25-tick live-tick soak, MQL5-vs-Pine SMA parity on 500 bars and synced `.mqh` libraries (`type: "library"` only for MQL5, Pine hashes unchanged). Engine input-metadata/host-state follow-up merged to `degenview/mql` `main` at `4ad88d1`, followed by community corpus report automation and release metadata at `85fcbe1`. User-docs branch `feat/mql5-indicators` pushed to `degenview/docs` with `docs/pine/mql5.md` and `mql5-studio.png` (`90317b9`); main pushes are protected and require a PR.

**MQL5 include and series follow-up (2026-12-23):** `degenview-mql` 0.1.1 (signed tag `v0.1.1`, published to crates.io) adds `Host::custom_indicator_file` include resolution for `iCustom` snapshots and the `SeriesInfoInteger(..., long&)` optional output overload. `degenview-mql` 0.1.2 (signed tag `v0.1.2`) adds the two-bar range clamp for `iSAR`, matching the MT5 fixture from its first reversal after warm-up (bars 7–199). `degenview-mql` 0.1.3 (signed tag `v0.1.3`) implements `CopySeries` with `COPY_RATES_*` flags in `MqlRates` field order, fixes `MqlRates` field indices and copies real volume for `CopyRealVolume`/`iRealVolume` (112 engine tests). DegenView pins `0.1.3`, resolves saved `.mqh` libraries in chart runs and `iCustom` snapshots (including `\` and `/` include paths), exports MQL5 libraries with `.mqh`, and remaps diagnostics from included files to the root `#include` line with `file:line:column` in the message (parse, check and chart runtime errors). App library suite: `9785 passed, 247 ignored`; clippy/fmt/changelog clean. Remaining documented gaps: warm-up offsets near short history starts and paired MT5 screenshots.

**MQL5 saved alerts (2026-12-24):** `PineAlertSnapshot` now carries `language` (serde default Pine) and `execution_identity` includes it. The alert editor compiles MQL5 with frozen `.mqh` libraries into input schema/capabilities, offers the `Alert()` signal with frequency selection, and saves the snapshot's language/libraries; Studio no longer refuses MQL `Create Alert`. `host::mql::alert::MqlAlertRun` owns a per-run interpreter thread (engine interpreter is single-threaded) and `PineSubscriptionHost` runs it on market bars per market/timeframe/input set: initial history, restatements and catch-up gaps are silent, `Alert()` outputs become `AlertCall` events, and the shared route/delivery path applies the chosen frequency (including `Only once` state). Tests cover alert runner warm-up/includes, subscription live-tick and bar-close frequencies, and editor save. App suite `9791 passed, 247 ignored`; clippy/fmt/changelog clean. Remaining documented gaps: warm-up offsets near short history starts and paired MT5 screenshots (plus protected-branch PR merge).

**MQL5 library creation in Studio (2026-12-24):** New Script now offers an MQL5 **Indicator**/**Library** kind choice (existing `Indicator`/`Library`/`Type` interface strings) and creates `.mqh` library scripts through `ScriptStore::create_with_language`, matching the Studio library picker and includes. App suite `9795 passed, 247 ignored` (including MQL alert input/compile-failure and alert identity compatibility coverage).

**Paired screenshots and snapshot export fix (2026-12-24):** Captured the original `PairedEmas` (12/26/50 EMA) indicator on EURUSD H1 in MetaTrader 5 build 6416 and in a DegenView `feat/mql5-support` release build on the Windows VM, both reading the same live MetaTrader 5 terminal feed. Raw images are checked in under `degenview/mql/oracle/screenshots/paired_eurusd_h1_{mt5,degenview}.png` and the docs page shows the side-by-side composite `docs/public/images/pine/mql5-compare.png`. While exporting, found that chart snapshots omitted MQL5 runs because `ChartCard::last_pine_outputs` gathered only Pine outputs; it now merges and orders MQL runs too, with a live-vs-snapshot test (`an_mql5_indicator_snapshots_as_the_live_chart_draws_it`). App suite `9796 passed, 247 ignored`; clippy/fmt/changelog clean. Remaining documented gap: warm-up offsets near short history starts (plus protected-branch PR merge).

**Stage 5 app integration slice (2026-12-23):** `crates/mql` workspace path crate included and
synced from `degenview/mql`; root `Cargo.toml` members/default-members/workspace dependency
updated; `crates/mql/src` listed in `layout_tests.rs` and `MARKET_CRATE_DEPENDENCIES`; app `cargo
check` and layout tests pass; `docs/mql.md` and `AGENTS.md` row added (commits `771151b70`,
`368867d05`). ScriptStore/model language support added (`ScriptLanguage` `.pine`/`.mq5`, `.mq5` compile via `degenview-mql` with mapped diagnostics, duplicate/import/rescan, tests) and sync snapshots/projections carry MQL5 language without changing Pine hashes (sync script tests pass). **Later Stage 5 slice (2026-12-23):** engine input metadata extraction (`InputDefinition`, `InputKind`, `InputDefault`), indicator buffer persistence across incremental `OnCalculate` calls and owned-host interpreter support were added to `crates/mql`; `host::mql` inputs/compiler/chart runner maps buffers to plots/candles/fills/markers, supports mapped chart objects, logs and runtime diagnostics, and routes MQL instances through `ChartCard`; Studio compiles/opens MQL `.mq5`, converts inputs to the Inputs schema, highlights/completes through the engine lexer/catalog (never compiling on keystroke), disables debugger/profiler with explanatory text, and marks saved alerts unsupported; MCP returns/accepts language and routes MCP compilation/input validation through the engine; iCloud snapshot language support was already added; changelog fragment and all-catalog translations added. Remaining: paired MT5 screenshots/docs PR in `degenview/docs`, MQL saved alerts, full app benchmark/soak. App-side `iCustom` runs a saved indicator snapshot from the script catalog, and `.mqh` libraries are now stored/synced/scanned by `ScriptStore`.

**Stage 5 original app scope (implemented except noted limitations):**
`ObjectCreate`/`Object*` family for mapped `ENUM_OBJECT`s and `OBJPROP_*`; unmapped are named
`MQL7xxx` warnings. App integration as in section 7: `.mq5` scripts in store + Studio (language,
editor highlighting/completion from symbol table, Problems, inputs via `pine_studio::inputs`,
legend rows, plot rendering/draw order, alerts, Print in Logs, settings popover), MCP tools,
iCloud ScriptSink, pseudo-locale check, docs PR on `degenview/docs` with screenshots, changelog
fragment, `docs/mql.md` + `AGENTS.md` row, debugger/profiler support added in engine 0.1.10 (0.1.11 fixes debugger
struct inspection) and Studio neutral debug/profiler integration. Exit:
an MQL5 indicator runs on a chart in the real app and is visually indistinguishable from MT5's
drawing in the paired comparison; all above checks pass on scratch HOME; release build GUI test.

**Stage 6 — oracle harness and corpus finish. — IMPLEMENTED 2026-12-23, merged (degenview/mql PR #6, merge `6051bd5`).**

Completed: `tests/corpus_run.rs` runs all original `corpus/valid` scripts/indicators; `tests/community_corpus.rs` scans `MQL_CORPUS_DIR` with small limits without committing community code; `corpus/README.md` holds the corpus/fixture report; stage 3/4 oracle fixtures remain checked in and CI-run without MT5. Community report automation (`MQL_CORPUS_DIR` + `MQL_CORPUS_REPORT`) and the report format are implemented; fetching/indexing third-party sources and an automated MT5 compare tool over those sources require external source access and the Windows VM.

**Original Stage 6 scope:**
Complete helper scripts + compare tool integration, fixtures for every rule/builtin, own corpus
with MT5 expectations, community corpus fetch/index/licence tooling and reports, dual compile/run
checks, fuzz/property suites wired into CI (slow tiers behind feature/env), `MQL_CORPUS_DIR`
documentation. Exit: corpus report published in repo README (parse/check/run rates, failure
histograms); fixtures run in CI without MT5.

**Stage 7 — hardening. — IMPLEMENTED 2026-12-23, merged (degenview/mql PR #7, merge `fa9f32f`); app tests verify incremental live ticks and 500-bar MQL5/Pine parity, with long external soak still non-CI.**

Completed: `ArrayResize` and `StringFill`/`StringInit` honour `Limits::max_memory_bytes` (`-1`/4004 and `false`); `tests/hardening.rs` covers bounds error `MQL4002`, memory limits, instruction limit `MQL4008` and a deterministic 500-bar `indicator_average` pass (109 tests overall; fmt/clippy clean). App-side tests now cover incremental 25-tick updates preserving history and MQL5-vs-Pine SMA parity over 500 bars; a long multi-hour live-market soak remains an external verification.

**Original Stage 7 scope:**
Performance: benchmark against equivalent Pine on the same data; no per-bar allocation in hot
loop; incremental `OnCalculate` linear in new bars. Memory/instruction limits exercised. Fuzzing
at every layer, long-running soak on live ticks, MT5 behaviours on market close and gaps. Exit:
corpus pass rates and known-difference list published in `degenview/mql` README; limits hold;
failures are coded diagnostics; definition of done (section 10) met.

**Stage 8 — Expert Advisors and MQL4 (separate effort, ask before starting).**
`OnTick`, `OnTrade*`, `MqlTradeRequest`/`OrderSend`/`CTrade`/`PositionSelect` mapped to the
existing `strategy::broker` and report; compare the tester's fill model with MT5's Strategy Tester.
MQL4 legacy model (`init`/`start`, old `OrderSend`, `Bars`, `iMA` returning values). Demo only,
never a real broker account, no live trading through scripts.

## 10. Definition of done (first release, stages 0–7)

- `degenview/mql` exists under the org with CI, README (supported subset, known differences, how
  to run the oracle), design doc and known-differences doc.
- MQL5 indicators from the corpus run in DegenView with buffers equal to MT5's and drawings
  matching in paired screenshots, on at least BTCUSDT-like crypto, a forex pair and a stock, over
  several timeframes, including live-updating bars.
- No panic on any input in fuzz runs; limits hold; every failure is a diagnostic with a code;
  unsupported features fail named, never silently.
- App integration, docs PR, changelog fragment, translations and pseudo-locale check done;
  `AGENTS.md` has the new guide row; VM lock released and VM folder cleaned; no release cut.
- Report: what is supported, what is refused and why, corpus numbers, each PR with a confidence
  percentage (excluding CI, provider terms and non-macOS rendering), and what was not verified.

## 11. Known unknowns to measure on MT5 (from the documentation pass)

- `#property indicator_digits/levels/levelvalue` (function-only per docs; test directive
  acceptance), `PLOT_SHOW_LABELS` existence, `#pragma` behaviour, class-template support
  (compiler error 359 contradicts the help index), typedef function-pointer syntax details.
- Per-style buffer order/semantics for `DRAW_BARS`, `DRAW_CANDLES`, `DRAW_FILLING`, `DRAW_ZIGZAG`,
  coloured variants; `EMPTY_VALUE` numeric value and default `PLOT_EMPTY_VALUE` per style;
  interaction of `PLOT_SHIFT`/`PLOT_DRAW_BEGIN`/DataWindow.
- Numeric edge cases: signed integer overflow wrap, integer division by zero at run time vs
  constant (compile error 198), shift counts ≥ width (warning 75), `uint` promotion details,
  double formatting via `Print`/`DoubleToString`/`NormalizeDouble` outside ranges.
- Error model: `_LastError` after successful calls (does success clear it?), error codes not in
  the official table (array out of range, divide by zero, series not ready), which builtins set
  which codes, exact `Copy*`/`BarsCalculated`/`iCustom` behaviour while a child indicator is still
  calculating.
- String internals: UTF-16 code units vs Unicode code points for `StringLen`, indexing,
  `StringSetCharacter` on surrogate pairs, max length behaviour.
- Recalculation triggers: when MT5 resets `prev_calculated` to 0 (history load, gap fill, symbol/
  timeframe change, template apply, tester vs live), non-`rates_total` return conventions.
- Sandbox enforcement details in indicators (whether `Socket*`/`SendMail`/`SendFTP` are blocked at
  compile, load or call time; “Allow DLL imports” gating), MetaEditor CLI details (`/s`, `/log`
  output format, encoding, exit codes, stdout).
- `#include` search order and `.mqh` resolution for app-stored scripts; `_AppliedTo`/input
  selection when changing chart symbols; `iCustom` resolution for saved DegenView scripts.

## 12. Risks and mitigations

- **Scope.** A full MQL5 front end + runtime is large. Mitigation: strict staged gates, own corpus
  driving builtin order, community corpus frequency analysis, EA/MQL4 cut out of stages 0–7.
- **Output mapping.** Pine `VisualOutput` may not express MQL drawing styles; stage 5 has a
  measure-first gate and a documented fallback (shared neutral types) rather than forking the
  renderer.
- **Packaging/pinning.** crates.io publication needs user approval; plan recommends workspace path
  crate until stage 4, publish before stage 5 ships (ask at end of stage 1).
- **Oracle availability.** MT5 only on the shared Windows VM with tight disk and another session's
  lock protocol; design fixtures and the offline corpus path so local/CI work does not depend on
  VM availability, and schedule VM bursts around the lock.
- **Semantic gaps in docs.** Every silent area is listed in section 11 and measured before its
  code is relied on; mismatches go to `docs/known-differences.md` with date/build.
- **App churn.** Touching script storage, Studio, sync, alerts and MCP risks regressions; keep
  language changes additive/backward compatible, layout tests updated, Pine tests unchanged, UI
  work behind scratch-HOME picture checks.

**MQL5 debugger and profiler (2026-12-25):** `degenview-mql` 0.1.10 adds `debug` (source map,
breakpoints/conditions/logpoints/hit rules, stepping, call stack, variables/expansion, read-only
watches/evaluation, runtime-error stops, logs, emitted debug events) and `profile` (region table,
recording runtime, reports, sessions) with interpreter hooks designed alongside the interpreter and
tests covering stepping, conditions, logpoints, errors, pause, expansion, profiles, failures and
inputs. DegenView pins 0.1.11; the Studio's debugger and profiler panels now run both languages
through neutral models/session adapters, hide/disable Pine-only bar controls for MQL5, show
indeterminate MQL5 profile progress, and keep docs, catalogs and changelog translations updated. App
catalog tests and MQL5 Studio debug/profiler tests cover the integration.

**MQL5 debugger/profiler real-app QA (2026-12-25):** Exercised the built app in a scratch HOME
with original MQL5 scripts: gutter breakpoints, condition/hit-rule/logpoint editing, continue,
step over/into/out, call-stack frame selection, variable expansion, watches, console evaluation,
restart/stop, runtime-error stop, profiler ready/stale/rerun/failed/partial and indeterminate
running/cancel states, plus the `en-XA` pseudo-locale. MQL5 hides Step bar and the bar strip; the
runtime-error wording and stale/partial/failed profile states are correct. Fixed two real-app
findings: MQL5 scripts now read as MQL5 (not Pine) in the script picker/detail and library meta, and
a partial single-pass MQL5 profile no longer claims a current bar ("cancelled before the script
finished" / "ran out of time before it finished"); all catalogs updated. App suite: 9816 passed,
247 ignored; fmt, clippy and changelog checks clean.

**MQL5 debugger/profiler Windows VM QA (2026-12-26):** Built and exercised the Windows app in a
scratch `DEGENVIEW_DATA_DIR` on the VM with original MQL5 scripts covering shadowed scopes, static
locals, arrays, nested structs, class methods/`this`, templates, macros, switch, runtime error
through four call-stack frames, invalid syntax, heavy-loop pause, profiler ready/partial/cancel and
instruction-limit timeout, and MQL5 Logs/Problems. Windows shortcuts F5/F6/F10/F11/Shift+F11/F9/Shift+F5/
Ctrl+Shift+F5/Ctrl+Alt+R all worked. Windows QA found and fixed two root-cause bugs: engine 0.1.11
reserves the built-in struct type id (`u32::MAX`) instead of colliding with the first user struct
id 0 (nested struct fields were nameless and failed watches/console/member access); DegenView
clears the debug panel UI drafts/filter/open breakpoint editor on script switch, and MQL5 uses
language-aware breakpoint hints, logpoint placeholder and Logs onboarding (Print/Comment/Alert)
instead of Pine copy. Engine tests, catalogs, full app tests and release 0.1.11 published/pinned.
