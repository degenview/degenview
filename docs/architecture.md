# DegenView Rust architecture

DegenView is a Rust/egui market dashboard with a small native-window boundary. This page is the
architecture index; use the topic documents for detail.

## Layers

| Layer | Responsibility |
| --- | --- |
| `app/`, `workspace/mod.rs`, `workspace/`, `host/` | Stateful coordination: the app, one chart tab (`workspace/` holds its concerns), and one host per feature |
| `model/` | Pure domain values and engines, one directory per domain |
| `service/` | Providers, network, caches, Keychain, and OS services |
| `store/` | SQLite persistence and Swift import |
| `sync/`, `native/swift/` | iCloud Sync: pure policy, merge and outbox logic, and the CloudKit bridge |
| `trading/` | Order entry for every venue (paper and brokers) behind one trait; brokers come from the `degenview-brokers` crate |
| `ui/` | Immediate-mode egui rendering |
| `pine/` | Pure Pine compiler, interpreter, strategy broker, debugger, profiler, and outputs |
| `pine_studio/` | Script library, editor, preview, assistant, debugger and profiler panels |
| `mcp/`, `host/mcp/` | Local MCP transport and app-thread bridge |
| `bin/` | The login-item alert agent (`degenview-alert-agent`) |

## The workspace crates

The market code is two workspace crates under `crates/`, beside the app package (`degenview`); a third
holds the chart's axes, and a fourth what a broker's statement is read into:

| Crate | Is | Depends on |
| --- | --- | --- |
| `degenview-market-core` (`crates/market-core`) | The pure types of a market: `market` (sources, timeframes, candles and their buckets, symbols, quotes), `exchange`, `depth` (the order book), `liquidation`, `taker_flow`, and the leaves `calendar` (the calendar and ISO-8601 arithmetic) and `lock` (locks that survive a poisoning panic). The names a caller uses most (`DataSource`, `Timeframe`, `Kline`, `Listing`, `InstrumentId`, `PmSeries`, `VenueSymbol`, `TimeUnit`) are re-exported at its root | `serde` and `thiserror` (`serde_json` in its tests) |
| `degenview-market` (`crates/market`) | The venues, their ports (`Http`, `Clock`, `Credentials`, `CacheStore`), paging, catalogs, the descriptions of a venue's sockets and the capabilities the app's feeds run them through | the core, `serde`, `serde_json` and `thiserror` |
| `degenview-chart-core` (`crates/chart-core`) | The chart's axes as pure arithmetic: which times and prices are labelled and which labels are bold (`axis::time`, `axis::price`, TradingView's rules; the crate is for chart logic that draws nothing). Text widths, month names and the time zone come in as arguments, so it builds for any target | the market core, for its calendar |
| `degenview-broker-core` (`crates/broker-core`) | What a broker's statement holds, and the readers that fill it in: `statement` (the positions, the fills, the options an account sold and the rows that could not be charted, each with its reason), `report` (the statement as its delivery wrote it: every section, column and row, including the ones no typed table reads), `option` (an option symbol's parts, and the premium band of one sold short), `csv` (records split and written back) and `ibkr::flex` (IBKR's Flex Web Service CSV, header-driven; `parse_report` keeps the whole delivery, `parse` is the typed projection of it). The names a caller uses most (`ParsedPositions`, `Position`, `Trade`, `SoldOption`, `SkipReason`, `cost_basis_for`, `sold_by_market`, `Report`, `Section`, `Cell`) are re-exported at its root | the market core, for its calendar and session; `serde` (`serde_json` in its tests) |
| `degenview` (the app) | Everything else: search ranking (`service::discovery`), the names directory, the trend loader, FX, `service::wiring` (the real network, clock, Keychain and cache behind the ports), the transport that runs a venue's sockets (`service::net::ws`, through the proxy) and the words (`model::labels`, `service::provider_message`, `model::statement`) | them, by path dependencies |

None of them draws, writes a sentence for a person, opens a socket or reads a file, and the
compiler says so: they depend on no egui, `ureq`, `tungstenite`, `i18n` or async runtime, and name
nothing of the app. `layout_tests.rs` keeps that so: `the_market_crates_depend_on_no_io_crate` lists
what one of their `Cargo.toml`s may name, and `the_market_crates_reach_the_world_only_through_ports`
fails for `std::fs`, `std::net`, `std::process` or `SystemTime` in any of them (they are `std`, which no
dependency list keeps out). The layers below the service (`model`, `pine`, `store`, `graphics`,
`crash_report`) may not name `degenview_market`, as they may not name `service`; the views name of it only
the types it defines for what they show (`views_name_only_the_types_the_market_defines_for_them`).

The app asks the venues through their capabilities (`service::for_source`) and answers them through
their ports; a venue calls nothing above it. Tests follow the code: a venue's test builds it from
`ports::fakes::Rig` and runs in the market crate, and a test that needs the app (its ranking, its
wiring, the live network) is the app's (`service::discovery::tests`, `service::tests`,
`service::wiring::live_tests`). The fakes are behind the market crate's `test-support` feature,
which only the app's `[dev-dependencies]` turn on: a release build has none.

`cargo test` at the root covers all three packages (`default-members`); `-p degenview-market` runs
one on its own, and builds without the app. The crates are `publish = false` path dependencies: nothing is
fetched for them and `Cargo.lock` lists them without a source.

## Topic map

| Work | Read |
| --- | --- |
| Module ownership, placement or directory layout | [Modules](architecture/modules.md) |
| Startup, windows, concurrency, persistence, portfolios, or paper trading | [Runtime and data flow](architecture/runtime.md) |
| Chart canvas, indicators, drawings, undo, or replay | [Charts and replay](architecture/charts.md) |
| Pine compilation/execution or the Pine Studio | [Pine](architecture/pine.md) |
| MCP transport, permissions, tools, or source editing | [MCP server](architecture/mcp.md) |
| Price/Pine alerts and webhook delivery | [Alerts and webhooks](architecture/alerts-webhooks.md) |
| Memory/disk caches and cache clearing | [Cache](architecture/cache.md) |
| Live trading and brokers | [Live trading](broker-trading.md) |
| iCloud Sync | [iCloud Sync](icloud-sync.md), [release checklist](icloud-sync-release-checklist.md) |
| Flatpak and the Linux sandbox | [Flatpak](flatpak.md) |
| Releases, signing, self-update | [Releases and updates](agent-guides/releases-updates.md) |

## Feature references

Behavior, what is verified against TradingView and what is decided here, per feature. The root
`AGENTS.md` says which to read for a task.

- **Charts:** [chart types](chart-types.md), [canvas](chart-canvas.md), [navigation](chart-navigation.md),
  [price scale modes](price-scale.md), [linked charts](chart-sync.md), [overlays](chart-overlays.md),
  [context menus](chart-context-menu.md), [snapshots](snapshots.md), [symbol picker](symbol-picker.md),
  [toolbar](workspace-toolbar.md), [Tab Linking](tab-linking.md).
- **Drawings and analysis:** [drawing tools](drawing-tools.md), [annotations](annotation-tools.md),
  [patterns, Elliott waves and cycles](pattern-tools.md), [forecast, volume and measurement](forecast-tools.md),
  [Fibonacci and Gann](fibonacci-gann-tools.md), [session statistics](session-stats.md).
- **Portfolio:** [portfolio cards](portfolio-cards.md), [Portfolio page](portfolio-page.md).
- **Pine:** [indicator catalog](indicator-picker.md), [user-defined methods](pine-user-methods.md),
  [volume footprints](pine-footprint.md), [Pine Logs](pine-logs.md), [debugger](pine-debugger.md),
  [profiler](pine-profiler.md), [colour picker](pine-color-picker.md), [editor themes](editor-themes.md),
  [AI assistant](ai-assistant.md).
- **MCP:** [implementation](mcp-implementation.md), [remaining work](mcp-remaining-work.md).
- **Reviews and audits:** dated records in [`reviews/`](reviews/), not guidance; the
  [architecture refactor](architecture-refactor/plan.md) tracks the November 2026 layering work, and
  the [decoupling review](architecture-refactor/decoupling-review.md) the cycles, coupling and
  crate-split blockers found after it.

[`context-menu.md`](context-menu.md) and [`profiler.md`](profiler.md) are task briefs written
as "Implement ..." prompts, not documentation of current behavior; use the feature docs above.
