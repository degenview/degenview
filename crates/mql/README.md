# degenview-mql

A clean-room MQL5 indicator engine for [DegenView](https://github.com/degenview/degenview).
It runs MetaTrader's MQL5 custom indicators in DegenView with the values and drawings MT5
produces, inside a bounded interpreter that never touches the user's disk, network or broker
account.

Pure Rust: no UI, no database, no network, no ambient clock. The application supplies bars,
symbols, timeframes and a clock through a host trait and receives neutral outputs (plots, chart
objects, alerts, log lines).

## Status

Stages 1–3 — front end, semantic analysis and interpreter core: preprocessor, lexer, parser,
diagnostics with recovery, pretty printer, symbol catalogue; separate span-keyed scope
resolution; type checker with implicit conversions, overloads, templates, references and
`const`, class access and operator overloading, function pointers, arrays and initializers,
enums, constant folding and approximate struct layouts; lowering to bound call/field targets
and a bounded deterministic interpreter (`Value`, arrays with series flag, structs, class
instances by handle with `new`/`delete` checks, function pointers, references, globals/static
locals, virtual dispatch, runtime limits and `MQL4xxx` diagnostics) with the stage 3 math,
string, conversion, array, date/time and Print/Alert/Comment built-ins. Fuzz/property tests
cover parsing, checking and lowering; MetaEditor compile-conformance covers syntax and semantic
accept/reject; original runtime probes on MetaTrader 5 build 6416 pinned numeric, formatting,
string, colour, array and date/time edges in `tests/oracle_runtime.rs` (measurements and probes
under `oracle/`). The remaining engine stages (indicator host, app integration, oracle/corpus,
hardening) land as stacked pull requests; see `docs/design.md` §15 and §4 for the
supported/refused matrix.

Not yet published to crates.io; publication happens only when the maintainer says so.

## Supported subset

Stages 1–3 provide preprocessing, parsing, scope resolution/type checking and a bounded
interpreter for the core MQL5 language. What is accepted and refused now, with every construct
and its reason, is in [docs/design.md](docs/design.md):

- **Stages 1–2 (done):** preprocessor (`#define` object/function macros with `##`, `#undef`,
  `#ifdef`/`#ifndef`/`#else`/`#endif`, `#include` through a host file resolver with source
  maps, `#property`; `#import`/`#resource`/`#pragma` and `#if`/`#elif` refused with named
  diagnostics), hand-written lexer, recursive-descent/Pratt parser with spans on every node,
  arena AST, error recovery yielding multiple diagnostics and a usable partial tree, pretty
  printer, stable diagnostic codes, symbol catalogue for the editor; span-keyed scope
  resolution (locals shadowing globals, parameters, class members/`this`, namespaces, enum
  constants), type checker (implicit conversions including measured string/number warnings,
  overload resolution, templates with explicit or deduced arguments, references/`const`,
  class inheritance/access/operator overloads, function pointers, arrays/initializers, enums,
  constant folding, approximate struct layouts).
- **Stage 3 (done):** lowering and bounded interpreter core (`Interpreter`, `value`,
  `builtins`, `host`): numeric types and conversions, strings, colors, datetimes, arrays,
  structs, class objects/references, function pointers, `new`/`delete`, references, overload
  calls, constructors and initializer lists, operator overloads, virtual method dispatch,
  globals/static locals, `GetLastError`/`ResetLastError`/`SetUserError`, limits (`MQL4008`
  instructions, `MQL4009` call depth), runtime errors (`MQL4001`–`MQL4011`), and the stage 3
  built-in families (math, string, conversion, array, date/time, Print/PrintFormat/Comment/
  Alert), with measured terminal oracle coverage for numeric/formatting/string/colour/array/
  date-time edges (`tests/oracle_runtime.rs`, `oracle/measurements/`).
- **Stage 4 (core in progress, stacked branch):** indicator metadata extraction from
  `#property indicator_*`, host-supplied bars/symbol properties (`Host`), buffers and plots
  (`SetIndexBuffer`, `PlotIndexSet*`/`PlotIndexGetInteger`, `IndicatorSet*`), `OnInit`/
  `OnCalculate` (both signatures)/`OnDeinit` lifecycle (`Interpreter::run_on_init`,
  `run_on_calculate`, `run_on_deinit`, `IndicatorResult`/`IndicatorBuffer`; buffer values persist
  across incremental calls), declared input metadata (`IndicatorMetadata::input_definitions` with
  kinds, defaults, titles and groups), owned-host interpreters for worker threads, series/copy/symbol
  builtins (`Bars`, `SeriesInfoInteger`, `Copy*`, `iTime/Open/High/Low/Close`, `iBars`,
  `iBarShift`, `iHighest/iLowest`, `Symbol*`, `Digits`, `Period`, `Point`), and initial built-in
  indicator handles (`iMA`, `iRSI`, `iATR`, `iMACD`, `iBands`, `iStochastic`, `iADX`, `iCCI`,
  `iStdDev`, `iMomentum`, `iOBV`, `iVolumes`, `iSAR`, `CopyBuffer`, `BarsCalculated`,
  `IndicatorRelease`), plus `OnTimer`/`OnChartEvent` dispatch (`OnTimer`, `OnChartEvent`,
  `EventChartCustom` queue), date-range `CopyBuffer`, buffer resize protection and nested
  `iCustom` execution from host-supplied MQL source. The original `SmaSample` indicator matches
  MetaTrader 5 buffers on exported EURUSD H1 and GBPUSD H4 fixtures
  (`oracle/measurements/indicator_sma_*.csv`), and the built-in indicator handles are pinned to
  an exported MT5 EURUSD H1 fixture (`oracle/measurements/builtin_eurusd_h1.csv`) in
  `tests/indicator.rs`; `CopySeries` and an exact oracle match for `iSAR` remain documented gaps.
- **Stage 5 (crate core in progress, app integration pending):** neutral chart-object state
  (`ObjectCreate`, `ObjectDelete`, `ObjectFind`, `ObjectName`, `ObjectsTotal`,
  `ObjectsDeleteAll`, `ObjectMove`, `ObjectSet/GetInteger/Double/String`,
  `ObjectGetTimeByValue`/`ObjectGetValueByTime`), chart properties and redraws
  (`ChartID`, `ChartRedraw`, `ChartWindowFind`, `ChartGet/SetInteger/Double/String`), exposed
  through `Interpreter::chart_objects()`/`chart_state()` and chart output events; unmapped
  object types/properties emit named `MQL7xxx` warning outputs with a neutral fallback. Mapping
  to DegenView drawings, app-side UI/MCP integration and paired screenshots are still pending.
- **Stage 8 (separate effort):** Expert Advisors and MQL4.

Sandbox refusals (`#import`, file I/O, network, resources, blocking/system calls, trading in
indicators) and their diagnostic families are listed in `docs/design.md` §13. Features a script
uses but this engine does not support fail with a named diagnostic at compile or run time —
never silently.

## Known differences

[Known differences](docs/known-differences.md) lists measured places where MT5 behaves
differently from this engine (or where our subset intentionally differs), with date, MT5
build and the script that measured it.

## Oracle

MT5 is the oracle. The harness and its original helper scripts (`ExportBars.mq5`,
`DumpBuffers.mq5`, `DumpObjects.mq5`, `PlotStyle.mq5`, `Shot.mq5`) live in `oracle/` and run on
the Windows VM with MetaTrader 5 and MetaEditor. MT5-measured expectations are checked in as
fixtures so CI runs the regression without MT5. Details: [docs/design.md](docs/design.md) §12.
Corpus scripts in `corpus/` are original code; community scripts are never committed — they are
cached outside git and pointed to by `MQL_CORPUS_DIR`.

The stage 3 runtime probes and measured outputs live in `oracle/probes/` and
`oracle/measurements/`; `oracle/README.md` lists what each probe measured on build 6416.
Corpus scripts, fixture coverage and the current corpus report are in
[`corpus/README.md`](corpus/README.md); Stage 7 hardening covers named bounds errors, memory and
instruction limits and a deterministic 500-bar indicator stress run (`tests/hardening.rs`). Set `MQL_CORPUS_DIR` to a folder of community `.mq5`
scripts to run the env-gated parse/check/lower scan (`tests/community_corpus.rs`); community
sources are never committed.

The compile-conformance harness is `oracle/metaeditor-conformance.sh` (MetaEditor 5.0.0.6416
on the Windows VM): it runs `/compile` over the four `conformance/` corpus folders (48 scripts),
checks in the UTF-8 logs and `conformance/metaeditor.json`, and `cargo test` compares
MetaEditor's accept/reject and error/warning lines with the front end and checker. Measured
MetaEditor CLI facts (quoting, `/s`, UTF-16 logs, exit code 1 = success) are in
`oracle/README.md`.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-features
cargo deny check
```

Dependencies come from crates.io only; workflows pin every action to a commit; the crate denies
`unsafe`, `unwrap`, `expect`, panics, indexing and ignored results outside tests.

See [AGENTS.md](AGENTS.md) for the engineering rules and [SECURITY.md](SECURITY.md) for the
security model.

## License

GPL-3.0-only. See [LICENSE](LICENSE).
