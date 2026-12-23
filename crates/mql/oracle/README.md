# Oracle helpers

Original MQL5 helper scripts and harnesses that run on the Windows VM with MetaTrader 5 /
MetaEditor and measure the behaviour this crate must reproduce. All code here is original;
never copy MetaQuotes examples, documentation or `.mqh` sources into this repository.

## MetaEditor compile conformance (stages 1–2)

`metaeditor-conformance.sh` copies `conformance/valid`, `conformance/invalid`,
`conformance/semantic_valid` and `conformance/semantic_invalid` to the VM
(`C:\dv\mql\conformance`), runs `MetaEditor64.exe /compile` on each file, fetches the logs and
writes `conformance/metaeditor.json` plus UTF-8 log copies under `conformance/logs/`. The corpus
currently has 48 original scripts: 9 valid syntax, 14 invalid syntax, 6 semantic-valid (including
diagnostics/warnings cases) and 19 semantic-invalid. Rust tests check parser accept/reject on the
syntax folders, checker accept/reject on the semantic folders, first-error line agreement for
semantic errors, and warning-line agreement on semantic-valid scripts. Diagnostic column
differences and the syntax warnings not yet emitted are listed in `docs/known-differences.md`.

Usage (from the repository root):

```sh
./oracle/metaeditor-conformance.sh
```

Defaults: VM `nico@192.168.64.7`, key `~/.ssh/kali_ed25519`, VM folder `C:/dv/mql`, lock file
`C:\dv\VM-LOCK.txt` (override with `MQL_VM_HOST`, `MQL_VM_KEY`, `MQL_VM_DIR`, `MQL_VM_LOCK`).
The script refuses to run while the lock exists, writes its own lock line `mql-conformance |
MetaEditor run | <UTC time>`, works only inside `C:\dv\mql`, and removes the lock on exit.
Never put real broker credentials on the VM; compilation needs no account.

### MetaEditor 5.0.0.6416 on the Windows VM (measured 2026-12-23)

- Path: `C:\Program Files\MetaTrader 5\MetaEditor64.exe` (terminal and tester 5.0.0.6416 beside
  it; portable data folders inside the install directory).
- Command line: `MetaEditor64.exe /compile:"<file.mq5>" /log:"<log path>"`. **Keep the quotes
  around both paths**; unquoted paths launched the GUI instead of compiling. In PowerShell use
  `Start-Process -Wait -PassThru -WindowStyle Hidden` (never `& $exe`, which returns before the
  editor finishes).
- `/s` performs a syntax-only check (no `.ex5` written). A full compile writes `.ex5` next to
  the `.mq5`.
- Logs are UTF-16 LE with BOM and CRLF. A good log ends with
  `Result: 0 errors, 0 warnings, ...`; `/s` logs use lowercase `result`. Diagnostics read
  `file(line,column) : error 149: ...`, `file(line,column) : warning 36: ...`.
- Exit code on build 6416 is counter-intuitive: `1` means success (0 errors, warnings allowed),
  `0` means compile errors or a missing source file (which writes no log). Parse the result
  line rather than trusting the exit code.
- `#if` / `#elif` are not MQL5 preprocessor commands: MetaEditor answers error 109 "invalid
  preprocessor command"; `#ifdef`/`#ifndef`/`#else`/`#endif` work.
- `int x = 0x;` is accepted with warning 36 ("hexadecimal constant is incomplete - 0 assumed")
  and value 0.
- `struct Point` is rejected with error 282 "identifier already used": `Point` is a predefined
  identifier in this build (our conformance script uses `SamplePoint`).
- No demo account or login is required to compile; terminal64.exe was never launched for these
  measurements.

The first compile after the VM idles can take ~10-35 s; later files take ~1-3 s. The conformance
run above recompiled the corpus in under a minute.

## Runtime probes (stage 3)

The stage 3 runtime oracle ran original `.mq5` probes on the logged-in MetaTrader 5 build 6416
terminal on the same Windows VM on 2026-12-23. Each probe is compiled with MetaEditor, copied to
`MQL5\Scripts`, attached to a chart from the Navigator, and writes `key=value` lines to
`MQL5\Files\numeric_probe.txt`; `Print`/`PrintFormat` lines land in the terminal journal
(`MQL5\logs\YYYYMMDD.log`). The VM lock protocol is the same as above; no orders or account
data are touched. Probe sources are in `oracle/probes/` (plus `oracle/NumericProbe.mq5`), outputs
in `oracle/measurements/` (`probe*.txt` and `journal_print_lines.txt`), and the regression tests
that pin the measured values are in `tests/oracle_runtime.rs`.

What the probes measured (MT5 build 6416):

- **Integer/number conversions:** casts truncate toward zero and wrap to target widths
  (`char(300)=44`, `(short)70000=4464`, `int` overflow wraps to `INT_MIN`), `uint/ulong` casts
  match, `MathRound` rounds ties away from zero.
- **`DoubleToString`:** fixed notation with half-away rounding and up to 16 decimals for
  non-negative digits; negative digits select scientific notation with half-even ties and an
  exponent formatted `e±NN`. `Print`/`%s` default formatting uses fixed notation for decimal
  exponents `[-6,16]`, scientific outside with a compact fixed fallback for values below `1e-6`
  that fit in 9 decimals, and keeps `.0` for integer-valued doubles; `-nan` keeps its sign.
- **`PrintFormat`/`StringFormat`:** C-style `%d/%i/%u/%x/%X/%o/%f/%e/%E/%g/%G/%s/%c`, flags
  `- 0 + space #`, width and precision, including `%g` significant-digit rules and truncating
  `%.Ns` strings.
- **`NormalizeDouble`:** half-away decimal rounding with an `FLT_EPSILON` tolerance in the scaled
  domain (so `1.005` with 2 digits is `1.01`, while `0.00499999` stays `0` and
  `0.004999999` rounds to `0.01`); negative digits leave the value unchanged; zero drops sign.
- **Strings:** `StringToInteger` saturates at signed 64-bit bounds and accepts only a decimal
  prefix; `StringToDouble` accepts `.5`, `5.`, `1e2`, `0x10`, `nan`/`inf` with sign and
  saturates overflow to `inf`. `StringTrimLeft/Right` mutate the argument and return the removed
  character count, `StringToLower/Upper` mutate in place and return `bool`, `StringFill` fills
  the existing length, `StringSetCharacter` returns `int` `1/0`, `StringCompare` compares
  case-insensitively first and ranks lowercase before uppercase on case tie; measured string
  methods on `string` are `Length`, `Substr`, `Find`, `Replace`, `Split`, `TrimLeft`, `TrimRight`,
  `Init`, `Fill`, `Reserve`, `Compare` (unsupported guessed methods such as `Len`, `ToLower`,
  `Trim`, `Double` were rejected by MetaEditor). Array `.Size()` exists.
- **Colours:** all 140 measured `clr*` names/values and canonical names (aliases `clrCyan` ->
  `clrAqua`, `clrMagenta` -> `clrFuchsia`); `ColorToString` with `true` returns a canonical name
  when one exists, otherwise `R,G,B`; implicit colour-to-string and `Print` use the same.
  `StringToColor` accepts case-insensitive `clr*` names without surrounding whitespace, and
  comma-separated `R,G,B` components parsed as decimal or `0x`-hex and masked to bytes.
- **Arrays:** an array with a size or an initializer list is static (`ArrayIsDynamic=false`);
  only an uninitialized `T name[]` is dynamic. `ArrayResize` fails with `-1` and last error
  `4007` on static arrays and `4011` for a negative size; `ArraySetAsSeries` returns `false` on
  static arrays; `ArrayCopy` never grows static arrays but grows dynamic destinations from the
  requested offset; `ArrayFree` only clears dynamic arrays; `ArrayBsearch` returns the first
  duplicate on a hit and the last compared index on a miss.
- **Date/time:** `TIME_DATE=1`, `TIME_MINUTES=2`, `TIME_SECONDS=4`; `TimeToString` defaults to
  flags 3 (`YYYY.MM.DD HH:MM`), flags 0 returns the epoch string, and flags compose date/time
  fields. Common `StringToTime` forms (`YYYY.MM.DD`, `YYYY/MM/DD`, `YYYY-MM-DD`, compact
  `YYYYMMDD`, optional `HH[:MM[:SS]]`) parse as UTC; out-of-range month/day normalizes through
  calendar arithmetic.
- **Nonexistent names:** MetaEditor rejected `TimeDay`, `TimeDayOfWeek`, `TimeHour`,
  `TimeMinute`, `TimeMonth`, `TimeSeconds`, `TimeYear`, `TimeDayOfYear`,
  `PlotIndexGetDouble` and `PlotIndexGetString` as undeclared identifiers; they were removed
  from the catalogue.

Not measured by these probes (still in `docs/known-differences.md`): runtime diagnostics for
dynamic integer division by zero, allocator-dependent `StringBufferLen`, extreme `NormalizeDouble`
digits beyond the common 0-8 range, `PrintFormat` of `nan`/`inf`, and terminal-specific timezone
settings for `TimeCurrent`/`TimeLocal`/`TimeTradeServer`.

## Buffers, objects and screenshots (stages 4-5)

Planned original helpers (each lands with its stage and records the MT5 build it was measured
on):

- `ExportBars.mq5` — export a symbol/timeframe window as CSV for DegenView's custom data source.
- `DumpBuffers.mq5` — attach an indicator via `iCustom`, dump every buffer with `CopyBuffer`.
- `DumpObjects.mq5` — dump every chart object, its properties and anchor points.
- `PlotStyle.mq5` — dump plot/indicator properties as MT5 resolves them.
- `Shot.mq5` — fixed-size `ChartScreenShot` for paired visual comparison.

## VM hygiene

- Coordinate through `C:\dv\VM-LOCK.txt`: check it before any build or GUI run, write
  `session | what | start UTC`, wait if another session's lock is recent (< 90 min), delete when
  done. Work only under `C:\dv\mql` (this project's folder); never delete other folders.
- Avoid Windows reserved file names (`con.*`, `nul.*`, `aux.*`).
- Disk free is about 9-10 GB; keep logs and `.ex5` files lean and clean build artifacts when no
  longer needed.

## Stage 4 probes (in progress)

`oracle/probes/Stage4Constants.mq5` and `ModeConstants.mq5` measured the MQL5 constant values on
build 6416 (`oracle/measurements/stage4_constants.txt`, `stage4_mode_constants.txt`). Notable
differences from the earlier catalogue: `PERIOD_H1..MN1` are `16385..49153`, `INIT_FAILED=1`,
`INIT_PARAMETERS_INCORRECT=32767`, `INIT_AGENT_NOT_SUITABLE=65535`, `INDICATOR_*` and `PLOT_*`
property ids differ from a sequential guess, `DRAW_SECTION=4`/`DRAW_HISTOGRAM=2`/`DRAW_ARROW=3`
are not sequential, `EMPTY_VALUE=DBL_MAX`, and `MODE_OPEN=0`, `MODE_LOW=1`, `MODE_HIGH=2`,
`MODE_CLOSE=3`, `MODE_VOLUME=4`, `MODE_SPREAD=6`, `MODE_REAL_VOLUME=7`. Nonexistent constants
(`SHRT_MIN`, `ERR_NO_ERROR`, `CHART_CHANGE`, `OBJ_POINT`, ...) were removed from the catalogue.

### Indicator buffer fixture

`oracle/indicators/SmaSample.mq5` is an original simple moving-average indicator used to measure
real `OnCalculate` buffer data. `oracle/scripts/DumpIndicator.mq5` loads it via `iCustom`, copies
bars and buffer values over the same positions, and writes `indicator_case.csv`; the measured
outputs are `oracle/measurements/indicator_sma_eurusd_h1.csv` (200 bars) and
`oracle/measurements/indicator_sma_gbpusd_h4.csv` (150 bars; same probe with GBPUSD/H4). The
Rust `tests/indicator.rs` runs the original MQL source through the engine and checks every
computed bar after the 14-bar warm-up against MT5 (tolerance 1e-6).

`oracle/scripts/DumpBuiltins.mq5` exports EURUSD H1 bars together with the buffer values of
the built-in indicator handles (`iMA` SMA/EMA/SMMA/LWMA, `iRSI`, `iATR`, `iStdDev`, `iMomentum`,
`iCCI`, `iBands`, `iMACD`, `iStochastic`, `iADX`, `iOBV`, `iVolumes`, `iSAR`) to
`oracle/measurements/builtin_eurusd_h1.csv`. `oracle/indicators/BuiltinHandles.mq5` is the
original test indicator that calls those handles and copies their buffers; `tests/indicator.rs`
compares every pinned buffer against the fixture (with warm-up/history tolerances for recursive
averages). `iSAR` remains an unpinned approximation.
