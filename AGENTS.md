# AGENTS.md — DegenView Rust

Guidance for AI coding agents working in this repository.

## Required reading

Always read [Core guidance](docs/agent-guides/core.md), then every guide whose scenario matches:

| Scenario | Read |
| --- | --- |
| Providers, symbols, timeframes, prediction markets, caches, icons, live data, or watchlists | [Market data](docs/agent-guides/market-data.md) |
| Live trading, brokers, broker credentials, or Settings ▸ Brokers | [Live trading](docs/broker-trading.md) |
| The symbol picker (⌘K, Add Chart and a watchlist's plus: markets, prediction markets, indices and portfolio cards), symbol search ranking, or how markets are named | [Symbol picker](docs/symbol-picker.md) |
| Any UI: a new or restyled window, sheet, panel, card, sidebar, icon, menu, button, link or dialog | [UI style](docs/agent-guides/ui-style.md) |
| Any user-facing text, interface languages, `tr!`, dates and times, translation catalogs (`.po`), or the language setting | [Localization](docs/localization.md) |
| Adding or updating a language, translating `.po` catalogs, or reviewing a translation | [Translation](docs/agent-guides/translation.md) |
| Chart rendering, price labels, chart types, canvas, templates, drawings, portfolio cards, or snapshots | [Charts](docs/agent-guides/charts.md) |
| The cursor menu (Cross, Dot, Arrow, Demonstration, Eraser), the crosshair's parts, the pointer shape over a plot, or the values tooltip on long press | [Chart cursors](docs/chart-cursors.md) |
| The Screenshot Studio, Select portion, snapshot compositions or backgrounds, or the camera menu | [Chart snapshots](docs/snapshots.md) |
| Markets compared on a chart (Compare, overlays), their data, scales, legend or the picker's compare mode | [Chart overlays](docs/chart-overlays.md) |
| The Portfolio tab: Overview, Holdings, Transactions, Statistics, their empty states, or portfolio revaluation | [Portfolio page](docs/portfolio-page.md) |
| Text, note, table, image or post drawings | [Annotation tools](docs/annotation-tools.md) |
| Chart patterns, Elliott waves or cycle drawings | [Chart patterns, Elliott waves and cycles](docs/pattern-tools.md) |
| Position, forecast, volume profile, VWAP or measurement drawings | [Forecasting, volume and measurement tools](docs/forecast-tools.md) |
| Fibonacci or Gann drawings, level lists, fans, circles, arcs, spirals or Gann angles | [Fibonacci and Gann tools](docs/fibonacci-gann-tools.md) |
| Session statistics: gap fills, prior-day breaks, weekday effects, `degenview_get_session_stats` | [Session statistics](docs/session-stats.md) |
| Company fundamentals and corporate events: dividends, splits, event markers, `degenview-fundamentals` | [Fundamentals](docs/fundamentals.md) |
| The market flow panel (Liquidations, Taker flow, Order book / DOM), the exchanges' liquidation, trade or order-book sockets, or adding an exchange to them | [Liquidations, taker flow and order book](docs/market-flow.md) |
| Pine language/runtime, Pine Studio, editor behavior, or example scripts | [Pine and scripts](docs/agent-guides/pine.md) |
| Recording a tutorial or demo video: screen capture, voice-over, subtitles | [Tutorial videos](tools/tutorial-video/README.md) |
| Adding an indicator to a chart: the toolbar's Indicators button, the indicator catalog, or the Pine indicators bundled with the app | [Indicator catalog](docs/indicator-picker.md) |
| Inputs set by clicking the chart (`confirm = true`, "Reset points…", Confirm Inputs, script points) | [Interactive inputs](docs/interactive-inputs.md) |
| User-defined functions or methods, overloads, call resolution, or the Pine type checker | [User-defined methods](docs/pine-user-methods.md) |
| Editor colours, syntax roles, editor themes or fonts | [Editor themes](docs/editor-themes.md) |
| Colour swatches in the Pine editor, the inline colour picker, or `color.*` rewriting | [Pine colour picker](docs/pine-color-picker.md) |
| `request.footprint()`, `footprint` or `volume_row` | [Pine volume footprints](docs/pine-footprint.md) |
| The Pine debugger: breakpoints, stepping, watches, the interpreter's debug hooks, `pine/debug/` | [Pine debugger](docs/pine-debugger.md) |
| The Pine profiler: the recorder, regions, profile sessions, the profile column and tab | [Pine profiler](docs/pine-profiler.md) |
| The top toolbar: its buttons, labels collapsing to icons, undo/redo, replay or chart-type controls | [Workspace toolbar](docs/workspace-toolbar.md) |
| The AI assistant, LLM providers, or the AI API keys | [AI assistant](docs/ai-assistant.md) |
| Price/Pine alerts or webhooks | [Alerts and webhooks](docs/agent-guides/alerts-webhooks.md) |
| Tab Linking: colour-tagged tabs that share symbol, interval, time or date range across windows | [Tab Linking](docs/tab-linking.md) |
| Proxies, VPN "system proxy", `HTTP(S)_PROXY`, building an HTTP agent, WebSocket connections, or Settings ▸ Network | [Network proxy](docs/network-proxy.md) |
| Tabs, windows, workspaces, saved layouts, session state, or app-wide state | [Tabs and state](docs/agent-guides/tabs-state.md) |
| MCP server, tools, permissions, or clients | [MCP](docs/agent-guides/mcp.md) |
| Import from TradingView: its app's cache, layouts, drawings, watchlists and scripts, symbol matching | [TradingView import](docs/tradingview-import.md) |
| Releases, signing, packaging, self-update, or update UI | [Releases and updates](docs/agent-guides/releases-updates.md) |
| The changelog, `changes/` fragments, release notes, or the sheet an update opens | [Releases and updates](docs/agent-guides/releases-updates.md#release-notes-and-the-changelog) |
| The Flatpak, Linux packaging, or the sandbox | [Flatpak](docs/flatpak.md) |
| Persisting user data: SQLite tables, `setting` keys, saved state, per-Mac IDs | [Storage and sync](docs/agent-guides/storage.md) |
| iCloud Sync, the sync outbox, or CloudKit | [iCloud Sync](docs/icloud-sync.md) |

For cross-cutting work, load all matching guides. They hold implementation constraints, not
background; never skip one because the code looks self-explanatory.

## Words go through `tr!`

New or changed user-facing text is written with `tr!` / `tr_n!` / `tr_c!` (`crate::i18n`), never as a
bare literal in a widget call, and never a sentence assembled from pieces. Existing literals move over
directory by directory. A new or reworded message is translated in every `assets/locales/*.po` in the
same change; the tests fail otherwise. Rules and the pseudo-locale for checking a screen:
[Localization](docs/localization.md).

## Never blue

Links are always gray (`theme::text_secondary()`, underlined); the blue accent is not used for new
UI: no links, buttons or decoration. Details and existing exceptions:
[UI style](docs/agent-guides/ui-style.md).

## Flat style

Flat surfaces: faint fill and hairline; no gradients, lit edges or shadows (except floating menus and
dialogs). Icons bare, no tile, disc or circle. Colour only for state and data. Settings pages have no
bottom bar or Save button: inputs save as entered. Secondary windows keep the platform title bar and
window controls. Reference: the Settings window; rules and helpers in
[UI style](docs/agent-guides/ui-style.md).

## Menus fit their rows

A pull-down is exactly as wide as its longest row. Never guess a width (`set_min_width(180.0)`): use
`kit::fitted_menu` (or `kit::menu_fit`), and look at the opened menu in a picture before shipping.
Details: [UI style](docs/agent-guides/ui-style.md).

## Root causes, no patchwork

Applies when you fix a bug, act on code-review comments, or change existing code in any way.

Never patch the symptom. Find the root cause (the place where the wrong model, wrong assumption or
missing rule lives) and change it there. The result must read as if the code had been designed that
way from the start, with no trace of the bug or of your fix.

- Trace the failure back to where the bad value or state is first produced before editing. A fix
  downstream of that point is a patch.
- No special cases, guards, flags, retries, clamps or one-off `if` branches whose only job is to hide
  a bad result. No "temporary" workarounds, no `// workaround for ...` comments.
- If the cause is in shared code (a helper, a type, another module), fix it there and update every
  caller, even when the diff grows.
- Reshape the surrounding code when the right design needs it: rename, move, delete what became dead,
  update docs and tests. Do not bolt a patch onto the old shape.
- Add a test that fails on the root cause, not only on the reported symptom.
- Review comments are usually symptoms: ask what in the design allowed the problem, fix that, and
  check for the same flaw elsewhere.
- If you cannot find or fix the root cause (too large, needs a user decision), say so and ask. Never
  ship a patch presented as the fix.

## Changelog

A pull request with a change a person using the app would notice and care about adds
`changes/<short-slug>.md`: one line per change, `new: ...`, `fixed: ...` or `fixed-rc: ...` (a bug
only release candidates had; hidden from stable updates), in plain words, what the user sees. Small
tweaks (spacing, colours, moved or renamed buttons, copy), refactors, tests, CI and docs get none.
One change, one fragment: look in `changes/` first and edit an existing line for the same change;
follow-ups to an unreleased change add nothing. `tools/release.sh <v> --dry-run` shows the section
to review before a release. `tools/release.sh` assembles `CHANGELOG.md` from the fragments; never
edit its sections by hand except to fix wording before a release. The update sheet and the release
notes read that shape. Details: [Releases and updates](docs/agent-guides/releases-updates.md#release-notes-and-the-changelog)
and `changes/README.md`.

## Supply chain

Nothing reaches a release that was not reviewed, pinned and built from a signed tag on `main`.
When touching `.github/`, `tools/`, `packaging/`, `build.rs`, `Cargo.toml`/`Cargo.lock` or the
updater (`src/service/update/`): pin every `uses:` to a commit,
keep job permissions minimal, never run third-party code on a macOS release job after the signing
certificate is imported, use `--locked`, add no git or non-crates.io dependency (the two workspace crates, `degenview-market-core` and
`degenview-market`, are path dependencies with `publish = false`; the dependencies they share
with the app go through `[workspace.dependencies]`, and `degenview-market-core` takes no network,
async, drawing or i18n crate: `layout_tests.rs` lists what each may name), keep
`cargo deny check` clean. No `[patch]` and no vendored copy: `eframe` is our own crate
`degenview-eframe` on crates.io (eframe 0.36.2 plus a Wayland fix, repository `degenview/eframe`),
pinned like `degenview-brokers`; go back to upstream `eframe` once egui ships the fix. Never ask for,
store or use a GitHub token with `admin:ssh_signing_key`,
`admin:*` or `delete_repo` scope; never push a tag. Details:
[Releases and updates](docs/agent-guides/releases-updates.md#build-hardening).

## Choosing the release type

When a task ends with "should we release this?", or the user asks what to release, check changes
since the last tag (`git tag --sort=-v:refname | head -3`, then `git log v<last>..HEAD`) and suggest
one row below with the resulting version. Never run `tools/release.sh` unless the user picked the
version. Procedure, channels and scheme:
[Releases and updates](docs/agent-guides/releases-updates.md).

| Changes since the last release | Suggest |
| --- | --- |
| Only bug fixes, copy or UI polish, docs, or performance with no behaviour change | PATCH, stable: `0.5.1` → `0.5.2` |
| A new feature or visible behaviour change, low risk | MINOR, stable: `0.6.0` |
| A new feature that touches the updater, signing or entitlements, iCloud/CloudKit records, the store schema, Pine runtime semantics, or anything that can lose user data | MINOR as a release candidate first: `0.6.0-rc.1`, then `0.6.0` after a clean RC |
| A breaking change to saved data or to the MCP or Pine public surface | MINOR (MAJOR from 1.0), release candidate first |
| A fix to a release candidate | The next candidate: `0.6.0-rc.2` |
| A fix needed on stable while a candidate is open | PATCH off stable (`0.5.2`), but `tools/release.sh` only cuts from `main`, which already holds the candidate's changes: tell the user, who needs a hotfix branch |
| Only docs, tests or tooling that no user build contains | No release |

Say which rows matched and why; when two match, prefer the safer. Tags are `v` plus the version;
prereleases are `-rc.N` (dotted, numbered from 1). A release candidate is never promoted: the final
version is a fresh tag.

## Running tests

The Pine corpus test (`src/pine/tests/corpus.rs`, ~295 community scripts) is most of the ~5 min
unit-test wall-clock, so it sits behind the `corpus` cargo feature, off by default:

- `cargo test` — fast suite, corpus excluded. The repository is a Cargo workspace (the app, and
  `crates/market-core` and `crates/market`), and `default-members` lists all three, so this runs every
  package's tests without `--workspace`. Add `-p degenview-market` (or `-p degenview-market-core`,
  `-p degenview`) to run one alone; the venues' tests build and run without the app. CI passes
  `--workspace` explicitly, so it does not depend on the default.
- `cargo test --features corpus` — full suite including the Pine corpus.
- Live market tests need the app's network and are the app's: `cargo test -p degenview --lib
  service::wiring::live_tests -- --ignored` ([Market data](docs/agent-guides/market-data.md)).

Iterating on one change: the app's library (`degenview`) is a single crate, so with incremental
compilation off (the default here, for disk) every edit to it recompiles all of it: 5+ min on a
loaded machine. In the one worktree you are iterating in, run
`CARGO_INCREMENTAL=1 cargo test -p degenview --lib <filter>`: the same edit rebuilt in about 2 min
(measured on a loaded machine; the first build is slower). The market crates are small and build
alone in seconds (`cargo test -p degenview-market`); an edit to them recompiles the app too, since
it depends on them. Use `cargo check` while you only need the compiler's answer, and trim the
caches when done (`tools/clean-worktrees.sh --trim-incremental`).

## Worktrees and build space

Each worktree builds into its own `target/` (5 GB fresh, growing every rebuild; cargo never deletes
old output). Finished worktrees are where the disk goes.

- On macOS, create worktrees with `git cow add`, not `git worktree add`: instead of
  `git worktree add -b branch-name ../worktree-name`, run
  `git cow add -b branch-name ../worktree-name`.
- One worktree per branch, beside the main checkout, building into `target/` or a `target-*`
  directory (both ignored). Never share one `CARGO_TARGET_DIR` between worktrees: concurrent builds
  block on its lock and overwrite each other's `target/debug/degenview`.
- Remove a worktree when its pull request merges. `tools/clean-worktrees.sh` lists every worktree and
  whether it can go; `--remove-merged` removes finished ones, never one with uncommitted changes,
  newer commits, no pull request, or a process running from it. `--clean-idle DAYS` deletes only the
  `target/debug` of worktrees not built for that long. `--trim-incremental` deletes only the
  `incremental/` caches, which were about 60% of 219 GB across 19 worktrees; run it when you finish
  a task, and any time the disk is under ~50 GB free.
- Incremental compilation is the main disk cost when several worktrees are live. Keep it off by
  default (`[build] incremental = false` in `~/.cargo/config.toml`) and turn it on with
  `CARGO_INCREMENTAL=1` only in the one worktree you are iterating in.
- `[profile.dev]` keeps line tables but drops variable-level debug info (about a third of a fresh
  `target/`; the incremental cache is the rest of the growth). To inspect your code's variables in
  lldb, build with `CARGO_PROFILE_DEV_DEBUG=true` into a separate `CARGO_TARGET_DIR`.
- A full disk shows as `rustc-LLVM ERROR: IO failure on output stream: No space left on device`.
  Check `df -h` and run the script first.

## Deeper references

- [Architecture](docs/architecture.md) — module map, data flow.
- [Localization](docs/localization.md) — `tr!` macros, `.po` catalogs, the language setting, the pseudo-locale, adding a language, what is not done.
- [Chart types](docs/chart-types.md) — construction rules, Pine semantics.
- [Chart cursors](docs/chart-cursors.md) — the cursor modes and the capability table that decides what each shows.
- [Chart navigation](docs/chart-navigation.md) — viewport, pan/axis gestures, older history, unverified items.
- [Price scale modes](docs/price-scale.md) — Regular, Percent, Indexed to 100, Logarithmic; reference price, ticks, corner menu, persistence.
- [Linked charts](docs/chart-sync.md) — position/zoom sync between a workspace's charts.
- [Chart canvas](docs/chart-canvas.md) — settings, geometry, layering, templates.
- [Chart context menus](docs/chart-context-menu.md) — right-click menus, Table view, Object tree, what is verified.
- [Drawing tools](docs/drawing-tools.md) — tools, geometry, verified vs inferred behavior, limits.
- [Pine execution-model audit](docs/reviews/pine-execution-model-audit.md) — engine vs TradingView's execution model: findings, stacked fixes, what is deferred.
- [Pine Logs](docs/pine-logs.md) — `log.*()` messages: sink, limits, batches, TradingView verification.
- [`ta.*` against TradingView](docs/pine-ta-parity.md) — the true-range family: what is compared, what still differs (conditional `ta.supertrend`, `ta.sar`), how to probe.
- [Portfolio cards](docs/portfolio-cards.md) — card design, known gaps.
- [New-tab page](docs/new-tab-page.md) — the blank tab: search launcher, tabs, sparklines, animated backdrop.
- [README hero GIF](tools/readme-gif/README.md): how the animated picture is recorded from the real app, and when to retake it.
- [Tutorial videos](tools/tutorial-video/README.md): narrated screen-capture tutorials from the real app (the Pine debugger one), how to make or retake one.
- [Chart snapshots](docs/snapshots.md) — camera menu, shared renderer, Screenshot Studio (Select portion, composer, backdrops, remembered look), hosted sharing via providers (ImgBB, your own host, adding one), privacy.
- [MCP implementation](docs/mcp-implementation.md) and [remaining work](docs/mcp-remaining-work.md).
- Also in Required reading, with details and what is verified versus decided:
  [Live trading](docs/broker-trading.md), [iCloud Sync](docs/icloud-sync.md),
  [Flatpak](docs/flatpak.md), [Chart overlays](docs/chart-overlays.md),
  [Tab Linking](docs/tab-linking.md), [Annotation tools](docs/annotation-tools.md),
  [Chart patterns, Elliott waves and cycles](docs/pattern-tools.md),
  [Forecasting, volume and measurement tools](docs/forecast-tools.md),
  [Session statistics](docs/session-stats.md), [Liquidations, taker flow and order book](docs/market-flow.md), [Fibonacci and Gann tools](docs/fibonacci-gann-tools.md),
  [Symbol picker](docs/symbol-picker.md), [Workspace toolbar](docs/workspace-toolbar.md),
  [Indicator catalog](docs/indicator-picker.md), [Pine colour picker](docs/pine-color-picker.md),
  [Pine debugger](docs/pine-debugger.md), [Pine profiler](docs/pine-profiler.md),
  [Editor themes](docs/editor-themes.md), [User-defined methods](docs/pine-user-methods.md),
  [Pine volume footprints](docs/pine-footprint.md), [AI assistant](docs/ai-assistant.md),
  [Portfolio page](docs/portfolio-page.md), [Network proxy](docs/network-proxy.md),
  [TradingView import](docs/tradingview-import.md), [Fundamentals](docs/fundamentals.md).
