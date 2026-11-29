# Core Agent Guidance

Read for every task, plus the matching topic guides from the root `AGENTS.md` (UI work: [UI style](ui-style.md); persisted data: [Storage and sync](storage.md)).

## Project

DegenView is a GPL-3.0-only Rust market dashboard on `eframe`/`egui`. A small `objc2` AppKit bridge handles native macOS windows, menus, Keychain and accessibility. Keep the coordinator/workspace architecture on other platforms; gate AppKit code with `#[cfg(target_os = "macos")]`.

Store secrets only through `service::keychain::webhook_secrets::platform` (macOS Keychain, Linux Secret Service, Windows Credential Manager). Never in SQLite, files or logs.

Read [Architecture](../architecture.md) before changing module boundaries or data flow.

## Quality bar

- **Ship finished work.** Code and design are polished and production-ready when you hand them over: no stubs, TODOs, debug output, dead code or placeholder UI, and every state of a screen (empty, loading, error, long text) looks intended. "Works for now" is not done.
- **Decouple, even when it costs a bigger change.** Keep modules independent behind narrow interfaces: pure logic in `model/`, side effects behind hosts and services, no reaching across layers. If the clean design needs a larger change or a refactor of existing code, make it instead of a shortcut that couples more; when it is large, say so first.
- **Clean code is a priority.** Clear names, one concern per file and function, no copy-pasted logic (extract and reuse), comments only for the why, unused code deleted. Match the surrounding style.

## Architecture

- **Modules, not MVVM.** `model/` pure domain logic; `service/` providers/networking; `ui/` egui rendering; `store/` SQLite; `host/` (one directory per domain) bridges stateful components; `workspace/mod.rs` chart workspaces; `app/` coordinates.
- **Immediate-mode UI.** Pass state into views; never add observed view models. Render charts with `egui::Painter`, not a chart library.
- **Background work.** Outside `src/mcp/`, threads and `std::sync::mpsc`, no async runtimes. Shared state `Arc<Mutex<...>>`; keep locks short.
  Work a frame starts and waits on for one answer (a search, a test connection, a file dialog, an
  upload) runs through `service::work_queue::Pending`: `start`, `start_for(source, …)` (a provider's
  rate-limit lane), `start_search(source, …)` (a picker's search, off the candle workers) or `SNAPSHOTS.start` (anything that waits on the user: panels, Keychain prompts),
  polled each frame; the job calls the `service::notify::Notify` it was given when it ends (`Some(ctx.into())` from a view or host: `Notify::from(&egui::Context)` asks for a frame), and a panicked job ends without an answer
  (`poll_or`). Views hold the `Pending` a host or service returned; they never spawn threads or build
  channels (`layout_tests.rs` checks `ui/` and `pine_studio/`).
- **Errors.** Each layer has its own error enums, and code decides on the variant (the kind), never
  on the text: no `message.contains("429")`. Most are `thiserror` enums whose `#[error(...)]` is the
  message a user sees (the sync engine's `sync::engine::SyncError`, the updater's `DownloadError`).
  Market providers are the exception: `degenview_market::error::ProviderError` is `{ venue, via, kind }`, a venue
  (and the service that answered for it, when it is not the venue's own API) and an `ErrorKind`
  (`RateLimited`, `Blocked`, `Unauthorized`, `NotInPlan`, `MissingKey`, `UnknownSymbol`, …) with
  `is_rate_limited()`, `is_transient()` and `ErrorKind::scope()` (what a quote round does about it).
  `degenview-market` has no `i18n` and its errors have no `Display`: every place that shows one to
  a person (chart, symbol picker, watchlist, Settings, MCP) calls
  `service::provider_message::message` (`quote_message` for a watchlist row), which writes the kind
  in the language in use. A venue classifies its own answers once, where it reads them, into a
  kind; never as free text and never as another status (no 429 for a rate-limit code). What an
  HTTP status means depends on the request (one that names a market, a list, an account), so the
  tables are per kind of request, not per venue ([Market data](market-data.md#adding-a-provider)). A `String` error is for text only shown, at the
  edge where it is shown.
- **Ports.** A market venue (`degenview_market`) is a value built with the ports it uses
  (`degenview_market::ports`: `Http`, `Clock`, `Credentials`, `CacheStore`) and calls no global: not
  `service::net::http`, `ureq`, `crate::clock`, `SystemTime::now`, `service::keychain`,
  `cache::lookup`, nor `service::for_source` / `service::fetch_*`, which answer from the app's
  wiring. The ports speak in their own types (`http::Error`, `http::Retry`, `cache::Cached`), so a
  venue does not depend on `service::net` or `service::cache`. The app's implementations are in
  `service::wiring` (private to `service`: the layers above go through `service::for_source`,
  `service::cmc_test_connection` and the like), which builds the one set of venues
  (`wiring::venues()`, what `service::for_source` answers from) and converts between the two sets
  of types; a test builds a venue from `ports::fakes::Rig` and checks the requests it makes and the
  errors it maps without a network. The market crate depends on none of that infrastructure, so it
  cannot name it; `layout_tests.rs` fails for `std::fs`, `std::net`, `std::process` or `SystemTime` in it.
  Secrets in a type that holds them are kept out of its `Debug`.
- **The service layer draws nothing.** `service/` names no `egui` or `eframe`: a job, a socket or a
  feed that wants a frame calls a `Notify` (`service::notify`), which `host` builds from the
  `Context` (`ctx.into()`). The modules that hand egui its pictures (decoded images, textures,
  loaders, the snapshot rasteriser) are listed as debt in `layout_tests.rs` and are to move into
  `ui/`. `ui/` and `pine_studio/` name of `degenview_market` only the types it defines for what a view
  shows (`SearchResult`, `EventInfo`, `ProviderError`, `ErrorKind`, `CandleRequest`: a list in
  `layout_tests.rs`), and `model/`, `pine/` and `store/` name none of it: a view asks `service::` (`search`, `fetch_*`, `cmc_latest_reading`),
  `service::discovery` (ranking, asset names, trends) or a host, and the data a view draws is in
  `model/`.
- **The market code is two crates.** `degenview-market-core` holds the pure market types (`market`,
  `exchange`, `depth`, `liquidation`, `taker_flow` and the leaves `calendar` and `lock`) and
  `degenview-market` the venues, on top of it; the app depends on both. Neither names the app, and
  the core has no dependency but `serde` and `thiserror` (and `serde_json` for its tests). The words for the types are in
  `model::labels`; `ProviderError`, `SearchResult` and the other types a venue produces are defined
  in `degenview_market`, not `service`. A type of a market goes into the crate it is built from; the app
  never re-exports one under its old path, callers import from the crates.
  [Architecture](../architecture.md#the-market-crates).
- **Locks.** Take a `Mutex`/`RwLock` through `degenview_market_core::lock::{lock, read, write}`, which recover from a
  poisoning panic; no `.expect("… poisoned")` and no hand-rolled `unwrap_or_else(PoisonError::into_inner)`.
  Code that treats a poisoned store as unavailable (`if let Ok(store) = store.lock()`) does so on
  purpose and says so in its tests.
- **Layering is tested.** `layout_tests.rs` fails when a module imports a layer above it (`model/` and
  `pine/` import no I/O, coordinator or view; `service/`, `store/`, `sync/` no `host/`, `ui/`, `app/` or
  `workspace/`) or when anything outside the view layers draws (`egui::Ui`, a window or a panel). Its
  debt lists only shrink: fix the import instead of adding to them.
- **Frame performance.** Code reached from `update`/`ui` must never parse JSON, make blocking system calls (XPC, `SMAppService`), or query SQLite beyond cheap change checks. Whether an API key is saved is read on a frame only through `api_keys::key_stamp` (atomics, no lock, no Keychain); a store's `is_configured` can block on the Keychain and belongs on a worker (`api_keys::sample_key`). Cache by change signal (e.g. `Store::layout_index` and the other `store::frame_cache` reads, see [Storage](storage.md)) or run it on a worker and poll (`work_queue::Pending`, see Background work).

## Build and Test

**Review before you push.** Read your own full diff once more as a reviewer would (naming, leftovers, edge cases, tests, docs), run the commands below, and fix what you find. Then push.

```bash
cargo test
cargo run
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
```

Finder-launchable app: `./tools/bundle.sh`, then open `target/DegenView.app`. Binary: `degenview`.

- CI runs `cargo test --locked`, `cargo fmt --check` and Clippy with `-D warnings` on macOS and Linux
  for every PR. Code used on one platform only is `cfg`-gated, not `allow(dead_code)`.
- Unit tests cover engines, parsing, layout, storage and policy. Manually verify affected UI; outside Pine Studio no complete GUI pass has been done.
- Tests disable Keychain. Launch dev builds with `DEGENVIEW_NO_KEYCHAIN=1` to avoid signing prompts. The MCP credential seal is always off in debug and ignores this variable in release.
- Optional cache override: `DEGENVIEW_CACHE_DIR=<scratch-dir>`.
- `DEGENVIEW_LOCALE=<tag>` names the interface language for one run (`en-XA` is the pseudo-locale that shows clipped and untranslated text); see [Localization](../localization.md).
- Live provider tests need `DEGENVIEW_ALPACA_KEY_ID`, `DEGENVIEW_ALPACA_SECRET_KEY`, or `DEGENVIEW_CMC_API_KEY`.

## Naming

- Snake-case modules; one concern per file.
- **Group modules in directories, never in prefixes.** `model/`, `pine/`, `pine_studio/`, `ui/`,
  `host/`, `service/`, `mcp/`, `sync/`, `workspace/` and `trading/` hold one directory per domain and
  few files at the root (`mod.rs`, plus single-purpose files such as `service/work_queue.rs`,
  `ui/icons`, `workspace/grid`, `pine_studio/workspace.rs`; `store/` keeps one file per single-table store). Use the domain names
  `model/` and `ui/` already use (`alert`, `chart`, `paper`, `portfolio`, `mcp`, ...). A new module goes
  in its domain's directory; a new domain gets a directory. Name the child without the directory's
  name: `model/paper/engine.rs` (`model::paper::engine`), not `model/paper_engine.rs`; `host::paper`,
  not `host::paper_host`. Three or more files sharing a prefix (`alert_*`, `ai_*`, `ta_*`,
  `settings_*`) belong in a directory. `layout_tests.rs` enforces this and the next rule.
- **`mod.rs`, not `foo.rs` + `foo/`.** A module with children or tests is `foo/mod.rs`, tests in
  `foo/tests.rs`. If the parent already has an inline `mod tests`, name end-to-end tests `studio_tests` or
  `integration_tests`. Never leave a `foo.rs` beside a `foo/`.
- **Moving a module.** Rewrite every call site to the new path; no `pub use ... as old_name` alias. A
  moved file's `super::` now points one level lower: use `crate::...` for items in the old parent and
  `pub(in crate::<parent>)` where it was `pub(super)`. Update `include_str!` paths, doc references
  (`docs/`, `AGENTS.md`, `tools/`) and the layout tables in [Modules](../architecture/modules.md).
- Services: grouped by domain under `service/` (`market/`, `keychain/`, `update/`, ...); a provider's module is named after the provider.
- UI: `*_view.rs` or role suffixes such as `*_sheet.rs`, `*_editor.rs`.
- Stores: one file per store in `store/` (a directory once a store has a second file); the `Store` implementation is in `store/mod.rs`.
