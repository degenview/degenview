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
| `pine_studio/` | Script library, editor, preview, assistant, debugger and profiler panels |
| `mcp/`, `host/mcp/` | Local MCP transport and app-thread bridge |
| `ingest/` | The push API: local programs send their own data series ([push-api.md](push-api.md)) |
| `http_server/` | Connection limits and token buckets the two local servers share |
| `bin/` | The login-item alert agent (`degenview-alert-agent`) |

## The market crates

The market code is two workspace crates under `crates/`, beside the app package (`degenview`); a third holds the chart's axes, one the chart kinds and the bars they construct, one the Pine engine, one the assistant Doji, one the economic calendar, and two a user's own data series:

| Crate | Is | Depends on |
| --- | --- | --- |
| `degenview-market-core` (`crates/market-core`) | The pure types of a market: `market` (sources, timeframes, candles and their buckets, symbols, quotes), `exchange`, `depth` (the order book), `liquidation`, `taker_flow`, and the leaves `calendar` (the calendar and ISO-8601 arithmetic) and `lock` (locks that survive a poisoning panic). The names a caller uses most (`DataSource`, `Timeframe`, `Kline`, `Listing`, `InstrumentId`, `PmSeries`, `VenueSymbol`, `TimeUnit`) are re-exported at its root | `serde` and `thiserror` (`serde_json` in its tests) |
| `degenview-market` (`crates/market`) | The venues, their ports (`Http`, `Socket`, `Clock`, `Credentials`, `CacheStore`), paging, catalogs, the descriptions of a venue's sockets and the capabilities the app's feeds run them through | the core, data-core, `serde`, `serde_json` and `thiserror` |
| `degenview-chart-core` (`crates/chart-core`) | Chart logic that draws nothing: which times and prices an axis labels and which labels are bold (`axis::time`, `axis::price`, TradingView's rules), and the chart grid (`grid`: columns, their saved form, sizes, resizing and drop positions). Text widths, month names and the time zone come in as arguments, so it builds for any target | the market core, for its calendar; serde |
| `degenview-bars` (`crates/bars`) | What a chart is drawn from, under both `model` and `pine`: `kind` (`ChartKind`, `ChartType` and its settings), `synthetic` (Heikin Ashi, Renko, Kagi, Line Break, Point & Figure, Range and the ticker modifiers), `volume_profile`, `session_choice` and the `{{placeholder}}` alert text (`alert_message`). No words for a person: their names are `model::labels` | the market core, `serde` (`serde_json` in its tests) |
| `degenview-pine` (`crates/pine`) | The Pine engine: lexer, parser, compiler and type checker, the interpreter and its runtime, builtins, the strategy broker, the debugger and profiler, and the outputs a chart draws. Pure: no drawing, network or words for a person. Features: `corpus` (the slow script corpus), `alloc-count` (the benchmarks' allocation counts) and `test-support` (the fixtures and accessors the app's own tests build on) | the market core, `degenview-bars`, `degenview-alert-core`; serde, thiserror, jiff (`serde_json` in its tests) |
| `degenview-calendar` (`crates/calendar`) | The economic calendar without its screens: releases, which markets they concern, biquote's answers over a `get` the app implements, when to ask again, which bar a release sits on and the calendar panel's week and filters (`docs/economic-events.md`). Portable: no I/O, threads or clock | the market core; serde, serde_json, thiserror |
| `degenview-doji` (`crates/doji`) | The assistant's parts that no model or process changes: `chat` (conversation, history trimming and repair, `Mode`), `agent` (the tool loop over the `Model` and `ToolHost` ports, with its step and repeat limits), `claude` (the arguments for the user's own `claude` and the parser of its `stream-json` output), `history` (the saved chats) and `prompt`. No I/O: the app implements the ports | `serde`, `serde_json`, `thiserror` |
| `degenview-data-core` (`crates/data-core`) | A user's own data series: names and definitions, observations, what was known when, candles from observations, the storage trait (`docs/custom-data.md`). Portable: no I/O, threads or clock | the market core; serde, jiff |
| `degenview-data` (`crates/data`) | A user's data on its way into a series: file formats, column mapping, timestamps, format detection, source definitions. Portable like data-core: bytes in, observations out | data-core, the market core; serde, serde_json, jiff; `parquet` behind a feature |
| `degenview-data-sqlite` (`crates/data-sqlite`) | The data series' storage trait in a SQLite file of its own, and read-only queries of a user's. The one crate under `crates/` that may touch files | data-core, `rusqlite`, `serde_json` |
| `degenview` (the app) | Everything else: search ranking (`service::discovery`), the names directory, the trend loader, FX, `service::wiring` (the real network, clock, Keychain and cache behind the ports), the transport that runs a venue's sockets (`service::net::ws`, through the proxy) and the words (`model::labels`, `service::provider_message`) | both, by path dependencies |

Neither crate draws, writes a sentence for a person, opens a socket or reads a file, and the
compiler says so: they depend on no egui, `ureq`, `tungstenite`, `i18n` or async runtime, and name
nothing of the app. `layout_tests.rs` keeps that so: `the_market_crates_depend_on_no_io_crate` lists
what a market crate's `Cargo.toml` may name, and `the_market_crates_reach_the_world_only_through_ports`
fails for `std::fs`, `std::net`, `std::process` or `SystemTime` in either (the Pine engine's tests read the corpus files and `time::now_ms` reads the wall clock for `timenow`, both named in `layout_tests.rs`; they are `std`, which no
dependency list keeps out). The layers below the service (`model`, `store`, `graphics`,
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
