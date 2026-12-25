# MQL5 scripts and indicators

DegenView's clean-room MQL5 engine lives in its own repository and crate, `degenview/mql`, and
is consumed from crates.io as the pinned dependency `degenview-mql = "=0.1.11"`. The engine is
pure: preprocessing, parsing, type checking, lowering and a bounded interpreter; it never reads
files, the clock or the network. The app supplies bars, symbols, time handlers, a clock and
cancellation through the engine's `runtime::Host` trait and receives neutral outputs (indicator
buffers, plots, chart objects, diagnostics, print/alert lines).

## Where things live

- `degenview/mql` — engine source, design (`docs/design.md`), measured differences
  (`docs/known-differences.md`), oracle probes/fixtures (`oracle/`), corpus (`corpus/`) and tests.
- `Cargo.toml` — pins `degenview-mql` to the published crates.io version (`0.1.11`); no engine
  source, tests, oracle fixtures, corpus, conformance data or workflows live in this workspace.
- `src/model/pine/script.rs` — `ScriptLanguage` (`Pine` default / `Mql5`), stored with each
  `LocalScript` and serialised backward compatibly.
- `src/store/scripts/mod.rs` — `.pine`/`.mq5`/`.mqh` files, templates, import/export,
  duplicate/rename, rescan and compile records (`mql-local-1` for MQL5; diagnostics mapped to the
  Studio shape). MQL5 libraries are `.mqh` files; includes resolve them from the script folder.
- `src/host/mql/` — input-schema adapter, compiler diagnostics adapter, `chart::ChartRuns`
  (the per-instance background runner and neutral-output/chart-object mapper), shared
  `session::MqlHost`/`build_session_host` for frozen debugger and profiler runs, and
  `alert::MqlAlertRun` (independent saved-alert evaluation on a dedicated interpreter thread).
- `src/ui/alert/pine_editor.rs` — shared script-alert editor for Pine and MQL5 (language-aware
  compile, `Alert()` detection, inputs, frequency and frozen `.mqh` libraries).
- `src/model/pine/instance.rs` — chart instances carry `language` (older saved instances default
  to Pine); `host::pine::chart::ChartRuns` handles Pine instances and `host::mql::chart::ChartRuns`
  handles MQL5 instances, with `ui::chart::card` combining their panes, legend rows, styles and
  logs in instance order.
- `src/pine_studio/` — one Studio for both languages: MQL5 compile/open/save, Problems, Inputs
  schema, Logs, editor lexer-based highlighting and token-based completion. New Script offers
  **Indicator** and **Library** kinds for MQL5 (`.mq5` / `.mqh`). The editor's debugger and
  profiler work for both languages through the Studio's neutral `debug::model` and
  `profiler::model` (engine sessions are adapted in `debug::engine` and `profiler::engine`):
  breakpoints/conditions/logpoints/hit rules, stepping, call stack, variables/expansion, watches,
  console evaluation and runtime-error stops for MQL5, and statement-level profiles for the same
  preview chart bars. MQL5 has no Pine-style bar context, `Stop at bar` or `Step bar`; those
  controls are hidden/disabled, and a profile reports the whole `OnCalculate` pass because MQL5
  processes the series in one call.
- `src/mcp/pine/` — the existing Pine script tools accept/return `language` (`pine`/`mql5`) and
  route MQL5 scripts through the engine compiler/input schema for list/get/create/update/save/
  compile/inputs/apply/chart-instance tools.
- `src/sync/record/project/mod.rs`, `src/host/sync/scripts.rs` — script snapshots carry
  `language: "mql5"` only for MQL5 scripts and `type: "library"` only for MQL5 `.mqh` libraries;
  Pine projections keep their existing hashes, and conflict copies/adopts preserve language/type.
  `docs/mql5-plan.md` tracks stages and remaining work.

## Rules

- Never copy MetaQuotes documentation, examples or `.mqh` sources into either repository; probes
  and fixtures under `oracle/` are original measurements from the Windows MT5/MetaEditor VM.
- The crate must never panic on script input; unsupported features fail with named `MQL7xxx`
  diagnostics, runtime failures with `MQL4xxx` codes.
- MQL source text, symbols, script names and script-generated messages are never translated.
  Interface strings go through `tr!`/`tr_n!`/`tr_c!` and every catalog in `assets/locales/*.po`.
- Scripts are sandboxed: no files, network, DLL/EX5 imports, resources or blocking UI. MQL5
  Expert Advisors, trading, strategies and MQL4 are refused; MQL5 scripts are indicators or
  `.mqh` include libraries.
- Debugger and profiler support MQL5 through the clean-room engine's `debug` and `profile`
  modules; saved MQL5 `Alert()` subscriptions run through the same alert subscription worker as Pine alerts, with an
  alert snapshot carrying `language: "mql5"`, frozen `.mqh` libraries, inputs and frequency.

## Supported surface in the app

- MQL5 custom indicators: `#property indicator_*` plots/levels/colors/styles, buffers, both
  `OnCalculate` forms, `OnInit`/`OnDeinit`, timers and chart events through the engine host;
  `DRAW_LINE`, `DRAW_HISTOGRAM`, `DRAW_SECTION`, `DRAW_ARROW`, colored variants, `DRAW_HISTOGRAM2`,
  `DRAW_ZIGZAG`, `DRAW_FILLING`, `DRAW_BARS`, `DRAW_CANDLES`, and mapped chart objects
  (`OBJ_HLINE/VLINE/TREND/RECTANGLE/TEXT/LABEL/ARROW*`, polyline shapes) are adapted to the
  chart's neutral `VisualOutput` drawings; unsupported types/properties produce named warnings.
- Declared inputs (`input`/`sinput`, input groups, names) become Studio Inputs cards and chart
  settings; datetime inputs are stored in milliseconds at the Studio boundary and converted to
  seconds for MQL5. `input` defaults are extracted from the checked program's constant values.
- Indicator runs use the newest 1,000 bars of the chart's `Kline` series (outputs are rebased
  onto the chart's bars by open time), with host symbol/timeframe properties, and refresh
  incrementally (`prev_calculated`), preserving earlier buffer values; a failed run leaves the
  last valid output visible. Standard `PERIOD_*` timeframes referenced by the script are fetched
  for the chart's or saved alert's market (cached briefly on the worker) and exposed to
  `iMA`/`iRSI`/... handles and series functions. Screen-anchored `OBJ_LABEL` objects map to
  corner-relative pixel labels with `OBJPROP_CORNER`, `OBJPROP_ANCHOR`, `OBJPROP_XDISTANCE`,
  `OBJPROP_YDISTANCE`, `OBJPROP_FONTSIZE` and `OBJPROP_FONT`. Runtime errors and warnings appear
  in Diagnostics/logs. Chart snapshot exports include MQL5 script outputs (plots, objects, panes),
  matching the live chart.
- Print/Comment/Alert output appears in the chart/Studio Logs pane; MQL diagnostics appear in
  Problems and the Problems chip.
- MCP tools expose MQL5 scripts through the existing Pine script domain: `language` is returned
  by list/get/compile and accepted for `create_pine_script` (`language: "mql5"`) and inline
  compile; chart instances carry language and inputs use the MQL schema.
- Saved `.mqh` library scripts resolve as `#include` files in Studio/preview compiles, chart runs
  and `iCustom` snapshots (`Host::custom_indicator_file`; `\` and `/` include paths use the file
  name); MQL5 `.mqh` libraries export with the `.mqh` extension.
- The MQL5 debugger runs `OnInit` and one `OnCalculate` pass on frozen preview bars with the same
  declared inputs, saved include/custom-indicator sources and multi-timeframe series as the chart
  host. Breakpoints, logpoints, hit rules, step into/over/out, pause, restart/stop, stack frames,
  local/global/static/built-in variables, array/struct/object expansion, read-only watches and
  console evaluation, and runtime-error stops are supported. The profiler measures each
  `OnCalculate`/`OnInit` statement and user function region with loop/branch metadata, showing the
  same editor column and Profile tab; stale/failed/cancelled runs and the AI profile tool handle
  MQL5 drafts too (the AI tool has no saved include files unless supplied).
- Saved script alerts work for `.mq5` indicators that call `Alert()`. The alert editor compiles
  MQL5 with frozen `.mqh` libraries, offers the `Alert()` signal and frequency, and the shared
  subscription worker runs `OnCalculate` on market bars per market/timeframe/input set (silent
  warm-up and replay), delivering `Alert()` lines with desktop/webhook delivery and history.

## Not done yet / known limits

- MQL5 history-dependent warm-up offsets (including the first `iSAR` bars) and other measured
  differences are listed in `degenview/mql/docs/known-differences.md`. Loading older chart history
  moves the warm-up window earlier and converges those values.
- MQL5 debugging has no per-bar stop/step-bar control and no bar context strip (an `OnCalculate`
  pass processes the whole series in one call); use statement breakpoints and conditions on the
  loop index. Profiler progress is indeterminate while the single MQL5 pass runs. Runtime failures
  are reported as "The script failed: …" since there is no Pine bar index.
- `iCustom` runs a snapshot of a saved MQL5 indicator with a matching name from the script
  catalog and resolves its `.mqh` includes from saved libraries. Saved MQL5 alerts are evaluated
  on the alert worker from their frozen source and libraries rather than on the chart.
- `.mqh` include files are scanned, saved, synced and resolved by file name from the script
  library folder (`ScriptStore`, Studio/preview, chart runner and `iCustom` snapshots);
  diagnostics inside an included file point at the root `#include` line and prefix their message
  with `file:line:column` from the included file.
- Paired MT5-vs-DegenView EURUSD H1 screenshots of the original `PairedEmas` indicator (2026-12-24,
  MetaTrader 5 build 6416 on the Windows VM) are stored in `degenview/mql/oracle/screenshots/` and
  shown in the user docs; engine buffer fixtures and deterministic chart output tests remain under
  `degenview/mql/tests` and `src/host/mql/chart.rs`.
- User documentation is prepared on the `feat/mql5-indicators` branch in `degenview/docs`
  (`docs/pine/mql5.md` plus `mql5-studio.png` from the app gallery); opening the PR needs the
  protected `main` branch's PR flow.

## Verification

- The engine's own repository runs its integration tests, oracle fixtures, corpus and hardening
  (`degenview/mql`, 115+ tests); this workspace consumes the published `degenview-mql 0.1.11`
  crate and exercises it through the app's chart/Store/Studio/MCP integration tests. The engine
  repository release is tagged `v0.1.10` (`v0.1.4` added automatic class objects; `v0.1.5`
  covered comma expressions, partial `CopyBuffer` writes, current-series handles, `PeriodSeconds`
  and indicator-buffer series persistence; `v0.1.6` parses signed property bounds and levels;
  `v0.1.7` adds the public-indicator sweep fixes; `v0.1.8` adds functional casts, C math
  aliases, multidimensional indexing and chart constants; `v0.1.9` pins the math/cast oracle and
  reports named MQL7002/3/4/7 sandbox refusals; `v0.1.10` adds the debugger and profiler; `v0.1.11` gives built-in struct values a reserved type id so the first user struct keeps its field names in debugger inspection).
- `cargo test -p degenview --lib` passes the full app library suite (9816 passed, 247 ignored), including
  `host::mql::chart::tests` (indicator run, mapped plots/objects, input overrides, style overrides,
  a live-tick update keeping history, top-level and `iCustom` `.mqh` includes, and included-file
  diagnostic locations), MQL5 debugger/profiler Studio tests (gutter breakpoints, stopping and
  variable/watch inspection, MQL5 profiling and line marks), MQL5 alert runner/subscription/editor
  tests (warm-up, includes, inputs, compile failures, live-tick and bar-close frequency), Store `.mq5`/`.mqh`
  compile/import/rescan/sync/include tests, Studio MQL5 preview/editor/library tests, language-aware
  picker/log/breakpoint texts, panel drafts reset on script switch, MCP `language` tests and iCloud
  script sync tests.
- `layout_tests` pass for the workspace layout; `cargo clippy` is clean for the root crate and the
  engine repository; all `assets/locales/*.po` catalogs and the template pass the i18n tests and
  `tools/changelog.sh check` accepts `changes/mql5-indicators.json`.
- User documentation lives on branch `feat/mql5-indicators` in `degenview/docs`
  (`docs/pine/mql5.md`, sidebar link and `docs/public/images/pine/mql5-studio.png` captured from
  the app gallery), pushed from the docs checkout.
