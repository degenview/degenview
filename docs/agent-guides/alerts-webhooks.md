# Alerts and webhooks guidance

## Alerts

- `AlertHost` owns in-app price alerts: loads persistence, drains `alert_command`, exposes the
  evaluated snapshot. The embedded login-item alert agent (`host/alert/runtime.rs`) runs the same
  host while the app is closed; exactly one process owns evaluation (a file lock).
- **App Nap.** A macOS app whose windows are all hidden or covered is "napped": the system stretches
  its timers and its threads' network traffic, so a half-minute quote round came a quarter of an
  hour apart and an alert was judged that late (measured 2026-12-08: CoinMarketCap read every 16
  minutes; every 4 to 5 with `NSAppSleepDisabled`). The window is not what stops: the `degenview-eframe`
  fork keeps running a hidden or occluded viewport's `logic`, so `AlertCoordinator::tick` and
  `tick_pine` still run and need no other driver. What is wrong is the nap, so a process holds an
  `service::system::activity::Activity` (`NSProcessInfo.beginActivity`,
  `UserInitiatedAllowingIdleSystemSleep`: the Mac may still sleep, so it never keeps a laptop awake)
  while it has alert work, and none otherwise. `host::alert::activity::needs_activity` says when: a
  price alert this process **evaluates** (active, not muted, and the app owning the runtime, not
  the agent: `AlertCoordinator::price_alerts_evaluated`) or a script alert armed on an open chart
  (`tick_pine`'s `watched` tabs). The login-item agent holds its own while it has an active alert
  (`run_alert_agent`), since it has no window at all. A new alert source that runs on a thread
  outside these two needs no change: the activity is the process's. Windows and Linux have nothing
  to hold (`Activity::begin` does nothing).
- iCloud Sync: only an alert's definition syncs; remote changes arrive as `alert_command`s, never
  table writes. An alert synced from another Mac is *muted* here (`price_alert_local`,
  `AlertEngine::set_muted`): defined, not polled or evaluated, so one Mac notifies. Keep runtime
  fields out of `sync::record::project`'s alert projection.
- Unseen count comes from `alerts.lastSeenAt`, never an event flag (snapshot replacement rewrites
  events). `ui::alert::banner` shows over every workspace.
- `PineSubscriptionHost::failure` exposes runtime-only `ScriptFailure` (compile error or stopped
  script). The Scripts tab shows it and `degenview_list_pine_alerts` reports `cannot_run`. A build
  that compiles the script again needs no re-arm. Runtime errors stop the run until a history
  replay (older bars, input changes, restart or Pause then Re-arm); success clears the error.
  Finishing or adding current bars never replays history.

- New-alert sheets opened from charts/watchlists belong to the requesting `ChartWorkspace` and send
  save/webhook actions back as `WorkspaceAction`s; only Alerts-window edits host the sheet there.
- An open sheet holds `alert_editor::quote_owner` demand and gets the current quote each frame,
  converted by app FX when the alert's unit is a conversion.
- **An alert's prices are in a `model::alert::PriceUnit`.** `Quote` (the default) is the market's
  own price: euros on `BTC-EUR`, never labelled USD unless the quote is a dollar or dollar coin.
  `Converted` is a fiat currency converted from that quote, offered only where the quote is a
  dollar, EUR, GBP, JPY or CHF. Take rates from `PriceUnit::rate(asset, rates)` for every value
  that crosses between chart prices and alert prices (evaluation, sheet, lines, drag, baselines);
  format with `PriceAlert::format_price`. Stored and synced as `unit`.
- The Create Script Alert and script alert webhooks sheets (`ui::alert::pine_editor`) follow the
  price alert sheet's layout: header, armed-item card, row cards, `webhook_picker` for endpoints
  (`send_section` without message for a script alert, `endpoint_picker` alone), hairline,
  summary + Cancel/Create footer. Neutral controls only (`kit::sheet_button`, gray badges). "Add in
  Settings" is an outcome (`OpenWebhookSettings`) the host acts on; the sheet stays open. Pictures:
  `cargo test --lib gallery_of_the_script_alert -- --ignored` with `DEGENVIEW_GALLERY_DIR` set.

- Script alerts close time-based bars when the next arrives or after the feed's
  `DataSource::settle_delay_ms` (30 s for streamed exchanges, minutes for late feeds, never
  for CoinGecko). Updates during that window are ticks, and older-bar corrections still within
  it keep what the script already saw. Price-based bars close by construction and clock.
  `request.*` candles and chart-script runs close by the clock, so a requested candle can
  confirm before the alert's chart bar. Chart scripts recompute without firing alerts.
- A market published late (`DataSource::data_delay`: a few US indices, 15 minutes) closes its
  bars that much later, in every run: `SymbolInfo::data_delay_ms` carries the delay and the
  runtime asks `has this bar closed?` of market time, so a caller passes the clock's `now_ms`
  and never shifts it (`timenow` and log times stay true). The settle delay comes on top. A
  requested series splits history and realtime at its own market's time
  (`SecurityDataProvider::data_delay_ms`). Not covered: a chart bar that closes commits the
  requested candles ending by then, so a market on time can commit a late market's candle before
  its values are all in.
  Watchlist and paper "Market closed" is judged at market time too.

- A delayed market (`DataSource::data_delay`, see [Market data](market-data.md)) alerts late: its
  prices are judged when they arrive. History and a webhook's `{{timenow}}` are when the alert
  fired, not when the price traded. A script alert's bar settles that much later; `timenow` is not
  shifted.

- A script alert remembers the hours its chart showed: its `symbol_key` carries the session
  (`model::chart::session_choice`). A chart switched to other hours reads "Other session on
  chart" in the alert list and is not run, as a chart switched to another timeframe is not.

- A chart id alone names no chart (every tab starts at 1): anything keyed by a chart across tabs
  takes `model::alert::pine::ChartKey`.
- A tab never hands out a chart id twice, so an alert of a removed chart cannot land on a new one:
  the counter is saved in the tab row (`PersistedWorkspace::next_id`) and only moves up
  (`ChartWorkspace::reserve_ids`), also when a saved layout is opened. A layout brings its own ids
  with it: the same id in the layout is the same chart.

## Webhooks

- Endpoints are global `store::webhook` documents. URLs and headers are plaintext templates with a
  `{{secret}}` placeholder, never the secret. Settings ▸ Webhooks shows the address in full, as
  typed. Logs and any text not the user's own configuration go through `webhook_policy::redact`.
- The single Keychain secret enters only at `{{secret}}`: percent-encoded in URLs, raw in headers,
  never in hostnames or bodies. Never log or persist resolved URLs or headers.
- `service::webhook::delivery` is the only transport (currently osascript-backed). Claim the delivery
  row before sending so each trigger reaches each endpoint once. No retries or redirects.
- Persisted alert/webhook fields need serde defaults for missing older fields: undecodable alert
  rows are dropped when the snapshot is rewritten.

Full flow: [architecture](../architecture/alerts-webhooks.md).
