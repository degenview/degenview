# Pine and Pine Studio guidance

## Runtime

- Pine engine stays under `src/pine/`; it and Pine domain types in `model/` are pure (no egui
  types). Alerts and subscriptions compile the same modules.
- Unsupported behavior is never silent: stand-ins emit `ignored_features` warnings
  (`PINE7001`–`PINE7006`) and live in `misc_builtins`; object results or feeds without one stay
  `PINE9003` errors.
- Arrays, maps, matrices and objects live in `RuntimeState` by handle and are freed by
  `runtime::reclaim` (mark and sweep) once nothing reaches them. A chart state is looked at after
  each confirmed bar, a request's state after each candle it commits, never during a bar (handles
  are on the interpreter's stack then). Handle numbers repeat only after a rewind, which takes back
  everything that could name the old ones; `RuntimeState::sweep` is rewound with `next_reference`.
  - A checkpointed state (`runtime::rewind`) is never weighed or swept: its checkpoint holds values
    aside that name collections the state no longer reaches, and the evaluation is thrown away,
    garbage and all. A nested request does commit on such a state. Whatever releases a checkpoint
    and keeps the state must call `collect` after the release; it looks at the requests' states
    too, whose own commits were skipped while they were marked.
  - A sweep is due (`Schedule`, part of the state) when the collections made since the last one,
    weighed as they are at the end of the bar that made them, add up to what that sweep walked (at
    least 32k elements), or after `max(128, walked / 128)` bars, since dropping a reference makes
    nothing. A loaded history is swept whole, requests' states included. Keep both bounds tied to
    what a sweep walks: a fixed interval makes long histories quadratic.
  - A session-level cache must not hold a handle (`library_constants` skips any value that holds
    one).
  - Roots: variables (`var`/`varip` stashes among them), `expression_values`, histories, what
    `ta.valuewhen` kept. A request's results hold nothing of the state (`SiteValue` has a heap of
    its own). `sweep` names every `RuntimeState` field, so a new one does not compile until it is
    traced or marked as holding no handle. A handle kept anywhere else (a `Session` field that
    outlives a bar, a `SecuritySite` field, a new vector in `ta::State`) must be added there.
  - A history is a root as far back as the program can read it, read off the syntax
    (`reclaim::history_reads`): `a[3]` keeps three bars, a computed offset keeps all. Each
    `expression[n]` has its own depth. Older
    entries keep their now dangling handle, so a new reader of a history by name has to be counted
    there. The replay of a skipped request bar (`variables_as_of`) does not count: a request
    looks handles up in its own state, never in the chart's.
  - Only series that have held a handle are walked: a new place that appends to a history calls
    `Reclaimer::note`.
  - A debugging session frees nothing (`keep_everything`). Garbage made inside one bar (a loop
    allocating a million arrays) lives until the bar ends.
  - Check changes with the differential tests in `reclaim/tests.rs` (`collect_every_time`).
- `log.*()` goes to `Session.logs`, never `RuntimeState` (rollback would discard it). Opt-in
  (`ExecutionController::with_logs`); readers apply `LogBatch`es in order via `LogHistory`. Limits in
  `pine::logs`; read [Pine Logs](../pine-logs.md) before changing them.
- `ta.tr`, `ta.atr`, `ta.kc`, `ta.kcw`, `ta.dmi` and `ta.supertrend` are checked against TradingView's
  own logs; what still differs and how to measure more is in
  [`ta.*` against TradingView](../pine-ta-parity.md). Read it before changing them.
- Debugger (`pine/debug/`, [Pine debugger](../pine-debugger.md)) is opt-in: `Session::debug` is
  `None` unless `attach_debugger` ran; hooks (statement loop, `invoke`, `execute_bar`,
  `request.security` evaluator) test it and call `#[cold] #[inline(never)]` helpers. Never hook
  `eval`, `budget` or any per-expression path, or add debugger-less work to the statement loop.
  Check `runtime/session/` changes with `tools/pine-bench.sh <base-rev>` (interleaved A/B;
  checksums prove both builds ran the same program). Watches/conditions must parse with
  `pine::debug::parse_expression`; its allow-list takes only calls that neither write state nor
  allocate a handle, tested against a clean run.
- Profiler (`pine/profile/`, [Pine profiler](../pine-profiler.md)) shares the gate: `Session::hooks`
  is `None` unless `attach_debugger` or `attach_profiler` ran (one or the other); statement loop,
  `invoke` and `execute` test it and call `#[cold] #[inline(never)]` helpers.
  - Keep the statement loop's shape (block-level test plus second loop measured 1–2% slower in
    layout alone).
  - Every `hook_before` needs `hook_after`/`hook_failed`; every `hook_enter_function` needs
    `hook_leave_function`.
  - Region = statement or user function, keyed by its parser anchor offset; library code
    (`context.scope`) is never timed.
  - Keep `Σ line time + not attributed = total` exact (tests assert it on a stepping clock).
  - `ProfileKey` (text plus `PreviewState::run_identity`) must cover all a script sees in the preview
    run; a new chart-run input (`host::pine::chart::ChartRuns::update`, `ChartFrame`) goes into the identity and
    `DebugFeed`.
  - Bench: `tools/pine-bench.sh <base-rev> <head-rev>` (head must be a commit; `profiled_*`
    workloads = recorder cost).
- `request.footprint()` handles are stateless (footprint = bar index; `volume_row` = bar index +
  row); data in `Session::footprints`, outside `RuntimeState`, so rollback leaves it alone. Read
  [Pine volume footprints](../pine-footprint.md) before changing the algorithm: mostly inferred.
- `ta.*` and a missing (`na`) source bar, as measured on TradingView (Binance bars, probes P03/P09, and the 120-bar comparison in [`ta.*` against TradingView](../pine-ta-parity.md#a-missing-source-bar)):
  `ta.ema`, `ta.rma`, `ta.macd` and the legs of `ta.kc`, `ta.tsi` and `ta.rsi` are `extra::Derived`
  averages: a `na` bar gives `na`, leaves the state alone and the average starts as the mean of the
  first `length` values that exist. `ta.rsi` is `na` while `ta.change(src)` is (the `na` bar and the one
  after). `ta.stdev`, `ta.variance`, `ta.median`, `ta.range`, `math.sum` and the stdev of `ta.bb` /
  `ta.bbw` skip the `na` bar and keep their value there (`last_valid`). `ta.wma` is `na` on the bar and
  later windows hold the last value before it in its slot. `ta.dev` stays strict (TradingView is,
  against its own manual). **Measured on TradingView, still
  strict here** (`na` for `length` bars after a gap, where TradingView carries on): `ta.cmo`,
  `ta.correlation`, `ta.hma`, `ta.mode`, `ta.vwma`, `ta.mfi`, `ta.percentrank`, `ta.highest`,
  `ta.lowest`, `ta.highestbars`, `ta.lowestbars`, `ta.rising`, `ta.falling`, `ta.cum`: what each does is
  in [`ta.*` against TradingView](../pine-ta-parity.md#a-missing-source-bar). Every other `ta.*`
  function is unmeasured here. A per-bar growing field of
  `ta::State` is a `rewind::Log`, never a `Vec` (a checkpoint would copy it).
- `ta.*` edge rules measured on TradingView (probes P09-P11): `ta.cmo` is `na` on a window where
  nothing moved (0/0); `ta.cci` repeats its previous value when the window is flat; `ta.mfi` is 100
  whenever the down flow is 0 (up flow or not) and, because a missing change counts the source on both
  sides as the reference code reads it, has its first value on bar `length - 1`; `ta.stoch` repeats the
  previous raw %K when the source sits exactly on a window with no range (a source 5e-11 off it is `na`) and is
  `na` when the range is 0 and the source is elsewhere; `ta.percentile_linear_interpolation` and
  `array.percentile_linear_interpolation` interpolate at the 0-based position `p * n - 0.5` held
  in `[0, n - 1]` (nearest rank is `ceil(p * n)` and already matched). `ta.wvad` on a bar without a range
  is `na`: **not measured** on TradingView.
- A chart run's output is of one series (`host::pine::chart::Series`: `SymbolInfo` with the market
  and chart type, the timeframe, a price-based type's `Construction` and bar length). A restart for a
  new source, inputs or colours keeps the last valid output up; over another series only what the
  script declares is kept (`Declared`: where it draws and what can be restyled), never what it
  computed, which is of other bars (bar-index right-aligned, so old plots, candles and drawings would
  land on the new ones). Until the new run answers there is no output: the chart draws
  `VisualOutput::placement`, and `status`/`output` say `None`, never an empty result. Whoever reads
  a run that no frame may have brought up to date says what it has to be of: `last_outputs` takes the
  series (snapshots), `status_of` the instance and the series (MCP). Anything new the chart passes a
  run that changes what its bars are goes into `Series`, not into a second check. Whoever hands a
  card its candles keeps its timeframe theirs, drawn or not (`Chart::note_arrival`, the Studio
  preview, which drops a fetch in flight when its market or timeframe changes).
- An output numbers bars from the first one its run saw, and a stopped script's ends early. The
  host keeps each result with the bars it was computed over (`Computed`) and hands the chart a copy
  laid on the chart's bars, matched bar by bar by open time (`BarMap`, `VisualOutput::on_bars`),
  so what draws it takes output bar `i` for chart bar `i`. That covers a stopped run, a kept last
  valid output after older history was paged in or a gap was filled, and the frames before a new
  bar's run answers. `status`/`output` stay on the run's own bar numbers (the report, MCP).
- A stopped script's state ends on a whole bar: `halt` restores the state before the failing one,
  and where a history replay kept none, `settle_failed_replay` runs the earlier bars again, off the
  evaluation deadline (cut short, it would leave another half-run bar).
- Execution-model gaps: [the audit](../reviews/pine-execution-model-audit.md); read it before relying
  on rollback exceptions. Still open: broker orders do not survive a rolled-back tick; runtime errors
  do not halt the script.
- Locals share the flat variable table, so none may share a name with something else alive at once.
  `syntax::rename` makes that true when the session is built (first, before `hoist::lazy_history` and
  `call_binding::bind`, so those judge variables and not written names; for the script
  and each imported library): a local or parameter whose name is also a global, a builtin variable
  (`low`), a parameter or another local becomes `name#<site>` (`name#L<n>_<site>` in the nth library,
  where every local is renamed), and every read `scopes::resolve` bound to it follows (the head of a
  dotted name too; a call that reads no variable keeps its name). A name nothing else uses stays as written; a
  global always does. `Parameter::name` is the label named arguments use, `Parameter::slot` the
  variable. Nothing saves or restores values around blocks, loops or calls to hide a global, and a
  function reads the global whatever its caller declared. A call still parks its locals' previous
  values (`invoke_with`'s `saved`, `restore_saved`) so none outlives it. A loop counter or block local
  that nothing shares stays in the table, so `i[1]` reads the previous bar's last count. `var`/`varip`
  locals are set at entry (stash value, else unset so the declaration initialises them). A call
  stashes only the ones that are set: "declared" is "present in the table", so a `var` in a block
  that has not run must leave no entry (not an `na`). TradingView initialises it on the block's
  first run (measured 2026-11-28).
  - **`for [x, y] in` and outer names** (TradingView, measured 2026-11-28; it looks like a
    compiler slip there, copied because scripts are written against what runs). Where the nearest
    `=` declaration or loop variable of a name (parameters not counted: a global wins over a
    parameter of its name) is an `=` declaration, the body reads that variable;
    `scopes::resolve` binds it so and lists the loop's slot as `unread`, which the rename turns
    into `_`. The single form and the counting loop always read their own variable. A `for ... in`
    name cannot be assigned (`PINE3075`, CE10174). The type checker gives a shadowing pair name the
    outer variable's type, which is what runs. Not copied: TradingView refuses a use that does not
    type-check for both the loop's type and the variable's (we check the variable's), and `name[1]`
    on a `for ... in` name (CE10070).
  - **A call that reads no variable keeps its written name; a variable is held under its slot.**
    `call_binding::is_declared_call` says which, mirroring the chain's order: a builtin
    (`is_builtin_call`: `route_of`, plus the by-value names in `is_by_value`: `request.*`, `log.*`,
    `ticker.*`, `str.split`, …), `Type.new` of a declared type, and a function or constructor of an
    imported library (`lib.f`, `lib.Type.new`). So `log.info(...)` and `lib.f()` work in a function
    that has a local `log` or `lib`, and the post-rename passes
    (`security_slice`, `replays_chart_bars`, `looks_ahead`) still see `request.security`. A call on a
    variable (`levels.push(x)`) is renamed with its receiver. `resolve_identifier` finds variables and
    fields by the held name and every builtin table (`market`, `flags`, `builtins::color`/`constant`,
    libraries, named constants, enums, `ta.*` variables, `line.all`) by `rename::display_text`, so
    `color.red` is the constant where `color` is a local without that field. The debugger applies the
    builtin part of that rule to a watch, condition or logpoint (`DebugExpression::in_scope`); it
    refuses constructors and the script's functions. A new builtin family
    must be a `Route` or listed in `is_by_value`; `every_registered_function_is_a_builtin_call` fails
    otherwise.
  - Anything that shows a name uses `rename::display_name` (`level#42` → `level`). The debugger builds
    its `SourceMap` from a renamed copy (`ScopeEntry::name` is the interpreter's name, `display()` the
    script's) and `DebugExpression::in_scope` rewrites a watch's names through the scope at the frame,
    so `u` in a block that hides a global `u` is the block's.
  - New code that reads or writes a variable by name does so after the rename; a pass that runs before
    it (the compiler, the type checker) sees the names as written.
- `varip` (`Session::intrabar`): globals kept by name, user-function locals by call-site stash key
  (`invoke_with`'s `stash_key`, via `intrabar_key`). After an unconfirmed tick
  `capture_intrabar_objects` keeps what each `varip` variable and `varip` UDT field points at plus
  every reachable array, map, matrix and object (they live in the rolled-back `RuntimeState`;
  imported types' `varip` fields indexed too); the bar's next tick gets them back. `intrabar`
  cleared at a new bar and at the close. Keep these out of `RuntimeState`: it is rolled back, and
  one extra set there once measured 11% slower with four sessions (`simultaneous_x4`).
- Builtin variables read with `[]` (`hlcc4[1]`, `ta.tr[1]`) are recorded by `read_history_builtins`
  at each confirmed bar's end; names found once by `history_builtin_names`. Inside
  `request.security` the same call runs in the request's frame, before its candle is committed
  (`evaluate_higher_timeframe`), so `ta.tr[1]` reads the requested series' previous bar.
- `strategy.*` state reaching the `expression` of `request.security`, `request.security_lower_tf` or
  `request.seed` is a compile error (`PINE3074`, TradingView's CE10059), `check/request_rules.rs`.
  A request's own broker is empty, so nothing it could read there is meaningful. It is a
  flow-insensitive data-flow pass over the whole script: variables, assignments (also after the
  request), conditions around them, objects, collections, functions and parameters carry the state.
  Measured on TradingView (2026-11-26), including quirks that are copied on purpose: only the first
  condition of an `if` chain or `switch` is followed (not `else if`, not later arms); the value of
  `x = if …` ignores lines it does not use, a function body counts every line. Symbol, timeframe
  and `strategy.long`/`strategy.short` are fine. Do not "fix" a quirk without compiling the case on
  TradingView first; a stricter rule breaks working scripts. When probing, compile every case with a
  fresh message timestamp: an earlier rule here was measured from stale ones and was wrong.
- Breakpoints and watches: local `scriptDebug.state` setting (never synced; in `sync::record::policy`'s local
  keys).
- `once` finished flag: `RuntimeState::once_finished` (by site key), deliberately in working state:
  a rolled-back unconfirmed realtime tick keeps the structure active until the block runs on a
  closing tick (as TradingView documents). Condition evaluated every bar (like `if`) so `ta.*` keeps
  history.
- Map `for [key, value] in m` uses the map's insertion order and reads each value when its
  iteration starts. Replacing a value does not change the order; adding or removing a key during
  direct iteration raises `PINE4039`, including changes through aliases. This follows the documented
  TradingView restriction on changing a map's size; the exact error timing and visibility of
  replacement values have not been verified on TradingView. A `map<float, V>` exposes numeric keys
  as floats, including whole-number keys that share the internal lookup key with an integer.
- A map made with `map.new<K, V>()` keeps its declared types and refuses a write of any other
  (`PINE4040` at run time; `PINE3073` when the checker knows the types): `put` and `put_all` widen an
  int to a float and take `na` as a value, nothing else. A slot declared as a script type or enum is
  only checked to be an object handle or an enum member; which type it is, is the checker's. A refused
  `put_all` stores nothing. `map.new<K, V>(...)` takes no arguments (`PINE3072`).
  Checked on TradingView (2026-11-25): `put`/`put_all` with a wrong key or value type, and
  `map.new<K, V>(1)`, are compile errors; a `map<string, int>` goes into `put_all` of a
  `map<string, float>` and into a `map<float, float>` parameter, but a `map<float, float>` does not
  go into a `map<int, float>`, and a `map<int, float>` cannot be assigned to a `map<float, float>`
  variable (`Ty::assignable`: a call may widen, an assignment may not).
- `matrix.*`: `matrix_builtins` (names in `MEMBERS`, offered directly by the editor).
  - Element arithmetic (`sum`, `diff`, `mult`) via `operators::apply` (ints stay ints, `na`
    propagates); float numerics (`pow`, `kron`, linear algebra) convert to
    `pine::builtins::matrix::linalg::Dense` (NaN = `na`) and back.
  - Bad shape/operand `PINE4037`; index/range outside `PINE4010`.
  - `Bound` holds six arguments (`matrix.fill`); more needs `BOUND_CAPACITY` raised and
    `tools/pine-bench.sh` run.
  - `det`, `inv`, `pinv`, `rank`, `eigenvalues`, `eigenvectors` in `linalg::Dense`: LU for
    `det`/`inv`, one-sided Jacobi SVD for `rank`/`pinv`, EISPACK `tred2`/`tql2` for eigen. `na` cell
    gives `na` (matrix/array of `na` for the others); singular `inv` is a matrix of `na`: data never
    stops a script. Eigen only for symmetric matrices, else `PINE4037` (TradingView names the same QL
    algorithm, silent on others).
- Drawing functions are exactly `drawings::{LINE,LABEL,BOX,LINEFILL,TABLE,POLYLINE}_MEMBERS` and
  `CHART_POINT_NAMES` (`handles` takes no `set_*`/`get_*`): misspelt members are compile errors;
  editor offers these names. Drawings store bar indexes and `time_anchored`; `set_xloc` re-reads
  coordinates and flips it. Label `yloc` stored with its price, ignored (may be `na`) above/below the
  bar; `PineLayer::label_y` resolves it against the candle, price scale unaffected.
- `table.cell_set_*` creates a blank cell if undefined (inferred). `text_font_family`
  (`font.family_default` / `font.family_monospace`) is stored as `FontFamily` on labels, boxes and
  cells and drawn through `chart_render::font_id` (egui's monospace face), measured in the same face.
  Bold/italic are not drawn and are warned via `ignored_features`, never silently dropped.
- Drawing calls bind through `drawings::parameters(name)` (`parameters.rs`, TradingView's order,
  handle first; `point_parameters` for the `chart.point` form of `line/label/box.new`): constructors,
  setters, getters, `copy` and `delete` all take their arguments positionally or by name, in any
  order. A new drawing function gets its entry there (a test fails for a member without one); never
  read `args[n]`. `pine::compiler::signatures` is the one lookup of a builtin's parameter names
  (its table, `ta`, collections, drawings): the editor's signature help and `ignored_features` both
  read it, so a positional argument (`label.new(…, text.format_bold)`) is warned like a named one.
  A method-style call (`lbl.set_text_formatting(…)`, also on `f()`) is warned under the builtin the
  checker resolved it to (`Checked::builtin_methods`, by call site); a receiver of unknown type
  (an untyped parameter) and a `chart.point` held in a variable (so the point form is not seen)
  are not.
- Text sizes are measured on TradingView (a probe of every size, drawn there and here with
  `gallery_of_a_script`, `ui::chart::card::snapshot_tests`), in `ui::pine::geometry`, never inline.
  Table and box text (`block_font_size`) is its named size in pixels: 8, 10, 14, 20, 36; a cell is
  1.68 font sizes high and 0.58 wider than its text (`cell_padding`), a table sits 10 points from
  the plot's edge. Label text (`label_font_size`) is 7, 9, 12, 18, 24, a bubble 2.1 font sizes high
  and 1.55 wider than its text (`label_padding`, `label_pointer`): the same names are smaller on a
  label. A numeric size (`Size::Points(n)`) is `n` for a table or box and `n * 12 / 14` for a label.
  A `plotshape` label shape (`shape_label`) keeps its text at the normal label size; its bubble and
  its tip's distance from the bar (11, 23, 38, 56, 75 points) grow with `size`. Measured heights
  match to a pixel at every size; widths differ by a few percent because the font does.
  A box's text is clipped to its top and bottom but runs past its sides, as on TradingView (a
  `size.huge` `0123` is wider than a narrow box).
  A line's `extend.right` runs past its second point and `extend.left` past its first, so a line
  written right to left swaps sides and an upright one extends up or down. A linefill is the band
  between the two lines run on only to the sides both extend (`LineExtend::shared`). Its extended
  ends lie where each line first leaves the plot enlarged by its own width and height on every
  side, which shows when the lines run opposite ways. It is drawn as two triangles that meet where
  its outline crosses itself (`geometry::band_triangles`). Boxes differ: their sides are by
  position, whichever of `left`/`right` is larger. All measured on TradingView.
  An extended box (`extend.*`) runs to the plot's edge from any distance, with no border on that
  side (`geometry::extended_box`), and its text stays placed by `left`/`right`. TradingView does the
  same once it has loaded those bars; before that it places the text of a box on older bars within
  the view, which is not copied (probe by scrolling back first).
  Unmeasured: the text a `plotshape` puts beside a non-label shape (reads the label scale) and the
  size of `plotchar` glyphs (always 12 points).
- Hover tooltips (`tooltip=`, `label.set_tooltip`, `table.cell_set_tooltip`):
  `hover_targets_in_order` gives drawn rectangles in paint order across scripts (behind-chart labels,
  other labels, then all tables; filled bubble includes pointer) and must keep sharing
  `label_geometry` and `table_placements` with the painters. `pine_chart_render::target_at` picks the
  topmost. Only `LiveOverlays` looks (`Overlays::pointer` is `None` for snapshots), showing egui's
  tooltip on a copy of the canvas response over the target (egui's delay and "only when still"
  apply). Repeated `table.cell` resets it. Unverified vs TradingView: delay, wrap width (320 pt
  here), crosshair hiding.
- `plotarrow()` = `ArrowOutput` (per-bar value, both colours; `offset`/`show_last` applied by
  `ArrowOutput::finished` on read). Length `min_height`–`max_height` proportional to value vs the
  series' largest absolute value (inferred); up arrows under the low, down over the high.
  `plot.style_stepline_diamond` = `PlotStyle::SteplineDiamond` (diamond where value changes). Shapes
  in `pine_geometry` (`arrow_shape`, `diamond_points`); test there.
  `ignored_features::ignored_values` (PINE7004) is empty but kept for the next unsupported constant.
- `ta.pivot_point_levels`: running period OHLC in `ta::State::pivot` (`ta_extra::PivotPeriod`),
  starting at each anchor bar; levels set at a period's end hold until the next ends; `developing`
  uses the running period; Woodie with `developing = true` is a runtime error (`PINE4035`, naming
  TradingView's RE10128). Classic published formulas (reference lists none); Woodie's uses the
  setting bar's open. Unchecked against TradingView output. `ta.rci` = Spearman
  (Pearson on mid-ranks) x 100.
- `timeframe.change(tf)` is per call site, like `ta.change` of the period: `ta::State::periods` (in
  `RuntimeState::ta_states`, key `site_key`) holds where the period found by the bar the site last
  ran on opens, and the same for the bar before (`ta::previous_period`). A run compares the period
  its own timeframe finds for the current bar with the one kept from the previous bar, so the
  timeframe may differ from run to run (`h < 12 ? "D" : "W"` changes whenever the two periods open
  at different times). It is not the previous bar's time cut by the current timeframe.
  - The first run of a site is false. A site that a branch, a short-circuit, a `switch` arm or a
    conditionally called function skips keeps what it found on the last bar it ran on. Two call
    sites, or one function reached from two sites, never share it; inside `request.security` the
    state is the request's own. The runs of one bar (a loop) all compare with the previous bar,
    and what the last run found is what the next bar compares with.
  - `""` is the running series' own timeframe.
  - Periods are cut on the grid of the series the call runs on (`Session::request_grid`, else the
    chart's `symbol.grid`), so a request for a stock counts the same from a crypto chart as from a
    stock one (probe Q1: `"240"`, `"D"` and a mix over ten sessions, 20, 10 and 20, and Bitcoin's
    72, 12 and 60, from either chart).
  - On a 24/7 market a period is named by its bucket's start. On a market with closing hours it is
    named by the first bar the series has in the bucket (`Session::period_of`, from `series_bars`,
    which a stock script that calls `timeframe.change` therefore keeps): a day, week or month opens
    with its first bar, so the day, the week that begins with it and the session's first `"240"`
    are one period, after a holiday too, without a holiday calendar (probe Q2, AAPL 30m around
    Labor Day and New Year: `"D"` before noon else `"W"` 16 and 20, else `"M"` 21). A history that
    starts inside a period names it by its first loaded bar. `time("W")` still reads the calendar's
    Monday where TradingView reads the first traded day (Q2: 8 September against 7).
  - It does not read the chart's previous bar (`last_committed_open_time` only guards against a
    repeated bar).
  - Measured on TradingView over fixed windows. Per call site (probe R2, BINANCE:BTCUSDT 4h,
    2026-11-01..11-15): global every bar 14; `if` over the window 13; `if inw and hour == 4` 13;
    `if hour == 4` that also runs before the window 14; each side of an `if`/`else` 13; ternary,
    `and`, `switch` arm 13; a conditionally called function 13, from two sites 13 and 13; two sites
    on every bar 13 and 13; `"D"` and `"W"` at `hour == 4` 14 and 2; a three-run loop 39; inside
    `request.security` 14 and 13. A timeframe that varies (probes R6, R8): `"D"` before noon else
    `"W"` 25; `"W"` at 04:00 else `"D"` 37; `"240"` and `"D"` on alternate bars 69; through a
    function 25; in a request 26; a loop naming `"D"`, `"W"`, `"240"` 69, 81, 83; weeks against
    months to November 31, 88 and 1866; `""` 83 of 84 bars. Stock (probe R9, NASDAQ:AAPL 30m,
    18 sessions): `"D"` 17, `"240"` 35, `"D"` before noon else `"240"` 35, `"240"`/`"60"`
    alternating 197, `"D"` before noon else `"W"` 31. `""` inside `"D"`, `"W"`, same-timeframe and
    `"720"` requests (Q3) 14, 2, 84 and 28. DegenView gives the same values on the same bar times
    (`"2W"` on AAPL 1D needs the yearly week anchor of `degenview_market_core::market::bucket`). Not measured: a
    stock's `""`. `ta.*` in a `for` loop still pushes one history entry per run (audit items 20/21),
    which `timeframe.change` does not.
- `session.*` reads `trading_session::MarketSessions` by `syminfo.type`: crypto 24x7 UTC (session =
  UTC day); `stock` New York 09:30-16:00 weekdays, pre- from 04:00, post- to 20:00 (on a half day,
  `session::is_early_close`, regular to 13:00 and post- to 17:00). Charts show the
  regular session, so `isfirstbar`/`islastbar` equal their `_regular` forms; a bar of a day or more
  is a whole session (`ismarket` true, pre/post false). First/last bar from the neighbouring bar's
  open time (`histories["time"]`), stateless. Known gap: `hour`, `dayofweek`, `time(..., session)` and
  other calendar parts default to UTC, not the exchange zone, so stocks differ from TradingView;
  `syminfo.timezone` and `session.*` use the exchange zone.
- `runtime.calculation.mode` = `Session::alert_mode` (set by `ExecutionController::with_alert_mode`
  for alert subscriptions). `timeframe.main_period` uses `Session::chart_bar_seconds`, set by the
  security evaluator while `bar_seconds` is the requested timeframe's. `weekofyear`: Sunday–Saturday,
  week 1 holds January 1 (inferred; reference only says "week number of the year").
- The chart's bar length (`timeframe.in_seconds()`, the window of a bar's intrabars) is told, not read off
  the gap between bars: a bucket cut short by midnight (the last of a `59s` day lasts 24 s) or a
  session's first bar after a night would give a length the chart does not have. The hosts pass the
  timeframe the chart is set to (`ExecutionController::with_timeframe_seconds`, `time::bucket::seconds_of`,
  Pine's 30-day month); a price-based chart's candle length (`with_bar_seconds`, which also turns the
  footprint's intrabars off) comes first; only a caller that passes neither (tests) infers the length.
  `bar_seconds` is a length (`timeframe.in_seconds()`, comparisons between timeframes), never an extent: where a
  time-based bar ends is its own close (`Session::bar_end`: `close_time + 1`), which `time_close`, a bar's
  intrabar window and the completion of a higher-timeframe bar all use. Pine's month is 30 days and a real one
  has up to 31, and a `59s` day ends in a 24 s bucket. A price-based chart's bars have no close of their own, so
  they use the length, a month, quarter or year the calendar's (`bucket::close_time`).
  What the provider could not give for a series (`Session::security_series`, `SeriesAnswer`) is only how things
  stood: it is asked for again after `security_retry_after` (15 s) and at once after a rebuild. What it did give
  (even an empty list) is kept for the run, the bars of one history load, and not beyond: a rebuild
  (`Session::reset`) asks again, since the chart it answered for may have grown or a live candle moved on (the
  host's own cache answers a repeat of the same span cheaply).
- `strategy.*` statistics: `strategy_builtins::statistic`, computed from the broker per read (trade
  lists) except equity extremes, kept by `Broker` as bars arrive (`EquityExtremes`, rolled back with
  state) and merged with the running bar. Losses negative in averages (`avg_losing_trade`), positive
  in `grossloss`; drawdown from running peak (starting at initial capital), run-up from running
  trough; percentages against those. `margin_liquidation_price` stays a warned `na` (no margin model).
- Trades carry order comments (`OpenTrade::entry_comment`, `Trade::{entry,exit}_comment`; exit
  `comment_profit` / `comment_loss` replace `comment` on limit / stop fill), shown in trade-list hover
  (`Trade::comments`) and MCP, and highest/lowest seen price for
  `strategy.{closed,open}trades.max_runup/max_drawdown(_percent)` (positive, pre-commission, closed
  quantity). `Broker::process` touches open trades at the open, each trigger price and intrabar path
  vertex (a trade closed at the next open skips that bar's range); with no pending orders, high and
  low.
- `strategy.risk.*` sets rules on `Broker::risk` (latest wins; invalid call changes nothing).
  `Broker::process` rolls the trading day (exchange zone, `Broker::zone`); `check_risk` runs after
  each bar's equity is recorded. A hit limit cancels pending orders, closes trades at the bar's
  close, then `place` ignores orders: `max_drawdown` (from peak equity, cash or %) and
  `max_cons_loss_days` for good; `max_intraday_loss` (from the day's best equity) and
  `max_intraday_filled_orders` (per filled order, reversal counts once) until next day.
  `allow_entry_in` and `max_position_size` act on `strategy.entry` only. Checked at bar closes, so a
  limit can be passed intrabar unseen. OCA (`oca_name` with `oca_type` cancel or reduce) applies to
  entries and orders; an exit's own `oca_name` is still ignored.
- `input.*` arguments matched by name or position in `pine::inputs::arguments` (per-function order;
  `input.int`/`float` take a range, or `options` when the third place is a list).
  `InputDefinition::control` gives the editor beyond the value type: `input.price` is a float;
  `symbol`/`session`/`text_area` and `timeframe` without `options` are strings with own controls
  (`pine_studio::inputs`). Stored values stay plain `InputValue`, so saved inputs are unchanged.
  `display` is warned.
  A value holds its input's declared type (`InputValue::typed`: a whole number for a float input
  is a float), in defaults, `options` and stored overrides alike. `CompiledProgram::input_sites`
  maps each `input.*` call to its variable, from the same walk that builds the schema; never find
  inputs a second way. Value overrides and edits: `pine::inputs::values`.
  `pine::inputs::points` pairs `input.time` / `input.price` into chart points; `confirm = true`
  and "Reset points" are in [Interactive inputs](../interactive-inputs.md).
- `active`: compiled by `pine::inputs::activity` into `InputDefinition::active`, an expression over
  inputs declared above (by name) and script constants (folded to literals), evaluated by
  `InputSchema::is_active` on edited values with `compiler::constant_value` (also folds comparisons,
  `and`/`or`/`not`, `?:`). Failing → card disabled; input keeps its value, script reads it. Anything
  else (series, call, later input, non-bool) warns `PINE7001` and leaves it editable. MCP input tools
  ignore it.
- Declaring a builtin variable's name (`open = 1`, local `float hl2 = ...`, loop counter):
  `PINE7006` warning; `CE10190` if the builtin was read above it (`structure_validator::check_name`).
  Neither "always an error" nor the manual's "any read anywhere": the corpus accepts a read below a
  local shadow outside its block (`aVFtPnUh`) and unread shadows of `low`, `hl2`, `second`
  (`mwTRA4dO`, `aVFtPnUh`, `5YEHyvSL`). Parameters may reuse the name with a warning. TradingView's
  message text is undocumented.
- Calls that skip bars (`check/execution_model.rs`, TradingView's texts, measured 2026-11-29). Three
  separate checks, so one call can get two: `CW10002` anywhere in the right operand of `and`/`or`
  (but not in the condition of a ternary written there, nor in a method's or field's receiver);
  `CW10003` anywhere in a local block a bar can skip (loop bodies, and `if`/`switch`/`while`/`once`
  decided by a series); `CW10004` a call that is itself the value of a series ternary arm, or of a
  later `else if` condition or `switch` test of a chain whose first condition is series (followed
  through operators and method receivers, not into call arguments or `[]`). In a chain only the first
  condition (with the `switch` subject) and an arm's own decide that arm; `else` follows the first. Only `CW10002` ignores what decides: a branch on an
  input, constant or `syminfo` value is silent. What is series is decided in `check/series.rs`.
  A typed parameter is series, and so is what the function makes of it, even from constant arguments.
  Stateful: `ta.*` except `ta.tr`, `math.sum`, `fixnan`, and every script function or method that
  calls one or reads the history of its own series (a variable's; not of a call or expression, nor of an object or enum value). Change a rule only with a TradingView
  measurement. Not copied: a function reading a `var float x = 0.0` global in `if x > 0`, and a
  `for` body whose condition variable turns series further down. Not measured: library functions
  (not warned). Tests keep bundled indicators, demos and the committed corpus scripts free of
  diagnostics. Bump `COMPILER_VERSION` when what a compile reports changes.
- Keep execution linear in bars and a tick independent of them: move `request.security` site state
  in and out, share function bodies with `Arc`. Benchmark: `PINE_CORPUS_BARS=5000
  PINE_CORPUS_REPORT=1`; ticks: the `ticks_after_*` workloads, whose two lengths should take the same
  time.
- **Never copy a state.** What may be undone (a realtime tick, a bar run on its own that can fail, a
  request's developing or read-ahead candle) runs on the state itself under `runtime::rewind`:
  `checkpoint`, then `rewind` or `release`. There is one chart state, `Session::working`;
  `uncommitted` says it holds an unconfirmed bar. A history replay (`bulk_replay`) runs unmarked and
  settles a failure by running again.
  - A value per bar is a `Log`; objects by handle are a `Table` (arrays, maps, matrices, instances,
    tables). Both copy only what changes. A builtin that takes an entry out to work on it uses
    `Table::lend`/`give_back`: `Lent` copies on the first mutable borrow, so reads are free.
  - A plot-like output's per-bar vectors are only appended to while the script runs, and are listed
    in `rewind/outputs.rs`; shifts and `show_last` apply to the copy handed out.
  - Everything else is bounded by the script and copied by `checkpoint`. A new `RuntimeState`,
    `SecuritySite` or `ta::State` field is placed there (they are destructured, so it does not
    compile until it is).
  - Never replace a `Log`, `Table`, history, `ta.*` state or request site wholesale: its marks go
    with it, and a rewind keeps only the entries it finds. Take a request site out of `securities`
    through `Session::through_site`.
  - Not covered: `Session::output` still builds the whole output after every update, and a
    collection the script grows with the chart is copied by the first tick write to it.

### request.security slices

A `request.security` expression that reads script variables (`longTrend` in
`request.security(sym, "15", longTrend)`) needs the statements that compute them run on the requested
series. `runtime::security_slice` finds them at build time, per request.

`syntax::scopes` (`resolve`, once per `build`) is the single scoping authority for static analysis:
it maps every identifier read, call head, declaration, assignment target, loop variable and function
parameter to a `Binding` (`Global`, `Local(LocalId)`, `Parameter { function, position }`, `Free`).
Keyed by source offsets, so it survives cloning the tree. An analysis asks it; it does not re-derive
Pine's scoping from names. Its rules are the ones `invoke_with` runs with (below), so a change to
how a name is scoped changes `scopes.rs` and its tests, not each analysis.

The module is a directory: `mod.rs` (`build`, `slice_for`, the position rule), `effects.rs` (what
functions and statements change), `reads.rs`, `locate.rs` (the blocks around a request), `members.rs`
(the builtin member tables).

- **What is sliced.** The statements **before the request** that declare, `:=`-reassign or may fill
  what the expression reads, through other statements and the script's functions. A statement may
  fill a collection through `array.push(samples, x)`, `samples.push(x)`, a call of the script's own
  function that changes the parameter it gets the variable as, or the global collection it changes
  (`Functions::{mutated, global_writes}`, a fixpoint over the call graph). A function that only reads
  its argument is not replayed. Unknown collection members count as mutating: `READ_ONLY_MEMBERS`
  lists the array/map/matrix queries and matrix predicates that do not.
- **Where the statements come from.** The top-level ones before the request's own, and those before
  the request in the blocks around it (`Location`, found by `locate`; replayed without re-checking
  the block's condition, since the request was reached). `evaluate_higher_timeframe` runs the slice
  in the request's own state, before the expression, with its own empty `Session::intrabar` (a
  `varip` there acts like `var`; the chart's is untouched).
- **Scoping, aliases and overloads.** Reads and writes are scope-aware, through the bindings: a
  block's own `level` is not the global. Plain-copy aliases are followed (`alias = samples`, also one
  a block or a helper makes, and one an inner block reassigns); a builtin's collection argument is
  found by its `id` label or its position. Aliases are per local (two blocks' `alias` are different
  `LocalId`s): `Walker` keeps what each was copied from as it walks in source order, a block's
  additions reach the enclosing block when the statement they belong to ends and never a sibling
  block, and the globals' aliases are groups of names (`Aliases`). Decisions that depend on the
  runtime's name-keyed variable table stay by name (a slice that would define a global a
  request-block local of the same name hides gets no slice). A function call follows the overload
  the type checker resolved (`Call::target`), all same-name ones when unresolved; a function's
  parameters, and the names its body declared before reading them, are not
  reads of a global (a `Local` or `Parameter` binding), the same scoping `invoke_with` runs them
  with. A dotted call of a builtin namespace (`ta.sma`) never matches a script function called
  `sma`, for writes as for reads, and a call the type checker resolved to a script method has that
  method's own effects, not the builtin ones of its name.
- **Position rule.** A name that is rebound (declared, `:=`) counts only before the statement that
  reads it (`Facts::writes_needed`, a limit per needed name). A statement's `Facts` are computed once
  (`FactsCache`), however many requests it precedes. A collection changed through its value,
  a `var`/`varip` and a `level[1]` read also see later writes.
- **No slice.** A statement in a block cannot be replayed when it declares something, reads a name a
  block declared, or sits in a loop or `once` body: when it would be part of the slice, the request
  gets no slice and reads the chart's values. A name that a block around the request declares before
  it (`level = 20.0` in the `if` it is in, a loop variable) is not resolved to the global of that
  name: the expression reads the chart's value (`security_globals`), and when the slice would define
  a global of that name the request gets no slice. A statement that makes a `request.*` call is never
  in a slice (nesting; its names keep the chart's value via `security_globals`), and requests inside
  functions are not sliced.
- **Alias groups.** Only script globals (`Binding::Global` on both sides of a copy) alias, and a
  copy (`a := b`, `a = b`, also in the blocks of an expression) reaches only the changes that start
  after it in the source, or any when it copies into a `var`/`varip`, which keeps it for the next
  bar (`Aliases::reaching`). A copy after a change in the same loop body is not seen as reaching it.
- **Alerts.** `alert()` does nothing while a request runs (`security_depth > 0`: a slice, or a
  function the expression calls): only the chart's own run fires alerts, and the once-per-bar ledger
  stays its own.
- **Request context.** The site's state starts at `bar_index` −1 (`RuntimeState::before_first_bar`),
  so a request's first candle is bar 0 and `barstate.isfirst` is true on it. `barstate.*` in a request
  follow the chart bar the call runs for (`ChartBar`). A candle is realtime when the chart bar is and
  the candle ends after the history did (`Session::history_end`: the end of the chart's last history
  bar, and with a live bar after it the moment of the load, `Session::now_ms`, which lies inside that
  bar). A candle that closed before the load is history even inside the live chart bar: of the 15m
  candles of a live 4h bar only the one forming at the load is realtime (TradingView probe S2,
  2026-11-24), and a developing candle on a historical bar is history.
  `islast` belongs to the requested series, not to the chart bar: it is true on the series' final
  candle on every chart bar that reads it, a `"1D"` request with `lookahead_on` on each chart bar of
  the day still forming (probes A, R3, R4). A series folded from the chart's bars has it on the
  candle that holds the chart's last bar's final instant (`ChartBar::last_end`, the end of its bucket:
  a 5h bar opened at 20:00 ends at midnight); a series the provider holds (finer, foreign) by its last
  candle (`SeriesEdges`). `islastconfirmedhistory` is the series' last candle that closed by the
  history's end, whose successor ends after it (folded) or the last in the list that closed by it
  (provider): `"1D"` on a 4h chart has it on yesterday's day (probe P12), a `"15"` request on the
  live 4h bar on the candle closed last before the load, and a closed stock's last hourly candle has
  both (probe S2). So a lower-timeframe request reads no `islastconfirmedhistory` on the chart's last
  confirmed history bar (probe R4: 15, 60 and 120 read 38, 240 54) and the forming candle is the one
  with `islast` and `isrealtime`. `barstate.isnew` in a request is true on history and, in real time,
  on the first tick of the chart bar that opens the candle; a chart bar that starts inside a candle,
  or a later tick, reads false (`ChartBar::new`; TradingView probe C, 2026-11-21: one true tick per
  requested candle open, none on a mid-candle chart bar). TradingView fires it one tick after the
  chart bar that opened the candle (feed latency, not modelled here), and a finer request's own
  candles open between the chart's ticks: probe R3 (BTCUSDT 5m, 9.6 minutes) read isnew true on 29
  of 1,373 ticks for `"1"`, about three per candle open, which this runtime cannot show: a series
  the provider gave is asked for again on a realtime tick only once it is 30 s old
  (`Session::security_live_refresh`, the host cache's lifetime), so a candle opens in the list up to
  that long after TradingView shows it. Before that refresh a bar that opened after the load read an
  empty list for as long as the chart stayed loaded (real window, BTCUSDT 5m with a `"1"` request,
  14:20: `n = 0`). A refresh the provider fails keeps the candles the run had; history runs never
  refresh (a rebuild asks again).
  `barstate.ishistory` in a request is `!isrealtime`, the final incomplete candle included. Probes
  A and B (2026-11-21) read ishistory 0 and isrealtime 0 there; that did not reproduce. Measured
  2026-11-23 to 11-26 (flags islast isconfirmed ishistory isrealtime islastconfirmedhistory), the
  setup of those probes with the market closed (AAPL 1D, `"1M"`, `lookahead_on`, US Thanksgiving)
  reads `0 1 1 0 1` on Oct 1, 15 and 30 as they did and `1 0 1 0 0` on Nov 2, 10 and 20; the
  incomplete candle also read ishistory 1 on XETR:SAP, TSE:7203 and ASX:BHP closed, on the history
  bars of a live BTCUSDT 4h chart and in Bar Replay on BTCUSDT 1D. Not checked: the primary NASDAQ
  feed and intraday replay (paid plans).
  `barstate.isconfirmed` in a request is true once the candle closed, and on history also for a
  developing candle (`lookahead_on`) that closes by the history's end (`ChartBar::loaded_end`): the
  candle is complete in the data whichever chart bar reads it. The candle still open at the
  history's end, and one developing in real time, read false (TradingView probes A, B and R1). The
  same holds for the elements of a finer request: the newest intrabar of a live chart bar is still
  forming, so it runs as a tick (`ChartBar::has_closed`, no commit) and reads islast + isrealtime and
  not isconfirmed (probe S4, BTCUSDT 1h, a `"5"` request at 13:11: `38 54 9`, the second tick on; a
  script that ran through the candle's close keeps the flags it had then, which a fresh load cannot
  reproduce). A finer request to another symbol takes the same path (`serve_finer_series`), not the
  higher-timeframe one: the last intrabar stands for the chart bar and the first with `lookahead_on`,
  on history and on the live bar alike (probe S5: ETHUSDT `"5"` on a BTCUSDT 1h chart reads offset
  55 / 0 on a history bar and 20 / 0 on the live one at 13:22, like BTCUSDT's own).
  A stock's buckets are cut on its session, not the UTC day (`bucket::Grid::UsEquities`, see
  [Market data](market-data.md#timeframes)): `SymbolInfo::grid` is the chart's grid, the provider
  says another symbol's (`SecurityDataProvider::grid`), and every `time::bucket` helper takes it. A
  4h candle of AAPL ends at 13:30 and at 16:00 New York, so a request closes the chart bar that ends
  there, and a day, week or month ends at the close of its last weekday (`Grid::session_end_ms`),
  not at the next UTC midnight (TradingView probe A8, 2026-11-25). A bucket that stops before the
  next one opens means a candle's successor is not found from where it ends: use
  `time::bucket::following_end` (the next bucket that can trade, `Grid::following_end_ms`), as
  `islastconfirmedhistory` does for a folded series. Asking for the bucket at the candle's own end
  answers with the same week again, and no stock week or month was ever the last confirmed one
  (AAPL 1D, 2026-11-26: the completed week and month read it). The differences that remain
  (extended hours, holidays, the `time("D")` of a day) are listed in
  [Market data](market-data.md#timeframes).
  `gaps_on` puts the value on the chart bar that closes the candle (`SecurityRequest::gaps_on`,
  `Session::owns_value`), and on the live bar that closes it the developing candle's value; with
  `lookahead_on` on the bar that opens the candle. Every other bar is `na`, for the chart's own symbol
  and another alike (probe S6b, BTCUSDT 1h live, a `"120"` request over the last three bars:
  `-60 / na / -60` and, with `lookahead_on`, `na / 0 / na`; `"60"` reads `0` on the live bar, which
  is its candle's only chart bar). A finer request ignores `gaps` (probe S6: `"5"` reads the same
  candles with it as without).
  `timeframe.change` in a request is per call site of the request's own state, so it is false on
  the first candle of the series (see the per-site rule above), TradingView-measured.
  A chart bar completes a higher-timeframe candle when its own end (`ChartBar::end`, the end of its
  bucket) reaches the candle's, never `open_time` plus the chart's length: a monthly chart is a
  nominal 30 days, so a 31-day month would never close its quarter or year and the `"3M"` / `"12M"`
  request would arrive one bar late (TradingView probe R5, BTCUSDT 1M).
  The chart's bar length is Pine's nominal one for a calendar bar (`bucket::nominal_length`):
  `Session` reads it off the bars when the app does not state it, and a 31-day month measures
  2,678,400 s, which made a `"M"` request on a monthly chart look finer than the chart and be served
  from other candles (real window, BTCUSDT 1M: `"W"` span 102, `"M"` span 33; now 100 and 23, as
  TradingView).
  A request finer than the chart reads the last of the chart bar's intrabars, the first with
  `lookahead_on` (an AAPL 1D chart reads a `"60"` request's 15:30 candle, and 9:30 with it, probe S1);
  its `timeframe.change("D")` sums to 0 over a window for the last intrabar and to the number of
  days for the first. A candle belongs to the chart bar its last instant falls in, the bar running
  from where it opens to where it closes (`Session::bar_end`, `serve_intrabars`): a stock's daily bar opens at 14:30 UTC and
  its 4h candles are cut at 12, 16 and 20 UTC, so the 12:00 candle that ends at 16:00 belongs to the
  day it ends in, not to the day before, and a 31-day month holds its last day (probes R2 and R5).
  On a realtime chart bar the same `lookahead_on` still returns the chart bar's FIRST intrabar, for a
  bar the script loaded inside and for one that opened while it ran, and `lookahead_off` the latest
  (probe S3, BTCUSDT 5m, `"1"` request, 2026-11-24); the Pine docs say a realtime bar returns the
  latest intrabar whatever the setting, TradingView does not.
  The chart's last bar is read from the data, never estimated with a length: `Session::load_history`
  takes the live bar's own open (`live_open`, from `ExecutionController::rebuild`), because
  `last open + 30 days` put `last_bar_time` on March 31 on a monthly chart with a live April bar and
  made the January-March candle the last one. The provider's range is `[start, end)` and covers up to
  where the last bar closes, the later of its calendar end (`bucket::bar_end`) and its open plus the
  chart's length (a stock's :30 hourly bar is off the UTC grid): cut at "October 1 + 30 days" the
  provider never sent October 31. `time_close` of a month, quarter or year is the calendar's
  (`bucket::close_time`; TradingView, BTCUSDT 1M: 31 days for October, 28 for February, the next bar
  opens at the close); other bars keep open + length. `Session::security_series` lives for one run:
  `reset` clears it, so a reloaded history asks the provider again. Not done: TradingView's
  `timeframe.in_seconds("M")` is 2,628,003 (3M 7,884,009, 12M 31,536,036, probe T2), the engine's
  month is 30 days (2,592,000); both sides of every comparison use the same nominal month.
- **Lookahead.** `lookahead_on` without an offset on a historical chart bar returns the requested
  bar as it ended, from the period's first chart bar on (TradingView probe P04: 0 mismatches over
  16,497 bars), because the chart's later bars exist. `load_history` keeps the bars it was given, and the
  live bar that follows them as it stood then, as `Session::known_bars` (an `Arc`, copied only when `looks_ahead` finds a `request.security` whose
  `lookahead` is not literally off; the chart bar replay passes truncated bars, so nothing past the
  replay point is read). `advance_site` evaluates the known bucket once, `commit = false`, on the
  first call in the bucket (`SecuritySite::ahead`) and reuses it. Another symbol needs none of this:
  the provider's candle of a historical bar is already the finished one. So the historical bars of a period still forming read it as it
  stood at the load, live price included (TradingView, BTCUSDT 4h, `"D"` request: all of today's
  bars read the price at the moment the script was added, while the live bar went on), and keep that
  until the next rebuild. A bar past the known bars or a realtime bar reads the developing candle as
  before, and `expr[1]` + `lookahead_on` is the previous
  completed bar, unchanged. A request's expression runs on the series of its candles, so a nested
  request reads ahead in those: `SecuritySite::known` holds the candles (the provider's, or the
  outer series' known bars folded).
- **Spans the chart's bars do not fold.** `time::bucket::nests(requested, chart)` says whether a
  requested bucket's boundaries are all chart bar boundaries. When they are not (45 minutes on 30
  minute bars, a month on weekly bars), `security_request` serves the chart's own symbol from the
  provider like another symbol (`straddles`), and fails with `PINE4021` when the provider has no
  such candles. `calc_bars_count` limits a request to the newest candles of its timeframe up to the chart's
  last bar, and it is a count everywhere, never elapsed time (a month, a weekend or a holiday makes
  time a poor measure of candles): it is clamped to `MAX_SERIES_CANDLES` once, where it is read
  (`calc_bars_count`), travels as `SeriesDepth::Newest(n)` in the `SecurityKey` (the provider fetches
  that many candles ending at the chart's end), and the evaluation start is an index into the
  candles the source gave (`newest_first_index`, another symbol) or the start of the n-th newest
  bucket counted over the chart's bar times (`Session::bar_opens`, `window_start`; a bounded scan, not
  a calendar walk); older chart bars read `na`, and no pre-chart warm-up is fed in. A request nested
  in another has no window. The unit is the same everywhere, candles of the timeframe the request
  asks for, and the candle still forming at the chart's last bar is the newest of them
  (TradingView, probes D and E: daily with `n = 1` gives only today's chart bars; `"60"` with
  `n = 8` on a live 4h chart at 08:xx gave values to 3 chart bars, the 8 hours back). For a finer
  timeframe (`request.security` and `security_lower_tf` alike) the window starts at the n-th newest
  finer candle that opens before the chart's last bar ends (`newest_first_index`): earlier chart
  bars get no intrabars (`na`, or an empty array), a chart bar the window cuts gets the intrabars
  inside it, and the expression never runs on the older ones. On the chart's own timeframe the count
  is of chart bars. **Known divergence:** on TradingView several requests on one timeframe in a
  script share one window and the largest `calc_bars_count` wins for all of them (daily with 1, 2
  and 3 in one script all see 3 days); here each request is windowed by its own count. A chart that opens inside a candle reads that first candle whole from the provider
  (`SecuritySite::first_candle`, set by `warm_up`) when it completes, and in `ahead_value` only
  when the run has the candle's last bar. The own-symbol warm-up (`WARM_UP_CANDLES` = 300 candles before the chart,
  and never fewer than 500 candles in all) stays, a deliberate and known divergence from
  TradingView, whose request has no candle before the chart's first bar (probe P04: `bar_index`
  requested from 4h is `na` on the chart's first bar). `WARM_UP_CANDLES` is in `host::pine`; how
  many candles a series is asked for, and how, is in `market-data.md`.
- **Returned references.** A request's result is a `SiteValue` (`runtime/site_value.rs`): arrays,
  maps, matrices and user-defined objects are copied into a heap of the value's own
  (`ReferenceExport`, which remaps nested references as part of one copy, so repeated references stay
  one object and cycles survive) and copied out into the chart's state every time the value is
  handed over, so what a script pushes to one never shows on a later bar or a second call. Missing
  or unsupported handles, such as drawings, become `na` rather than being read in the chart's state.
- **Adding a read-only member.** Add a new array/map/matrix query to `READ_ONLY_MEMBERS`, or a
  slice will treat it as a write and replay more than needed.

## Editor

- Editing assistance: pure `pine_studio::editor::edit_ops`, not `editor.rs`; text + selection in,
  one `Edit` or `None` out. Character-offset indices; four-space indent; Pine braces unpaired.
- `pine_studio::editor::syntax` is the sole per-text classification: strings from the lexer, comment
  scanning respects strings, names match whole tokens. Never use lexer indent/dedent for editor
  indentation (incomplete parentheses erase them). Outputs `SyntaxRole`s, never colours;
  `classify(source, Some(&table))` takes cached `EditorState::symbols()` (scope-aware, authoritative
  for names), `classify(source, None)` is the lexical fallback for snippets outside the editor.
  - Colours: `ui::editor_appearance` (`current()` editor, `chrome()` code on app background); never
    `theme::syntax` or hard-coded colours in editor code. New role/surface → `model/editor_theme/roles.rs`
    and every built-in theme.
  - Font: `editor_appearance::editor_font()` (size, line height, `editor-code` family, default
    built-in JetBrains Mono: `theme::bundled_editor_font`, OFL, see `assets/fonts/README.md`); layout
    constants follow it (`gutter_width`, `chrome_scale`). No 13-point assumption.
  - Theme and font owned by `host::editor_theme` (saved after a pause, never while Settings
    draws); change through it so all windows repaint. See [Editor themes](../editor-themes.md).
- Completion never compiles, runs, re-lexes or touches network/storage. Builtins from the symbol
  catalog, signatures from `pine::compiler::signatures`: add new builtins to both. `array.*`/`map.*`
  come from `array_builtins::KNOWN` / `map_builtins::NAMES` (signatures `parameters()`), no editor
  edit needed. List shows `COMPLETION_ROWS` (10) and scrolls to the highlight on ↑/↓;
  `completion_keys` consumes keys before drawing, so set `CompletionView::scroll_to_selected`, don't
  read `key_pressed`. Accepting an `Item` with `callable` (builtin functions, user `name(args) =>`)
  writes `name()` with caret inside, unless `(` follows.
- `pine_studio::editor::diff` is the sole saved-vs-source comparison. Cache `EditorState::changes()`
  for gutter, status, popover, revert; never diff while painting. Hunks: zero-based half-open ranges,
  terminators preserved; deleted hunks at `new_lines.start`, no fake rows. `is_dirty()` stays a string
  comparison.
- `revert_edit` rejects stale text; apply via `apply_hunk_edit` (one undo step). Only
  `mark_saved`/`replace_source(saved)` move the baseline. Colors: `theme::editor_diff_*`.
- `pine_studio::editor::symbols` (go-to-definition, rename) reads lexer tokens, not the AST (no spans
  for parameters, loop variables, tuple names, aliases; drops unparsable statements), so it works
  mid-edit. Scopes from each statement's raw leading whitespace; declarations visible from the end of
  their statement and block; values and callables separate namespaces; members, fields, `lib.fn`
  unresolved. Cache `EditorState::symbols()` by text hash. Renames are never reasoned about:
  `SymbolTable::rename` applies, re-analyses, refuses unless every name resolves to the same
  declaration. Test with CRLF and astral characters; ranges are char indexes.
- Multiple carets: egui owns the *primary* caret; `editor/carets.rs` keeps others in
  `CaretState::extra`. With extras, `carets::apply` takes editing/moving keys before egui into pure
  `pine_studio::editor::multi_cursor` (`edit_ops` per caret, one shared scan, edits applied together;
  overlap drops the later caret). Any other text change (egui typing, undo, find/replace, rename,
  sync) fails the `hash` check and drops extras (so undo collapses them); never give extras their own
  undo history. Escape blurs egui's field before editor code, so `apply` reads
  `had_focus_last_frame` and re-takes focus. Clicks: `note_pointer` before egui moves the caret,
  `resolve` on laid-out text after; ⌘/Ctrl-click jumps on a defined name, else adds a caret; ⌥-click
  always adds one.
- Suggestion list and signature panel: `egui::Area`s on their own layer (outside the editor's clip
  rect) following `caret_rect`. `EditorState::caret_hidden` (caret outside visible text, set in
  `show`) hides both and drops the list so Enter/Tab cannot accept an invisible row. Never
  `Area::constrain_to` (pins to the edge instead of hiding).
- Jump flash: `Flash`, the landed character or (`show_line`: profile hot lines, debugger frames) a
  whole-line band behind text that holds, then fades over 700ms.
- Constant colours get a swatch (`editor/swatches.rs`, [Pine colour picker](../pine-color-picker.md)),
  its room a section's `leading_space` from `syntax::layout_job_with_gaps`: text and offsets
  untouched, but such rows are wider than `columns * char_width`; take positions from the galley,
  never a column. Detection: lexer tokens in `pine_studio::editor::color_sites`. Picker edits rewrite
  from the gesture's starting text, one undo step via `UndoGesture`, never a second undo stack.
- Editor rail: `pine_studio/rail.rs` mounts a right panel around the whole editor column (code,
  assistant, debugger) and holds the assistant, profiler and debugger buttons, the preview chart's
  position menu and toggle. It is drawn by `kit::bar::show_column` (the bar's buttons, vertical,
  icon only); add a panel's button there, not to the top bar, whose right run is empty.
- Right-click menu, ⌘-hover cue, inline rename box: `editor/navigation.rs`. An egui `Area` takes no
  focus on its first frame (only measures), so the rename field asks on the second.
- Menu strip: `pine_studio/menu_bar/` draws File, Edit, View and Theme at the top of the editor
  column (a `Panel::top` inside `rail::show`'s remaining area, so it spans the code and the assistant
  and debugger panels). Rows are plain `Entry` data built by `file`, `edit`, `view` and `themes`,
  drawn and sized by `entry` (`fitted_menu_rows`, submenus `menu_fit_rows` inside; an `Entry::Scroll`
  block scrolls past `kit::MENU_MAX_HEIGHT`); a row's command is a `Cmd`. The problems chip
  (`editor::status::ProblemsChip`) sits at the strip's right end, not under the code.
  - **Theme menu** (`themes.rs`): Automatic, the built-in themes and the person's own, as Settings'
    tiles list them, the one worn checked, then "Configure Themes…". The studio holds the app's
    `host::editor_theme::EditorThemeHost` (`PineStudio::new` takes it; `with_script_store`, for tests,
    a placeholder that publishes nothing). The rows come from `EditorThemeHost::choices()` (the worn
    theme and the custom names, no colours), read only while the menu is up. `Cmd::SetEditorTheme`
    runs `EditorThemeHost::select`, the same call as a Settings tile, so every window repaints;
    `Cmd::OpenThemeSettings` pushes `PineStudioAction::OpenEditorThemeSettings`, which the app turns
    into `SettingsHost::open_editor_themes` (the Pine Studio page).
  - **Every item of every context menu in `pine_studio/` is in the strip**, except the rows of a
    list that act on that row alone (Problems, Logs, the debug panel's variables, watches and
    breakpoint list). A context menu and the strip build their rows from one function so they cannot
    drift: `library::script_actions` (picker row menu and File), `editor::breakpoint_rows` and
    `change_rows` (the gutters' menus and Edit's Breakpoint and Change submenus). A new item goes
    into that function, not into a copy.
  - **Edit-menu actions** are `editor::EditAction` (`edit_actions.rs`), requested with
    `EditorState::request_edit` (`Cmd::Edit` from the strip, the app from the macOS menu) and run at
    the start of the editor's next frame. Undo and Redo step egui's own `TextEditState` undoer the
    way ⌘Z does (feed the text, then `undo`/`redo`): there is never a second history. Toggle
    Comment, Duplicate and Move Line call `assists::line_edit`, the function the keys use.
  - **`EditorState::menu_state`** is the Edit menu's enablement. It reads the *stored* caret and
    selection, never the keyboard focus (the native menu's `update_menu` is gated on focus and is
    left alone). Called only while the Edit menu is up: undo availability clones the history.
    What costs a scan of the text (declaration, usages, whether a line can move) is cached by text
    hash, selection and caret.
  - **Keyboard.** A click on the strip makes the editor surrender focus, and an unfocused
    `TextEdit` collapses its selection, which would grey out Cut and Copy as the menu opens. So the
    strip requests focus back for the editor each frame a menu is up (if the editor had it when the
    menu opened) and the frame after a row was chosen, but only while nothing else holds the
    keyboard: the find field, the picker's search or a sheet's field that took it keeps it. The
    strip (and the picker) consume Esc after they have used it, so the editor under them does not
    also close its find bar or drop its extra carets.

## Drawer tabs

- Report, Problems, Profile share `pine_studio::drawer::tab_chrome`: 46px toolbar with a
  `state_field`, hairline, cards of rows. Logs (`ui::pine::logs_view`, shared with the chart
  workspace) mirrors it; keep `TOOLBAR_HEIGHT`, `MARGIN`, `BUTTON` equal.
- Width before height: `chrome::wide` (520pt) puts parts in `chrome::columns`;
  `pine_logs_view::intro` puts a picture beside its steps. Nothing outside a scroll area may exceed
  the drawer (minimum 90pt): bodies `chrome::scroll`, empty states `centered` (scrolls), scroll areas
  `min_scrolled_height(0.0)` (egui's default 64 overflows a short drawer). `drawer_tabs_tests` asserts
  fit at five sizes; `DEGENVIEW_GALLERY_DIR` for pictures.
- Empty tabs: `centered` + `pine_logs_view::intro` (picture, three steps, example; see
  `drawer_intro`), never a bare text placeholder. Inputs too (`drawer_intro::inputs`,
  `drawer_tabs_tests::inputs_fit_the_drawer` at five sizes).
- Pine Studio with no scripts (`pine_studio::library::empty_library`): detail area `centered` +
  `intro`, the two ways to begin as footer; the script picker's list a short form with the same
  picture (`empty_library::short`). No-match search stays the small "No matches" tile. Pictures: `cargo test --lib empty_library -- --ignored`
  with `DEGENVIEW_GALLERY_DIR` set.
- Problems copy button copies all problems (errors first); right-click a row copies it or just its
  message.
- `pine_report::show` / `report_content` (chart settings) keep the compact look. The drawer's Report
  has its own: `drawer/figures.rs` (net profit large, key figures, quieter ones, aligned `grid`),
  `drawer/plot.rs` (the equity and simulation charts: scale at the right edge with the capital,
  readout under the pointer), `drawer/trades.rs` (aligned columns; bars held gives way first when
  narrow). Pictures in both themes: `cargo test --lib gallery_of_the_report -- --ignored` with
  `DEGENVIEW_GALLERY_DIR`.
- Report's Simulation card (`drawer/simulation.rs`) shows `pine::strategy::monte_carlo`: closed
  trades redrawn with replacement (fixed seed, so a report always gives the same figures). Drawing
  with replacement is what spreads the final equity (a sum of the drawn profits, so order never
  changes it); order only shapes the path, so it matters to drawdown. Say that, never "how much came
  from the order". Profits are added as money, so a percent-of-equity strategy is approximated, not
  compounded. Takes `MIN_TRADES` (10) to `MAX_TRADES` (20,000) closed trades: runs shrink from 1,000
  to 100 as the list grows, and `DRAW_BUDGET` is never exceeded, which is why a longer list is
  refused (`Unavailable`) instead of run. A loss is judged on the run's accumulated gain with a
  rounding tolerance, not `equity < initial`, and drawdown is not capped at 100%. Frames reuse the
  answer (or the refusal) until `trades_fingerprint` changes; never run the resampling per frame.
  Figures are painted galleys, so each carries an accessibility label (`Figure::spoken`). Compact
  chart settings report does not show it.

## Manager lifecycle

- **Scripts edited outside the app** (a person's editor, a coding agent in the Scripts folder) reach
  the open editor via `pine_studio::library::external` (pure state machine; `mod.rs` does I/O,
  `disk_banner` asks). The library rescans every 1.5 s (`PineStudio::begin_frame`); the open script's metadata is read every
  ~400 ms (`ScriptStore::file_stamp`); a moved or settling file triggers a rescan and
  `reconcile_open`. Act only on the same text seen twice, 300 ms apart (never load half-written
  files).
  - **Clean editor**: show file text via `editor::apply_script` (one undo step) + `mark_saved`;
    "Reloaded" note in the status strip.
  - **Unsaved typing is never overwritten**: banner offers *Reload from disk* (undoable) or *Keep my
    version* (`rebase_saved`: typing stays, file text becomes the saved baseline, so a later Save
    overwrites on purpose); Save held while open.
  - **Saving checked at the store**: `save_open` uses `ScriptStore::save_if_unchanged(id, source,
    saved_source)`; a file rewritten since the last look is never silently overwritten (next look
    asks at once, `Watch::force`). Equality ignores a missing final newline (`external::same_text`).
  - Not covered: chart instances keep their added source (as after any Save); outside edits make no
    revision; drafts of non-open scripts are unprotected from outside edits.
- `PineStudio` owns its window. `workspace::PreviewState` drives one crypto/stock preview (debounced
  apply, stale output, no alert coordinator). `pine_studio::inputs` renders a precompiled
  `InputSchema`, shared with chart settings.
- Scripts can fail at run time after compiling (some names judged only when run).
  `pine_studio::drawer::problems` is the one problem list: compile diagnostics plus chart and profile
  failures, each only if its run was of the editor's current text, never beside a compile error.
  Problems tab, badge, editor chip and red underline all read it; never handle a failure in one place
  only. `ExecutionController` keeps `last_error`; a no-change update repeats it (else it reads as
  success).
- **New builtins are registered in `pine::compiler::registry`**, which gathers module name lists
  (`array_builtins::KNOWN`, `math::SUPPORTED`, `drawings::NAMESPACES`, `strategy_builtins::NAMES`, …)
  plus inline-evaluated names (`TA_INLINE`, `STR_INLINE`, `OTHER_FUNCTIONS`); compiler and completion
  read it. Module tables remain the interpreter's dispatch: add there **and**, if inline, to the
  registry. Two guards: every registered function runs and is not `PINE4007` (registry ⊆ runtime);
  every `"ns.member"` literal under `src/pine` in a closed namespace is registered or a known value
  (runtime ⊆ registry).
- **Closed** namespace (`registry::CLOSED`): unregistered call is `PINE3053` error with "Did you
  mean". **Value-closed** (`CLOSED_VALUES`): unknown variable read is `PINE3050`. A builtin *function* read without a call (`plot(ta.sma)`, `x = nz`) is `PINE3050` too, in any namespace, open or closed, unless a value has that name (`ta.tr`, `time`): TradingView calls it an undeclared identifier (`name_check::is_function_read`). Add a namespace only
  when both guards pass and the Pine corpus is unchanged. `request` stays open (own `PINE9003`);
  `syminfo`, `strategy`, `runtime` stay open for values (Pine adds variables; `syminfo.cftc_code`
  failed the corpus). A false error on a working script is worse than a missed typo.
- **Own functions and methods are bound too.** The type checker resolves a callable (`callables.rs`;
  id = position among top-level functions); `call_binding::bind` writes `Expression::Call::target`;
  `Session::call_target` runs `Session::callables[target]`, a dotted call's receiver as first
  parameter (`Supplied`). Untypeable calls keep the by-name path in `user_methods.rs`.
  `Session::ignore_routes` disables both `route` and `target`. Read
  [User-defined methods](../pine-user-methods.md) before changing either side; check with
  `tools/pine-bench.sh` (`user_functions*` / `user_methods*` twins must stay equal).
- **Builtin calls are routed, not searched** (a per-execution search of `Session::call`'s families
  cost ~100 string tests before `ta.sma`, 180 before `plot`). At session build `call_binding::bind`
  sets `Expression::Call::route` on every call nothing in the program can capture (no function,
  method, type or import alias of that name or head); `call_routed` (`call_routes.rs`) goes straight
  to the family. The chain handles the rest (user functions/methods, variable receivers like
  `levels.push`, `request.*`, `log.*`, `ticker.*`, debugger watch expressions, parsed separately and
  never bound) and is the backstop raising `PINE4007`. Each family is one method both entrances call.
  - **New builtin → a family. New family → a `Route`, an arm in `route_of` in chain order, an arm in
    `call_routed`.**
  - Fail-safe: a family returning `None` hands back to the chain (wrong route costs time, not
    correctness).
  - Guards: `call_binding_tests` (every registered function both ways, four argument shapes;
    workloads both ways; user methods/types/aliases that must stay on the chain) and
    `PINE_CORPUS_DUAL=1` (every community script both ways). Bench with `tools/pine-bench.sh`:
    `many_ta`, `many_math`, `many_str`, `plots_and_drawings`, `containers`, `map_counting`.
- **A `[]` on a call in a lazy operand runs the call on every bar** (`call_binding::hoist`, after
  `syntax::rename` and before `bind`, libraries included). `cond ? ta.sma(close, 3)[1] : na`, the right side of
  `and`/`or`, the arms of an `if`/`switch` used for a value and a `switch` condition after the first read
  the value the call has when it runs on every bar (TradingView: P09 S3, P10 C1-C3), while the call
  without `[]` keeps its own state. The call moves, unchanged and with its `site`, into a synthetic
  declaration `\u{1}h<n> = <call>` before its statement, and the operand reads `\u{1}h<n>[k]`: the
  ordinary history of a variable, no new runtime code.
  - Only a *total* call moves: running it on a bar its branch skips cannot fail or change anything
    (`Calls::expression`, an exhaustive match over `Expression`: a new variant must be decided). Which
    builtins are total is `call_binding::total::is_total`, decided by the evaluator, not by its family:
    `math.*` (not `math.random`, which draws on the generator) and the `ta` table cannot fail because
    their evaluators return a bare value; the inline and extra `ta` functions and the scalars return a
    `Result` and are opt-in by name (`total::NAMES`; `runtime.error`, `ta.pivot_point_levels`, `time`
    and `time_close` raise). A test makes every name of those families be in `NAMES` or `REFUSED`, so a
    new builtin must be decided; anything unknown, `array.*`, `str.*`, `request.*`, a method or a draw
    is not total. A user function is total when its body, and the defaults of its parameters (every
    call that leaves one out evaluates it), only compute with total calls and declarations of its own.
    A loop is total only when its bounds and step are numeric literals and the step is not zero (a zero
    step raises); no `while`, `for … in`, field assignment, method or field read, or assignment to a
    global. A moved call adds its cost to every bar, and a bar has a budget the guard may be keeping the
    script under (PINE8004, 20 million instructions): a function that costs more than `RUN_AHEAD_WORK`
    (100k statements run and loop passes, its callees' loops included) stays where it is, however its
    loops are written, and so does a call whose cost times the passes of the loops around it (a loop
    whose passes are not known counts as all of them) passes it. A loop counts as known only when it
    ends: bounds past 2^53, or a step below two gaps between the floats there, can stop the
    counter (half a gap rounds back to the same float on every other value). What is not
    counted: how often a function that holds a moved call is itself called. Counting a cost walks each function body once; calls resolved by name (a library's) can make a cycle that is not a recursion, so past `MAX_WALKS` bodies a function costs everything and its calls stay where they are. A script close to the
    budget can be pushed over it by what does move. A
    history only at a literal non-negative offset (`close[lag]` raises PINE4006 for a negative `lag` a
    guard may keep out). A call that reads a variable its statement declares or assigns stays; another
    variable of the same name does not count.
  - Nothing moves out of a loop inside an arm or a `while` condition.
  - **Scope**: the script's own statements and the libraries it imports. A lazy `call[]` written
    directly inside a `request.*` expression is not moved (that expression runs on the requested
    series, in the request's own state), so it keeps its old reading, `na` on the bars its branch
    skips; the same expression on the chart is hoisted (`a_lazy_history_directly_inside_a_request_expression_is_not_run_ahead`).
    A variable the request reads is replayed by its slice, hoisted call included.
  - `SYNTHETIC` (`syntax::ast`) starts the name; `Statement::is_synthetic` makes the debugger's
    `hook_before`/`hook_after` skip it and `SourceMap`/`RegionTable` leave it out, so the debugger shows
    no such variable or stop (it can stop where a moved call fails, which only a resource limit does,
    and a breakpoint in a function a moved call runs is hit on bars the guard excludes). The profiler times
    it as the statement it came from, written in the open region (`RegionTable::statement_around`,
    `ProfileRuntime::enter_run_ahead`), without counting an execution; its time goes into the
    statement's next execution (an execution of its own when the bar is cut before the statement
    starts), so Slowest is never below the average. A function is named to the
    profiler by its declaration (`RuntimeFunction::declared_at`), never by its first body statement,
    which may be a synthetic one. Its range starts at the call, unique among declarations in
    `syntax::scopes`.
  - A hoist inside a block runs when the block does, so the history carries over the bars it did not run
    (not measured on TradingView).
  - Not part of the hoist, and still different from Pine: `nz(a, ta.sma(…))` evaluates its second
    argument only when `a` is `na` (`Session::scalar_call`), where Pine evaluates both.
- A run-time failure has no profile (`Profiler::finish`), only the failure, also in Problems.
- Never close a Pine Studio tab or quit over unsaved editor text or retained drafts without the
  `unsaved` flow. Tab close starts `begin_exit(CloseTab)` and cancels close; quit/update restart use
  `DegenViewApp::request_quit` plus the native termination intercept. Failed save cancels exit.
  Don't Save restores saved text and calls `ScriptStore::discard_draft`.
- `pine_studio::library::demo` seeds examples once and on demand from an empty state; deleted demos
  stay deleted. Names = filenames, no “Demo” prefix. Examples: original GPL-compatible work, zero
  diagnostics including warnings.

`src/pine/tests/corpus.rs` uses the optional cached community corpus in `tools/pine-corpus/`. Reduce
failures with original code; never copy corpus scripts into the repository.

## iCloud Sync

User scripts sync as files via `sync::record::scripts::ScriptSink` (`host::sync::scripts::StoreScriptSink` over `store::scripts::ScriptStore`).
Drafts and revisions never sync; unmodified bundled examples are neither uploaded nor kept over an
incoming same-name script; text being typed is never overwritten (incoming waits in the sync inbox).
Two edits to one script keep both; the loser becomes a conflict-copy script. Sync code writes script
files only through the sink. See [iCloud Sync](../icloud-sync.md).
