# Independent Pine alerts — handoff

Branch `feat/independent-pine-alerts` in the linked worktree `DegenView-pine-alerts`.
The original checkout was read-only. The sibling `repo-base` holds the independent Git database.
Keep the two directories together. The original implementation was checkpointed in `b098cf1de`
and `2971bc9aa`. Network access recovered, and upstream main `e5caa2c9f` was fetched and
integrated in `e0f4d525b`. Local commits are unsigned because the configured SSH signing key
needed an interactive passphrase. No remote branch or release has been published.

## Implementation

- Six gpt-6.2-sol medium assignments covered the domain, storage, execution, market data, editor
  and manager. The integration connects the app, macOS agent, delivery, MCP and localized UI.
- The [plan](independent-pine-alerts.md) describes the intended user flow and acceptance criteria.
  [Architecture](architecture/alerts-webhooks.md) describes the implementation and platform limits.
- The initial offline baseline passed. The first focused test run passed 111 tests with two
  ignored visual galleries. Later edits added UI and market tests. All five catalogs were updated.

## Market-data checks

The focused offline suite passed the request-count tests for 1, 10, 50 and 100 identical and
independent datasets, including one history load and one grouped stream for identical alerts. It
also covered shared 5,000-bar warm-up, handoff from an open chart, source/timeframe/session identity,
retry backoff, queued work cancellation and secondary-series release. Additional tests exercise
socket release for an inactive chart and REST repair after a reconnect.

## Final integration

- The editor supports chart, Pine Studio and saved-script entry points. The combined alert list
  includes trigger history, an in-app banner and a shared unread indicator. The desktop app and
  macOS login item coordinate through a dedicated Pine lease.
- The first migration assessment preserves each active legacy payload. An unmatched row requires
  explicit review even when the matching chart returns on a later launch.
- The final focused run passed 130 tests with three visual galleries skipped. A separate gallery
  run rendered the named-condition and dynamic-call sheets in dark and light themes. The VitePress
  user guide includes the named-condition capture and built successfully in the sibling checkout
  DegenView-alert-docs at commit 54e71cc. Formatting and whitespace checks passed.
- Run `cargo test --locked --offline --workspace --no-fail-fast` from the application worktree.
  Use `DEGENVIEW_GALLERY_DIR=/tmp/alert-gallery cargo test --lib gallery_of_the_script_alert_sheets -- --ignored`
  to repeat the editor captures after creating the destination directory.

## Before release

The request counts use a simulated provider. Check a live Binance connection, packaged macOS
login item takeover, notification permissions and delivery against a test webhook. No live
exchange account or external webhook was used in these checks. Windows and Linux monitoring
requires a running app. Separate provider datasets can require distinct upstream requests.

The full workspace run had 12,241 passes, 208 ignored tests and one unrelated failure.
In native_bridge::picture_tests, macOS returned NULL from NSPasteboard.pasteboardWithUniqueName.
Repeat that test in a session with a working pasteboard. No native bridge code was changed.

## Sheet refinements

The editor now uses the Alerts illustration, market and venue card, one interval picker with
custom entry, aligned form controls and expandable input and notification rows. Delivery uses
the Settings switches. The shared webhook endpoint list still serves both alert types.
The editor gallery covers named and dynamic signals, inputs, open delivery and small windows
in both themes. The focused run passed 75 tests. The desktop and user guide builds passed.
