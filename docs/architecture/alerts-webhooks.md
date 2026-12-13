# Alerts and webhooks

## Create and manage a Pine alert

Choose **Create Script Alert** on an applied indicator or in Pine Studio, or choose a saved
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
  subscriptions before relinquishing its Pine lease. The GUI reads a status mirror. Pine
  evaluation runs on a dedicated thread outside the UI and storage locks.
- `crates/alert-core` defines pure selector and frequency policies. Compiler metadata and
  emitted events use a UTF-16 source offset for an individual condition in a frozen script.
  The VM keeps its own per-call ledger for dynamic calls. Strategies expose dynamic calls only.
- `host/pine/subscription` groups equivalent execution configurations. Each group advances
  one controller. The router filters its realtime events per member and renders overridden
  message templates using the bar context. Initial history, restatements, replaced history and
  a hand-off or restart warm up silently; a warm-up's forming-bar tick claims no once-per-bar slot.
  Changes limited to names or destinations preserve the controller.
- `ExecutionController` continues a run whenever the new snapshot continues the bars it saw:
  bars cut from the front of the window, several new bars at once, or bars that resume after a
  failed request or a repaired stream gap. Each new bar that closed is run as a realtime close,
  and its close signals are delivered once, if the run was following the feed when it closed
  (updates no more than five minutes apart since before the close) and it closed at most five
  minutes ago beyond its feed's settling time; otherwise it is caught up as history. A cut window
  is then re-based by a silent warm-up.
- A bar closes by the clock only when the data covers its close: the series' `Freshness` says
  when its bars were last current (fetch begun, live candle arrived), and the settle delay is
  counted from then, not from the wall clock. A failed request leaves bars that are only older
  and keeps them running; a stream gap (`Freshness::gap`) stops evaluation until a fetch repairs
  it.
- `host/pine/alert_market` holds one series per canonical venue symbol, session and timeframe.
  Matching chart publishers supply unconstructed candles. Without a current publisher, the
  alert worker loads and pages history, groups supported feeds by listing and base interval,
  and shares refreshes and retries. The last reader releases demand. Different base intervals
  can require separate provider subscriptions. `security_cache` serves requested series.
- `store/pine` checks revisions on edits and claims. The transaction that records an accepted
  trigger also completes a one-shot condition. Deleted, paused, expired and stale definitions
  cannot claim a trigger. The bounded history carries the rendered message and revision.
  Clearing history leaves frequency guards intact. MCP lists recent trigger metadata only.
- Legacy rows without snapshots never execute directly. At startup only an unambiguous restored
  attachment can migrate automatically. A migrated definition retains all-sites behavior and a
  backup of the original payload. Review other rows in the Alerts window.

## Delivery

The GUI shares the unseen bell and banner preferences across both rule types. Native desktop
notification support depends on the platform and packaging. Pine history records the notification
outcome and associates webhook attempts by event ID. A successful OS request does not guarantee
that the user saw the notification.

Endpoint IDs refer to global webhook settings. The existing transport claims each trigger and
endpoint pair before sending, with no automatic retries or redirects. A crash after a claim can
leave a delivery incomplete. The Keychain secret is resolved only during request construction,
percent-encoded in URLs and raw in headers. Delivery records exclude the resolved URL and headers.
