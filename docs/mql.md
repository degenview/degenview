# MQL5 scripts and indicators

DegenView's clean-room MQL5 engine lives in the public repository `degenview/mql` (crate
`degenview-mql`) and is synced into this workspace as `crates/mql` (`publish = false`) until
publication is approved. The engine is pure: preprocessing, parsing, type checking, lowering and
a bounded interpreter; it never reads files, the clock or the network. The app supplies bars,
symbols, time handlers, a clock and cancellation through the engine's `runtime::Host` trait and
receives neutral outputs (indicator buffers, plots, chart objects, diagnostics, print/alert lines).

## Where things live

- `degenview/mql` — engine source, design (`docs/design.md`), measured differences
  (`docs/known-differences.md`), oracle probes/fixtures (`oracle/`), corpus (`corpus/`) and tests.
- `crates/mql` in this workspace — only the library crate source (`src`, `Cargo.toml`, `README.md`,
  `LICENSE`) needed as a temporary path dependency until `degenview-mql` is published. The engine's
  integration tests, oracle fixtures, corpus, conformance data and workflows stay in
  `degenview/mql`; `layout_tests.rs` checks this copy's dependency and source-layout rules.
- `src/model/pine/script.rs` — `ScriptLanguage` (`Pine` default / `Mql5`), stored with each
  `LocalScript` and serialised backward compatibly.
- `src/store/scripts/mod.rs` — `.pine`/`.mq5` files, templates, import/export, duplicate/rename,
  rescan and compile records (`mql-local-1` for MQL5; diagnostics mapped to the Studio shape).
- `src/host/mql/` — input-schema adapter, compiler diagnostics adapter, and `chart::ChartRuns`,
  the per-instance background runner and neutral-output/chart-object mapper.
- `src/model/pine/instance.rs` — chart instances carry `language` (older saved instances default
  to Pine); `host::pine::chart::ChartRuns` handles Pine instances and `host::mql::chart::ChartRuns`
  handles MQL5 instances, with `ui::chart::card` combining their panes, legend rows, styles and
  logs in instance order.
- `src/pine_studio/` — one Studio for both languages: MQL5 compile/open/save, Problems, Inputs
  schema, Logs, editor lexer-based highlighting and token-based completion. Debugger and profiler
  are disabled for MQL5 with an explanatory panel.
- `src/mcp/pine/` — the existing Pine script tools accept/return `language` (`pine`/`mql5`) and
  route MQL5 scripts through the engine compiler/input schema for list/get/create/update/save/
  compile/inputs/apply/chart-instance tools.
- `src/sync/record/project/mod.rs`, `src/host/sync/scripts.rs` — script snapshots carry
  `language: "mql5"` only for MQL5 scripts; Pine projections keep their existing hashes, and
  conflict copies/adopts preserve language. `docs/mql5-plan.md` tracks stages and remaining work.

## Rules

- Never copy MetaQuotes documentation, examples or `.mqh` sources into either repository; probes
  and fixtures under `oracle/` are original measurements from the Windows MT5/MetaEditor VM.
- The crate must never panic on script input; unsupported features fail with named `MQL7xxx`
  diagnostics, runtime failures with `MQL4xxx` codes.
- MQL source text, symbols, script names and script-generated messages are never translated.
  Interface strings go through `tr!`/`tr_n!`/`tr_c!` and every catalog in `assets/locales/*.po`.
- Scripts are sandboxed: no files, network, DLL/EX5 imports, resources or blocking UI. MQL5
  Expert Advisors, trading and MQL4 are a separate stage and are refused.
- Debugger and profiler are explicitly unsupported for MQL5 in the first release. Saved MQL5
  script alerts are not wired to the alert subscription worker yet; `Alert()` output appears in
  Logs, and creating a saved alert for an `.mq5` script explains that limitation.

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
- Indicator runs use host bars/symbol/timeframe properties, mapped to the chart's `Kline` series
  and refreshed incrementally (`prev_calculated`), preserving earlier buffer values; a failed run
  leaves the last valid output visible. Runtime errors and warnings appear in Diagnostics/logs.
- Print/Comment/Alert output appears in the chart/Studio Logs pane; MQL diagnostics appear in
  Problems and the Problems chip.
- MCP tools expose MQL5 scripts through the existing Pine script domain: `language` is returned
  by list/get/compile and accepted for `create_pine_script` (`language: "mql5"`) and inline
  compile; chart instances carry language and inputs use the MQL schema.

## Not done yet / known limits

- MQL5 indicator `iSAR` parity, `CopySeries` and `SeriesInfoInteger` optional output overloads,
  history-dependent warm-up offsets, and other measured differences are listed in
  `degenview/mql/docs/known-differences.md`.
- Saved MQL5 `Alert()` subscriptions are not wired yet. `iCustom` runs a snapshot of a saved
  MQL5 indicator with a matching name from the script catalog; its includes are not resolved
  inside the snapshot.
- `.mqh` include files are resolved by file name from the script library folder (`ScriptStore`,
  Studio and preview compiles); they are not yet scanned, synced or managed as saved library
  scripts, and diagnostics inside an included file point only at the root source position.
- Paired MT5-vs-DegenView screenshot comparison for an original MQL5 indicator is not recorded in
  this repository yet; engine buffer fixtures and deterministic chart output tests are checked in
  under `crates/mql/tests` and `src/host/mql/chart.rs`.
- `degenview/docs` user documentation PR/screenshots are pending because the docs repository is
  separate from this workspace.

## Verification

- The engine's own repository runs its integration tests, oracle fixtures, corpus and hardening
  (`degenview/mql`, 109 tests); this workspace compiles the library copy as `degenview-mql` and
  exercises it through the app's chart/Store/Studio/MCP integration tests.
- `cargo test -p degenview --lib` passes the full app library suite (9780 passed, 247 ignored), including
  `host::mql::chart::tests` (indicator run, mapped plots/objects, input overrides, style overrides
  and a live-tick update keeping history), Store `.mq5` compile/import/rescan/include tests,
  Studio MQL5 preview/editor tests, MCP `language` tests and iCloud script sync tests.
- `layout_tests` pass for `crates/mql` and the workspace layout; `cargo clippy` is clean for the
  root crate and `degenview-mql`; all `assets/locales/*.po` catalogs and the template pass the
  i18n tests and `tools/changelog.sh check` accepts `changes/mql5-indicators.json`.
- User documentation lives on branch `feat/mql5-indicators` in `degenview/docs`
  (`docs/pine/mql5.md`, sidebar link and `docs/public/images/pine/mql5-studio.png` captured from
  the app gallery), pushed from the docs checkout.
