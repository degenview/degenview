# Core Agent Guidance

Read this and every matching topic guide in [AGENTS.md](../../AGENTS.md).

## Project

DegenView is a GPL-3.0-only Rust market dashboard on `eframe`/`egui`. A small `objc2` AppKit bridge handles native macOS windows, menus, Keychain and accessibility. Keep the coordinator/workspace architecture on other platforms; gate AppKit code with `#[cfg(target_os = "macos")]`.

Store secrets only through `service::keychain::webhook_secrets::platform` (macOS Keychain, Linux Secret Service, Windows Credential Manager). Never in SQLite, files or logs.

Read [Architecture](../architecture.md) before changing module boundaries or data flow.

## Quality bar

- Ship complete code and UI, including empty, loading, error and long-text states. Remove stubs,
  TODOs, debug output and dead code.
- Keep interfaces narrow, domain logic pure and side effects behind hosts and services. Refactor
  when decoupling requires it and flag large changes before starting.
- Use clear names, one concern per file and function, shared logic and comments that explain why.
  Match surrounding style.

## Architecture

- **Modules, not MVVM.** `model/` pure domain logic; `service/` providers/networking; `ui/` egui rendering; `store/` SQLite; `host/` (one directory per domain) bridges stateful components; `workspace/mod.rs` chart workspaces; `app/` coordinates.
- **Immediate-mode UI.** Pass state into views; never add observed view models. Render charts with `egui::Painter`, not a chart library.
- **Background work.** Use threads and `std::sync::mpsc` outside `src/mcp/`. Share state with
  `Arc<Mutex<...>>` and keep locks short. Views poll a host or service's `service::work_queue::Pending`
  each frame and leave thread and channel creation to those layers. Use `start`, `start_for(source, …)`
  for a rate-limit lane, `start_search(source, …)` for picker searches, and `SNAPSHOTS.start` for
  user-blocking jobs (dialogs and Keychain prompts). On completion the job calls its
  `service::notify::Notify` (`Some(ctx.into())` from a view or host). `poll_or` handles a panic
  without an answer. A thread never calls `request_repaint` on a `Context` itself: that names no
  window, so Settings, Alerts or a second chart window shows the answer only at its next input. It
  calls a `Notify`, which wakes the window it was made in and the main one. A feed or a worker that
  lives as long as what it feeds takes `host::main_window_notify(ctx)`, since its tab can move to
  another window. A service set up with the app, whose answers a Settings page shows, takes
  `host::settings::notify(ctx)`. A test waits for a job with
  `work_queue::wait_until` (or `recv_timeout(JOB_DEADLINE)`), never a fixed number of tries: every
  test shares these queues, so a job that takes no time can still wait its turn for seconds.
  In tests the requests a workspace makes for candles stay unanswered and open no socket
  (`workspace/chart/requests.rs`): a provider's answer would replace the test's own candles. Ask
  for candles in a workspace through that module only, and hand the chart an answer when a test
  needs one. `WatchlistQuoteCoordinator::new` asks for no quotes in tests either; a test about
  quotes uses `with_provider`.
- **Errors.** Each layer owns typed errors. Branch on variants and reserve string errors for
  display at the edge. Most `thiserror` messages are display text. Market venues classify HTTP
  statuses and response envelopes once, at the endpoint, as `ProviderError { venue, via, kind }`.
  Market errors have no `Display` or i18n dependency. Use `is_rate_limited()`, `is_transient()`
  and `ErrorKind::scope()` for decisions, and `service::provider_message::{message, quote_message}`
  for localized text in the UI and MCP. See [Market data](market-data.md#adding-a-provider).
- **Market boundaries.** `degenview-market-core` holds pure market types (`market`, `exchange`,
  `depth`, `liquidation`, `taker_flow`, `calendar`, `lock`). It depends on serde and thiserror,
  plus serde_json for tests. `degenview-market` adds venues and injected ports. The app depends
  on both and provides the ports and venue instances privately through `service::wiring`.
  Import types from their defining crate and keep localized labels in `model::labels`. Omit
  secrets from `Debug`. See [Architecture](../architecture.md#the-market-crates).
- **Views and services.** Services use `Notify` for repaint requests and stay free of egui/eframe.
  Move the image, texture, loader and snapshot-rasterizer exceptions tracked in `layout_tests.rs`
  toward `ui/`. Views in `ui/` and `pine_studio/` use hosts, public `service::` and
  `service::discovery` APIs, `model/` data and the market types allowed by `layout_tests.rs`.
  Of the two market crates, `model/` and `store/` use only `degenview-market-core`; the Pine engine (`crates/pine`) is a crate of its own that imports no app module.
- **Locks.** Take a `Mutex`/`RwLock` through `degenview_market_core::lock::{lock, read, write}`, which recover from a
  poisoning panic; no `.expect("… poisoned")` and no hand-rolled `unwrap_or_else(PoisonError::into_inner)`.
  Code that treats a poisoned store as unavailable (`if let Ok(store) = store.lock()`) does so on
  purpose and says so in its tests.
- **Layering is tested.** `layout_tests.rs` fails when a module imports a layer above it (`model/` imports no
  I/O, coordinator or view, and the crates under `crates/` name only the crates listed for them, `degenview-pine` among them; `service/`, `store/`, `sync/` no `host/`, `ui/`, `app/` or
  `workspace/`) or when anything outside the view layers draws (`egui::Ui`, a window or a panel). Its
  debt lists only shrink: fix the import instead of adding to them.
- **Frame performance.** Frame code skips JSON parsing, blocking system calls and SQLite beyond
  cheap change checks. Use a [change-cached read](storage.md) or poll a worker. For API keys use
  `api_keys::key_stamp` (atomic) on a frame and `api_keys::sample_key` (potentially blocking
  `is_configured`) on a worker.

## Build and Test

Review the full diff before pushing and fix what you find. Run the
[contributor checks](../../CONTRIBUTING.md#build-and-check) and manually verify affected UI.

Finder-launchable app: `./tools/bundle.sh`, then open `target/DegenView.app`. Binary: `degenview`.

- Gate platform-only code with `cfg`. Unit tests cover engines, parsing, layout, storage and
  policy. Outside Pine Studio there has been no complete GUI pass.
- Tests disable Keychain. Launch dev builds with `DEGENVIEW_NO_KEYCHAIN=1` to avoid signing
  prompts. See [MCP sealing](mcp.md#sealed-trust-state) for debug and release behavior.
- Optional cache override: `DEGENVIEW_CACHE_DIR=<scratch-dir>`.
- `DEGENVIEW_LOCALE=<tag>` names the interface language for one run (`en-XA` is the pseudo-locale that shows clipped and untranslated text); see [Localization](../localization.md).
- Live provider tests need `DEGENVIEW_ALPACA_KEY_ID`, `DEGENVIEW_ALPACA_SECRET_KEY`, or `DEGENVIEW_CMC_API_KEY`.

## Naming

- Snake-case modules; one concern per file.
- Group domains in directories, with few files at each layer's root. Use existing domain names
  and omit them from children (`model/paper/engine.rs`, `host::paper`). Three or more files with
  a shared prefix belong in a directory. Name provider modules after the provider and UI files
  by role (`*_view.rs`, `*_sheet.rs`, `*_editor.rs`).
- A module with children or tests uses `foo/mod.rs` and `foo/tests.rs`. If inline tests already
  exist, use `studio_tests` or `integration_tests` for end-to-end tests. `layout_tests.rs`
  enforces directory and module layout.
- When moving a module, update every caller without compatibility re-exports. Check `super::`,
  scoped visibility (use `pub(in crate::<parent>)` for the old parent), `include_str!`, docs and
  the [module tables](../architecture/modules.md).
- Keep one file per store under `store/` and make a directory on the second file. The `Store`
  implementation lives in `store/mod.rs`.
