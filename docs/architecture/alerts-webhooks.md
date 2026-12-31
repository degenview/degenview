# Alerts and webhooks

## Create and manage a Pine alert

Choose **Create Script Alert** on an applied indicator or in the Pine editor, or choose a saved
script from the Alerts window. Select the named condition to monitor. A single compatible
condition is selected automatically. Named indicator conditions support an editable message
and a delivery frequency. **Any alert() function call** uses the message and frequency of each
call in the script. Neither option subscribes to the other kind of signal.

The Alerts window manages both price and script alerts. A script alert keeps its own copy of the
source, resolved imports, input overrides, market, timeframe, session and bar construction. Editing
a chart, changing layouts or deleting the original script leaves the snapshot intact. Edit an
alert to change its inputs or market. **Update Script** explicitly picks up saved source changes.
Verify the selected condition when updating a script, especially if a title has changed or appears
twice. Trigger history survives edits and deletion.

The desktop app monitors alerts independently of its open charts. The bundled macOS login item
takes over while the app is closed if background monitoring is enabled. Other platforms require
the app to be running. This is local monitoring. A sleeping or offline machine can miss triggers.
Loading old candles and repairing a data gap do not deliver historical notifications. After a
short stall the closes of bars that ended in the last five minutes are still delivered.

## Ownership and execution

- Price rules use `AlertHost`, `alert_command` and the price runtime lease. Pine's separate
  `pine_runtime.lock` lets the GUI own Pine while the login item owns price evaluation.
  `host/alert/pine_worker.rs` observes the app-open lock and releases the agent's market
  subscriptions before relinquishing its Pine lease. The GUI reads a status mirror, and the open
  Alerts window draws four times a second to follow it (`app::window::keep_live`): the worker knows
  no window, and the app's tick wakes only the root one. Pine
  evaluation runs on a dedicated thread outside the UI and storage locks.
- `crates/alert-core` defines pure selector and frequency policies. Compiler metadata and
  emitted events use a UTF-16 source offset for an individual condition in a frozen script.
  The VM keeps its own per-call ledger for dynamic calls. Strategies expose dynamic calls only.
- `host/pine/subscription` groups equivalent execution configurations. Each group advances
  one controller. The router filters its realtime events per member and renders overridden
  message templates using the bar context. Initial history, restatements, replaced history and
  a hand-off or restart warm up silently; a warm-up's forming-bar tick claims no once-per-bar slot.
  Changes limited to names or destinations preserve the controller. A panic while a group compiles
  or runs is contained to that group: its alerts show the runtime failure `PINE9999` and stay
  quiet until a different configuration, a pause and resume, a hand-off or a restart replaces the
  group, so a lasting fault is not re-run on every pass. A panic elsewhere in a pass drops every
  group's state and the worker resumes after five seconds; the thread itself never ends.
- `ExecutionController` continues a run whenever the new snapshot continues the bars it saw:
  bars cut from the front of the window, several new bars at once, or bars that resume after a
  failed request or a repaired stream gap. Each new bar that closed is run as a realtime close,
  and its close signals are delivered once, if the run was following the feed when it closed
  (updates no more than five minutes apart since before the close) and it closed at most five
  minutes ago beyond its feed's settling time; otherwise it is caught up as history. A cut window
  is then re-based by a silent warm-up. Alerts of one execution share a run, but a close is
  routed only to those that were running when the bar closed (`PineSubscriptionHost` keeps when
  each became active; `AlertEvent::close_time`), however late the run reports it.
- A bar closes by the clock only when the data covers its close: the series' `Freshness` says
  when its bars were last current (fetch begun, live candle arrived), and the settle delay is
  counted from then, not from the wall clock. A failed request leaves bars that are only older
  and keeps them running; a stream gap (`Freshness::gap`) stops evaluation until a fetch repairs
  it, and only a fetch asked for after the stream broke does: an older request's answer can end
  short of the break.
- `host/pine/alert_market` holds one series per canonical venue symbol, session and timeframe.
  Matching chart publishers supply unconstructed candles. Without a current publisher, the
  alert worker loads and pages history, groups supported feeds by listing and base interval,
  and shares refreshes and retries. The last reader releases demand. Candle sockets are shared
  with the charts: every `LiveFeed` subscribes to the hub in `service/live/hub/mod.rs`, which keeps
  one connection set per venue and base interval for the union of the markets anyone asked for
  (a 1m chart and a 22m alert both read the venue's 1m stream) and gives each reader its own inbox.
  The set is rebuilt when the union changes, so the venue splits markets over connections as its
  limits allow and a market nobody wants cannot keep the rest failing; the old set serves until the
  new one is up, so a rebuild is no gap. A break is a gap for the markets of that connection only
  (`CandleSockets::markets`), named by `LiveFeed::take_gaps`, so an alert on another market keeps
  evaluating. The last reader ends the set. Different base intervals use separate sets.
  `security_cache` serves requested series.
- `store/pine` checks revisions on edits. A trigger is checked against the stored row's
  execution identity (`PineAlertSubscription::execution_identity`: source, market, timeframe and
  session, inputs, libraries, construction, selector and frequency) rather than its revision: the
  runner's copy can be one pass behind an edit, and a rename or a message, destination or expiry
  edit landing at a bar close must not drop that close. The transaction that records an accepted
  trigger also completes a one-shot condition. Deleted, paused, expired definitions and those
  whose execution identity changed cannot claim a trigger. The bounded history carries the
  message and revision of the copy that rendered it. Once-per-bar claims are keyed by the same
  identity for every selector, migrated all-sites alerts included.
  The trigger goes where the stored row says when it is claimed (webhook endpoints, desktop
  notification and sound), not where the runner's copy says. A claim an earlier build wrote
  without the identity still holds its bar. Clearing history leaves frequency guards intact. MCP lists recent trigger metadata only.
- Legacy rows without snapshots never execute directly. At startup only an unambiguous restored
  attachment can migrate automatically. A migrated definition retains all-sites behavior and a
  backup of the original payload. Review other rows in the Alerts window.

## Delivery

The GUI shares the unseen bell and banner preferences across both rule types. Native desktop
notification support depends on the platform and packaging: on macOS only the bundled app sends
them; Windows uses toast notifications and registers the app's name and icon under
`HKCU\Software\Classes\AppUserModelId\<APP_ID>` at start, so an unpackaged build shows them too,
and the installer's uninstaller removes the key; other platforms send none. Windows takes a toast
it will not show without complaint, so delivery reports failure while notifications are turned
off. It also fails on a tag of 64 characters or more, a control character or about 12 KB of text: the
notifier digests long identifiers and cuts long lines. A script alert's sound is the notification's own chime, so where no
notification goes out a script alert is silent too. Pine history records the notification
outcome and associates webhook attempts by event ID. A successful OS request does not guarantee
that the user saw the notification.

A trigger is committed before it is delivered. When the Pine runtime changes hands (start,
app and login item handing over, or a pass that panicked), the new owner settles what an earlier
owner committed but did not finish, in one store transaction so only one process acts on it: a
desktop notification still pending is sent if it was recorded in the last five minutes and marked
failed otherwise; an owner always finishes its notifications before it releases the runtime.

Endpoint IDs refer to global webhook settings. The existing transport claims each trigger and
endpoint pair before sending, with no automatic retries or redirects. Requests run on four
workers behind a queue of 64; a request that finds the queue full is not sent and is recorded as
failed (`queueFull`), so an unresponsive endpoint never holds up evaluation or notifications. A
claim left pending by a process that quit is marked failed (`interrupted`) by the next owner and
never resent, since the request may have reached the server; if the earlier process is still
finishing it, its real outcome replaces that mark. The Keychain secret is resolved only during request construction,
percent-encoded in URLs and raw in headers. Delivery records exclude the resolved URL and headers.
