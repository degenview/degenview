# MCP guidance

## Threads and authorization

- Only the two local servers may use async: `src/mcp/` (one current-thread Tokio runtime on the
  `mcp-server` thread, for rmcp/axum; one more per open session of the built-in assistant, thread
  `doji-tools`, see [the assistant](#the-assistant-built-into-the-app)) and the
  [push API](../push-api.md) in `src/ingest/`. Keep MCP egui-free; `host/mcp/mod.rs` bridges stateful
  workspace access.
- Tools validate and enqueue `mcp::bridge::Request`; `DegenViewApp::tick_mcp` hands it to its
  domain's `host::mcp::<domain>::run` on the app thread. Tool/HTTP threads never lock
  `TabSlot`/`ChartWorkspace` or write SQLite. A domain gets the parts of the app it reaches (an
  `McpTabs` view of the tabs, a store, a host), never `DegenViewApp`.
- Authorize each call from fresh `McpShared` state. Map every tool in `tools::required_permission`
  and test direct-call denial. Unmapped routed tools never run (`call_tool` fails closed;
  `every_routed_tool_has_a_permission_and_an_unmapped_name_is_not_run` fails the build), and
  `the_tool_list_and_its_permissions_are_pinned` holds the whole list.

- `tools/list` returns every tool with a permission mapping, whatever the credential holds: a stateless
  server cannot tell a client that kept the list that a grant changed it. Never filter it by
  permission again. The call is what is authorized (`run_tool`), and `with_permission` marks each
  tool with the permission it needs (description, `_meta.degenview`). A new tool needs no extra step.
  See [implementation](../mcp-implementation.md#as-built-every-tool-is-listed).
- Parse tool timeframes through `chart::control::parse_timeframe` / `Timeframe::parse`.
  Keep the legacy `1H` spelling readable. Return `INVALID_ARGUMENT` with the parse message
  and `TIMEFRAME_GRAMMAR` (also in descriptions), and write result labels with
  `Timeframe::label`. See [Market data](market-data.md#timeframes).

## Adding a tool

In its domain (`chart`, `alert`, `pine`, `paper`, `portfolio`, `market` for watchlists, `replay`,
`snapshot`, `data`):

1. Name and permission: a `const` with the domain's other names (`mcp/tools.rs` or
   `mcp/<domain>/tools.rs`), its arm in `tools::required_permission` (a new `Permission` if no
   grant fits) and its row in `the_tool_list_and_its_permissions_are_pinned`.
2. The handler in the domain's `#[tool_router]`: it takes `Caller(client): Caller` beside its
   `Parameters`, checks every argument, then `self.bridge.call(&client, permission,
   <Domain>Command::…, REQUEST_TIMEOUT)`. A tool that needs no app thread (search, quotes) skips the
   bridge.
3. The command: a variant of the domain's command enum (`mcp::<domain>`) and its arm in that
   enum's `Confirm::gate` (see Confirmation).
4. The app-thread work: its arm in `host::mcp::<domain>::run`; reuse an `McpReply` variant or add one.
5. Results: a field that takes a closed set of words (a status, a kind) is an enum
   (`wire_words!` in `mcp::types`, snake_case), never a `String` set from a literal.
   `call_tool` takes the sign off every minus zero (`mcp::zero`; the sum of no numbers is one):
   some clients refuse an answer that has one.

Both matches are exhaustive, so a missing step does not compile. So is `McpCommand::shown_chart`:
say whether the answer can carry a chart's values (see below). `app/mcp.rs` and
`mcp/bridge.rs` change only for a new domain: an `McpCommand` variant (and its `from_domain!`
entry and `McpCommand::domain` arm), its arms in the app's `run_mcp_command` and
`confirmation_summary`, and its router in `DegenViewMcp::new`.
- Persist before publishing shared state. Store/log only SHA-256 token verifiers, never tokens.
  `McpShared::authenticate` carries a match across its lock gap as the client id, re-checking the
  verifier; never a list index.
- Settings holds the store lock: its MCP UI returns `McpAction`s for `McpHost::queue`; never call
  `McpHost::apply` inside the Settings closure.

## The assistant built into the app

The app's own assistant calls the same tools through `mcp::inapp`, with no socket and no token:
`Session::open` makes an identity (`in-app:doji:<n>`, `McpShared::open_in_app_session`), serves
`InAppServer` (a `DegenViewMcp` that puts that identity on each request as `InAppCaller`) over an
in-memory pipe, and gives the assistant's thread blocking `tools()` and `call()`. Every check a
client goes through still runs: `required_permission`, `run_tool`, the activity log, the gate, the
bridge round trip.

- **Identity is never read from a request.** `identity()` takes `InAppCaller` only from the pipe's own
  server end; over HTTP it takes the connection's `ClientIdentity`. A credential whose id merely starts
  with `in-app:doji:` is not a session: `McpShared::effective` finds no open session and grants nothing.
- **Permissions are `McpSettings::in_app`**, sealed with the rest (`Sealed::in_app`, absent while the
  default so older seals verify) and changed only with `McpAction::SetInAppPermissions`. They are not
  capped by "Maximum permissions" (that cap is for credentials handed to other programs; its default has
  no write permission, so it would stop the assistant drawing), nor by the remote ceiling. A failed seal
  check sets them to nothing (`fail_closed`). Defaults (`default_in_app_permissions`): look at
  everything; change charts, drawings, indicators, scripts, alerts and watchlists; off: portfolio, paper
  trading, replay and the user's own data.
- **Ask is enforced here**: `Config::in_app_effective` intersects the list with `PermissionSet::read_only()`
  for an `Ask` session, so a model that calls a changing tool is refused whatever it was told.
  `Session::set_mode` applies from the next call.
- **Questions**: `confirm::needs_approval` asks about every `Gate::Ask` command for the assistant, whatever
  "Ask before high-impact requests" says (that switch is for other programs), and never about `AskRemote`
  ones. The one way to stop them is **Settings ▸ AI Assistant ▸ Permissions ▸ "Ask before changing
  things"**, `McpSettings::in_app_always_allow` (sealed like `in_app`, skipped while false so older seals
  verify, changed only with `McpAction::SetInAppAlwaysAllow`, mirrored to `McpShared::in_app_always_allow`,
  and false again after a failed seal check). It lifts only the questions; the permissions still hold,
  and nothing it allows reaches live trading. A watchlist question counts both the markets and the
  section headers it takes out, and its `Summary::scope` holds the approval to those very ones.
  Outside clients' questions are a dialog in the window in front, Doji's own window included. `Session::call` waits for the answer (through `Approvals`; the app implements it over
  `ConfirmationHost` as `HostApprovals`) and repeats the identical call, at most three questions per call.
  Cancel ends the wait at once; the question is left to expire.
- **Generation**: its requests are held to a generation that never moves (`McpShared::generation_of`), so
  turning the user's MCP server off or changing its port neither refuses them nor clears their
  questions (`ConfirmationHost::tick`).
- A session lasts as long as its `Session` value: drop removes its permissions first, then stops the thread.

## Sealed trust state

- `mcp.settings`, `mcp.permissions` and every `mcp_client` row are HMAC-sealed under a Keychain key
  (`mcp::transport::seal`, `keychain::mcp_seal`); a bare verifier would let anyone who can write the SQLite file
  add a credential.
- Write them only via `McpHost::persist` (`Store::save_mcp_state`: all three plus `mcp.seal` in one
  savepoint, rewritten from memory, never patched). Never `set_mcp_settings`,
  `set_mcp_global_permissions` or `replace_mcp_clients` for a trust change. `last_used_ms` is
  unsealed on purpose, so the usage save may use `replace_mcp_clients`.
- New access-deciding field: add to `mcp::transport::seal::Sealed` plus a case in `every_trust_field_is_covered`.
- Sealing is off in tests, every debug build (new code identity per rebuild = Keychain prompt every
  launch), and `--release --features dev-unsealed-mcp` builds started with `DEGENVIEW_NO_KEYCHAIN`;
  other release builds ignore that variable, never rely on it there. Test with
  `McpHost::load_with_keys` and a shared `MemoryBackend`. See
  [Sealed credentials](../mcp-implementation.md#sealed-credentials).

## Cancellation, audit, limits

- A dropped bridge call cancels its queued `Request` (`CancelOnDrop`); keep it in
  `BridgeClient::call`. rmcp keeps a handler alive after the client leaves, so keep `call_tool`'s
  race against `context.ct`; never spawn work outliving the tool's future without a drop guard.
  Stateless `notifications/cancelled` arrives as a separate POST: `call_tool` registers calls in
  `McpShared::calls()`, `cancel::honour_cancellations` cancels them. That layer sits outside the
  concurrency cap, inside the bearer check.
- `AuditGuard` in `call_tool` (`mcp/audit.rs`) records every `tools/call`; any new way to end a call
  goes through it. Rows hold only what `audit.rs` allows (id-shaped ids, a code), never an argument
  value or `McpError::message()`. `McpHost::tick` writes the log, not request threads; Settings and
  the activity sheet read `McpHost::activity()`, never SQLite. Filtering/paging: `model::mcp::activity`
  (pure, tested); a new outcome or row kind needs a `McpActivityStatus` there. `mcp_audit` is
  local-only in `sync::record::policy`.
- Rate limits: `mcp/transport/limits.rs`, applied in `require_bearer`. Bad tokens may get 429; a valid token
  is never refused for others' failures. `transport::serve` (not `axum::serve`) accepts connections
  so header, time and connection limits hold; add limits there.

## Confirmation

- Classify each new command in its domain's `Confirm::gate` (`mcp::<domain>`, an exhaustive match;
  `Gate::Ask` and `Gate::AskRemote` carry the tool's name for the log). If it asks: describe it in
  `host::mcp::<domain>::describe` with a summary from `host::mcp::confirmation`, from what the app
  knows of the target, never agent text (missing target: own error, unasked); add its tool to
  `confirm::GATED_TOOLS`; say so in the tool description.
- A summary names its action with a `model::mcp::operation::Operation`, never a string:
  `Operation::wire` is the English line a client is told and the log keeps, `label` and `question`
  are the user's words in the language in use. The target and note are written with `tr!` by whoever
  builds the summary; a new command adds a variant with all three.
- The gate runs on the app thread before dispatch, never waits: it answers `CONFIRMATION_REQUIRED`
  and the agent repeats the call. An approval is consumed by its call; never widen it beyond the
  exact command and client. An "all" command records what it resolved to in `Summary::with_scope`,
  so approval never covers later additions. Only `Summary::client_line` (the action) may reach a
  client's response; target text can name things the credential may not read.
- Approval is decided by `confirm::needs_approval(shared, client_id, command)`, never `gate` alone.
  `remote_allowed` credential: asked about every change (`Gate::Ask`, `Gate::AskRemote`), "ask before
  high-impact requests" setting ignored. Local: `Gate::Ask` only, never with the setting off. An
  `AskRemote` command also needs a `Confirm::plain_summary` (read through `confirm::remote_summary`),
  else it is refused, not run unasked. Turning the setting off drains only local questions
  (`ConfirmationBook::drain_where`).

## Tools

- Price alerts: plan against `AlertHost` in `host/mcp/alert.rs`, enqueue `AlertRuntimeCommand`; never
  write alert tables or reimplement the sheet's rules (build a `model::alert::draft::PriceAlertDraft`,
  as the sheet does). The snapshot is up to 1 s old and shared per frame, so commands carry an
  `AlertPrecondition` (`Create`: id free, below the cap, no identical alert; `Unchanged`: alert still
  matches the planned base) checked by `AlertEngine::apply`. Refusals land in `rejected_commands`
  and surface as `CONFLICT` via `AlertCommand::CommandOutcome`. Never use snapshot `revision` as
  a precondition (moves on every quote and delivery). An unqueueable save is an error, never "queued".
- Read saved scripts through `mcp::pine` with `ScriptStore` and compiler on a worker. Read
  chart-private state via `ChartWorkspace::pine_instance_views` on the app thread.
  `degenview_list_pine_alerts` shows stored `state` (`active`, `paused`, `triggered`, `expired`,
  `needs_review`) and runtime `cannot_run` when an active script failed. It also lists the 50
  newest trigger events as `recent_events` (one line each: time, alert id, market, interval; never
  the message) when the history table can be read. Absence can mean it hasn't run. Reports and
  alert history require real results.
- Apply validated saved scripts and inputs via `ChartWorkspace::{insert_script,
  edit_script}` for undo, never `add_script` (it asks a person for `confirm` inputs). Drafts stay in the editor.
- `degenview_create_pine_script` (`mcp::pine::create_script`, app thread) adds a new file: a taken name
  is a `CONFLICT`, never an overwrite, so it needs no revision and is asked about only of a remote
  credential (`Gate::AskRemote`). It has a permission of its own (`pine.scripts.create`): a grant made
  to edit drafts does not write new files. A script's type is what its own declaration says; `kind` only picks
  the template when there is no source.
- Run revision-checked `mcp::pine::{update_draft, save_script}` on the app thread via
  `McpTabs::find_in_pine_studios`, then `PineStudio::adopt_external_text`. Saves compare
  `open_disk_state` with disk via `ScriptStore::save_if_unchanged` and refuse unresolved
  external conflicts. Keep live revision checks and script file writes on the app thread.

- Drawings: a chart's drawings are the set of the market it shows (each market has its own, see
  `docs/drawing-tools.md`), so the tools list, add, edit and remove on that market. Plan from `ChartWorkspace::chart_data` with `mcp::chart::data`, commit via
  `apply_planned_drawings` (pointer's path, one undo step); tool threads never read `Chart.drawings`
  or `Chart.candles`. Validate in `mcp::chart::drawings` before queueing; never edit a locked drawing.
  Some of that list is shared with other charts: each drawing function calls
  `follow_shared_drawings` first (the app refreshes tabs after the MCP tick), `DrawingInfo::sync`
  reports the mode, new drawings take the user's setting, and removal questions say what other
  charts lose. See [Shared drawings](../drawing-tools.md#shared-drawings).
- `degenview_get_candles` returns the market's own candles, not constructed bars. Indicator readings
  use the drawn bars (`ChartWorkspace::constructed_bars` for Heikin Ashi, Renko etc.), never raw
  candles.
- Search/quotes (`mcp/market/tools.rs`) run on tool threads, no bridge: `McpShared::market_search`;
  a `QuoteLease` on the app's quote feed (`attach_quotes`), released on drop. Watchlist tools use the
  bridge and `WatchlistStore::edit_list`; never write watchlist rows from a tool thread. Second
  permissions (`get_watchlist` with `include_quotes`): `McpShared::allows`.
- Company data (`mcp/fundamentals`): the tool thread asks `FundamentalsHost::ask` and polls `peek`;
  never `view`/`known`, which register an egui window for repaints. Wait with a deadline, ask once
  (the service re-asks on its own schedule; asking again after an error repeats it), and re-check the
  grant afterwards. Advice for a missing key or SEC contact is written in `build`, not taken from
  `degenview_fundamentals::Error`. A figure not reported is `null`, never zero.
- `degenview_get_fear_greed` (CoinMarketCap's index) is no market: no `McpSource`, no bridge. It reads
  through `McpShared::fear_greed_fetch` on CoinMarketCap's lane and fails whole when its history fails.
- Live trading is unreachable: nothing under `src/mcp/` may mention `degenview_brokers` or
  `host::broker` (`host::broker::tests` fails the build). A tool reaching a real broker needs its
  own design, permission and confirmation, not a new arm here. See [Live trading](../broker-trading.md).
- Paper writes (`mcp/paper/tools.rs`, `host::mcp::paper::place_paper_order` and friends): only via
  `PaperHost::{submit,modify,cancel,close_position}`, `tradable_account` checked first (another
  Mac's account is never changed over MCP), each new write behind its own off-by-default permission.
  A paper `request_id` is bound to its order (another order under it: `CONFLICT`).
  An order's market need not be loaded, so its exchange's price step is looked up first
  (`mcp/paper/price_step.rs`, `service::load_price_step`). Where the exchange publishes steps but the
  market's cannot be had, or its list has none for it, an order that names a price is refused, never
  checked against the fallback of `PaperInstrument::chart`, and so is any order of an account with
  slippage, which is counted in steps. A repeat of an order (an approval, a `request_id`) is told by
  `PaperOrderRequest::is_same_order`, which leaves out what was looked up of its market.
- The user's own data (`CUSTOM:`) needs `data_sources.read` from **every** tool that would show
  its values, whatever else the client may do: [Custom data](../custom-data.md#mcp). A tool that
  reaches values by another route than `source`, a chart or a watchlist quote adds its own check.
- Write tools never return data behind a read grant the caller lacks: paper writes drop the account
  without `paper.read` (re-checked after the write). Anything waited on is re-checked afterwards for
  every permission covering the final payload.

## Remote access

- Non-loopback: `BindMode::Interface(ip)`, one named address, TLS only, never `0.0.0.0` or `::`
  (`BindMode::interface` rejects them; a stored one fails the load). Sole gate: `Listen::check` in
  `McpServer::start_listening`, refusing before a socket opens any address `BindMode::interface`
  would refuse (the variant can be built directly), a missing certificate, or one for another
  address. Never add a bind path around it. `bind` is sealed but written only when not loopback, so
  old seals keep verifying.
- Certificate: `mcp::transport::tls` (`mcp-tls.pem` in the data directory; owner-only on Unix, DPAPI on Windows
  via `mcp::transport::tls_protect`). Only through `AtRest`: repaired on load, written via a fresh temp file,
  held to naming its recorded address, created under the `mcp-tls.lock` lock so processes share one
  identity; new steps go inside `load_or_create_locked`. `Host` list: `BindMode::allowed_hosts`, not
  the port. See "Remote access" in [implementation](../mcp-implementation.md).
- Origin: `McpShared::authenticate_from(token, peer)`, from the socket peer `transport::serve_with`
  records as `PeerAddr`, never a header. Credentials are local-only unless `McpClient::remote_allowed`
  (then anywhere, or only `allowed_cidrs` if set). Local = `Peer.local`: loopback or the address the
  connection arrived on (this Mac via the bound LAN address counts); use `Peer::of_connection`, never
  `is_loopback()`. A refused address looks like an unknown token (401, failed-auth bucket), records
  no use. No peer = remote. Never add a second way to authenticate. (`mcp::tool_proxy`, the private
  door Doji's Claude Code backend uses, is not one: it authenticates nobody, it serves a `ToolHost`
  that is already the in-app session, behind a per-chat in-memory token. See [Doji](../doji.md).)
- `McpClient::effective(global, remote_ceiling)` caps a `remote_allowed` client by
  `McpSettings::remote_ceiling` (default: every read-only permission), wherever it calls from. These
  client, settings and ceiling fields are sealed and omitted from the stored form while default, so
  old rows and seals read back unchanged.
- A queued `Request` carries its `Origin` (peer, `remote`, from `ClientIdentity`): pass the identity
  to `BridgeClient::call`, never a bare client id. `Request::run` re-checks the address
  (`accepts_origin`) and gives the origin to the gate (`needs_approval(.., remote_origin, ..)`);
  never decide "remote" at execution from the credential's current state alone.
- Remote failed sign-ins hit the address's own bucket first (`RateLimiter::failed_auth(peer, now)`,
  bounded table), then the shared one; one `AuthRefused` row per address per minute. Audit rows
  carry `peer` (empty for this machine), never a token or request content.
- Security card "Remote connections" (`ui/settings/mcp/security.rs`) saves nothing until `SetBind` is sent
  with an address `parse_interface` accepted. Fingerprint from `McpHost::tls_fingerprint`, never
  computed in the page. `detect_local_address` is a system call: on click only, never per frame.

## Verifying

`127.0.0.1:<port>/mcp` with seeded `mcp.settings`/`mcp_client` rows, throwaway `HOME`,
`DEGENVIEW_NO_KEYCHAIN=1` (seeded rows only load unsealed: debug build or
`cargo build --release --features dev-unsealed-mcp`), `Authorization: Bearer ...`.

See [implementation](../mcp-implementation.md) and [remaining work](../mcp-remaining-work.md).
