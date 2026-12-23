# DegenView MQL5 engine — design

Status: stage 0 design, 2026-12-23. This document is the reference for what `degenview-mql`
accepts, refuses, computes and emits, and for what still has to be measured on MetaTrader 5
(MT5). Sections marked **[documented]** come from the official MQL5 reference and MetaEditor
help; **[to measure]** means the documentation is silent, ambiguous or contradicted and MT5 is
the oracle. The measured results replace those notes as stages land, and disagreements are
recorded in [known-differences.md](known-differences.md).

This is a clean-room implementation: only the public behaviour of MQL5 is reproduced. No
MetaQuotes documentation text, example code or Standard Library source is copied into this
repository. All scripts in `corpus/` and `oracle/` are original.

## 1. Sources

- MQL5 reference: <https://www.mql5.com/en/docs> (language basics, types, variables, functions,
  operators, preprocessor, OOP, namespaces, event handlers, custom indicators, timeseries,
  technical indicators, chart and object functions, conversion/math/string/array/date/common
  functions, runtime errors and compiler errors/warnings).
- MQL5 Book: <https://www.mql5.com/en/book/intro> (execution model, `OnCalculate`, buffers).
- Migration guide: <https://www.mql5.com/en/docs/migration> (MQL4 differences; MQL4 is stage 8).
- MetaEditor compilation and command line:
  <https://www.metatrader5.com/en/metaeditor/help/development/compile>,
  <https://www.metatrader5.com/en/metaeditor/help/beginning/integration_ide>.
- Oracle: local Windows VM with MetaTrader 5 and MetaEditor (see §12).

## 2. Architecture and crate boundary

```text
source (.mq5/.mqh) + include resolver
        │
        ▼
preprocessor ──► tokens (with expansion source map)
        │
        ▼
lexer ──► parser (recovery, arena AST, spans) ──► pretty-printer
        │
        ▼
scope resolution (one pass; Bindings keyed by source spans, slots)
        │
        ▼
type checker (conversions, overloads, templates, classes, enums, constant folding)
        │
        ▼
lowering ──► compact IR (slot-addressed, no run-time name lookup)
        │
        ▼
bounded interpreter  ──► neutral outputs (plots, objects, alerts, logs, comments)
        ▲
        │  Host trait: bars/series, symbol/timeframe, clock, indicator requests, output sink
```

The crate is pure: no `egui`, no filesystem, no network, no process or ambient clock, no
translated text. Time, bars, symbol properties and indicator requests arrive through the host
trait. This keeps it testable on every platform and allows DegenView to run it on its worker
threads.

Public surface (final names fixed in stage 1):

| Item | Purpose |
| --- | --- |
| `parse(source, files, limits)` | Preprocess, lex and parse to an AST plus diagnostics (recoverable, usable partial tree). |
| `check(tree, kind)` | Scope resolution, type checking, constant folding; returns a checked program and diagnostics. |
| `compile(source, config, files)` | Convenience pipeline producing a `CompiledProgram` (metadata, symbol catalogue, IR, diagnostics). |
| `CompiledProgram` / `Instance` | `on_init`, `on_calculate` (both documented forms), `on_deinit`, events; yields an output batch and diagnostics per call. |
| `Host` | Series/symbol/timeframe/clock access, indicator instance requests, output sink. |
| `Diagnostic`, `Severity`, `Span`, `Code` | Stable diagnostics (see §3). |
| `symbols::SymbolCatalog` | Keywords, builtin functions/constants, enums, declared names; feeds the editor's highlighting and completion without compiling. |

The crate declares these lints for non-test code: `unused_must_use` (as `deny`), plus clippy
`let_underscore_must_use`, `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, and
`unsafe_code = "forbid"`. Every result that matters is `#[must_use]`. Tests may use `unwrap`
etc.; the interpreter never panics on any script text (§11).

## 3. Diagnostics

Severity is `Error`, `Warning`, `Info` or `Hint`. Every diagnostic carries a stable code, a
severity, a source span (file, line, column, end), a message and optional notes/help. Codes are
frozen once used:

| Range | Meaning |
| --- | --- |
| `MQL1xxx` | Lexical, preprocessing and source-mapping errors (bad literal, unterminated comment/string, bad directive, include not found, macro arity, source too large). |
| `MQL2xxx` | Syntax errors (unexpected token, missing `;`/`)`/`}`, bad declaration/statement/expression grammar, recovery notes). |
| `MQL3xxx` | Semantic/compile errors (unknown name/type/function, wrong arguments, no matching overload, type mismatch, invalid conversion, const violation, duplicate declaration, missing/incorrect event handler, unsupported construct in this program kind). |
| `MQL4xxx` | Runtime errors (invalid handle, array bounds, division by zero, null/invalid object pointer, limit/deadline exceeded, unsupported operation reached at run time). |
| `MQL7xxx` | Unsupported-feature diagnostics: a named warning with documented fallback, or an error when the feature is refused. Never silent. |
| `MQL9xxx` | Internal invariant violations. Must never escape in a release build; tests and fuzzing assert zero. |

Recovery requirements: lexer/preprocessor report every lexical problem it can and still hand
tokens on; the parser synchronises at statement/declaration boundaries so one file yields
several diagnostics and a partial AST the editor can use. Diagnostics from macro expansions and
included files point at the original file, line and column through the source map.

Conformance goal: for checked-in conformance scripts, our accept/reject and each diagnostic's
kind, line and column match MetaEditor's `/compile` results (message text is our own wording and
may differ); every difference is recorded in [known-differences.md](known-differences.md).

## 4. Language subset matrix

**Status:** `S<n>` = supported from stage n; `R` = refused with a named diagnostic; `W` =
accepted with a named warning and a documented fallback; `L` = later (stage 8, EAs/MQL4).
Reason is shown for every `R`/`W` and for deferred items.

### 4.1 Program kinds

| Feature | Status | Notes |
| --- | --- | --- |
| Custom indicator (`#property indicator_*`, `OnInit`, `OnCalculate`, `OnDeinit`) | S4 | Primary target. |
| Indicator with `OnTimer`/`OnChartEvent` | S4/S5 | Driven by the host; timer/event scheduling is host-owned. |
| Expert Advisor (`OnTick`, `OnTrade*`, trading) | L (S8) | Refused before S8 (`MQL3xxx`: program kind not supported). |
| MQL4 indicator (`init`/`start`, MQL4 runtime) | L (S8) | Refused (`MQL3xxx`: MQL4 not supported). |
| Library (`.mqh`) | S1 | Included sources, not standalone programs. |

### 4.2 Lexical and preprocessor

| Feature | Status | Reason / notes |
| --- | --- | --- |
| `//` line and `/* */` block comments | S1 | Nested/termination rules measured. |
| Identifiers, keywords, numeric/string/char/date/color literals | S1 | Literal forms in §6. |
| `#define` object-like and function-like macros (≤8 parameters) | S1 | `##` token paste, `\` line continuation, `#undef`. |
| `#ifdef`, `#ifndef`, `#else`, `#endif` (nested) | S1 | Measured on MetaEditor 5.0.0.6416 (2026-12-23). |
| `#if`, `#elif`, `defined(...)` | R | Measured on MetaEditor 5.0.0.6416 (2026-12-23): `#if` answers error 109 "invalid preprocessor command". Refused here with `MQL1002` like MT5; the reference lists no `#if`. |
| Predefined macros (`__MQL5__`, `_DEBUG`, `_RELEASE`, `__FILE__`, `__LINE__`, `__FUNCTION__`, `__FUNCSIG__`, `__DATE__`, `__DATETIME__`, `__MQLBUILD__`) | S1 | Values and expansion timing measured. |
| `#include "file"` / `#include <file>` | S1 | Resolved by the host's virtual file resolver; source map retained. Search order measured. |
| `#property` | S1 parse, S4/S5 semantics | Indicator/chart properties in §9; directives inside included files are ignored (documented). Supported/deprecated names measured. |
| `#import` (DLL/EX5) | R | `MQL7001` compile error: external code is never loaded. |
| `#resource` | R | `MQL7005` compile error: scripts cannot embed or read files. |
| `#pragma` / unknown directives | R | `MQL100x` lexical error unless MT5 proves a supported directive is needed. |

### 4.3 Types, declarations and expressions

| Feature | Status | Reason / notes |
| --- | --- | --- |
| `bool`, `char`, `uchar`, `short`, `ushort`, `int`, `uint`, `long`, `ulong` | S1–S3 | Widths and conversions in §6. |
| `float`, `double` | S1–S3 | IEEE 754; formatting measured. |
| `string` | S1–S3 | Unicode; indexing/`StringLen` width measured (UTF-16 code units or code points). |
| `datetime`, `color` | S1–S3 | 64-bit seconds since 1970-01-01; colour as integer RGB bytes. |
| `enum` (including built-in enums) | S1–S3 | Integer-backed; member names and values. |
| `struct`, `class` | S1–S3 | Value structs; class objects by pointer with `new`/`delete`. |
| Inheritance, `virtual`/`override`/`final`, `this`, abstract classes/interfaces, `dynamic_cast` | S1–S3 | Single inheritance, as documented. `virtual` only on classes. |
| Constructors/destructors, copy constructors, member access specifiers | S1–S3 | Invocation order measured. |
| Operator overloading (`operator@`) | S2/S3 | Only the documented allowed operator set; edge cases measured. |
| Static members, `const` methods, `const`/`&` parameters | S1–S3 | `const` object cannot call non-const methods. |
| Function overloading, default parameters (trailing), references `&` | S1–S2 | Resolution order documented in §7. |
| Function templates (≤8 template parameters, explicit overloads) | S1–S2 | Templates cannot be `virtual`. |
| Class templates | S1–S2 | Measured on MetaEditor 5.0.0.6416 (2026-12-23): a template class compiles cleanly despite reference error 359. Accepted; template parameters are permissive placeholders in stage 2 (no per-instantiation validation yet). |
| Typedef function pointers | S1–S3 | Exact declaration syntax measured; pointers to methods are unsupported (documented error 386). |
| Namespaces, nested namespaces, `::` | S1–S3 | Global `::` qualification. |
| `static`, `const`, `input`, `input group`, `sinput`, `extern` | S1–S3 | Inputs are read-only and set before `OnInit`; complex/array inputs are compile errors. |
| Static and dynamic arrays (up to 4 dimensions), `ArraySetAsSeries` | S1–S3 | §8. |
| Control flow: `if`/`else`, `switch`, `for`, `while`, `do…while`, `break`, `continue`, `return` | S1–S3 | |
| Operators: arithmetic, comparison, logical, bitwise, shift, ternary, casts, assignment, `++`/`--`, `[]`, `.`, `::` | S1–S3 | Integer division truncates toward zero (documented); overflow and division by zero measured. |
| Literals: decimal/hex/binary integers, floats, strings with escapes and adjacent concatenation, chars, `D'…'`, `C'…'`, `NULL`, `true`/`false` | S1–S3 | Non-documented escape/date forms measured. |
| Object/array values returned from functions | S3 | Arrays cannot be returned; objects returned need a copy constructor (documented). |

### 4.4 Standard library and built-ins

| Feature | Status | Reason / notes |
| --- | --- | --- |
| Math, string, conversion, array, date/time, common (`Print`, `Alert`, `Comment`), error state | S3 | Glossary in §13. |
| Indicator buffers, plots, properties, built-in indicator handles, series access, symbol info | S4 | §8–§10 and §13. |
| Chart objects and chart queries/writes | S5 | Subset mapped to DegenView drawings; others `MQL7xxx` (§10, §13). |
| File functions (`FileOpen`, `FileRead*`, `FileWrite*`, `FileDelete`, …) | R | `MQL7002`: scripts never touch the user's disk or the terminal's files. |
| Network: `WebRequest`, `Socket*`, `SendMail`, `SendFTP`, `SendNotification` | R | `MQL7003`: no network or external messaging. |
| Blocking/UI/process calls: `Sleep`, `MessageBox`, `PlaySound` | R | `MQL7004`: no blocking or system UI; chart redraws are host-driven. |
| Trading functions (`OrderSend`, `CTrade`, …) in indicator mode | R | `MQL3xxx`: indicators are analytical; trading is stage 8 only. |
| Standard Library `.mqh` classes (`CTrade`, `CArray*`, `CList*`, …) | L | Not bundled or copied. Only the built-in language and functions are implemented; scripts including library files resolve them only if the user supplies the `.mqh` source (never from MetaQuotes' tree). |
| Any MQL5 built-in that exists in MT5 but is not implemented yet | R | `MQL7xxx` error naming the function; added by corpus frequency (stage 6). |

### 4.5 Sandbox and determinism

- Scripts get no file system, no network, no DLL/EX5 loading, no process or shell access, no
  clipboard, no notifications and no message boxes. Anything not listed as supported is refused
  with a diagnostic, never ignored.
- The only state a script can affect is its own indicator instance, its buffers/plots, chart
  objects on its chart (through the output sink), `Alert` and `Print`/`Comment` outputs.
- The host supplies the clock, all series data and identifier handles. The same host inputs
  produce the same outputs (deterministic); RNG is seeded from a host-provided seed.

## 5. Program lifecycle and execution model

### 5.1 Lifecycle

1. **Compile and instantiate.** Preprocess, parse, resolve, check, lower. The host binds
   buffers and creates the instance.
2. **`OnInit`.** Called once. Returns `INIT_SUCCEEDED` (0) or a failure code; a failed init
   runs deinit/unload with `REASON_INITFAILED` and reports diagnostics. Indicator handles and
   buffers are normally created here (documented recommendation), though the runtime checks
   buffers at calculation time too.
3. **`OnCalculate`.** Called when the host asks for a calculation:
   - **Full form** (7 or 9 arguments): `rates_total`, `prev_calculated`, `time[]`, `open[]`,
     `high[]`, `low[]`, `close[]`, `tick_volume[]`, `volume[]`, `spread[]` (the 9-argument form
     adds real volume). The current-form signature is the 7-array OHLCV + spread form with
     `tick_volume` and real `volume`.
   - **Single-series form**: `rates_total`, `prev_calculated`, `begin`, `const double &price[]`.
     The host supplies the applied price (default `PRICE_CLOSE` or the
     `indicator_applied_price` property; `_AppliedTo` names the source).
   - On the very first call `prev_calculated` is 0. The return value becomes the next call's
     `prev_calculated`. Returning 0 requests a full recalculation on the next call and shows
     nothing in the DataWindow. A normal return is `rates_total`.
   - Incremental scripts start their loop at `prev_calculated - 1` (to recompute the last,
     still-changing bar) or at 0, guard `rates_total` and handle `IsStopped()`.
4. **Deinit.** `OnDeinit(reason)` with the documented reason code (`REASON_PROGRAM`,
   `REASON_REMOVE`, `REASON_RECOMPILE`, `REASON_CHARTCHANGE`, `REASON_CHARTCLOSE`,
   `REASON_PARAMETERS`, `REASON_ACCOUNT`, `REASON_TEMPLATE`, `REASON_INITFAILED`,
   `REASON_CLOSE`); `_UninitReason` and `UninitializeReason()` reflect it. Handles are released
   and chart objects created by the script are removed when the indicator is removed.
5. **Events (stage 4/5).** `OnTimer` from host timer ticks (`EventSetTimer`,
   `EventSetMillisecondTimer`, `EventKillTimer`, one timer per program), and `OnChartEvent`
   with `CHARTEVENT_*` ids and `lparam`/`dparam`/`sparam`. Custom events (`EventChartCustom`,
   `CHARTEVENT_CUSTOM + n`) are delivered by the host; callback and chart-object events only
   where DegenView can supply them. Unsupported event sources stay inactive and documented.
6. **Expert Advisors (stage 8).** `OnTick`, `OnTrade*`, `OnTradeTransaction` and trading are
   not part of stages 0–7.

### 5.2 Host-driven recalculation

- **First calculation:** `prev_calculated = 0`; all buffers sized to `rates_total` (host owns
  allocation, scripts cannot resize indicator buffers).
- **New bar:** host extends series by one bar and calls `OnCalculate` with the last returned
  `prev_calculated`; scripts typically recompute the previous and current bar.
- **Live tick on the forming bar:** the forming bar's OHLCV changes; host recomputes the
  current bar (same `prev_calculated` convention as MT5) and replaces that bar's buffer values.
  A failed/aborted run leaves the last complete output.
- **Full recalculation:** history rewritten/extended backwards, gap filled, symbol/timeframe or
  inputs changed, or the script returned 0/short value → `prev_calculated = 0`.
- **Return value handling:** the host stores the script's returned value as the next
  `prev_calculated`; if it is not `rates_total`, the host recomputes from the lower of returned
  and `rates_total` on the next call. Exact MT5 treatment of odd return values is measured
  (§14).
- **Cancellation/limits:** `IsStopped()` reflects host cancellation; instruction, memory and
  deadline checks stop the script with a clear diagnostic and leave the previous valid buffers.

## 6. Types, literals, conversions and formatting

**[documented]**

- Integer widths: `char` −128…127, `uchar` 0…255, `short` −32768…32767, `ushort` 0…65535,
  `int`/`uint` 32-bit, `long`/`ulong` 64-bit. `bool` is true/false. `float` is 32-bit IEEE 754,
  `double` 64-bit. `datetime` is 64-bit unsigned seconds since 1970-01-01 (documented range
  1970–3000). `color` is 4 bytes with an ignored byte and B/G/R components; integer form is
  `0x00BBGGRR` (red in the low byte). `string` is Unicode.
- Integer literals: decimal, `0x` hex, `B'…'` binary. Float literals: decimal point/exponent.
  Character literals: single quotes, escapes, values 0…65535, type `ushort`. String literals:
  double quotes, escapes, adjacent-literal concatenation, `NULL` becomes an empty string. Date
  literals `D'yyyy.mm.dd hh:mi:ss'` (incomplete date warns). Colour literals `C'r,g,b'` or
  `C'0xBB,0xGG,0xRR'`.
- Promotion: `char`/`uchar`/`short`/`ushort` promote to `int`; mixed arithmetic converts to the
  higher-priority operand; `string` has the highest simple-type priority so mixed `+`
  concatenates. Integer division truncates toward zero (`1/2 == 0`). `MathRound` rounds,
  `MathMod` returns the real remainder with the dividend's sign. Casts: float→int truncates;
  out-of-range integer casts wrap to the target width; `long`/`ulong`→`double` loses precision
  beyond 53 bits. Constant division by zero is a compile error (MT5 code 198).
- Implicit `string` ↔ number conversions are accepted with warnings (measured MetaEditor
  5.0.0.6416: `int x = "42";` warning 93, `string s = 7;` warning 94, and `int f(){return
  "text";}` compiles with warning 93). Our checker allows them implicitly and reports `MQL3104`
  warnings at the conversion expression. Numeric narrowing also converts implicitly in
  MetaEditor (warnings such as 43 are not yet emitted here).
- `NormalizeDouble(value, digits)` accepts digits 0…8. `DoubleToString(value, digits)`: fixed
  for 0…16 digits, scientific for −1…−16 (other values fall back to 8). `Print` of a double
  exposes the underlying double; explicit formatting is recommended. `MathIsValidNumber`
  detects NaN/Inf.

**[to measure]** signed overflow behaviour (wrap vs other), integer division by zero at run
time (diagnostic vs value), shift counts ≥ width, `uint` promotion corners, exact
`DoubleToString`/`Print`/`NormalizeDouble` output and rounding, datetime string formats,
string UTF-16 vs code-point semantics and the 65534/65535 length limits, float precision in
mixed expressions. Stage 3 measures each on MT5 and records the result.

## 7. Scoping and names

- **Separate resolve pass.** Names are resolved once after parsing into bindings keyed by
  source spans (like DegenView's Pine pass). The interpreter executes slot-addressed IR; it
  never looks up a name by string at run time.
- **Lexical scopes.** Block scopes with shadowing; function parameters; locals shadowing
  globals and outer locals; static locals; the `this` receiver and class members; namespace
  and class/struct/enum member namespaces; typedef/type names; global scope and `::`.
- **Resolution order:** block locals → enclosing blocks in order → function parameters →
  members (with `this`) → class/base members → file globals → namespaces/imported namespaces →
  builtin functions, predefined variables and constants. Function overloading is resolved by
  the type checker (exact match, then class methods → base-class methods → free functions, as
  documented).
- **Shadowing** is reported the way MetaEditor reports it. Measured on MetaEditor
  5.0.0.6416 (2026-12-23): hiding a global variable warns (code 62) from locals, inner blocks
  and parameters; hiding a predefined variable warns (code 64, e.g. `_Digits`); hiding an outer
  local by another local produces no warning; a local named like the built-in function
  `Period` produces no warning. Our warnings `MQL3102`/`MQL3103` fire on those rules at the
  declarator span; warning code names and wording are our own scheme.
- Name lookup never depends on the runtime environment; the symbol catalogue for the editor is
  derived from the same declarations.

## 8. Arrays and series rules

**[documented]**

- Static arrays `T a[N]` and dynamic `T a[]`, up to 4 dimensions, 0-based. Dynamic arrays
  are freed at scope exit and passed by reference (they are "dynamic array objects"); fixed
  arrays and structs are passed by reference with `&` where the language allows.
- Dynamic arrays grow with `ArrayResize(array, new_size, reserve)`, which returns the new
  element count or −1; total elements cannot exceed 2,147,483,647. `ArrayFree` resets one.
  `ArrayIsSeries` is true only for dynamic one-dimensional arrays flagged as series.
- `ArraySetAsSeries(array, flag)` makes index 0 the newest element for dynamic non-multidim
  arrays; `ArrayGetAsSeries` queries it. Input arrays of `OnCalculate` and indicator buffers
  are **not** guaranteed to be series-indexed; scripts call `ArraySetAsSeries` explicitly.
  Binding via `SetIndexBuffer` resets the array to common (non-series) indexing.
- `Copy*` series functions write results oldest-at-start in memory. The target's series flag
  changes which physical element is index 0 for the script, not the order in memory:
  with series indexing, `out[0]` is the newest copied value; without it, `out[0]` is the oldest.
  Position-based calls use 0 = current bar; date-based calls use `(start_time, count)` or
  `(start_time, stop_time)`. Return is the copied count, or −1/0 on failure/not-ready.
- Indexing outside an array is a critical run-time error in MT5 that stops the program; our
  runtime reports a named `MQL4xxx` error and stops the instance cleanly (never a panic).
- `ArrayInsert`, `ArrayRemove`, `ArrayReverse`, `ArraySwap`, `ArrayCopy`, `ArraySort`,
  `ArrayBsearch`, `ArrayMaximum`, `ArrayMinimum`, `ArrayFill`, `ArrayInitialize` follow their
  documented parameter and return contracts.

**[to measure]** multi-dimensional array memory layout and copying, `ArrayResize` failure side
effects, sorting stability/NaN order, `ArrayMaximum`/`ArrayMinimum` direction, series-flag
behaviour of `ArraySort`, target series flags after `Copy*` errors, and exact index 0 mapping
for date ranges.

## 9. Indicator buffers, plots and properties

### 9.1 Binding

`SetIndexBuffer(index, array, ENUM_INDEXBUFFER_TYPE)`:

| Type | Role |
| --- | --- |
| `INDICATOR_DATA` | A plotted data buffer. |
| `INDICATOR_COLOR_INDEX` | Colour-index buffer for the preceding coloured plot; values index the plot's colour list (up to 64 colours). |
| `INDICATOR_CALCULATIONS` | Working buffer not drawn. |

The buffer must be a one-dimensional dynamic `double` array; `index` is below the declared
buffer count; buffers are resized by the host and cannot be resized by the script. Binding
clears the series flag. Colour buffers must be bound immediately after their plot's data
buffer(s).

### 9.2 Draw types and buffer counts **[documented]**

| `ENUM_DRAW_TYPE` | Data buffers | Colour-index buffers |
| --- | --- | --- |
| `DRAW_NONE`, `DRAW_LINE`, `DRAW_SECTION`, `DRAW_HISTOGRAM`, `DRAW_ARROW` | 1 | 0 |
| `DRAW_HISTOGRAM2`, `DRAW_ZIGZAG`, `DRAW_FILLING` | 2 | 0 |
| `DRAW_BARS`, `DRAW_CANDLES` | 4 | 0 |
| `DRAW_COLOR_LINE`, `DRAW_COLOR_SECTION`, `DRAW_COLOR_HISTOGRAM`, `DRAW_COLOR_ARROW` | 1 | 1 |
| `DRAW_COLOR_HISTOGRAM2`, `DRAW_COLOR_ZIGZAG` | 2 | 1 |
| `DRAW_COLOR_BARS`, `DRAW_COLOR_CANDLES` | 4 | 1 |

**To measure:** the semantic order of the buffers for multi-buffer styles (`BARS`, `CANDLES`,
`FILLING`, `ZIGZAG`) and the exact geometry each style draws. Stage 4 measures them on MT5
before implementing the renderer mapping.

### 9.3 Plot and indicator properties **[documented]**

`PlotIndexSetInteger/Double/String(plot, property, …)` and `PlotIndexGet*` take 0-based plot
indices (whereas `#property indicator_typeN/colorN/…` use 1-based N):

- Integer: `PLOT_DRAW_TYPE`, `PLOT_LINE_COLOR`, `PLOT_COLOR_INDEXES` (colour count),
  `PLOT_LINE_STYLE` (solid/dash/dot/dashdot/dashdotdot; effective for width 0/1),
  `PLOT_LINE_WIDTH`, `PLOT_ARROW` (Wingdings code for `DRAW_ARROW`), `PLOT_ARROW_SHIFT`,
  `PLOT_SHIFT` (bars), `PLOT_DRAW_BEGIN` (initial bars omitted from drawing and DataWindow),
  `PLOT_SHOW_DATA`.
- Double: `PLOT_EMPTY_VALUE` (value whose bars are not drawn; commonly used for warm-up bars).
- String: `PLOT_LABEL` (series name; `;` separates names for multi-buffer styles).
- `PlotIndexSetInteger(plot, PLOT_LINE_COLOR, color)` sets one colour;
  `PlotIndexSetInteger(plot, PLOT_LINE_COLOR, index, color)` sets colour `index`;
  `indicator_colorN` accepts a comma-separated colour list.
- `#property` indicator selection: `indicator_chart_window` or `indicator_separate_window`
  (one is required; missing one warns), `indicator_buffers`, `indicator_plots`,
  `indicator_applied_price`, `indicator_minimum`, `indicator_maximum`, `indicator_height`,
  `indicator_labelN`, `indicator_colorN`, `indicator_widthN`, `indicator_styleN`,
  `indicator_typeN`, `indicator_levelN`, indicator level colour/width/style, and general
  `version`, `description` (repeatable), `copyright`, `link`, `icon`, `stacksize`, `library`.
  Properties inside included files are ignored. `indicator_digits`, `indicator_levels` and
  `indicator_levelvalue` are not documented as directives; `IndicatorSetInteger/Double/String`
  sets accuracy (`INDICATOR_DIGITS`), level count/values/colours/styles/widths and short name.
- `EMPTY_VALUE` marks a bar with no value; `PLOT_EMPTY_VALUE` can override the sentinel.

**To measure:** numeric `EMPTY_VALUE`, per-style default `PLOT_EMPTY_VALUE`, interaction of
`PLOT_SHIFT`/`PLOT_DRAW_BEGIN`/`PLOT_SHOW_DATA`, `indicator_levels` and `PLOT_SHOW_LABELS`
existence, buffer-count mismatch warnings and what happens when a colour buffer is missing.

## 10. Output model

The crate produces neutral values; DegenView's adapter maps them to its chart renderer (the
mapping choice is made in the stage 5 app PR and stated there: either directly onto existing
Pine visual/drawing types or via a shared renderer-neutral layer — never a forked renderer).

- **Chart metadata:** overlay vs separate window, fixed minimum/maximum, height in a separate
  window, digits/precision, short name, levels with value/colour/width/style.
- **Plots:** plot index; draw type; data-buffer indices; colour list or per-bar colour index;
  width, line style, shift, draw-begin, arrow code/shift, empty value, label(s), show-data;
  per-bar values with explicit gaps (`NONE`), never a bare NaN sentinel leaking to the UI.
- **Chart objects:** name, `ENUM_OBJECT`, anchor points (time/price or x/y pixels), mapped
  properties, z-order, and a redraw/revision marker. The host validates names (unique up to 63
  characters) and anchors.
- **Events:** alert events (`Alert`), print log lines (`Print`, `PrintFormat`) with message
  and source location/time, and chart comments (`Comment`).
- **Diagnostics:** compile/run diagnostics are separate from outputs and always carry codes.

Object mapping (stage 5, decided per object after measuring): `OBJ_HLINE`, `OBJ_VLINE`,
`OBJ_TREND`, `OBJ_RECTANGLE`, `OBJ_TEXT`, `OBJ_LABEL`, `OBJ_ARROW_UP`, `OBJ_ARROW_DOWN`,
`OBJ_ARROW`/arrow buy/sell variants, `OBJ_FIBO`, `OBJ_CHANNEL`, `OBJ_TRIANGLE`, `OBJ_ELLIPSE`.
Every `OBJPROP_*` that cannot be represented emits `MQL7xxx` with the object and property name;
unlisted object types are refused or warned with a named diagnostic, never dropped silently.

Chart functions: `ObjectCreate` and the `Object*` family, `ChartRedraw`, `ChartID`,
`ChartWindowFind`, `ChartGet*` and `ChartSet*` only for properties DegenView can map;
`ChartScreenShot`, `ChartOpen`/`ChartClose`/`ChartApplyTemplate`/`ChartNavigate` and similar
are refused with `MQL7xxx` (the app owns windows and screenshots).

## 11. Error model, limits and safety

### 11.1 `_LastError` state **[documented]**

- `_LastError` is a predefined integer variable; `GetLastError()` returns it without clearing
  it; `ResetLastError()` sets it to 0; `SetUserError(code)` writes a user-defined error code.
- Many built-ins document failure return values and error codes. Success is not documented to
  clear `_LastError`, so callers reset before a sensitive sequence and check only after a
  documented failure return. Our runtime keeps the same model: built-ins set/leave the error
  state per MT5-measured behaviour; success does not blindly clear it. The full table of
  implemented built-ins' success/failure values and error codes is part of the stage 3/4
  tests and the measured fixture set.
- Documented code families: 4001–4025 (memory, parameters, array, type, handle, objects),
  4101–4116 (chart), 4201–4205 (objects), 4301–4306 (market/symbol), 4401–4407 (history/series,
  buffer size), 4601–4603 (indicator property/buffer), 4801–4812 (indicator handles/parameters),
  5001–5063 (files — refused here), 5200–5275 (network — refused here). Common values include
  `ERR_NOT_ENOUGH_MEMORY` 4004, `ERR_INVALID_HANDLE` 4024, `ERR_HISTORY_NOT_FOUND` 4401,
  `ERR_INDICATOR_CANNOT_CREATE` 4802. `ERR_ARRAY_INDEX_OUT_OF_RANGE`,
  `ERR_DIVIDE_BY_ZERO`/`ERR_SERIES_NOT_AVAILABLE` do not appear in the official table; their
  actual codes are measured.
- A script that ignores a failure must behave as in MT5: failed calls return their documented
  failure value (`false`, `-1`, `INVALID_HANDLE`, `0`, `EMPTY_VALUE`, …) and execution
  continues, never aborting with a host panic.

### 11.2 Resource limits

Every execution is bounded. Limits are configurable by the host and fixed in the compiled
program's metadata for reporting:

| Limit | Default (stage 4, may be tuned by benchmark) | Diagnostic |
| --- | --- | --- |
| Source bytes | 1 MiB per file; include depth 32; include count 256; macro expansion cap | `MQL10xx` |
| Tokens / AST nodes | 200,000 tokens, 100,000 AST nodes per file | `MQL10xx`/`MQL20xx` |
| Instructions | 50,000,000 per `OnCalculate` call (configurable), checked every loop/back-edge and call | `MQL4xxx` |
| Wall-clock deadline | host-provided (e.g. 10 s per call) | `MQL4xxx` |
| Call depth | 128 frames; 64 template depth | `MQL4xxx` |
| Memory | 64 MiB per instance for arrays/strings/objects; string ≤ 65,534 chars (measured); arrays ≤ 2,147,483,647 elements and 4 dimensions | `MQL4xxx` |
| Outputs | bounded plots/buffers (declared count ≤ 512), objects, alerts and log lines per call; excess produces a diagnostic | `MQL4xxx`/`MQL7xxx` |

A limit hit stops the current call cleanly with a coded diagnostic; the host keeps the last
valid complete output and reports the error on the instance. No per-bar heap allocation in the
hot path is a stage 7 requirement; incremental calculation is linear in new bars.

### 11.3 Panic freedom

The interpreter, parser, preprocessor, checker and builtins never panic on any input. The
crate lint gate denies `unwrap`, `expect`, `panic`, indexing and ignored results outside tests;
fuzzing (cargo-fuzz or proptest) covers every layer from stage 1 onward. `MQL9xxx` internal
errors are bugs caught by tests and fuzzing, not a runtime path.

## 12. Oracle harness and corpus

**Windows VM.** UTM Windows VM reachable as `ssh nico@192.168.64.7` with key
`~/.ssh/kali_ed25519`; SSH command chaining uses `&` (not `;`). GUI automation uses the
scheduled-task PowerShell agent recipe. Coordinate through `C:\dv\VM-LOCK.txt` (write
`session | what | start`; wait if under 90 minutes old; delete afterwards), work only in this
project's folder (`C:\dv\mql\` or `C:\Users\nico\mql\`), never touch another session's files,
and avoid reserved Windows device names. Disk is tight (~4 GB free): MetaTrader data stays
lean; DegenView is not built on the VM. Demo account only; never real credentials.

**MT5 setup.** Install MetaTrader 5 and MetaEditor (free) on the VM, record versions/builds.
All measurements record date, MT5 build, symbol, timeframe and inputs.

**Original oracle helpers in `oracle/`:**

| Script | Output |
| --- | --- |
| `ExportBars.mq5` | `CopyRates` window (time, OHLC, tick/real volume, spread) as CSV for DegenView's custom data source (identical candles for both applications). |
| `DumpBuffers.mq5` | Attaches an indicator with `iCustom`, reads every buffer via `CopyBuffer`, writes CSV (bar time, buffer index, value, empty marker). |
| `DumpObjects.mq5` | Iterates `ObjectsTotal`/`ObjectName`, writes every `OBJPROP_*` and anchor time/price as CSV. |
| `PlotStyle.mq5` | `PlotIndexGet*` and indicator parameters, confirming what `#property`/`PlotIndexSet*` produced; helper semantics verified against the reference first. |
| `Shot.mq5` | `ChartScreenShot` at a fixed chart size, symbol, timeframe, scale and window. |

**Compile conformance.** `metaeditor64.exe /compile:"<file>" /include:"<MQL5 dir>"
/log:"<log>"` over the conformance corpus; compare accept/reject (stage 1) and diagnostic kind,
line, column and message class (stage 2); record MetaEditor version. The harness lives in
`oracle/metaeditor-conformance.sh` (copies the corpus to `C:\dv\mql\conformance` on the VM,
takes the lock, runs MetaEditor, converts the UTF-16 logs and writes
`conformance/metaeditor.json`); tests compare our parser with it. The machine-readable log
format, encoding and exit code are always parsed rather than assumed.

**Measured on MetaEditor 5.0.0.6416, 2026-12-23** (our original probes and conformance corpus):

- MetaEditor64.exe lives beside terminal64.exe. `"/compile:\"C:\\path\\file.mq5\"
  /log:\"C:\\path\\file.log\""` compiles headlessly; keep the quotes around both paths. `/s`
  checks syntax only without writing `.ex5`; `/log` without a path writes `<source>.log` beside
  the source. Output `.ex5` goes next to `.mq5`.
- Logs are UTF-16 LE with BOM and CRLF; good runs start with "information: compiling ..." and
  end with `Result: 0 errors, 0 warnings, ...`; errors look like
  `name.mq5(line,column) : error 149: '...' - unexpected token`. Warnings do not stop an
  executable.
- In this build exit code 1 means success (0 errors, with or without warnings) and 0 means
  compile errors or a missing source (a missing source writes no log). Parse the log's result
  line, not just the exit code.
- `#if` is rejected: error 109 "invalid preprocessor command" (and follow-on syntax errors),
  confirming the reference's omission; `#ifdef`/`#ifndef`/`#else`/`#endif` work.
- `int x = 0x;` is accepted with warning 36 ("hexadecimal constant is incomplete - 0 assumed")
  and the value 0. Our lexer emits `MQL1005` as a warning and the value 0.
- A `struct` named `Point` is rejected with error 282 "identifier already used": the name
  collides with the built-in `Point()` function (our conformance script uses `SamplePoint`).
  User type names are checked against built-in functions, values and types in stage 2.
- `input group "Title"` has no semicolon (measured against the reference example and
  MetaEditor); the parser accepts an optional one and the pretty printer omits it.
- Conformance corpus result: 9 valid scripts accepted with 0 errors, 14 invalid scripts
  rejected; CI-checked test `metaeditor_agrees_with_parser_accept_reject` compares our parser
  with `conformance/metaeditor.json`.

**Compare tool.** A dev-only binary in this repository reads MT5 CSV outputs and our run's
output over the same bars and prints diffs: buffer values (stated tolerance, `EMPTY_VALUE` vs
gap), object type/anchors/properties/z-order, plot styles. Mismatches are fixed at the cause or
recorded in `known-differences.md` with the measured MT5 behaviour.

**Fixtures.** MT5-measured expectations (CSV + script + MT5 build/date) are checked in so CI
runs regressions without MT5. Paired screenshots (same size/scale/bars) confirm drawings in
both applications.

**Corpus.** Own corpus (`corpus/`, original code): one small script per language rule and per
builtin (success and failure returns) plus realistic indicators. Community corpus: never checked
in and never copied; a cache outside git (path via `MQL_CORPUS_DIR`, documented for worktrees)
with a fetch script that checks each source's licence and records source/licence in an index.
Reports: parse/check/run pass rates and failure histograms by diagnostic code and missing
builtin.

**Stage 2 semantic measurements (MetaEditor 5.0.0.6416, 2026-12-23).** The semantic
conformance corpus (`conformance/semantic_valid` 6 scripts, `conformance/semantic_invalid` 19
scripts) checks accept/reject and first-error lines against MetaEditor:

| Construct | MetaEditor 5.0.0.6416 | Our diagnostic |
| --- | --- | --- |
| Undeclared identifier | error 256 at the name | `MQL3001` at the name |
| Unknown type | error 149/256 (parser-like) | `MQL3002` at the type (first error line matches the declaration) |
| Wrong argument count | error 199 | `MQL3004` |
| Struct/array to numeric parameter | error 246 | `MQL3006` |
| Ambiguous overload (string to int/double) | error 182 | `MQL3007` |
| Duplicate local in one scope | error 125 | `MQL3009` |
| Assign to `const` | error 189 | `MQL3010` |
| Value returned from `void` | error 167 | `MQL3011` |
| `string * int` | error 150 | `MQL3013` |
| Index a non-array | error 241 | `MQL3014` |
| Member not found | error 256 | `MQL3015` |
| Private member access | error 211 | `MQL3016` |
| `delete` a non-object | error 237 | `MQL3017` |
| `break` outside loop/switch | error 153 | `MQL3018` |
| Constant division by zero | error 198 | `MQL3019` |
| Array size 0 / invalid size | error 203 | `MQL3020` |
| Const variable without initializer | error 389 | `MQL3022` |
| Array returned from `int` function | error 120 | `MQL3005` (line matches) |
| Implicit string/number conversion | warnings 93 (to number) / 94 (to string) | `MQL3104` warning at the value expression |
| Type named like a built-in (`struct Point`) | error 282 "identifier already used" | `MQL3009` duplicate declaration at the declaration |
| Hides global variable (local or parameter) | warning 62 | `MQL3102` warning |
| Hides predefined variable (`_Digits`) | warning 64 | `MQL3103` warning |
| Syntax warning: operator precedence | warning 80 | not emitted (known difference) |
| Syntax warning: empty controlled statement after a bad condition | warning 69 | not emitted (known difference) |

- Class templates compile cleanly in build 6416 (contrary to the reference's error 359 note);
  our checker accepts them and treats template parameters permissively (no instantiation
  validation yet).
- Diagnostic columns are sometimes on a different token of the same line (e.g. ours points at
  the start of the `'*'` expression or declaration, MetaEditor at the operator/name); first-error
  lines agree across the semantic corpus. Our numeric code scheme (`MQL3xxx`) is deliberately
  not MetaEditor's error numbers.
- `const int Count = 4;` as a local fixed-array size (`int arr[Count];`) was rejected by
  MetaEditor 5.0.0.6416 with error 203 "invalid index value", while our constant folder accepts
  it; recorded in `known-differences.md`. Enum-sized arrays (`int Table[SIZE_LARGE];`) compile.
- Stage 2 implementation scope: `scope::resolve` is the separate binding pass (uses keyed by
  spans, local slots, lexical scopes, class members/`this`, namespaces, enum constants,
  warnings); `check::table` collects types/functions/globals/builtins and class/namespace
  lookup; `check::checker` type-checks all statements/expressions, overloads (including
  templates with explicit or deduced type arguments), references/`const`, class access and
  operator overloads, function pointers, arrays/initializers, enum constants, constant folding
  (Map by `ExprId`, plus global/local constants), `sizeof`, and computes approximate struct
  layout offsets/sizes for the primitive layout model (layout in bytes is inferred; exact
  packing is still to be measured on MT5 in stage 3).

**Stage 3 runtime implementation (2026-12-23).** `lower::lower` binds every call site to a
`CallTarget` (concrete `FunctionId`, method, `BuiltinId` or string method), flattens struct
fields to slots and keeps resolved bindings/types so the interpreter never looks up a variable
name at run time. `runtime::value::Value` holds `Void`, `Null`, `Bool`, `Int(i64)`/`Uint(u64)`
for the sized integer types normalized on assignment/cast, `Float(f64)` (rounded to `f32` for
`float`), `String`, `Color` (with the measured 140-entry named-colour table in `src/colors.rs`),
`Datetime`, `ArrayValue` (with `as_series`, a static/dynamic allocation flag and the element
default used when growing), `Struct` (by value), `Object(Rc<RefCell<ObjectInstance>>)` (class
references with an `alive` flag checked on every access/call) and `Function(FunctionId)`. `Interpreter` owns global slots, static-local slots,
lexical frame slots/reference aliases, lvalue paths (`Slot`, `ObjectField`, `StructField`,
`Index`), runtime outputs (`Print`/`Alert`/`Comment`), `_LastError` state, deterministic RNG
and instruction/call-depth limits (`MQL4008`/`MQL4009`; other runtime failures `MQL4001`–
`MQL4011`). Implemented: coercion and wrapping integer widths, integer division/modulo
truncation, float IEEE arithmetic, string concatenation and number conversions, comparisons,
short-circuit logical operators, assignments/compound assignments, pre/post increment,
casts, `sizeof` (primitive/layout), ternaries, `new` with constructor selection and member/base
initializer lists, `delete` invalidating objects, references and array aliasing, function
pointers, overload/template calls, operator overloading, virtual override dispatch on the actual
object class, globals initialized before the first call, static locals initialized once,
`switch` fallthrough, loops/break/continue, arrays (static vs dynamic allocation, resize/
copy/sort/search/fill/insert/remove/reverse/swap/free, series indexing, `.Size()`), the measured
string methods (`Length`, `Substr`, `Find`, `Replace`, `Split`, `TrimLeft`, `TrimRight`, `Init`,
`Fill`, `Reserve`, `Compare`), Date/time helpers, `Print`/`PrintFormat`/`Comment`/`Alert`, and the
stage 3 built-in ids in `lower::BuiltinId`. Unit tests in `tests/runtime.rs` cover these language
rules; `tests/oracle_runtime.rs` pins the values measured on the terminal.

**Stage 3 oracle measurements (MetaTrader 5 build 6416, 2026-12-23).** Original `.mq5` probes
under `oracle/probes/` (and `oracle/NumericProbe.mq5`) ran in a logged-in MetaTrader 5 terminal
on the Windows VM and wrote their results to `oracle/measurements/` (`probe*.txt` and
`journal_print_lines.txt`). They drove the following corrections in the engine:

- Integer cast widths/overflow, integer division/modulo truncation, `MathRound` ties, `MathMod`
  signs and negative-NaN `MathSqrt` output were confirmed and pinned.
- `DoubleToString` was corrected to fixed half-away rounding (positive digits, clamped to 16),
  scientific half-even with signed zero-padded `e±NN` exponents (negative digits), and its
  `Print` default formatter now follows the measured exponent thresholds (`[-6,16]` fixed,
  compact fixed fallback below `1e-6` when at most 9 decimals, `.0` for integer-valued doubles).
- `NormalizeDouble` now uses the measured `FLT_EPSILON` tolerance in the scaled rounding domain,
  leaves values unchanged for negative digits and drops the sign of zero results.
- `StringToInteger` saturates at signed 64-bit bounds; `StringToDouble` accepts decimal/scientific,
  `.5`/`5.`, signed `nan`/`inf` and `0x` hex prefixes with overflow to infinity.
- The measured string built-ins are mutating where required: `StringTrimLeft`/`Right` return the
  removed count and rewrite the argument; `StringToLower`/`Upper` rewrite and return `bool`;
  `StringFill` preserves length; `StringSetCharacter` returns `int`; `StringCompare` compares
  case-insensitively first and ranks uppercase after lowercase only when the lower-cased strings
  tie. Non-existent guessed methods and built-ins (`String` `.Len`/`.ToLower`/`.ToUpper`/`.Trim`/
  `.Double`/`.Integer`/`.Time`, `TimeDay`/`TimeHour`/... part functions and
  `PlotIndexGetDouble`/`PlotIndexGetString`) were removed from the catalogue.
- Colours now carry all 140 measured `clr*` names/values (canonical names `clrAqua`/`clrFuchsia`
  for aliases), `ColorToString(..., true)`/implicit colour-to-string/`Print` return the canonical
  name or `R,G,B`, and `StringToColor` parses named colours and comma-separated decimal/hex
  components as measured.
- Arrays now distinguish static allocation (explicit size or initializer) from dynamic
  allocations (`T a[]` without an initializer): `ArrayResize` error codes `4007`/`4011`,
  `ArraySetAsSeries` returning `false` on static arrays, `ArrayCopy` growing only dynamic
  destinations, `ArrayBsearch` returning the first duplicate or the last compared index on a miss,
  and `ArrayFree` only clearing dynamic arrays were all pinned.
- `TIME_DATE=1`, `TIME_MINUTES=2`, `TIME_SECONDS=4`; `TimeToString` flags/defaults (flags 3,
  flags 0 returns epoch seconds) and common `StringToTime` forms (dot/slash/dash/compact dates,
  optional time, UTC calendar fields and out-of-range month/day normalization) now match.
- `PrintFormat`/`StringFormat` follow C-style printf for the measured specifiers/flags
  (`%d %i %u %x %X %o %f %e %E %g %G %s %c`, `- 0 + space #`, width/precision, `%g`'s
  significant-digit rules and `%.Ns` truncation).

Remaining approximations are recorded in `docs/known-differences.md`: MT5's 16th-decimal CRT
rounding artifacts on some values, `NormalizeDouble` digits above the common 0-8 range,
allocator-dependent `StringBufferLen`, odd `StringToTime`/`StringToColor` partial inputs,
`PrintFormat` special-value casing/unmeasured specifiers, unmeasured array operation edge cases,
literal-receiver lvalue diagnostics for three string methods, terminal timezone settings
(stage 4/5 host clock) and unmeasured terminal runtime error codes. `TerminalInfo*`/`MQLInfo*`
return neutral zero/empty values until the app host supplies properties.

**Stage 4 core implementation (in progress, 2026-12-23).** `src/indicator.rs` extracts
`#property indicator_*` metadata (`chart_window`/`separate_window`, buffer/plot counts, per-plot
draw type/colours/style/width/labels/shift/levels, inputs and entry points). `runtime::host`
now exposes `Bar` data and symbol properties (`symbol`, `period`, `digits`, `point`, `bars`,
`symbol_info_*`) with default empty implementations so `FixedHost` tests stay deterministic.
`runtime::indicator` holds mutable metadata, `SetIndexBuffer` bindings (`BufferBinding`),
indicator handles (`IndicatorHandle`) and `IndicatorResult`/`IndicatorBuffer` snapshots.
`Interpreter` exposes `run_on_init`, `run_on_calculate(prev_calculated)` (builds full 10-array or
single-series 4-argument `OnCalculate` arguments, resizes/zero-fills bound buffers before the
call and returns oldest-first buffer snapshots) and `run_on_deinit(reason)`; predefined
`_Symbol`/`_Period`/`_Digits`/`_Point`/`_Bars`/`_AppliedTo`/`_UninitReason` now read host/runtime
state. Stage 4 builtins in `runtime/builtins.rs` implement buffers/plots/indicator properties,
series/copy/symbol access and initial built-in indicator handles with handle storage; the
measured constants probe corrected the period, indicator/plot property, draw-type, init and
mode constant values (see `oracle/README.md`). `OnTimer`/`OnChartEvent` dispatch with the
`EventChartCustom` event queue, date-based `CopyBuffer`, buffer resize protection and nested
`iCustom` execution from host-supplied MQL source are implemented. The original `SmaSample`
indicator matches MT5 buffers on 200 EURUSD H1 and 150 GBPUSD H4 bars
(`oracle/measurements/indicator_sma_*.csv`), and the built-in indicator handles (MA families,
RSI, ATR, StdDev, Momentum, CCI, Bands, MACD, Stochastic, ADX, OBV, Volumes) are compared to
an exported MT5 EURUSD H1 fixture (`oracle/measurements/builtin_eurusd_h1.csv`) in
`tests/indicator.rs`. `CopySeries` reports the named unsupported diagnostic (`MQL4007`) until
measured; `iSAR` uses the standard parabolic algorithm but was not numerically pinned to MT5 in
the fixture (documented in `known-differences.md`).

**Stage 5 crate core (in progress, 2026-12-23).** `runtime::chart` holds neutral
`ChartObject` records (name, chart id, subwindow, object type, anchor points, integer/double/
string property maps) and `ChartState` (chart property maps and redraw counter). Builtins
implement the object lifecycle/property functions (`ObjectCreate` preserves up to all supplied
anchor pairs, `ObjectMove` updates/extends points, `ObjectsDeleteAll` filters by chart id,
prefix and optional type, property get returns `0`/`0.0`/`""` when unset) and
`ChartGet/SetInteger/Double/String`, `ChartID`, `ChartWindowFind`, `ChartRedraw`. `RuntimeOutput`
adds `ChartRedraw`, `ChartObjectChanged`, `ChartObjectDeleted`; the application reads
`Interpreter::chart_objects()`/`chart_state()`. `tests/chart_objects.rs` covers lifecycle,
duplicate/invalid names, property modifiers, interpolation (`ObjectGetTimeByValue`/
`ObjectGetValueByTime`), deletion prefixes, chart properties and `MQL7xxx` warning outputs for
unmapped object types/properties (stored in the neutral fallback maps). Mapping objects to DegenView
drawings, UI/MCP integration and paired screenshots remain Stage 5 work in the application repo.

**Stage 6 corpus and oracle harness (2026-12-23).** The oracle directory holds the original
MetaEditor conformance harness (`metaeditor-conformance.sh/.ps1/.py`), the Stage 3/4 runtime and
indicator probes (`oracle/probes/`, `oracle/scripts/`, `oracle/indicators/`) and all measured
outputs under `oracle/measurements/`; CI compares against the checked-in fixtures without MT5.
`corpus/valid/` holds original scripts and indicators, `tests/corpus_run.rs` executes every
valid corpus script (indicators run one deterministic `OnInit`/`OnCalculate` pass) and
`tests/community_corpus.rs` scans an optional `MQL_CORPUS_DIR` with small limits. The report and
known gaps live in `corpus/README.md` and `docs/known-differences.md`. Community fetches are
external and never committed.

**Stage 7 hardening (2026-12-23).** Array resize and string allocation built-ins honour
`Limits::max_memory_bytes` (returning documented failure values with `_LastError` 4004 for
arrays/false for strings), out-of-bounds array access and long loops fail with coded `MQL400x`
errors, and `tests/hardening.rs` runs a 500-bar `indicator_average` pass deterministically and
checks repeatability. Existing proptest/fuzz suites cover parser/checker/lowering panic freedom;
bounded recursion, instruction and call-depth limits are covered in `tests/runtime.rs` and
`tests/hardening.rs`. Full Pine-vs-MQL5 performance benchmarking and long live-tick soak remain
deferred until the application host integration is wired.

## 13. Builtin glossary by stage

Only names in this glossary plus whatever later corpus work adds are accepted; any other MQL5
builtin produces `MQL7xxx` ("builtin not implemented") — never a silent no-op. Success/failure
returns and `_LastError` effects are tested per function when implemented.

### Stage 3 — core runtime

- **Math:** `MathAbs`, `MathArccos`, `MathArcsin`, `MathArctan`, `MathCeil`, `MathCos`,
  `MathExp`, `MathFloor`, `MathLog`, `MathLog10`, `MathMax`, `MathMin`, `MathMod`, `MathPow`,
  `MathRand`, `MathRound`, `MathSin`, `MathSqrt`, `MathSrand`, `MathTan`,
  `MathIsValidNumber`; constants `M_PI`, `DBL_EPSILON`, `FLT_EPSILON`, `DBL_MAX`, `DBL_MIN`,
  `DBL_DIG`, etc.
- **String:** `StringLen`, `StringSubstr`, `StringFind`, `StringReplace`, `StringSplit`,
  `StringFormat`, `StringConcatenate`, `StringTrimLeft`, `StringTrimRight`, `StringToLower`,
  `StringToUpper`, `StringGetCharacter`, `StringSetCharacter`, `StringBufferLen`,
  `StringFill`, `StringReserve`, `StringInit`, `StringCompare`, plus string methods
  (`Len`, `Substr`, `Find`, `Split`, `Trim`, `ToLower`, `ToUpper`, `Replace`, `Format`, …).
- **Conversion:** `DoubleToString`, `NormalizeDouble`, `IntegerToString`, `StringToInteger`,
  `StringToDouble`, `CharToString`, `StringToCharArray`, `CharArrayToString`, `ShortToString`,
  `ShortArrayToString`, `StringToShortArray`, `ColorToString`, `StringToColor`, `EnumToString`,
  `TimeToString`, `StringToTime`, `TimeToStruct`, `StructToTime`, `ColorToARGB`, `ColorToPRGB`.
- **Array:** `ArrayResize`, `ArraySize`, `ArrayRange`, `ArrayGetAsSeries`, `ArraySetAsSeries`,
  `ArrayIsSeries`, `ArrayIsDynamic`, `ArrayInitialize`, `ArrayFill`, `ArrayCopy`, `ArraySort`,
  `ArrayBsearch`, `ArrayMaximum`, `ArrayMinimum`, `ArrayInsert`, `ArrayRemove`, `ArrayReverse`,
  `ArraySwap`, `ArrayFree`.
- **Date/time:** `TimeCurrent`, `TimeLocal`, `TimeGMT`, `TimeTradeServer`, `TimeDay`,
  `TimeDayOfWeek`, `TimeHour`, `TimeMinute`, `TimeMonth`, `TimeSeconds`, `TimeYear`,
  `TimeDayOfYear`.
- **Common/error:** `Print`, `PrintFormat`, `Comment`, `Alert`, `GetLastError`,
  `ResetLastError`, `SetUserError`, `GetTickCount`, `GetTickCount64`, `GetMicrosecondCount`,
  `IsStopped`, `UninitializeReason`, allow-listed `TerminalInfoInteger/Double/String` and
  `MQLInfoInteger/String`, predefined `_LastError`, `_RandomSeed`, `_StopFlag`, `_UninitReason`,
  `_IsX64`, `_Digits`, `_Point`, `_Period`, `_Symbol`, `_Bars`, `_AppliedTo`.

### Stage 4 — indicator host

- **Buffers/plots:** `SetIndexBuffer`, `PlotIndexSetInteger`, `PlotIndexSetDouble`,
  `PlotIndexSetString`, `PlotIndexGetInteger`, `PlotIndexGetDouble`, `PlotIndexGetString`,
  `IndicatorSetInteger`, `IndicatorSetDouble`, `IndicatorSetString`, `IndicatorParameters`,
  `IndicatorRelease`, `CopyBuffer`, `BarsCalculated`.
- **Series:** `Bars`, `SeriesInfoInteger`, `CopyRates`, `CopyTime`, `CopyOpen`, `CopyHigh`,
  `CopyLow`, `CopyClose`, `CopyTickVolume`, `CopyRealVolume`, `CopySpread`, `CopySeries`,
  `iTime`, `iOpen`, `iHigh`, `iLow`, `iClose`, `iTickVolume`, `iRealVolume`, `iVolume`,
  `iSpread`, `iBars`, `iBarShift`, `iHighest`, `iLowest`.
- **Built-in indicator handles:** `iMA`, `iRSI`, `iATR`, `iMACD`, `iBands`, `iStochastic`,
  `iADX`, `iCCI`, `iStdDev`, `iMomentum`, `iOBV`, `iVolumes`, `iSAR`, `iCustom`
  (further built-ins added from corpus frequency, each measured against MT5).
- **Symbol/timeframe:** `Symbol`, `Period`, `Digits`, `Point`, `SymbolInfoDouble`,
  `SymbolInfoInteger`, `SymbolInfoString`, `SymbolInfoTick`.
- **Events:** `OnInit`, `OnCalculate` (both signatures), `OnDeinit`, `OnTimer`,
  `OnChartEvent`, `EventSetTimer`, `EventSetMillisecondTimer`, `EventKillTimer`,
  `EventChartCustom`.

### Stage 5 — chart objects and app

- **Objects:** `ObjectCreate`, `ObjectDelete`, `ObjectFind`, `ObjectName`, `ObjectsTotal`,
  `ObjectsDeleteAll`, `ObjectMove`, `ObjectSetInteger`, `ObjectSetDouble`,
  `ObjectSetString`, `ObjectGetInteger`, `ObjectGetDouble`, `ObjectGetString`,
  `ObjectGetTimeByValue`, `ObjectGetValueByTime`.
- **Chart:** `ChartRedraw`, `ChartID`, `ChartWindowFind`, `ChartGetInteger`/`Double`/`String`
  and `ChartSet*` for allow-listed properties; everything else `MQL7xxx`.
- **Mapped `ENUM_OBJECT`:** `OBJ_HLINE`, `OBJ_VLINE`, `OBJ_TREND`, `OBJ_RECTANGLE`,
  `OBJ_TEXT`, `OBJ_LABEL`, `OBJ_ARROW_UP`, `OBJ_ARROW_DOWN`,
  `OBJ_ARROW`/`OBJ_ARROW_BUY`/`OBJ_ARROW_SELL`, `OBJ_FIBO`, `OBJ_CHANNEL`, `OBJ_TRIANGLE`,
  `OBJ_ELLIPSE`; others refused or warned with `MQL7xxx` after stage 5 measurement.

### Stage 8 — not in stages 0–7

- Expert Advisor events and trading: `OnTick`, `OnTrade`, `OnTradeTransaction`,
  `OrderSend`, `OrderCheck`, `PositionSelect`, `CTrade` and trade/account functions.
- MQL4 compatibility: legacy `init`/`start`/`deinit`, old `OrderSend`, MQL4 indicators.

### Refused groups (named diagnostics, all stages)

| Group | Examples | Code family |
| --- | --- | --- |
| External modules | `#import`, DLL/EX5 calls | `MQL7001` error |
| File system | `FileOpen`, `FileRead*`, `FileWrite*`, `FileDelete`, `FileMove`, `FileCopy`, folder functions | `MQL7002` error |
| Network/messaging | `WebRequest`, `Socket*`, `SendMail`, `SendFTP`, `SendNotification` | `MQL7003` error |
| Blocking/system UI | `Sleep`, `MessageBox`, `PlaySound`, `TerminalClose`, process/OS calls | `MQL7004` error |
| Resources | `#resource`, resource functions | `MQL7005` error |
| Trading in indicators | `OrderSend`, `CTrade`, trade/account calls | `MQL3xxx` error |
| Unknown/unimplemented builtin | any other MQL5 builtin | `MQL7xxx` error |
| Unrepresentable object/property | unlisted `OBJ_*`, `OBJPROP_*` | `MQL7xxx` warning with fallback |

## 14. Open questions to measure on MT5

These are the known gaps in the public documentation. Each is resolved by an oracle run in the
stage shown and the answer recorded here / in `known-differences.md`.

1. **Properties and preprocessor (stage 1/4):** `#property indicator_digits`,
   `indicator_levels`, `indicator_levelvalue`, `PLOT_SHOW_LABELS`; `#pragma` handling;
   predefined macro values and
   expansion timing; `#include` search order and nested `.mqh` resolution for app scripts.
   (`#if`/`#elif` measured rejected by MetaEditor 5.0.0.6416, see §12.)
2. **Draw styles (stage 4):** per-style buffer order and meaning for `DRAW_BARS`,
   `DRAW_CANDLES`, `DRAW_FILLING`, `DRAW_ZIGZAG` and colour variants; numeric `EMPTY_VALUE`;
   default `PLOT_EMPTY_VALUE`; `PLOT_SHIFT`/`PLOT_DRAW_BEGIN`/`PLOT_SHOW_DATA` interaction;
   behaviour when declared buffers are fewer than plots need.
3. **Numeric semantics (stage 3):** signed overflow; integer division by zero at run time vs
   constant (compile error 198); shifts ≥ width; `uint` promotion corners;
   `Print`/`PrintFormat`/`DoubleToString`/`NormalizeDouble` exact outputs and rounding; `float`
   precision in mixed expressions; colour/datetime arithmetic and formatting. (Incomplete hex
   `0x` measured as warning 36 with value 0; see §12.)
4. **Strings (stage 3):** UTF-16 code units vs Unicode code points for `StringLen`, indexing,
   `StringSetCharacter` on surrogate pairs, max length and truncation behaviour.
   (Incomplete hex `0x` measured accepted with warning 36; see §12.)
5. **Error state (stages 3/4):** codes for array out-of-range, divide-by-zero and series-not-
   available (absent from the official error table); which builtins set/clear `_LastError` on
   success; `Copy*`/`BarsCalculated`/`iCustom` returns while a child indicator calculates;
   outcomes when handles are invalid or released twice.
6. **Recalculation (stage 4):** exact triggers that reset `prev_calculated` to 0 (history load,
   gap fill, symbol/timeframe change, template, tester vs live); handling of non-`rates_total`
   return values.
7. **Sandbox/tooling (stages 1/5):** whether `Socket*`/`SendMail`/`SendFTP` are blocked at
   compile, load or call in indicators; “Allow DLL imports” gating; MetaEditor CLI `/s`, `/log`
   forms, output encoding and exit codes; `#include` path behaviour with `/include`.
8. **Object mapping details (stage 5):** anchor counts and default properties per `OBJ_*` type,
   pixel vs time/price anchors, font/scale handling, object draw order and z-order effects.

## 15. Stage summary

Stage 0 (this document, repository and CI), stage 1 front end, stage 2 scopes and types, stage
3 interpreter core and common builtins, stage 4 indicator host, stage 5 chart objects and app
integration, stage 6 oracle harness and corpus, stage 7 hardening, stage 8 Expert Advisors and
MQL4 (separate go-ahead). Exit criteria for each stage live in the DegenView repository's plan
and in the stage PR descriptions.
