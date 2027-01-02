# Alerts and webhooks guidance

## Alerts

- `AlertHost` owns in-app price alerts: loads persistence, drains `alert_command`, exposes the
  evaluated snapshot. The embedded login-item alert agent (`host/alert/runtime.rs`) runs the same
  host while the app is closed; exactly one process owns evaluation (a file lock).
- **App Nap.** A macOS app whose windows are all hidden or covered is "napped": the system stretches
  its timers and its threads' network traffic, so a half-minute quote round came a quarter of an
  hour apart and an alert was judged that late (measured 2026-12-08: CoinMarketCap read every 16
  minutes; every 4 to 5 with `NSAppSleepDisabled`). The window is not what stops: the `degenview-eframe`
  fork keeps running a hidden or occluded viewport's `logic`, so `AlertCoordinator::tick` still runs
  and needs no other driver. What is wrong is the nap, so whatever judges alerts holds a
  `host::alert::activity::AlertActivity` (`service::system::activity`, `NSProcessInfo.beginActivity`
  with `UserInitiatedAllowingIdleSystemSleep`: the Mac may still sleep, so it never keeps a laptop
  awake) while it has work, and none otherwise. Price alerts: the active ones that are not muted, in
  the process that owns the price runtime (`AlertCoordinator::tick` in the app, `run_alert_agent` in
  the login item). Script alerts: the scripts `PineWorker` runs, in the process that holds the Pine
  lease. A new alert engine on a thread of its own holds one the same way. Windows and Linux have
  nothing to hold (`Activity::begin` does nothing).
- Alerts on the user's own data behave differently (what counts as current, corrections, negative
  levels, reading while the app is closed): [Custom data](../custom-data.md#alerts).
- **The agent outlives an update.** It is a separate login-item process: replacing the bundle
  (the updater's swap, a dragged-in `.app`, Homebrew) leaves the old one running from a bundle that
  has moved or is gone, and from there it cannot reach the shared Keychain access group
  (`secretUnavailable`) or post notifications. Both processes write `AlertRuntimeHealth::build`
  (`build_info::BUILD_ID`); when the app sees a fresh `Agent` heartbeat from another build
  (empty = written before the field) it restarts the login item once per run
  (`AlertRegistration::decide`, `host::alert::runtime::agent_is_stale`): unregister + register on
  a worker thread, then the usual start-up grace. A service that is not `Enabled` is never touched.
- **Never ask for the login item's status by the clock.** Each `SMAppService.status` makes macOS
  verify the signatures of the whole bundle, tens of megabytes read from disk.
  `host::alert::status_checks::StatusChecks` says when the answer can have changed: after a
  registration (backing off over two minutes while it needs approval), when one of the app's windows
  has the focus again, when Alerts or Settings opens, and for two minutes after the Login Items
  button. Who runs the alerts follows the agent's heartbeat, so an old status changes only what the
  two windows show.
- iCloud Sync: only an alert's definition syncs; remote changes arrive as `alert_command`s, never
  table writes. An alert synced from another Mac is *muted* here (`price_alert_local`,
  `AlertEngine::set_muted`): defined, not polled or evaluated, so one Mac notifies. Keep runtime
  fields out of `sync::record::project`'s alert projection.
- **An alert's sound is decided once, when it fires.** `PriceAlert::sound_choice` (`Option<AlertSoundChoice>`,
  `None` is silent) is copied by the engine onto the trigger (`AlertTriggerEvent::sound`), `None`
  when the master sound switch of Settings ▸ Notifications is off. `host::alert::play_alert_sounds`
  plays what the triggers carry, in whichever process owns the runtime (the app or the login-item
  agent, so it is heard with the app quit), and `price_alert_content` silences the notification's
  chime for a trigger that carries one. `service::sound` plays them one at a time on its own
  thread, so alerts firing together never cut each other off. Never ask the alert again at delivery time: it may have
  been edited or deleted since. The sound plays whether or not notifications are on (it is for the
  moment the notification centre is quiet). A new alert setting goes into `PriceAlert::duplicate`
  and `same_definition`, and a synced one into `sync::record::project::ALERT_DEFINITION_FIELDS`,
  the only list (apply reads it too).
- A click on a notification shows the app. macOS: the delegate runs `open -b`. Windows: a toast
  launches the `degenview-notification:` protocol, registered at each start, so it also works after
  the sender quit; the new process raises the running window and leaves
  (`service::system::window_activation`), or starts the app.
- Unseen count comes from `alerts.lastSeenAt`, never an event flag (snapshot replacement rewrites
  events). `ui::alert::banner` shows over every workspace: the state is one shared `SharedAlertBanner` and each tab window paints it (an egui area stays in the viewport that drew it, and the root viewport is hidden, so painting from `update` shows nothing).
- Pine snapshots are local. Only the worker holding the Pine lease evaluates them. Use
  `PineSubscriptionHost::failure` and `data_status` on its status mirror for diagnostics.
  A stopped run retries on replay, restart or a new execution configuration. The chart and
  library identifiers are provenance. Never use them to rebind an independent alert.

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
- **What a crossing is lives in `AlertCondition::crossed`**, for all five conditions, and the
  way an alert fires is `AlertCondition::way()` (`Way::{Up, Down, Both}`, `None` for an unknown
  condition): match on it wherever a direction is shown, dragged or edited, never on a bool.
  `Way::Both` (`Crosses`) has no side to wait on (`is_armed_at` is always true) and is armed
  again as it fires, so a rebound fires at once; the engine re-arms any alert from
  `is_armed_at` and nothing else.
- A condition tag a build does not know decodes as `Unsupported` and keeps every field it came
  with (`rest`), so an older build that saves or syncs the alert back does not strip its level.
  A new condition is still a format change: ship it in a release candidate first.
- Use `ui::alert::pine_editor` from the indicator menu, Pine Studio and the Alerts manager: a sheet (`show_sheet`) over a chart
  or Pine Studio, but a window of its own (`show_window`, opened by `app::alert::window` centred
  over the Alerts window) from the Alerts manager, whose small window cannot hold the script's
  inputs beside the form. A row of inputs that does not fit beside its title stacks (title, then
  its controls wrapping): measure, never guess a width.
  Persist through the revision-checked row APIs in `store::pine`. Preserve the saved library
  resolver during ordinary edits. Update source explicitly and validate the selector again.
  The shared webhook picker returns an action for Settings and keeps the editor open.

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

- A script alert stores its session in `symbol_key` via `degenview_bars::session_choice`.
  Preserve session and timeframe when sharing market demand. Chart IDs are local to a tab.
  During legacy migration use `ChartKey` and require a unique match.

## Webhooks

- Endpoints are global `store::webhook` documents. URLs and headers are plaintext templates with a
  `{{secret}}` placeholder, never the secret. Settings ▸ Webhooks shows the address in full, as
  typed. Logs and any text not the user's own configuration go through `webhook_policy::redact`.
- A price alert's message fills `{{ticker}}`, `{{exchange}}`, `{{close}}` (the price that crossed the
  target, in the alert's unit) and `{{timenow}}`, and its editor offers those four
  (`alert::message::PRICE_ALERT_PLACEHOLDERS`). It is judged from a quote and has no bar, so the bar's
  placeholders, which script alerts fill, stay as written: never invent a value. The message and the
  editor's example take their values from the one `price_alert_context`.
- The single Keychain secret enters only at `{{secret}}`: percent-encoded in URLs, raw in headers,
  never in hostnames or bodies. Never log or persist resolved URLs or headers.
- `service::webhook::delivery` is the only transport (currently osascript-backed). Claim the delivery
  row before sending so each trigger reaches each endpoint once. No retries or redirects.
- Persisted alert/webhook fields need serde defaults for missing older fields: undecodable alert
  rows are dropped when the snapshot is rewritten.

Full flow: [architecture](../architecture/alerts-webhooks.md).
