# MQL5 scripts and indicators

DegenView's MQL5 engine lives in the public repository `degenview/mql` (crate `degenview-mql`)
and is currently synced into this workspace as `crates/mql` (`publish = false`) until publication
is approved. The engine is pure: preprocessing, parsing, type checking, lowering and a bounded
interpreter; it never reads files, the clock or the network. The embedding app supplies bars,
symbols, a clock and cancellation through the `runtime::Host` trait and receives neutral outputs
(outputs, indicator buffers, chart objects and diagnostics).

## Where things live

- `degenview/mql` — engine source, design (`docs/design.md`), measured differences
  (`docs/known-differences.md`), oracle probes/fixtures (`oracle/`), corpus (`corpus/`) and tests.
- `crates/mql` in this workspace — workspace copy of that crate; `layout_tests.rs` checks its
  dependency and source-layout rules.
- `docs/mql5-plan.md` — implementation plan and stage status/log.

## Rules

- Never copy MetaQuotes documentation, examples or `.mqh` sources into either repository; probes
  and fixtures under `oracle/` are original measurements from the Windows MT5/MetaEditor VM.
- The crate must never panic on script input; unsupported features fail with named `MQL7xxx`
  diagnostics, runtime failures with `MQL4xxx` codes.
- MQL source text, symbols, script names and script-generated messages are never translated.
- Debugger and profiler are explicitly unsupported for MQL5 in the first release; show the
  unsupported state rather than Pine controls when Studio supports `.mq5` files.

## Current status

The engine stages 0–7 are merged in `degenview/mql` and the crate is included in this workspace.
`ScriptStore` now tracks `ScriptLanguage` (`pine`/`mql5`, backward-compatible Pine default),
stores `.mq5` files for MQL5 scripts, compiles them through `degenview-mql` (mapping diagnostics
to the Studio compile record with `mql-local-1`) and keeps `.mq5` through duplicate, rename,
import and rescan; script sync snapshots/projections carry `language: "mql5"` while omitting it for
Pine (preserving existing Pine hashes), and conflict copies/adopts keep the language. Remaining
Stage 5 app work: Studio language/editor highlighting/completion and
Problems/Inputs/Logs wiring, chart host indicator runs/object drawing, MCP/iCloud language
shapes, pseudo-locale check and screenshots/docs.
