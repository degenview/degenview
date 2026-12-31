# AGENTS.md — DegenView Rust

Guidance for AI coding agents working in this repository.

## Required reading

Always read [Core guidance](docs/agent-guides/core.md), then every guide whose scenario matches:

| Scenario | Read |
| --- | --- |
| Providers, symbols, timeframes, prediction markets, caches, icons, live data, or watchlists | [Market data](docs/agent-guides/market-data.md) |
| Live trading, brokers, broker credentials, or Settings ▸ Brokers | [Live trading](docs/broker-trading.md) |
| Paper orders: how a size or an exit is typed, take profit and stop loss levels, their lines and handles on the chart | [Paper orders](docs/paper-orders.md) |
| Interactive Brokers, Trader Workstation, IB Gateway, `ports::gateway`, `ibapi`, or Settings ▸ Market Data ▸ Interactive Brokers | [Interactive Brokers](docs/interactive-brokers.md) |
| dxFeed, dxLink, `ports::dxlink`, or Settings ▸ Market Data ▸ dxFeed | [dxFeed](docs/dxfeed.md) |
| Custom data sources: the user's own series (files, web APIs, streams, databases, push), the `custom` market, `crates/data*`, Settings ▸ Custom Sources | [Custom data sources](docs/custom-data.md), [push API](docs/push-api.md) |
| The symbol picker (⌘K, Add Chart and a watchlist's plus: markets, prediction markets, indices and portfolio cards), symbol search ranking, or how markets are named | [Symbol picker](docs/symbol-picker.md) |
| A feature that needs a key, account, sign-in or permission before it works, or the Setup Assistant itself | [Setup assistant](docs/setup-assistant.md) |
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
| Formula symbols (`BTCUSDT/ETHUSDT`, `(BTC/ETH)-TOTAL2`, spreads), `DataSource::Formula`, or reading symbols written as text | [Formula symbols](docs/formula-symbols.md) |
| Session statistics: gap fills, prior-day breaks, weekday effects, `degenview_get_session_stats` | [Session statistics](docs/session-stats.md) |
| Economic events on charts: their markers, popup, settings, the calendar panel, the biquote calendar, `crates/calendar` | [Economic events](docs/economic-events.md) |
| Market news: the news panel, the chart's news marker, Alpaca, Yahoo and publisher RSS news | [Market news](docs/news.md) |
| Company fundamentals and corporate events: dividends, splits, event markers, `degenview-fundamentals` | [Fundamentals](docs/fundamentals.md) |
| The market flow panel (Liquidations, Taker flow, Order book / DOM), the exchanges' liquidation, trade or order-book sockets, or adding an exchange to them | [Liquidations, taker flow and order book](docs/market-flow.md) |
| Pine language/runtime, Pine Studio, editor behavior, or example scripts | [Pine and scripts](docs/agent-guides/pine.md) |
| Recording a tutorial or demo video: screen capture, voice-over, subtitles | [Tutorial videos](tools/tutorial-video/README.md) |
| The indicator picker (the toolbar's Indicators button and Pine Studio's script button), its favorites and recents, the indicator catalog, or the Pine indicators bundled with the app | [Indicator catalog](docs/indicator-picker.md) |
| The indicator legend on a chart and its panes: rows, values, the row buttons and menu, folding, the chart values line | [Indicator legend](docs/indicator-legend.md) |
| Inputs set by clicking the chart (`confirm = true`, "Reset points…", Confirm Inputs, script points) | [Interactive inputs](docs/interactive-inputs.md) |
| User-defined functions or methods, overloads, call resolution, or the Pine type checker | [User-defined methods](docs/pine-user-methods.md) |
| Editor colours, syntax roles, editor themes or fonts | [Editor themes](docs/editor-themes.md) |
| App colours, app themes, a new colour token, Settings ▸ Appearance's themes | [App themes](docs/app-themes.md) |
| Colour swatches in the Pine editor, the inline colour picker, or `color.*` rewriting | [Pine colour picker](docs/pine-color-picker.md) |
| `request.footprint()`, `footprint` or `volume_row` | [Pine volume footprints](docs/pine-footprint.md) |
| The Pine debugger: breakpoints, stepping, watches, the interpreter's debug hooks, `pine/debug/` | [Pine debugger](docs/pine-debugger.md) |
| The Pine profiler: the recorder, regions, profile sessions, the profile column and tab | [Pine profiler](docs/pine-profiler.md) |
| The top toolbar: its buttons, labels collapsing to icons, undo/redo, replay or chart-type controls | [Workspace toolbar](docs/workspace-toolbar.md) |
| MetaTrader 5: the terminal on this computer, its server clock, Settings ▸ MetaTrader 5 | [MetaTrader 5](docs/metatrader.md) |
| The AI assistant, LLM providers, or the AI API keys | [AI assistant](docs/ai-assistant.md) |
| Doji, the floating assistant: its window, chats, modes, tools or backends | [Doji](docs/doji.md) |
| Price/Pine alerts or webhooks | [Alerts and webhooks](docs/agent-guides/alerts-webhooks.md) |
| Tab Linking: colour-tagged tabs that share symbol, interval, time or date range across windows | [Tab Linking](docs/tab-linking.md) |
| Proxies, VPN "system proxy", `HTTP(S)_PROXY`, DNS over HTTPS, host-name lookups, building an HTTP agent, WebSocket connections, or Settings ▸ Network | [Network proxy and DNS](docs/network-proxy.md) |
| Tabs, windows, workspaces, saved layouts, session state, or app-wide state | [Tabs and state](docs/agent-guides/tabs-state.md) |
| MCP server, tools, permissions, or clients | [MCP](docs/agent-guides/mcp.md) |
| Import from TradingView: its app's cache, layouts, drawings, watchlists and scripts, symbol matching | [TradingView import](docs/tradingview-import.md) |
| Releases, signing, packaging, self-update, or update UI | [Releases and updates](docs/agent-guides/releases-updates.md) |
| The changelog, `changes/` fragments, release notes, or the sheet an update opens | [Releases and updates](docs/agent-guides/releases-updates.md#release-notes-and-the-changelog) |
| The Flatpak, Linux packaging, or the sandbox | [Flatpak](docs/flatpak.md) |
| Persisting user data: SQLite tables, `setting` keys, saved state, per-Mac IDs | [Storage and sync](docs/agent-guides/storage.md) |
| iCloud Sync, the sync outbox, or CloudKit | [iCloud Sync](docs/icloud-sync.md) |

For cross-cutting work, read all matching guides before implementing.

## Words go through `tr!`

New or changed user-facing text is written with `tr!` / `tr_n!` / `tr_c!` (`crate::i18n`), never as a
bare literal in a widget call, and never a sentence assembled from pieces. Existing literals move over
directory by directory. A new or reworded message is translated in every `assets/locales/*.po` in the
same change; the tests fail otherwise. Rules and the pseudo-locale for checking a screen:
[Localization](docs/localization.md).

## Setup assistant

When a feature needs a key, account or permission, add a Setup Assistant step in the same change: it
explains why, what the user gets and whether it is free. A new step opens the assistant once for
existing users who have not set it up. Embed the Settings page's own form piece, never a copy.
Details and the checklist: [Setup assistant](docs/setup-assistant.md).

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

For fixes, reviews and changes to existing code, trace the bad value or state to its source.
Fix the model, assumption or rule there, including every caller and similar case. Reshape the
surrounding code, remove dead paths and update docs as needed. Add a regression test for the
cause. Avoid symptom-only branches and temporary workarounds. Ask if you cannot resolve the
cause, or if resolving it requires a user decision.

Tests are for behaviour. Write none that only pins spacing, size, colour or position, a fixed
cosmetic bug included: check those in a picture. Before adding one, look for a test that already
covers the case and extend it.

## Adding a market

A new market source is done when all of these hold; read [Market data](docs/agent-guides/market-data.md)
first.

- **Stream** rather than poll wherever the provider has a socket; polling is the fallback and the
  history.
- **Logos** load in the symbol picker and in watchlists, for every kind of market it lists.
- **Volume**: check whether the provider gives it, and load it if so.
- **History**: load as much as the provider has. Check whether results are paginated, and read
  every page.
- **Countdown** to the candle's close shows under the price on its charts
  (`DataSource::counts_down_bars`; where the provider publishes no market hours,
  `counts_down_only_while_said_open`), and not over a shut market.
- **Compare with TradingView** once it works: check its candles against the live chart there.
- **Picker tabs**: its results appear under the right one (Crypto, Stocks, Indices, Forex and so
  on); see [Symbol picker](docs/symbol-picker.md).

## Changelog

A pull request with a change a person using the app would notice and care about adds
`changes/<short-slug>.json`: a list of changes, each with a `kind` (`new`, `fixed` or `fixed-rc`, a
bug only release candidates had), a `rank` from 0 to 10 (how important it is; the most important is
listed first, the number is never shown) and its `text` in English and every language of
`assets/locales/*.po`, in plain words, what the user sees. Small tweaks (spacing, colours, moved or
renamed buttons, copy), refactors, tests, CI and docs get none. One change, one entry: look in
`changes/` first and edit an existing entry for the same change; follow-ups to an unreleased change
add nothing. `tools/release.sh <v> --dry-run` shows what to review before a release.
`tools/release.sh` writes `release-notes.json` and `CHANGELOG.md` from the fragments; never edit
either by hand. The update sheet and the release page are built from them. Format and ranking:
`changes/README.md`; details:
[Releases and updates](docs/agent-guides/releases-updates.md#release-notes-and-the-changelog).

## User documentation

New features are also documented on the documentation site, [degenview/docs](https://github.com/degenview/docs)
(`docs.degenview.app`): submit a pull request there for them, and for a change that makes an existing
page wrong. Add screenshots where they apply and help the reader. Writing and screenshot rules are in
that repository's README: mark what the last release does not have as newer builds, and never take a
picture from a real user profile. The `docs/` folder in this repository is developer documentation
and does not count.

## Supply chain

Nothing reaches a release that was not reviewed, pinned and built from a signed tag on `main`.
When touching `.github/`, `tools/`, `packaging/`, `build.rs`, `Cargo.toml`/`Cargo.lock` or the
updater (`src/service/update/`): pin every `uses:` to a commit,
keep job permissions minimal, never run third-party code on a macOS release job after the signing
certificate is imported, use `--locked`, add no git or non-crates.io dependency (the workspace crates under `crates/`, `degenview-market-core`,
`degenview-market`, `degenview-chart-core`, `degenview-calendar`, `degenview-data-core`, `degenview-data` and `degenview-data-sqlite`, are path dependencies with `publish = false`; the dependencies they share
with the app go through `[workspace.dependencies]`, and `degenview-market-core` takes no network,
async, drawing or i18n crate: `layout_tests.rs` lists what each may name), keep
`cargo deny check` clean. No `[patch]` and no vendored copy: `eframe` is our own crate
`degenview-eframe` on crates.io (eframe 0.37 plus window fixes, repository `degenview/eframe`),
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

- `cargo test` runs the default suite for every workspace package. CI passes `--workspace`
  explicitly. Use `-p degenview`, `-p degenview-pine`, `-p degenview-market` or `-p degenview-market-core` to test one.
- `cargo test --features corpus` includes the slow Pine corpus (`crates/pine/src/tests/corpus.rs`, about
  295 scripts).
- Live market tests use the app's network. Run `cargo test -p degenview --lib
  service::wiring::live_tests -- --ignored`. See [Market data](docs/agent-guides/market-data.md).

Use `cargo check` for compiler feedback and `CARGO_INCREMENTAL=1 cargo test -p degenview --lib
<filter>` when iterating in one worktree. Market crates can build and test without the app.
Trim incremental caches afterward.

## Worktrees and build space

- On macOS use `git cow add -b branch-name ../worktree-name`. Keep one worktree per branch
  alongside the main checkout, each with its own ignored `target/` or `target-*`. Sharing
  `CARGO_TARGET_DIR` blocks concurrent builds and overwrites binaries.
- Run `tools/clean-worktrees.sh` to list worktrees. `--remove-merged` removes merged PR worktrees
  with no uncommitted changes, newer commits or running processes. `--clean-idle DAYS` clears
  only `target/debug` in worktrees idle for that long.
- Keep `[build] incremental = false` in `~/.cargo/config.toml`. Run `--trim-incremental` on the
  cleanup script when a task finishes or free space is below ~50 GB. Check `df -h` on disk errors.
- Dev builds keep line tables and omit variable-level debug info. For lldb variables set
  `CARGO_PROFILE_DEV_DEBUG=true` and use a separate `CARGO_TARGET_DIR`.

## Deeper references

- [Architecture](docs/architecture.md) — module map, data flow.
- [Localization](docs/localization.md) — `tr!` macros, `.po` catalogs, the language setting, the pseudo-locale, adding a language, what is not done.
- [Chart types](docs/chart-types.md) — construction rules, Pine semantics.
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
- [MCP implementation](docs/mcp-implementation.md) and [remaining work](docs/mcp-remaining-work.md).
