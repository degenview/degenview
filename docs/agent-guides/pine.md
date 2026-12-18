# Pine and Pine Studio guidance

## Pine Studio preview chart

The preview is a `ChartCard` with `set_preview`: a workspace chart's header (no drag handle or
watchlist star; the market's name opens the market picker) and indicator legend. The script's row
cannot be removed and has no menu; it hides the script and opens `PineSettingsPopover` (not
dockable), which edits the same inputs as the drawer's Inputs tab. Style choices last as long as the
script stays open in the preview.

## Pine Studio preview history

The preview runs the script over its history range (`pine_studio::preview::history`): 500 candles
(the default), 5,000 (`SCRIPT_DEPTH`), 20,000 or 99,000 (`FULL_CANDLES`), saved on this computer as
`scriptPreview.range`. At 500 the series is each fetch of the newest candles, so it moves on with the
market and nothing is paged.

A longer range fetches the same newest 500, then pages older ones with the chart tabs' rules
(`market::history`). Each page is a work queue job of its own, so a provider with one worker serves
others between pages, and the pages are collected until there are 5,000 candles or ten of them before
the script sees them. Loaded history is never longer than the range; new candles add to it, as on a
chart, until it is a page over (`history::bound`), because cutting one for each that opens would start
the script over on every bar. A shorter range drops the oldest candles and the pages on their way;
scrolling never loads past the range, so a backtest does not change by looking at it. Sources that
hold less answer less: the report prints the dates and the bar count of the run whose figures it
shows. A script that needs more than the runtime's deadline (`Limits::deadline_seconds`, 40 s) over a long
range fails as it would on a chart. Chart and picker runs use `work_queue::SCRIPTS`, never the
workers that fetch candles.

## Runtime

- A chart instance holds its own copy of a script's source. `ScriptStore::save` notes every save
  that compiles without errors (`store::scripts::saved`), and the app's tick carries it to the open
  charts and their undo history (`ChartWorkspace::script_saved`): never write script files around
  `save`. A script that imports a library runs again when the library catalog changes. Alerts keep
  their snapshot.
  - Stored charts (layouts, session) are never rewritten: a chart loaded from one takes the
    library's newest text that compiles (`saved::current`, `take_library_scripts`), published on
    every read of the library. So a saved script's source and name are not part of a layout's
    "(unsaved)" comparison (`ChartStudies`' `PartialEq`).
- Pine engine stays in the `degenview-pine` crate (`crates/pine/src/`); it and Pine domain types in
  `model/` are pure (no egui types). The app's tests reach its fixtures and test-only accessors through
  the crate's `test-support` feature (`fixtures`, `profile::support`), never by a `cfg(test)` item the app
  cannot see. Alerts and subscriptions compile the same modules.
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
- A request's expression that changes a collection or object also runs on the chart, at the call,
  with the chart's values (`security_slice::changing_requests`, `Session::run_on_chart`), as
  measured on TradingView: the value is dropped, `log.*()` writes nothing, `runtime.error()` still
  stops the script. An expression that changes nothing runs only on the requested series.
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
- `math.random` draws what TradingView draws: `java.util.Random` (measured). Seeded generators are
  kept per call site key and seed in `RuntimeState` (so a request has its own) and are **not** in
  `StateMark`: a draw on a live tick stays drawn. A request's throw-away evaluation on
  history (the look ahead) gives its draws back, as the candle is committed later. Without a seed (or with `0`) it draws from
  `Session::unseeded`, which `restart_state` seeds again so a replay draws the same values. The
  rules, na seed included, are in `builtins::random`.
- `plot(linestyle =)`, measured on TradingView 2026-12-26. Takes the three `plot.linestyle_*`
  constants only (`PINE4047` at run time here, a compile error there). Line, linebr, the step lines and
  area outlines are dashed; dashed is 5 and 6 line widths, dotted 1 and 3 (`pine::geometry::plot_dashes`;
  drawings keep `dash_pattern`). One unbroken line keeps one run of dashes across colour changes
  (`canvas::dashed_from`), counted back from
  its newest drawn point, which closes a whole dash (TradingView sets `lineDashOffset` so). A `simple` or `series` value is a compile error (`PINE3067`, measured 2026-12-28).
  The checker calls every reassigned variable `series`, so one reassigned without a condition is
  refused here where TradingView takes it.
- `fill(plot1, plot2, ..., fillgaps = true)` draws over a bar where a plot is `na` as TradingView does:
  each plot is bridged on its own, straight between its nearest values, within a run of one fill colour;
  at a run's ends a plot with nothing to bridge to closes on the other one, and the edge of the view
  is such an end. The rules and what was measured are in `pine::outputs::fill_gaps`. The engine only
  records the flag (`FillOutput::fill_gaps`); the bridging runs on what is in view (`FillOutput::bridged`,
  for the renderer and for the pane's autoscale, which has to reach the bridged values), because the
  closing depends on the view. It interpolates in screen y, so an edge is straight on a logarithmic
  scale. What lies past the view comes from `GapIndex`, built once per output by
  `VisualOutput::index_fill_gaps` (after the style choices and the chart's bars are laid on it, in
  `host::pine::chart`): never walk the bars per frame. `fill()` binds its three overloads by
  position (`FLAT_PLOT_FILL`, `FLAT_HLINE_FILL`, `GRADIENT_FILL`), so a positional `fillgaps` works.
  Measured on TradingView too: gradient fills follow the same rules, a logarithmic scale draws the
  edge straight on the screen, and all three overloads take `fillgaps` by position.
- `ta.*` and a missing (`na`) source value: each function has its own rule, measured on TradingView
  and tabled in [`ta.*` against TradingView](../pine-ta-parity.md#a-missing-source-bar). Read it
  before changing a window; skipping is not the default (`ta.dev`, `ta.cci` and `ta.cog` are
  strict), and a function the table does not name is unmeasured. A function that skips reads
  `ta::State::keep`'s series of the values that exist, never a backwards scan of `inputs`, which
  costs the whole history on a sparse source. A per-bar growing field of `ta::State` is a
  `rewind::Log`, never a `Vec` (a checkpoint would copy it).
- A `ta.*` call under an `if`: some windows are over its own evaluations, some over chart bars,
  where a bar without a call holds the last value
  ([the table](../pine-ta-parity.md#calls-made-on-some-bars-only)). Positions come from
  `ta::State::advance`, so get a site's state through `Session::ta_state`, which tells it the bar.
- Pivots read the last `left + right + 1` values that exist (`ta::pivot`): a hole and a bar without a
  call are the same, any value before the pivot may tie it, and the warm-up counts chart bars.
  `ta.cross` compares with the last time the two series differed; `ta.crossover`/`crossunder` with
  the last time both had a value. To check a rule, extend
  `crates/pine/src/tests/data/ta-conditional-rules.pine`: it must give 0 in the engine **and** inside
  TradingView, on sources with ties and holes. `ta.sar` reads chart bars through `State::evaluation_on` and seeds on bar 1 only.
- `ta.vwap`: an argument left out is not one passed as `na`. Without an anchor it restarts each day;
  with one it is `na` until the first `true`; a passed `na` source poisons the sums until the next
  anchor (`bind_named` binds both cases as `na`, so `call_routes::is_passed` tells them apart).
- `ta.*` edge rules measured on TradingView (probes P09-P11): `ta.cmo` is `na` on a window where
  nothing moved (0/0); `ta.cci` repeats its previous value when the window is flat (0 when there is
  none); `ta.mfi` is 100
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
  - **`for row in matrix`** (TradingView, measured 2026-12-02; `tests/matrix_for_in.rs`) walks the
    live matrix: the row count is read again before every step, and each row is copied into an
    array of its own as its step starts (`row.set` leaves the matrix alone). `[i, row]` gives the
    row index. Reassigning the matrix variable does not change what is walked.
  - **`for x in array` walks the live array** (TradingView, measured 2026-12-02 on BINANCE:BTCUSDT
    1W; `run_for_in`). The length is read again before every step: removing the element under the
    cursor skips its successor (`[1,2,3,4,5]` removing `v <= 3` leaves `[2,4,5]`), an element
    pushed meanwhile is visited, and `clear()` ends the loop. A snapshot loop made BigBeluga's
    OrderFlow Volume S/R keep a different `topFlow`. Maps still refuse key changes (PINE4039).
    The walked array is the one the loop started on, also if its variable is reassigned.
  - **`array.slice()` is a window onto its array** (TradingView, measured 2026-12-02;
    `runtime::arrays`, expected values in `tests/array_slice.rs`). It is the only function probed
    that shares data: `copy`, `abs`, `sort_indices`, `matrix.row/col/submatrix/copy/transpose/
    remove_row`, `matrix.add_row/add_col/concat` (their argument), `map.keys/values/copy/put_all`
    are independent on TradingView too, and element objects are shared everywhere (shallow).
    A handle in `RuntimeState::arrays` is `Array::Own` or `Array::Window { parent, from, len }`;
    read and write only through `Table<Array>`'s methods, never by matching `Own` alone. A window
    keeps its parent alive (`reclaim`) and counts as an alias of it for request slices
    (`security_slice`, `shared_with`; a slice of a field counts as an alias of the object). What a `request.*` returns is a copy of what it shows
    (`site_value`).
    - On live ticks the array that holds the elements decides whether they survive: a write through
      a `varip` slice of an ordinary array rolls back, one through an ordinary slice of a `varip`
      array stays. The slice's end follows how the slice itself is held (TradingView,
      2026-12-03): it survives where a `varip` variable or `varip` field names it, and rolls back
      otherwise, also in a plain field of a `varip` object (`capture_intrabar_objects`).
    - The positions are fixed: inserting into or removing from the parent slides elements under
      the window. A resize through the window resizes the parent and moves the window's end, and
      the end of every window it looks through. A slice of a slice looks through the first, on
      the bar that takes it: once that bar confirms, a resize through the second no longer moves
      the first's end, nor does the first's end bound the second (TradingView, 2026-12-03,
      whatever holds the two: `var`, `varip`, a field, a function's local).
      `detach_slices` re-points the second at a copy nothing else names.
    - Two slices of one array come apart too (TradingView, 2026-12-04). Once a `var` or `varip`
      name has taken a slice made in the running execution, also through a call, an `if` or a plain
      name, the array is claimed for that execution (a historical bar; one tick of a live one): any
      slice made of it afterwards in the same execution looks at a copy of the elements from the
      bar's confirmation on, all of them at one shared copy. Which slices those are is settled as
      the execution ends (`Window::parted`), so one that survives the tick still comes apart, and
      one made on a later tick stays linked. Slices made before the claim, and in other
      executions, stay on the array. A field or a collection claims nothing, a name that moves on
      or lets go keeps the claim, and slices of slices are not counted
      (`runtime::session::slice_claims`).
    - What a slice came apart onto, either way, is held by no name, and no live tick rolls it back
      (TradingView, 2026-12-04, also for a `var` slice): under a slice of a slice the copied
      window keeps its end, under a second slice of an array the copy keeps its elements. The
      slice itself still rolls back or not by how it is held (`RuntimeState::detached_copies`).
      An object the tick made and put into a copy is still there afterwards, blank: not `na`, its
      fields `na` (a `bool` `false`), its `varip` fields kept, with what those hold. A `request.*` series does
      the same between the live ticks of one of its candles, whichever chart bar reads it, also
      when first called on a live bar (`Session::request_carried`; not in the site's own state,
      which a rewind may drop). So a request on the chart's own timeframe reads what the chart
      reads, as on TradingView (probed 2026-12-04, 99 ticks; a higher timeframe carries too,
      probed the same day, though TradingView runs it on fewer ticks than the chart).
    - `from` must name an element (`slice(size, size)` fails), `to` may be the size.
    - Parent shrunk below the end: the window shows what is left and grows back. `set`, `fill`,
      `insert`, `push` and `remove` first bring the stored end back to the parent's *size* (not to
      the elements visible); `pop`, `shift` and reads do not (the windows above the one popped do,
      as for a `remove`); `concat` appends at the stored end
      and so fails. Parent shrunk below `from`: reads as empty; `copy`, `push`, `get` fail.
      `copy` also fails when a slice further up the chain starts past its own parent.
    - Slices nest only so deep (`MAX_SLICE_DEPTH`): eleven slices of a slice run, the twelfth is a
      runtime error (TradingView: "more than 10 times"), also across bars, so
      `a := a.slice(1, a.size())` stops on bar 11. Slices side by side and `copy()` do not count.
      This is what keeps a chain of windows short.
    - `sort`/`reverse` on a slice of a slice, however deep, reorder the whole outermost slice
      (`Table::reordered`); `set`, `fill` and the resizing members stay within their own slice.
    - Not matched: TradingView answers `sort`/`reverse` on a shrunk slice with "Internal server
      study error"; we sort or reverse what it shows.
    - Not matched (#971): a `var` name assigned another's slice, or the array itself
      (`s := u`, `s := a`), gets a window or an array of its own on TradingView once the bar
      confirms; here both names keep one. TradingView also fails with "id of array is na" on a
      slice that came apart after the claiming name let go on the same bar; here it works.
    - Not matched: TradingView treats a slice of an array that no variable holds (and a slice
      built inline in a constructor, `T.new(x.slice(0, 2))`) as historical once its bar is past:
      writing through it fails there and works here. On live ticks it keeps the writes of a `var`
      slice over such an array (#982).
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
- A library's code never reads the script's names. The variables, their histories and a request's
  chart values are tables keyed by name, so `Session::sees` lets library code read only what
  `rename` and the session's passes named (`#`, `SYNTHETIC`, `INTERNAL_PREFIX`). Any other name it
  writes is a builtin or its own constant or enum (`library_identifier`), and `OFFSET[1]` of a
  constant keeps a series per call site. `methods_in_sight` hides the script's methods from it, and a
  parameter's default is evaluated in the declaring scope (`eval_in_library`).
- `varip` (`Session::intrabar`): globals kept by name, user-function locals by call-site stash key
  (`invoke_with`'s `stash_key`, via `intrabar_key`). After an unconfirmed tick
  `capture_intrabar_objects` keeps what each `varip` variable and `varip` UDT field points at plus
  every reachable array, map, matrix and object (they live in the rolled-back `RuntimeState`;
  imported types' `varip` fields indexed too); the bar's next tick gets them back. `intrabar`
  cleared at a new bar and at the close. Keep these out of `RuntimeState`: it is rolled back, and
  one extra set there once measured 11% slower with four sessions (`simultaneous_x4`).
  - **`varip` keeps which object is named, not its fields** (TradingView, measured 2026-12-02/03,
    #967; expected values in `tests/varip.rs`). The plain fields of an object named by a `varip`
    variable or `varip` field, and what hangs under them, roll back
    (`is_left_to_rollback`). An array under them that a slice from an earlier bar looks at is kept
    (`sliced_under`): TradingView keeps what is written through a `var` or `varip` slice. An object
    a `varip` array, map or matrix holds keeps everything. A
    `chart.point` named by `varip` keeps its fields. An object made on a tick keeps them until a
    bar confirms it.
  - Not matched: for an object in a `varip` collection TradingView goes by the path the script
    uses. Written through the collection or a plain name it stays kept, as here. Read or written
    through a `var` or `varip` name it rolls back there and is kept here; so does one such a name
    held first, or a `var` slice looks at. It also restores lazily: an array in a plain field
    rolls back only on executions that read it through its object (`get`, not `size`), a lasting
    slice or not. We roll it back always without a slice, and never with one.
  - Not matched: TradingView goes by where an object was first stored. One from a `var` variable,
    field or collection that a holder made on a tick also reaches (`W.new(x)`, `array.from(x)`,
    `copy`) rolls back there and is kept here; a `var` array held that way is also cut loose from
    the holder. One first stored in a `varip` array stays kept both there and here through copies
    and moves, so "do not follow into older objects" would break `varip r = ...; r := r.copy()`.
    Matching needs the origin tracked (measured 2026-12-03).
  - Not matched (open): TradingView gives every `var` and object field its own copy of an array,
    map or matrix once a bar confirms, with no `varip` involved; we keep sharing one.
- Builtin variables read with `[]` (`hlcc4[1]`, `ta.tr[1]`, `box.all[1]`) are recorded by `read_history_builtins`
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
- A drawing list's past (`line.all[1]`) is read like the list itself, a new array each time
  (`past_drawing_list`): a write to it never reaches the history. TradingView runs
  `array.clear(line.all[1])` to no effect and stops the same write through a variable
  (RE10051, measured 2026-12-24); we allow both.
- Number and list text (`builtins/number_format.rs`, TradingView-measured 2026-12-02). There are two
  formatters and they must not borrow from each other. Both read the pattern syntax of Java's
  `DecimalFormat` (`builtins/decimal_pattern.rs`: grouping, text affixes with `'` quoting, `%`, `E0`
  exponents, a `;` negative form) and differ in rounding. Every unquoted `0 # , .` is a digit place,
  also one after other text (`#K0` is `1235K`), and what Java refuses (`0#`, `#,`, two points, two
  `%`, `#.##E+0`) stops the script (`PINE4042`); `str.tostring` reads a pattern only to write a
  finite number.
  - `str.tostring`: no format prints the shortest digits, rounded to ten fraction digits, and `1E21`
    from 1e21. A pattern rounds halves up on the written digits (`1.005` with `#.##` is `1.01`). With
    decimals it rounds the value first, so a zero has no sign; without, or with `%`, the sign stays
    (`-0%`, `-$0`, `(0)`) unless the text is a bare `-0`. `format.mintick` lets `x / mintick` decide a
    tie (`1.005` is `1.00`, `2.675` is `2.68`), and on a tick of 1 or more leaves a whole number as
    it is. `format.percent` is two fixed digits and does not multiply
    by 100. `format.volume` is a whole number below 1000, then `K`/`M`/`B`/`T` with up to three
    digits; the suffix is picked before rounding (`999999.9` is `1000K`). The constants' values there
    are the bare words (ours too), so `"percent"` means `format.percent` while `"format.percent"` is a
    pattern (`format1235.percent`); `inherit` is not special, so `str.tostring(5, format.inherit)`
    writes `inherit5`. `""` is Java's default (`1,234.5678`, `-.5`). Without a number:
    `na` is `NaN` (`NaN%` with percent), an infinity `NaN`, `NaN%`, `NaNT` with volume and
    `Infinity` with mintick. `¤` is written as it is, `¤¤` as `XXX`.
  - `str.format()` and `log.*()`: Java's `MessageFormat`, template included: `'` starts or ends
    plain text and is not written (`it's {0}` is `its {0}`), `''` writes one, and `{ 0 }`, `{a}`,
    `{-1}`, an index past 32 bits or an unclosed brace stop the script (`PINE4042`, TradingView's
    words), as does a wrong number pattern, whatever the slot's value.
  - A plain `{0}` number (ints too) is
    `#,##0.###`, ties to even on the binary value, `-0` for a negative that rounds away, `∞`. In
    an exponent pattern a whole number's tie goes up (`1005` with `0.##E0` is `1.01E3`). `¤` is `$`,
    `¤¤` is `USD`.
    `{0,number,…}` takes `integer`, `percent`, `currency` or a pattern (not trimmed, and not the
    `format.*` words: `{0,number,format.percent}` writes `format1235.percent`). It stops the script
    (`PINE4042`) on a value that is not a number, as does a type other than `number`, `date`, `time`
    or `choice`; `log.*()` formats a typed slot even when nobody reads the logs, so that holds in
    every run.
  - An array prints as `[a, b]`, every item with the same format, strings unquoted, `na` as `NaN`;
    `str.tostring(matrix)` is one such line per row, and stops the script (`PINE4043`) past 40960
    characters, TradingView's string limit (no other string is bounded here). `str.format()`, `log.*()` and `array.join()`
    write array items differently (`message_item`): floats as Java's `Double.toString` (`2.0`,
    `1.0E7`, `Infinity`, all digits).
  - Ints keep every digit here. TradingView's are doubles (`2^53 + 1` writes as `…992`), and its
    `format.mintick` of `1e307` saturates to a wrong number; ours keeps the value.
  - Open: TradingView formats `{0,date,…}` / `{0,time,…}` and picks a text for `{0,choice,…}` (ours
    writes the raw number); writes a default `str.tostring` of something like `1e-300` with an
    exponent, and past 9×10¹⁵ other last digits; refuses `str.tostring(string, pattern)` and
    `str.format()` of a matrix at compile time; stops on `{0,number}` of a `string(na)` (ours `NaN`,
    `na` is untyped here), and writes `str.tostring(string(na))` as empty; prints an empty float array in a message as
    `[NaN]`; rounds float arithmetic it can work out
    at compile time to sixteen decimals (the constant `0.1 + 0.2` is `0.3` there, while the same sum
    of series values is `0.30000000000000004`, as ours always is; tiny results are left alone, and
    the exact rule is unmeasured), so probe number text with series values.
- `math.round_to_mintick` (`builtins/math.rs`, TradingView-measured 2026-12-03): below a tick of 1
  only the fraction is counted in ticks, going up from a half short by less than 1e-10 of a tick
  (`1.005` is `1.01`, `59000.005` is `59000`), and the count is divided by `1 / mintick` (the last
  bit matches); from a tick of 1 the value divides by the tick. It is not `format.mintick`'s rule
  (above), which on fractional ticks (`ZB1!`, 1/32) also differs: TradingView takes the decimals
  from the price scale there (`344.4`), we from the tick (`344.43750`).
- Comparisons (`runtime/operators.rs`, one `apply` for the interpreter, switch arms and constant
  folding): floats are equal when they are at most 1e-10 apart (`floats_equal`, absolute, whatever
  the magnitude) and every operator goes through it: `<` and `>` are false for equal floats, `<=` and
  `>=` true, `==` and `!=` are false when either is not finite while `inf > 1` and `-inf < inf`
  hold; `<=` and `>=` mean strictly ordered or equal, so `inf <= inf` is false. Two ints compare exactly. TradingView-measured (probes P10, P11, P13-P16), which is not the
  manual's "round to nine fractional digits" (`1 + 4e-10` and `1` differ, `1e-10 == 2e-10` holds).
- Division by zero, infinities and NaN (`RuntimeValue`, `runtime/operators.rs`; one rule, measured on
  TradingView, probes P09 S5, P10 A, P11 S3). `x / 0` is an IEEE infinity (`0 / 0`, `inf - inf`,
  `0 * inf` are NaN, stored as `Na`: `RuntimeValue::ieee` maps NaN to `Na`). `RuntimeValue::number()`
  returns None for a float that is not finite, so every builtin, plot, drawing, order, loop bound and
  `ta.*` input sees it as na; `RuntimeValue::is_na()` (`na()`, `nz()`) agrees. Only the arithmetic and
  ordering operators, unary minus, `math.max`/`math.min` and the `float()` cast read
  `RuntimeValue::raw_number()`, the IEEE value: `1 / (close / 0)` is 0, `close / 0 > 1e300` is true,
  `math.max(close / 0, 5)` stays +inf, `100 - 100 / (1 + up / down)` with `down` = 0 is 100. `==` and `!=`
  keep their non-finite rule in `float_relation`. Never read a plot, drawing or order quantity with
  `raw_number`: the renderer does not check for infinities.
  - Probe `V7_infinity_corners.pine` (TradingView BTCUSDT 4h, 2026-11-21): every `math.*` function
    reads the IEEE value and keeps an infinity (`abs`, `sqrt`, `exp`, `floor`, `ceil`, `log`,
    `pow(inf, 2)`, `pow(2, inf)`, `avg(inf, 1)` are +inf, `sign` is 1 / -1, `exp(-inf)` is 0,
    `pow(inf, 0)` is 1); NaN results (`sin(inf)`, `avg(inf, -inf)`, `sqrt(-1)`) are na; `math.round` of an
    infinity is na (`math.round_to_mintick` too). `math.min(inf, 5)` is 5. `>=` and `<=` between two
    infinities of one sign are false (`x > y || floats_equal`), `-inf < inf` is true. `x % 3` and
    `5 % 0` are NaN, `5 % inf` is 5. A divisor that folds to zero from literals (`1 / 0`,
    `close / (1 - 1)`, `x /= 0`) is the compile error CE10224 "Division by zero"
    (`check/constant_division.rs`, probes V7 U1 and P18); `%`, `%=`, a function parameter, an input
    and a series are fine. TradingView also refuses a zero it follows through the script's own
    level (measured 2026-12-01, #882): `z = 0`, `const int z = 0`, `float z = 0.0` and `var z = 0`
    then `close / z`, `y = z * 5`, `z = 1` then `z := 0`, `x /= z`, and `math.abs(0)` / `int(0.5)`.
    The check walks the top-level statements in order and keeps what straight-line code made
    constant (`Flow`; the calls fold through `compiler::folded` with `Folding::Numbers`, which
    `constant_value`'s other callers, input settings, do not use). A zero that a branch may change
    compiles (`z = 0`, `if …` / `z := 1`), so a name assigned inside any block is never followed.
    A constant condition that rules a division out saves it (measured 2026-12-20):
    `z != 0 ? close / z : 0.0`, `z != 0 and close / z > 1`, `false ? close / math.abs(0) : close`;
    a literal `0` is refused even there. So names, `math.abs` and `int` are followed only in code
    certain to run; blocks, ternary arms, the right side of `and`/`or` and later `switch` conditions
    otherwise take literals only. TradingView also refuses `close > 0 ? close / z : 0.0`, which this
    leaves to the run. `false ? close / (1 - 1) : close` is refused here and not there.
    Probe compile errors through the Pine Editor (`save/new_draft`): `translate_light` misses every
    followed case.
    **Not measured, so not refused** (a stricter rule breaks working scripts; probe on TradingView
    before widening): a tuple's names, `varip`, a `var` that is reassigned, object fields and
    defaults, and number functions other than `math.abs` and `int` (`math.floor(0.5)`).
  - Still unmeasured, chosen conservatively: `ta.*` inputs, `int()`, `fixnan` see an infinity as na and
    `float()` keeps it; a `for` bound that is not finite runs no iteration; an `input.*` default that
    folds to an infinity is `PINE3010`.
- Breakpoints and watches: local `scriptDebug.state` setting (never synced; in `sync::record::policy`'s local
  keys).
- `once` finished flag: `RuntimeState::once_finished` (by site key), deliberately in working state:
  a rolled-back unconfirmed realtime tick keeps the structure active until the block runs on a
  closing tick (as TradingView documents). Condition evaluated every bar (like `if`) so `ta.*` keeps
  history.
- `once` is not a reserved word (TradingView compiler, measured 2026-12-20): it names variables,
  parameters, functions, types and fields. The lexer gives it `TokenKind::Once` only where a
  statement beginning with it reads as a block (`lexer::once_opens_block`), so the parser, the
  highlighter and the symbol table need no case of their own. A block is the word alone, or in front
  of a condition, with an indented block under it; `once (x)` and `once -x` without one are a call
  and a subtraction. `once [x]` is never a block. A block wins over a function called `once`
  (`once(c)` with a block under it). `once c` with no block is still "Expected an indented block".
  Every other keyword the lexer has is refused as a name by TradingView too, except `na`.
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
  editor offers these names. A drawing keeps its x as the script wrote it: a bar index, or with
  `time_anchored` a Unix ms time, which the getters return. Only `drawings::place_by_time`, as a
  run's output is read, turns times into bar indexes: the first bar opening at or after the time,
  past the data on `market::bucket::Calendar` (measured on TradingView; its viewport-dependent
  choice of the earlier bar for a time in a gap far ahead on an intraday stock chart is not
  copied). The calendar is `Session::calendar`: the chart's configured `Timeframe` (a length alone
  would make a `30D` chart monthly), and none on a price-based chart, whose bars keep times of their
  own (`SymbolInfo::bar_grid`). Coordinate setters and `set_xloc` store `na`; a `chart.point`'s `time` and `index` never
  stand in for each other. Label `yloc` stored with its price, ignored (may be `na`) above/below the
  bar; `PineLayer::label_y` resolves it against the candle, price scale unaffected.
- One table per position (`drawings::table::place_table`, measured on TradingView 2026-12-03):
  `table.new` and a `table.set_position` that moves a table delete the script's other table there,
  even when the newcomer has no cells; the deleted one leaves `table.all`, and deleting the newer one
  brings nothing back. `force_overlay` tables have positions of their own (also in an
  `overlay = true` script). Different scripts do not delete each other's: they are painted over each
  other.
- A deleted table (replaced or `table.delete`d) leaves a `DeletedTable` in
  `RuntimeState::deleted_tables`, which `runtime::reclaim` drops once no handle is left. `table.cell`
  and `table.clear` still check its grid (`PINE4013`); `table.set_position` to somewhere else than
  it was last put deletes the table there; setters and `merge_cells` say nothing.
- A position is `position.*` or TradingView's value of it (`top_left`). `na` or anything else stops
  `table.new` and `table.set_position` (`PINE4044`), even on a deleted or `na` table. Our constants
  still read as `position.top_left` in a script, unlike TradingView.
- A column or row (measured 2026-12-04): `na` is the first one, and an `na` or missing end is the
  start. `table.cell`, the setters, `merge_cells` and `table.clear` check every one against the grid;
  a `table.clear` range that ends before it starts clears nothing.
- Builtins have no required parameters in the checker, so calls TradingView refuses to compile run:
  `table.new` with no position goes top right, and `table.clear` with no start clears the table.
- Not copied: `table.cell` on an `na` table stops the script on TradingView ("number of columns is
  0").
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
- Keep drawing geometry in `ui::pine::geometry`. Compare the output of `gallery_of_a_script`
  in `ui::chart::card::snapshot_tests` with the same size probes in TradingView.
  - Table and box sizes (`block_font_size`): 8, 10, 14, 20, 36 px. A table sits 10 pt from the
    edge. Cells are 1.68 font sizes high and add 0.58 font sizes to text width (`cell_padding`).
  - Label sizes (`label_font_size`): 7, 9, 12, 18, 24 px. Bubbles are 2.1 font sizes high
    and add 1.55 font sizes to text width (`label_padding`, `label_pointer`). Numeric `Size::Points(n)`
    is `n` for a table/box and `n * 12 / 14` for a label. `shape_label` keeps normal text
    size while the bubble and tip offset grow (11, 23, 38, 56, 75 pt). Font widths differ a few
    percent. Non-label shape text uses the label scale and `plotchar` glyphs use 12 pt, both
    unmeasured against TradingView.
  - Box text clips vertically only. Extended boxes reach the plot edge without a border on
    that side and keep text anchored to stored sides (`geometry::extended_box`). TradingView
    can shift text onto visible bars before loading older anchors. Scroll back before probing.
  - Line extensions follow endpoint order, including reversed or vertical lines. Linefill
    extends only where both lines do (`LineExtend::shared`); each line caps against the plot
    expanded by its dimensions. Use `geometry::band_triangles` at self-intersections. Box
    sides instead follow coordinate order.

- Hover tooltips (`tooltip=`, `label.set_tooltip`, `table.cell_set_tooltip`):
  `hover_targets_in_order` gives drawn rectangles in paint order across scripts (behind-chart labels,
  other labels, then all tables; filled bubble includes pointer) and must keep sharing
  `label_geometry` and `table_placements` with the painters. `pine_chart_render::target_at` picks the
  topmost. Only `LiveOverlays` looks (`Overlays::pointer` is `None` for snapshots), showing egui's
  tooltip on a copy of the canvas response over the target (egui's delay and "only when still"
  apply). Repeated `table.cell` resets it. Unverified vs TradingView: delay, wrap width (320 pt
  here), crosshair hiding.
- `offset` (`plot`, `plotshape`/`plotchar`, `plotarrow`, `bgcolor`): applied when the output is read.
  The per-bar series stay one value per bar; what passes the last bar is in `ahead` (at most 500),
  which only the drawing, the price scale, `future_bars` and `BarMap` read. `show_last` is applied before `offset` (it counts the bars
  the script ran on, measured on TradingView). `fill()` colours move by
  the smaller of its two plots' offsets; a future `abovebar`/`belowbar` marker hangs off the last
  candle (both measured on TradingView). `plotcandle`/`plotbar` take no `offset`.
- A named argument a built-in does not have is a compile error (`PINE3077`), as on TradingView.
  `signatures::accepted` is what is allowed: `signatures.rs` and the family lists (`ta`, arrays,
  matrices, maps, drawings), plus `OTHER_FORMS`. `lists_match_tradingview` holds them equal to
  `compiler/tradingview_parameters.txt`, taken from TradingView's v6 reference; a new built-in needs
  its line there. Signature help shows the forms of those lines (`signature_forms`): the first that
  has every keyword written and takes every positional argument. An argument's kind is read from its
  parsed expression, the script's declarations and `builtin_types`; `signature_forms::takes` says
  which parameters refuse a kind, and an unknown one fits every form.
- `show_last` on `plot()` and `fill()` hides bars without removing values (`PlotOutput::draws`,
  `FillOutput::draws`, positions counting `values` and then `ahead`); the renderer, legend and data window ask them. Measured on TradingView:
  - a plot counts the bars the values were computed on, then `offset` moves them;
  - a fill counts chart bars and ignores its plots' `show_last` and `offset`, so it can show where
    neither line does;
  - the price scale still reaches the hidden values;
  - only the flat fill between plots has the parameter.
  `show_last = 0` is a compile error there (`CE10033`) and draws every bar here.
- `plotshape`, `plotchar`, `plotarrow` and `bgcolor` follow the plot rule: `show_last`, then
  `offset`. `barcolor` does not: TradingView shifts its colours and shows them on the chart's last
  `show_last + offset` bars (`ColorOutput::finished_bar_colors`).
- `plotarrow()` = `ArrowOutput` (per-bar value, both colours; `offset`/`show_last` applied by
  `ArrowOutput::finished` on read). Length `min_height`–`max_height` proportional to value vs the
  series' largest absolute value (inferred); up arrows under the low, down over the high.
  `plot.style_stepline_diamond` = `PlotStyle::SteplineDiamond` (diamond where value changes). Shapes
  in `pine_geometry` (`arrow_shape`, `diamond_points`); test there.
  `ignored_features::ignored_values` (PINE7004) is empty but kept for the next unsupported constant.
- `ta.pivot_point_levels`: running period OHLC in `ta::State::pivot` (`ta_extra::PivotPeriod`),
  starting at each anchor bar; levels set at a period's end hold until the next ends; `developing`
  uses the running period; an anchor on the first call takes that bar's range and the previous chart
  close (measured); Woodie with `developing = true` is a runtime error (`PINE4035`, naming
  TradingView's RE10128). Classic published formulas (reference lists none); Woodie's uses the
  setting bar's open. Only P of Traditional under an `if` and the first-anchor values are checked
  against TradingView output. `ta.rci` = Spearman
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
  - Verified on fixed BTCUSDT and AAPL windows (probes R2/R6/R8/R9 and Q3), including conditional
    and repeated calls, variable timeframes and `""` in requests. R2 uses BINANCE:BTCUSDT 4h,
    2026-11-01–15 (14 daily changes when called globally, 13 with the window as a guard).
    A stock's `""` is unmeasured.
    Ordinary `ta.*` still pushes history per loop iteration (audit items 20/21).

- `session.regular` / `session.extended` are `"regular"` / `"extended"`, as `syminfo.session` is;
  read on TradingView 2026-12-04. On a stock chart (`SymbolInfo::grid`) `syminfo.session` is
  `"extended"`, `"24h"` or `"23h"` for those candles, and `syminfo.tickerid` carries the
  session (`ALPACA:AAPL@extended`, `degenview_bars::session_choice`), so
  `request.security(syminfo.tickerid, …)` reads the chart's hours and a plain symbol the regular
  ones. `ticker.new`/`modify`/`inherit`/`standard` set that suffix; `adjustment` is dropped.
  `ticker.new` without a session takes an extended intraday chart's, and no other. A request of a
  day or more is always the regular session's candles, the chart's own symbol included
  (`security_call::regular_hours`).
  Probed on TradingView 2026-12-08 (`AAPL`, hourly): `timeframe.change("D")`, `time_tradingday`,
  `ta.vwap` and `strategy.risk.max_intraday_filled_orders` start the day at 04:00 extended, 20:00
  on 24 hours and 21:00 on 23 hours, as ours do on the same bar times. Reading `session.is*` on its
  23 hour chart fails there ("Internal server study error"), so those flags are by analogy.
- `session.*` reads `trading_session::MarketSessions` by `syminfo.type`: crypto 24x7 UTC (session =
  UTC day); `stock` New York 09:30-16:00 weekdays, pre- from 04:00, post- to 20:00 (on a half day,
  `session::is_early_close`, regular to 13:00 and post- to 17:00). On a regular chart
  `isfirstbar`/`islastbar` equal their `_regular` forms, on an extended or 24 hour one they mark the
  ends of the day shown (probed 2026-12-08: night bars are none of `ismarket`, `ispremarket`,
  `ispostmarket`, and the 09:00 hourly bar is still pre market); a bar of a day or more
  is a whole session (`ismarket` true, pre/post false). First/last bar from the neighbouring bar's
  open time (`histories["time"]`), stateless. Known gap: `hour`, `dayofweek`, `time(..., session)` and
  other calendar parts default to UTC, not the exchange zone, so stocks differ from TradingView;
  `syminfo.timezone` and `session.*` use the exchange zone.
- Time zone names are TradingView's (`time::timezone::resolve`, probed 2026-12-04): IANA ids in
  their own letter case without `EST`, `MST`, `HST`, `ROC`, `Factory` and `Etc/Unknown`; `Z`; `UTC`,
  `GMT` or `UT` with `+h`, `+hh`, `+hmm`, `+hhmm`, `+hhmmss`, `+h:mm`, `+hh:mm` or `+hh:mm:ss` up
  to 18 hours. Any other raises RE10133 here as PINE4042, also with an `na` time; `time()` and
  `time_close()` alone take `""` and `na` as the exchange zone. Known gaps: `timestamp()` with an
  `na` zone given by position is `na`, not an error; offsets in date strings are read by their own
  parser, which does not refuse an unknown zone at compile time as TradingView does (CE10275).
- `runtime.calculation.mode` = `Session::alert_mode` (set by `ExecutionController::with_alert_mode`
  for alert subscriptions). `timeframe.main_period` uses `Session::chart_bar_seconds`, set by the
  security evaluator while `bar_seconds` is the requested timeframe's. `weekofyear`: Sunday–Saturday,
  week 1 holds January 1 (inferred; reference only says "week number of the year").
- A stock's day or longer bar (`Grid::is_us_session`) is stamped with its date, and a script reads
  when it trades: `time` is its first session's open and `time_close` its last session's close, on
  the chart and in a request (`Session::bar_opens`, `bar_end`, from `Calendar::opens_at` and
  `closes_at`). The running bar's `time` is `RuntimeContext::time`; every script read takes it from
  there, never from `Kline::open_time`: `time`, its history, `time()`, the calendar variables and
  argument-less calls, `chart.point.now`, `{{time}}` and a fill's time (`Broker::process`).
  `last_bar_time` and `chart.*_visible_bar_time` are the chart's, also inside a request
  (`Session::chart_opens`). The `Kline` keeps the date, which the chart matches bars by.
- What is shown of a bar's time goes through `ui::pine::bar_time`, never through the stamp or a
  plain format: a US or Canadian stock's day, week or month (`Grid::is_us_session`) is its trading
  date (`Calendar::trading_date`), whatever the viewer's zone. A trade, an alert or a report's range
  on a day or longer bar of any other market, or of a price-based chart, is that bar's date too
  (`BarDates::daily`); everything else is the moment the bar opens. The engine hands the calendar
  over with the times (`VisualOutput::calendar`, `LogEvent::calendar`, `BarContext::calendar`).
  Trade hover, the report's alerts and dates, the logs' bar range and the debugger take it from
  there. A log message on such a bar is written on the exchange's clock (`09:30 -05:00`), any other
  in UTC. The MCP report gives the script's `time` as a UTC instant. What finds a bar
  (`LogEvent::bar_time_ms`, `AlertEvent::time`, the debugger's stop) stays the stamp.
- Another series' stock day, week or month: an intraday chart reads it only once its first session
  has opened, `calc_bars_count` included (`Session::before_first_session`); a bar of a day or more
  reads by date. A live tick without `lookahead_on` reads what there is now, so a bar the session
  opens inside turns to the new day at that moment (BTC 1h and 4h at 14:30 UTC); with it, and on
  every closed bar, the bar's open decides. A stock's daily bar takes the intrabars from its open to its close, so a crypto
  series' night is left out. Measured on TradingView 2026-12-24 (`NASDAQ:AAPL`, `NASDAQ:MSFT`,
  `BINANCE:BTCUSDT`): a half day closes at 13:00, a week opens on Tuesday after a Monday holiday.
  Not copied: on an **intraday** chart its `time_close("W")` and `("M")` give the next period's
  open; ours give the last close, as its own do on a 1D chart.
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
  A held answer also says how far the chart had reached (`SeriesAnswer::reaches`) and is asked for again
  once the chart's last bar is newer than that and ends after the newest candle held, or where it ends if
  the answer came while the chart was inside it: that candle may be half formed (`Session::has_outgrown`).
  A bar replay step or an arriving history bar would otherwise read values frozen at the load. A day's
  candle serves all its hours but the last; a series of the chart's own length or finer is asked for once
  per bar. A request site keeps its place in a series by time (`SecuritySite::completed_through`), since a
  series asked for again need not begin where the last one did. A candle the chart was inside at the last successful ask
  is never committed (`SecurityRequest::may_be_half_formed`): if the ask on the bar that closes it
  fails, the site keeps its last value until an ask succeeds. With `lookahead_on`, a half-formed candle
  is shown as it stood at that ask until the bar that closes it. A failed extension keeps the old candles and waits `security_retry_after`. A history bar
  applied after the load also moves `history_end`, so its intrabars are confirmed.
  The host's `SeriesCache` answers such an ask from memory when the candles up to the chart's end are
  final and it holds one past them, which a replay of a chart that was live mostly does; otherwise each
  one is a request to the venue.
  In a replay `lookahead_on` on another symbol shows the requested candle's final value, as TradingView's
  Bar Replay does (probed 2026-12-04, a `"1W"` request on a 1D chart); the chart's own symbol is cut at the
  replay position.
- `strategy.*` statistics: `strategy_builtins::statistic`, computed from the broker per read (trade
  lists) except equity extremes, kept by `Broker` as bars arrive (`EquityExtremes`, rolled back with
  state) and merged with the running bar. Losses negative in averages (`avg_losing_trade`), positive
  in `grossloss`; drawdown from running peak (starting at initial capital), run-up from running
  trough; percentages against those.
- Sizes and margin (`strategy/broker.rs`, measured on TradingView): quantities are cut to
  `SymbolInfo::min_contract` (`DataSource::min_contract`, None for coins); an entry's size is fixed in
  `Broker::place`, a price order's at where it can fill (`Broker::expected_price`). An entry is
  checked against the account it was placed in (`Placement`), not against fills in between: two
  orders can each be affordable and be margin called together. Only the order's own quantity is
  checked (`Broker::affordable`): the part that reverses trades regardless. One affordable as placed and not at
  its fill does nothing at all. One unaffordable as placed closes the other side and opens nothing;
  what is worth placing is judged on what is open as the order is placed, never on pending orders
  (`Broker::payable`): a `strategy.order`, market or price, has to afford what it opens past the
  other side or it is not placed; a price `strategy.entry` from flat that can afford its own
  quantity has to afford its reversal with it; a market one that can afford its own
  quantity has to afford with it what it reverses of entries still waiting to fill, both as placed and at the fill price (reversing what is open is free), and one
  with no side open or pending has to
  afford its quantity. One never placed gives what fills before it no margin and nothing to close.
  `margin_call` runs at the open, after every fill there (price orders the gap passed included), and
  at high, low and close. Each fill at one price that leaves a shortfall sizes the call
  (`Broker::note_shortfall`); a later fill there that covers it does not cancel it, and it closes
  from whatever is then open, a reversed position included. Fixtures: `tests/margin.rs`.
- An entry's reversal is fixed as it is placed (`Order::reversal`): the opposite position once the
  pending market orders have filled (price orders not counted, one the account cannot afford not
  counted). The order trades that plus its own quantity whatever the position is by its fill. An
  entry placed again under the same id finds the first still pending and reverses nothing.
- At one price, market orders fill before price orders, every buy before any sell, each group in
  call order (`Broker::market_orders`; a close buys when it closes a short). Price orders reached at
  one price, exits included, fill stops before limits, then buys before sells (`consider`). One
  exception, at an open only and not at a `process_orders_on_close` close: a buy stop the open has
  passed fills before the first market sell.
- A `close` or `close_all` with `immediately=true` fills at the close of its bar, ahead of the
  market orders pending there (`Broker::fill_immediate_closes`). It takes only what they will
  leave of the position and is dropped if that is nothing (`Broker::push_close`).
  `strategy.position_size` shows it from the next execution.
- `pyramiding` and `max_position_size` are applied to an entry as it is placed and never at its fill
  (`Broker::admit`), against the trades as they will be after the pending market orders
  (`Broker::projected`, which the reversal quantity comes from too; pending price orders do not
  count). A market entry placed again does not count itself; a price order replacing a market entry
  does. A refused entry still removes the pending order of its id.
  It counts the entries with contracts left for their own `close` and `exit` (`Broker::lots`), not
  the open trades: `close("b")` takes the oldest trade but `b`'s contracts.
- The broker sees prices on ticks (`on_tick`): a bar's go to the nearest, a half up
  (`(price / mintick).round()`); a buy limit and sell stop go down, a sell limit and buy stop up;
  slippage is added after. Scripts still read the bars as they are.
- `commission_type=cash_per_order` is one fee per order, shared by size among every trade that order
  closes and opens. Fixtures: `tests/fills.rs`.
- `strategy.exit` fills each entry once (`OpenTrade::exits_filled`) and reserves its quantity on
  every entry it covers in the order of their turns (`Order::sequence`, not the list's order;
  `Broker::exit_quantity`); changing, narrowing or widening an exit keeps its turn, cancelling
  frees it. `qty_percent` is of the opened size. It is ignored with no open or
  pending entry to cover, waits while it has covered nothing, and ends once the trades it covered are
  closed (`Order::covered_side`, `Broker::cull_exits`, run after every fill: an entry closed and
  opened again between two fills of one bar does not inherit the exit). Exits are one per (id, `from_entry`): a call
  for one entry takes that entry from an exit for every entry, and the reverse replaces all
  (`Order::overridden`).
- `process_orders_on_close` fills at the bar's close the market orders, then every price order the
  close has already passed, entry or exit, `strategy.entry` or `strategy.order`
  (`Broker::fill_orders_at_close`). One not passed waits for the next bar.
- `strategy.close` and `close_all` take what is open as they are called: flat they are ignored. Two
  `close` calls on one bar are two orders, each selling what it was placed with even where the
  first has spent the entry; a second `close_all` waiting beside one is ignored.
- `close_all` is not placed at all where the market orders waiting before it use up what some entry
  order bought (`Broker::uses_up_an_entry`; a part of each entry is not enough), unless one adding
  to the position waits (one cut to no whole contract adds nothing). Nor is it where waiting `close`
  calls or a reversal on a position of several entries already take everything, whatever also waits
  to buy, or a reversal of the one entry does with nothing bought back after it. Where it is placed,
  its size is what the waiting sells leave of the position plus what waits to be bought, at most the
  position (`Broker::close_all_size`; where only a `strategy.order` finishes it, the whole
  position). Under the default close rule, where calls made before it already sell all but what a
  call made after it bought, neither `close` nor `close_all` sells it (`close_trade`) (an order
  placed again under its id counts from its first placing, a `close_all` from its latest call). A
  `close` or `close_all` that what fills before it has left short of its size opens the other way
  instead, as far as the entry orders called before it and still to fill will take it back
  (`close_trade`, the same for the fill and for the projection later entries are sized with). With
  its own side gone altogether, a `close` opens nothing after a reversing `strategy.entry`, and a
  `close_all` nothing after an entry or order where the position had several entries. Only sells
  fill after it, so this shows on a short. Under `close_entries_rule="ANY"` it instead takes all
  that is held as it fills, a same-bar buy too. Not matched there: beside a `close` on one bar,
  TradingView closes less than the position, by rules not worked out, and can leave contracts that
  no later `close_all` sells.
  An ignored `close_all` still cancels the pending exits of every entry the waiting orders leave
  whole (`Lot::exits_cancelled`); one they partly spend keeps them, and a later `exit` call
  covers any again.
- A trade's comment read by a script is the order's ID where the order gave none or an empty one,
  entry and exit side; the stored comment stays empty, so the report shows no comment line. An
  empty `comment_profit` or `comment_loss` leaves `comment`. Not matched: a risk rule's closing
  trade, which TradingView names after the rule in both `exit_id` and `exit_comment`.
- Contracts and quantity are kept apart: `open_trades` is what is held, `Broker::lots` what each
  entry can still be closed for under its id. `strategy.close`/`exit` take the oldest trades
  (FIFO) and spend the named entry; with `close_entries_rule="ANY"` they take that entry's own.
  Reductions naming no entry spend the oldest, as does what a close takes past its entry's own. Exit levels in ticks count from the named entry's
  price. Fixtures: `tests/exits.rs`.
- Trades carry order comments (`OpenTrade::entry_comment`, `Trade::{entry,exit}_comment`; exit
  `comment_profit` / `comment_loss` replace `comment` on limit / stop fill), shown in trade-list hover
  (`Trade::comments`) and MCP, and highest/lowest seen price for
  `strategy.{closed,open}trades.max_runup/max_drawdown(_percent)` (positive, pre-commission, closed
  quantity). `Broker::process` touches open trades at the open, each trigger price and intrabar path
  vertex (a trade closed at the next open skips that bar's range); with no pending orders, high and
  low.
- `strategy.risk.*` sets rules on `Broker::risk` (latest wins; invalid call changes nothing).
  `Broker::process` rolls the trading day, which is the grid's (`Grid::trading_day`, what
  `time_tradingday` reads): a currency pair's and a future's rolls over at 17:00 New York, a kept
  zone's at its midnight, the UTC grids' at UTC midnight. Never derive a day from the market's time
  zone: a market whose session crosses UTC midnight needs a grid of its own (`Grid::Zoned`), which
  moves its charts' days and the risk rules' together. `check_risk` runs after each bar's equity is
  recorded. A hit limit cancels pending orders, closes trades at the bar's close, then `place`
  ignores orders: `max_drawdown` (from peak equity, cash or %) and `max_cons_loss_days` for good;
  `max_intraday_loss` (from the day's best equity) and `max_intraday_filled_orders` (per filled
  order, reversal counts once) until next day.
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
  maps each `input.*` call to its id, from the same walk that builds the schema; never find
  inputs a second way. Every call is a setting wherever it stands: a declaration's value (id = the
  variable; `len#N` in an `if` or `switch` block, `len#fN` in the body of a function, loop or `once`: each
  numbered among those of its name, so a function's never moves an `if`'s saved value), or inside
  another expression (`plot(ta.sma(close, input.int(3, "Length")))`; id `input.int#N`, numbered
  among the inline calls of its function, titled by `title`, else labelled `input.int`). A call
  with no setting would read `na` silently, so none is left out. TradingView's rules for the call
  (probed 2026-12-02): no `defval` is an error wherever the call stands (`PINE3010`, its words); an
  input alone on a line of the script's own level is a syntax error (`PINE3049`), while alone in a
  block, loop or function, or as a block's last line, it compiles. A library may not export a
  function that contains an input call, directly or through a function it calls, or reads a variable
  declared with an input (`PINE3076`, `declaration_rules::exported_inputs`; TradingView's words).
  Settings are sorted by where their call is written (`InputCollector::sort_by_source`); a library's
  call sites never match a setting (`Session::input_value` goes through `site_key`). Value overrides and edits: `pine::inputs::values`.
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
  Only a read that means the builtin counts (`builtin_reads`, over `syntax::scopes`): not one of a
  variable, parameter or loop counter of that name, and a top-level name is the script's only after
  its declaration (a function written above it reads the builtin). A declaration's own value counts
  as above (`var low = low`, `open = open * 2`), as does a `for ... in` collection, but not the
  bounds of a `for ... to` (`for second = 0 to second` compiles). Parameter and function names are
  never refused for it (all TradingView, measured 2026-12-03). So no accepted script reads the
  builtin where the script's own variable is in scope, and the session keeps such a variable like
  any other. It used to remove it before each bar, which reset a `var second` every time.
  Neither "always an error" nor the manual's "any read anywhere": the corpus accepts a read below a
  local shadow outside its block (`aVFtPnUh`) and unread shadows of `low`, `hl2`, `second`
  (`mwTRA4dO`, `aVFtPnUh`, `5YEHyvSL`). TradingView's
  message text is undocumented.
- A builtin *function's* name (`fill`, `nz`, `na`, `int`, `year`) is free for a declaration, with
  no warning, and a variable of it leaves calls to the builtin. A function or method of it is one
  more overload (measured 2026-12-02): it counts only after its own end (a call inside its body is
  the builtin), runs when it takes the call, and otherwise the builtin runs. Which one a call means
  is decided once, right after parsing (`check::builtin_overloads`): a call the script's
  declarations take is renamed `nz#own`, and `CompiledProgram::overload_calls` lists for its
  site the declarations the checker found and whether the builtin takes it when a value of a type the checker cannot tell
  fits none. The run chooses among those only (`call_overload`), never again by name. Keep it that
  way: whatever reads a call by spelling may then trust a bare builtin name, and code that looks up
  the script's functions by a call's name goes through `builtin_overloads::split`.
  The builtin's parameter names count for the script's function by their place in the builtin
  (`nz(source = 3)` runs a user `nz(x)` with 3; measured 2026-12-25), and `mark` writes such a call
  without them, in the builtin's order. The builtins that draw, alert, declare the script or make
  an input keep such a call, as does `timestamp` (`plot`, `fill`, `alert`, `input` and the rest of
  `KEEP_NAMED_CALLS`; measured 2026-12-27). TradingView does give a two-parameter user `alert`
  `alert(message = "x", freq = …)`; here the builtin has it. A call that skips a parameter stays the builtin's (unmeasured).
  Known gaps: a `na` of a type the checker cannot tell goes to the script's function (#1092).
  `time`, `time_close` and `max_bars_back` are not in the list, so a script's function of one
  takes every call of it,
  where TradingView gives the builtin a call that does not fit. TradingView also warns about a
  declaration with the builtin's own signature (`method nz(float x)`); DegenView does not.
- A type's keyword (`int`, `float`, `string`) names a variable, a loop counter or element, a tuple
  element, a function or a method, as on TradingView (compiler, 2026-12-04). One rule says which
  token can name a declaration, `TokenKind::declared_name` (identifier or type keyword), and the
  parser's loop, tuple and function paths and the editor's symbol table (`Tok::name`) all ask it. A
  keyword in front of another name is still that name's type (`for int i = 0 to 2`,
  `float x = 1`), and a parameter's type keyword is its name only when `,`, `)` or `=` follows it
  and no qualifier is in front (`f(int) => int`; TradingView refuses `f(series int)`, CE10147, this parser lets it pass). The
  editor drops type keywords from the type words of a declaration before it resolves them
  (`without_type_keywords`): `float x` is no read of a variable called `float`. Measured on
  TradingView 2026-12-06 (compiler, positive and negative controls): all type keywords name
  counters, elements, tuple elements, parameters, locals, `type` fields and `enum` members (a
  type or enum itself cannot be named so, CE10284/CE10278); `na` does too (`for na = 0 to 2`,
  `[na, b] = f()`, `na = 1`), which is **not done** here (`na` is a literal in an expression).
  TradingView refuses a type before a `for ... in` element or tuple name (`for int i in`,
  `for [int i, x] in`: CE10159, CE10013), where this parser still reads one.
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
- Indentation, as on TradingView (measured 2026-12-30). A block is exactly one level (four spaces
  or a tab) under the line that opens it (`PINE2019`), and no other line is indented under one that
  opens none (`PINE2018`). The first line of code may be indented by one to three
  spaces, which count for nothing, and no further (`PINE1002`). Outside `()` and `[]` a
  wrapped line takes any indentation but a multiple of four (`PINE1006`; inside them anything
  goes). The one exception is a line after a comma between statements: at a multiple of four it is
  a line of its own, otherwise a wrapped one. The lexer marks a too deep indent with `OverIndent`
  after `Indent`, and the parser words it. The editor's Return indents a wrapped line by two
  (`edit_ops::newline`).
- Compile errors TradingView raises that the parser and checker mirror (measured 2026-11-30):
  `CE10025` (`syntax/parser.rs`: a collection inside the type template of `array`, `matrix` or `map`,
  with TradingView's own message per place, and `array[]`/`matrix[]`/`map[]`) and `CE10150`
  (`identifier_rules::RESERVED_WORDS`: `catch class do ellipse in is polygon range return struct text
  throw try` as any *declared* name, methods, types, enums, fields, members, import aliases and names
  inside a block used as a value included; named arguments, the `text.*` namespace and `ta.range` stay
  free). `array.from` given a collection is `CE10123` (type checker, so only where it knows the type:
  one passed through an untyped parameter still gets in).
- A history offset may be a float, as on TradingView: the fraction is dropped toward zero
  (`close[1.9]` is `close[1]`, `close[-0.5]` is `close`). `ast::history_bars` is that rule; whatever
  reads an offset before a run (`call_binding/hoist.rs`, `reclaim/history_reads.rs`) uses it too.
- A field assignment's object is a path of names and fields (TradingView compiler, 2026-12-04).
  Parentheses may stand around part of it, not around the whole target. A call, a conditional or a
  history read anywhere in it is `CE10137`: `array.get(a, 0).v := 2` does not compile, `p =
  array.get(a, 0)` then `p.v := 2` does. The parser hands on one dotted name, so nothing later sees
  any other target.
- Structures used for their value (`x = if …`, `switch`, `for`, `for … in`, `while`; measured on
  TradingView 2026-12-01, `tests/loop_values.rs`). A block's value is its last line's, `na` when that
  line has none, whatever came before. A reassignment, of a variable or an object's field, gives what
  it stored. A loop's is that of the last pass which ran to the end of the body: a pass cut by
  `break` or `continue` gives none.
- Pine v6 has no `na` bool (measured 2026-12-01). A structure or function that gives a bool reads
  `false` where it gives nothing: the type checker says which these are (`Checked::blanks`,
  `ast::Blank`, per element for a tuple) and the runtime applies it. So do history before the first
  bar, a new bool array or matrix, a key a bool map lacks, an unset bool field, `ta.change` (which says whether
  it changed) and `ta.valuewhen` over a bool, and `request.security` of one before it has a value. Where the checker cannot
  type the value (a builtin it has no type for, a library's function seen from the script that
  imports it) it stays `na`. A last line that is a name of unknown type, an untyped parameter
  most often, is decided when the call runs (`Blank::Dynamic`, `Session::finish_empty`): a bool
  there makes the empty value `false`. A call of such a function as the last line of a structure
  that did not run is a bool when an argument it hands to that parameter is (positional only; a
  method's receiver is its first parameter, so `b.m(x)` hands `x` to the second). A comparison,
  `and`, `or` and `not` are bools whatever their operands are, known or not. Known gaps, left at
  `na`: a bool handed through a call chain (`g(f(true))` where `f` returns its parameter), through
  a tuple, by name (`h(x = true)`), or as a default value of the parameter.
- An `na` has no type at run time either, so `nz()` of a missing int needs the checker: the calls
  it types as int are listed in `CompiledProgram::int_nz` (a library's under the library, as
  `request_blanks` are), and those give the int 0. A float gives the float 0, as does a source the
  checker cannot type (an untyped parameter, a tuple element, `x = if …`, `request.security`).
  What is int follows TradingView (`translate_light`, 2026-12-30): `ta.barssince`,
  `ta.highestbars`, `ta.lowestbars` and places in strings and arrays always; `ta.valuewhen`,
  `ta.change`, `ta.median`, `ta.mode`, `ta.range`, `fixnan` and the array and matrix statistics
  where the source holds ints, an average too; `ta.highest`, `ta.sma`, `math.sum` and `math.avg`
  never. A matrix `sum`, `diff`, `mult` or `pow` with a float *scalar* stays an int matrix, with a
  float matrix or array not. Being int, these are refused as conditions. Many of them still give a
  float at run time, so an `int` slot of a map takes a whole float (`Map::admit`).
- `var x = for …` (also `while`, `for … in`, `varip`) stops at the first pass that reaches the end of
  its body, which fills the variable for good; until one does, the loop runs again on the next bar
  (`Session::run_loop_initializer`). Any reassignment before that fills it too, `x := na` included. A loop deeper in the initializer (`var x = if …` holding it)
  and `x := for …` run in full.
- A `for` loop reads its start and step once, and its end once for the direction and then before
  every pass (v6, TradingView-measured 2026-12-03; v5 read it once, and only v6 runs here). A body
  that changes what the end depends on lengthens or shortens the loop; the direction stays, and an
  `na` end stops it. A call the hoisting pass moves out of an end reads nothing the loop changes.
- `break` and `continue` inside a structure used for its value leave or continue its loop at once;
  the statement holding it does not happen (`Session::leave_value`; measured on TradingView
  2026-12-01). Not copied: TradingView refuses a branch that *ends* in one (a void value,
  `CE10098`/`CE10235`); DegenView runs it.
- A value alone on a line (`PINE3048`) is refused at global scope only, as on TradingView.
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

### Symbols a script names

`request.security("<symbol>", …)` and a script alert's key read their symbol with
`degenview_market_core::market::venue::resolve`, whose prefixes are the ones the watchlist import
and the symbol picker read, so a script can name every market they list: `BINANCE:ETHUSDT`, a pair
joined as TradingView writes it where the venue writes it apart (`COINBASE:BTCUSD`,
`venue::pair_from_tradingview`), `NASDAQ:AAPL` (the US
exchanges are Alpaca's with keys saved, else Yahoo Finance's, which needs none), `CRYPTOCAP:TOTAL3`, and bare symbols as `venue::bare` reads them, the same inside a formula:
`TOTAL` or `BTC.D` for the crypto market caps, a `^` index on Yahoo, a well-known US share or fund
(`market::well_known`: `AAPL`, `SPY`, as TradingView reads them, `DIA` the fund and not the coin),
and any other is Binance's, as written; a prefix nothing serves resolves to nothing and the script gets
PINE4022 (`unserved_symbol_message`). There is no table of prefixes of Pine's own: add a provider's
slug in `DataSource::watchlist_slug` and scripts have it.

Known gap, unchanged: inside a `request.security` expression `syminfo.*` still describes the chart's
symbol, not the requested one.

### request.security state

One call site reads many series when `symbol` or `timeframe` varies (a loop, a `series` argument).
State is kept per `SiteId`: the call site and the series it asked for there (`RequestContext`:
symbol, timeframe). Never key request state by call site alone. `gaps`, `lookahead` and
`calc_bars_count` are `simple` on TradingView (CE10123, probed 2026-12-24): a site that changes one
stops with PINE4046, at run time because the checker's qualifiers are not precise enough to refuse
it at compile time. The `expression` is not part of the key: TradingView refuses one that depends on
a loop's variables (CE10052), which this engine does not check yet.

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
- **Request context.** Each site starts at `bar_index` −1 (`RuntimeState::before_first_bar`), so its
  first candle has index 0 and `barstate.isfirst`. `timeframe.change` uses the site's own state.
  `ChartBar` supplies the caller's state and the loaded series supplies the request's edges.
  - `isrealtime`: the chart bar is realtime and the candle ends after `Session::history_end` (the
    last chart history bar's end, or the load instant `now_ms` within a live bar). Already-closed
    intrabars inside a live chart bar are history. Developing candles on historical chart bars
    are history too. `ishistory` is its inverse, including the final incomplete candle
    (probes A/B reruns, 2026-11-23–26, closed AAPL/SAP/7203/BHP, live BTCUSDT and daily replay).
    Primary NASDAQ and intraday replay remain unmeasured.
  - `islast`: final requested candle, on every chart bar that reads it. For a folded series use
    `ChartBar::last_end` (the last chart bar's final instant); for provider data use `SeriesEdges`.
    `islastconfirmedhistory` is the final requested candle closed by `history_end`, found using
    the next tradable bucket's end for folds or the last closed candle in the provider list.
    A closed stock's last candle can have both flags. A lower-timeframe request can have neither
    on the last confirmed chart bar (probes P12, R3/R4, S2).
  - `isnew`: true on history and on the first realtime tick of the chart bar that opens the
    requested candle (`ChartBar::new`). Mid-candle chart bars and later ticks read false. The
    TradingView feed delay is unmodelled (probe C). Finer candles may open between ticks. A
    provider series refreshes on realtime ticks only after 30 s (`security_live_refresh`,
    the host cache lifetime). Failed refreshes keep held data. History runs refresh on rebuild.
  - `isconfirmed`: true once closed, also for historical `lookahead_on` candles complete by
    `ChartBar::loaded_end`. A candle still developing at that edge or in realtime is unconfirmed.
    Live forming intrabars run as ticks without a commit (`ChartBar::has_closed`) and have
    `islast` and `isrealtime`. A fresh load cannot reproduce flags saved by a run through the
    candle's close (probes A/B, R1, S4).
  - `gaps_on` uses `Session::owns_value`: emit on the chart bar closing the requested candle
    (its developing value on a live bar), or on the opening bar with `lookahead_on`; other bars
    get `na`. Applies to both own and foreign symbols. Finer requests ignore `gaps` (S6/S6b).
  - Finer requests, including foreign symbols (`serve_finer_series`), choose the last intrabar,
    or the first with `lookahead_on`, on history and realtime alike. This differs from Pine's
    documented realtime behavior (S1/S3/S5). An intrabar belongs to the chart bar containing its
    final instant (`Session::bar_end`, `serve_intrabars`).
  - Every bucket helper uses the series' grid (`SymbolInfo::grid` or
    `SecurityDataProvider::grid`). US stock buckets follow the session, ending at the last
    tradable slot, including the last weekday's close for days, weeks and months. Use
    `following_end` to find a successor across nontrading hours. See [Market data](market-data.md#timeframes)
    for stock parity gaps.
  - Compare actual bucket ends for higher-timeframe completion (`ChartBar::end`), including
    31-day months (R5). Use Pine's nominal lengths for timeframe comparisons, including
    `bucket::nominal_length` when no length was passed. Our nominal month is 2,592,000 s versus
    TradingView's 2,628,003 (T2). Actual calendar closes come from `bucket::close_time`.
  - `load_history` receives the live bar's actual `live_open` for `last_bar_time`. Provider ranges
    are `[start, end)`, through the later of the last bar's calendar end and its open plus
    chart length (for off-grid stock bars). `Session::reset` clears `security_series`.
  - **Host cache lifetime.** `host::pine::security_cache` is process-wide but owns nothing: it
    holds `Weak` entries, and each `KlineSecurityDataProvider` keeps what it asked for in its
    `SeriesHold` (the latest per `SecurityKey`). A series goes with its last holder.
    `Session::reset` calls `SecurityDataProvider::replay_started` and `ExecutionController` calls
    `replay_finished` once a replay gets through: what it did not ask for again is released. A
    wrapping provider forwards both. A chart run that replaces another gets
    `SeriesHold::succeeding`, so an input edit refetches nothing, a chart that came to start
    elsewhere (older history, another timeframe) makes its series from the held ones
    ([Market data](market-data.md)), and a market switch releases the old series after the new
    run's first replay. An alert keeps a controller only
    while an open chart feeds it (`PineSubscriptionHost::reconcile`). No size cap: evicting a
    series a live script reads would refetch it every 30 s. The Studio's profiler and debugger
    find the preview chart's series; they keep nothing between their own runs.
- **Declarations.** `host::pine::declaration::Declarations` (one per `ChartCard`) is keyed by
  instance id only; whatever changes `ChartCard::instances` calls `forget_absent_declarations`.
  A script not yet on a chart is compiled with `ScriptDeclaration::of`. A frozen snapshot
  carries its own declarations (`FrozenOutputs`) and never goes through the card's cache.

- **Lookahead.** Without an offset, `lookahead_on` on a historical chart bar returns the requested
  bar as it ended, from the period's first chart bar (probe P04). `load_history` keeps the given
  bars, and the following live bar as it then stood, in `Session::known_bars` (an `Arc`, copied
  only when `looks_ahead` finds a `lookahead` not literally off; chart replay passes truncated
  bars). `advance_site` evaluates the known bucket once with `commit = false`
  (`SecuritySite::ahead`) and reuses it. Another symbol needs none of this. A period still forming
  at load keeps its load-time value, live price included, on historical bars until rebuild. Bars
  past the known ones and realtime bars read the developing candle; `expr[1]` + `lookahead_on` is
  the previous completed bar. Nested requests read ahead through `SecuritySite::known`.
- **Spans the chart's bars do not fold.** When `time::bucket::nests(requested, chart)` is false
  (45m on 30m, month on weekly), `security_request` serves the chart's own symbol from the
  provider (`straddles`), or fails with `PINE4021`.
- **`calc_bars_count`.** A candle count of the requested timeframe up to the chart's last bar, the
  forming one included, never elapsed time. Clamped once to `MAX_SERIES_CANDLES`, carried as
  `SeriesDepth::Newest(n)` in `SecurityKey`. Evaluation starts at `newest_first_index` (provider
  candles) or `window_start` over `Session::bar_opens` (folded); older chart bars read `na` or an
  empty array, with no warm-up. On the chart's timeframe it counts chart bars; nested requests have
  no window (probes D, E). **Known divergence:** TradingView shares one window per timeframe (the
  largest count wins); here each request has its own.
- **First candle and warm-up.** A chart opening inside a candle reads it whole from the provider
  (`SecuritySite::first_candle`, set by `warm_up`) when it completes, and in `ahead_value` only
  when the run has its last bar. The own-symbol warm-up (`WARM_UP_CANDLES` = 300 in `host::pine`,
  at least 500 candles in all) deliberately differs from TradingView, which has none. Fetch depth:
  [Market data](market-data.md).
- **Returned references.** A result is a `SiteValue` (`runtime/site_value.rs`): arrays, maps,
  matrices and objects are copied into the value's own heap (`ReferenceExport` remaps nested
  references in one copy, so repeats stay one object and cycles survive) and copied into the
  chart's state on every handover, so a push never shows on a later bar or a second call. Missing
  or unsupported handles, such as drawings, become `na`.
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
- `pine_studio/menu_bar/` draws File, Edit, View and Theme across the entire editor column,
  with `ProblemsChip` at the right. Menus produce `Entry` rows and `Cmd` actions. Size with
  `fitted_menu_rows` / `menu_fit_rows` and use `Entry::Scroll` past `kit::MENU_MAX_HEIGHT`.
  - Theme rows mirror Settings (Automatic, bundled and custom names, selected check,
    Configure Themes…). Read `EditorThemeHost::choices()` only while open. `SetEditorTheme`
    uses the shared host's `select`; `OpenThemeSettings` sends
    `PineStudioAction::OpenEditorThemeSettings` to `SettingsHost::open_editor_themes`.
    `with_script_store` uses a placeholder host in tests.
  - Every Studio context action also appears in the strip except actions on individual list
    rows (Problems, Logs, debug variables, watches and breakpoint list).
    Share row builders such as `library::script_actions`, `editor::breakpoint_rows` and
    `change_rows`.
  - Strip and macOS menu edits queue an `EditAction` via `EditorState::request_edit` for the
    next editor frame. Feed the current text to egui's own undoer before undo/redo. Toggle
    Comment, Duplicate and Move Line share `assists::line_edit` with shortcuts.
  - When Edit is open, `EditorState::menu_state` uses the stored caret/selection independently
    of focus (the native menu still gates on focus). Undo availability clones history.
    Cache declaration/use and line-movement checks by text hash, selection and caret.
  - If the editor had focus before the menu opened, restore it each frame the menu is open
    and one frame after selection, provided no other field holds it. An unfocused
    `TextEdit` collapses selection. The strip and picker consume handled Esc to preserve
    the editor's find bar and extra carets.

## Drawer tabs

- Report, Problems, Profile share `pine_studio::drawer::tab_chrome`: 46px toolbar with a
  `state_field`, hairline, cards of rows. Logs (`ui::pine::logs_view`, shared with the chart
  workspace) mirrors it; keep `TOOLBAR_HEIGHT`, `MARGIN`, `BUTTON` equal.
- Width before height: `chrome::wide` (520pt) puts parts in `chrome::columns`;
  `pine_logs_view::intro` puts a picture beside its steps. Nothing outside a scroll area may exceed
  the drawer (minimum 90pt): bodies `chrome::scroll`, empty states `centered` (scrolls), scroll areas
  `min_scrolled_height(0.0)` (egui's default 64 overflows a short drawer). Check fit
  in pictures (`DEGENVIEW_GALLERY_DIR`).
- Empty tabs: `centered` + `pine_logs_view::intro` (picture, three steps, example; see
  `drawer_intro`), never a bare text placeholder. Inputs too (`drawer_intro::inputs`).
- Pine Studio with no scripts (`pine_studio::library::empty_library`): detail area `centered` +
  `intro`, the two ways to begin as footer; the script picker's list a short form with the same
  picture (`empty_library::short`). A search that finds nothing says so in one line. Pictures: `cargo test --lib empty_library -- --ignored`
  with `DEGENVIEW_GALLERY_DIR` set.
- Problems copy button copies all problems (errors first); right-click a row copies it or just its
  message.
- `pine_report::show` / `report_content` (chart settings) keep the compact look. The drawer's Report
  has its own: `drawer/figures.rs` (net profit large, key figures, quieter ones, aligned `grid`; the
  Risk and return card under them),
  `drawer/plot.rs` (the equity and simulation charts: scale at the right edge with the capital,
  readout under the pointer), `drawer/trades.rs` (aligned columns; bars held gives way first when
  narrow). Pictures in both themes: `cargo test --lib gallery_of_the_report -- --ignored` with
  `DEGENVIEW_GALLERY_DIR`.
- A report figure is a `ui::pine::metric_help::Metric`: its name and what it means, with the info icon
  that says it, the same in both layouts. A new figure gets a variant, never a bare label.
- Two bases, never mixed. The Sharpe and Sortino ratios (`pine::strategy::performance`) are
  TradingView's: monthly returns of closed trades (daily under three months; an open position counts
  in the last period only), not annualised. Yearly growth, volatility and Omega
  (`pine::strategy::risk`) come from the equity after the last bar that ends on each UTC day, open
  positions included (a stock's day or longer ends with its last session, not where it is stamped; an
  account that ends owing has no yearly growth), kept as sums in the broker so a bar costs the same
  however long the run is. Growth needs a run of 30 days, the other two 30 returns. A bar still
  forming counts as far as the market has got (`Session::reached`).
- A figure is never cut: a card's grids take their columns from `figures::card_columns`, none
  narrower than the card's widest name, value or aside, and an aside (or the headline's return)
  that does not fit beside its value goes under it.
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
- **A chart script's settings** (`ui::pine::settings_popover`, opened by `ChartWorkspace::toggle_script_popover`)
  are one `PineSettingsPopover` in three places, with TradingView's dialog as the model. A popover on its
  chip: Apply sends the edits and closes; Cancel drops them. *Auto apply* (a `setting`,
  `scriptSettings.autoApply`, this computer only) makes each frame's edit an `Outcome::Live`, which the
  workspace applies and keeps the popover open for; Apply and Cancel become one Close. The title drags it
  (`kit::popover::show_moved`: an offset from its chip, kept in the window): moved, it drops the arrow,
  and only Esc or its close button end it, not a press outside. The pin docks it as an
  `egui::Panel::right` drawn by `show_script_dock` before the central panel; docked always applies live,
  and opening another script's settings keeps it docked (`set_docked`). The dock is not stored: a new
  session opens the popover on its chip, as TradingView does.
- **A strategy's properties** (`model::pine::strategy_properties::StrategyProperties`, on
  `PineInstance::properties`, serde-default so old workspaces load, saved, undone and copied with
  the instance): `SettingOverrides` (initial capital, order size as `QuantityType` and amount,
  commission %, slippage ticks, pyramiding (1 or more, as the engine holds at least one entry),
  fill on bar close; the same type background backtests take) and a `BarMagnifier` (on or off, a
  lower timeframe or `None` for the longest valid one). The popover's Properties page
  (`ui::pine::properties_view`; always offered for a strategy, with Inputs, and Style when it has
  rows; the tab counts the settings changed) shows the declared value until one is changed, a
  reset back to it per row, and applies like inputs (`ScriptChange::properties`). A commission the
  script charges per order or per contract leaves the % field empty, saying so in its placeholder.
  A change made elsewhere while the popover is up (undo, MCP) is taken in setting by setting
  (`rebase_properties`), so Apply never writes it back; the magnifier's choices follow the chart's
  timeframe and type. The chart run patches the compiled declaration with
  `ExecutionController::with_strategy_settings` before its first bar. Properties are part of what a
  run is of (`Run::is_of`), and a run counts for the report only once it has answered
  (`Run::answered`). Until a run has computed cleanly itself, what is drawn is the run before's
  (`Run::own_valid`); if it fails meanwhile its status is `stale`, and
  `degenview_get_pine_report` says it failed instead of giving the old figures. The report panel
  shows the figures of no failed run.
- **The chart's bar magnifier** (`host::pine::chart::magnifier`): `choices` lists the lower
  timeframes `magnifier_problem` accepts and the market can serve, longest first, or why there are
  none (price-based chart, no timeframe or no divisor, a source with no shorter candles). A
  timeframe chosen that no longer refines the chart (it changed timeframe) is not swapped for
  another: the run goes without and the report says so. The candles are held per plan (market,
  timeframe, lower timeframe) in `ChartRuns`, shared by every strategy of the chart that asks for
  them; a fetch is dropped, and stops, once no run waits for it, and candles in once no run is of
  their plan. `Fetching` asks for them a page (20000 candles' window) at a time on the market's
  lane, newest first, so the market's other requests go between pages; dropped, it asks for no
  more. An empty window may be a gap in the history or a closed session, so the windows go on to
  the oldest bar; only the provider's `NoOlderData` ends them early (never said to be capped). It
  stops once `CHART_MAGNIFIER_BARS` candles (the job's cap shared by its 8 markets, 375000) are
  held, or after `WINDOWS_PER_CAP` (4) caps' worth of windows, so a market with nothing to give is
  not asked forever; either way short of the oldest bar is said to be capped. A page that fails
  after others came in leaves those, marked partial. A run that wants the candles does not send
  its first request until they are in, so the report says the strategy is running; from then on
  it keeps what it started with (`Run::started_along`, which its results carry to the report as
  `InstanceStatus::magnifier`) and never waits
  again, even when the plan is fetched anew for another run. Coverage is refreshed only when a run
  starts (other inputs, properties, source, theme, symbol or timeframe), never under a run going
  on: live bars and history paged in run unmagnified until then. At that start (`Loaded::lack`):
  closed bars past the newest candle asked for are fetched alone, from the open of the bar the
  candles reached into, and carried on (`Fetching::newer`, `Magnifier::extended`, the oldest bars
  let go past the cap; a failure leaves the candles as they were). If the cap or the windows'
  bound stops that fetch short of the candles in, only the newest are kept, said to be capped, so
  no bars between go unmagnified unsaid. A bar still open is no reason to fetch: on a live chart a
  run starts at once, and the open bar runs unmagnified past the candles in until a run starts
  after it has closed. Older bars paged in, while the cap has room and history did not begin, load
  the plan again. Candles that could not all be had (none, or
  partial) are asked for again by a run started 30 s or more later. The report's coverage line
  names the magnifier, how many bars it covered and whether the cap cut it or older candles
  failed to load.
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
  mean". **Value-closed** (`CLOSED_VALUES`): unknown variable read is `PINE3050`. A builtin *function* read without a call (`plot(ta.sma)`, `x = nz`) is `PINE3050` too, in any namespace, open or closed, unless a value has that name (`ta.tr`, `time`): TradingView calls it an undeclared identifier (`name_check::is_function_read`). So is the script's own function read without a call, and a call of its own variable (`foo = 1`, `foo(1)`) is `PINE3051`: `name_check::Declared` keeps what each name is declared as. A bare name is callable only as a function, a builtin or a cast (`line(na)`): a namespace (`size`, `order`) or a type is not.
- **Scope and order** are TradingView's (measured 2026-12-24, `tests/name_rules.rs`): a variable is there from its declaration to the end of its block (`scopes::Bindings::is_in_sight`), a function, method, type or enum only below its declaration (above it, `label.new` or `open` is still the builtin), so `x = nz(x[1])` and a call of a later function are errors.
- A namespace (`size`, `color`) is no value; only a variable is, also one that names a namespace too (`dayofweek`). A variable wins a same-named type read bare, and `T.new` still constructs.
- **Values that are no operands** (`type_checker::structured`): objects and collections take no operator and are no condition, an enum only `==`/`!=`. A type's name is a value of its type (`x = T` compiles, `not T` does not), an enum's name is none, and a tuple in brackets is an argument or the end of a block, never an operand.
- Add a namespace only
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
  to the family. A dotted call no builtin answers (`levels.push`) gets `Route::Receiver` and goes
  straight to the variable at its head (`receiver_call`). The chain handles the rest (user functions,
  constructors, library calls, `request.*`, `log.*`, `ticker.*`, debugger watch expressions, parsed
  separately and never bound) and is the backstop raising `PINE4007`. Each family is one method both
  entrances call.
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
  - Hoist only total calls: safe on a skipped bar and free of side effects.
    `Calls::expression` must decide every AST variant. `call_binding::total::is_total` allows
    infallible math (excluding `math.random`) and table-driven `ta`; fallible inline/extra
    `ta` and scalars must be tested in `total::NAMES` or `REFUSED`. Unknown, collection,
    string, request, method and drawing calls stay. History offsets must be literal and
    nonnegative (`PINE4006`). A call that reads its own statement's binding stays.
  - Total user functions compute with local declarations and total calls, including default
    arguments. Exclude global assignments, field reads/writes, methods, `while` and
    `for … in`. Counting loops need literal bounds and a nonzero step with guaranteed
    progress (beware bounds past 2^53 and steps below two float gaps).
  - Keep hoisting within `RUN_AHEAD_WORK` (100k statements/iterations, counting callees and
    multiplying enclosing loop passes). An unbounded loop or exceeding `MAX_WALKS` (including
    by-name library call cycles) exhausts the allowance. The estimate excludes how often
    the containing function is called. Hoisting can still push a near-limit script over its
    per-bar budget (20 million instructions, PINE8004).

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

`crates/pine/src/tests/corpus.rs` uses the optional cached community corpus in `tools/pine-corpus/`. Reduce
failures with original code; never copy corpus scripts into the repository.

## iCloud Sync

User scripts sync as files via `sync::record::scripts::ScriptSink` (`host::sync::scripts::StoreScriptSink` over `store::scripts::ScriptStore`).
Drafts and revisions never sync; unmodified bundled examples are neither uploaded nor kept over an
incoming same-name script; text being typed is never overwritten (incoming waits in the sync inbox).
Two edits to one script keep both; the loser becomes a conflict-copy script. Sync code writes script
files only through the sink. See [iCloud Sync](../icloud-sync.md).
