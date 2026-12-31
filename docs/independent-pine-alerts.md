# Independent Pine alerts — implementation plan

## User journey

An alert is an automation with its own immutable execution configuration. The indicator menu, the Pine editor (including unsaved compiled source), and Alerts window library picker open the same editor. Prefill exchange, symbol, timeframe, session, construction and inputs from context. A single compatible condition is selected automatically. Users should be able to create a chart alert in two or three clicks.

- Each indicator alertcondition() is individually selectable by title. Disambiguate duplicates by location. Default to once per confirmed bar close. Offer only once, once per bar, bar close, and every matching update. Support editable messages with placeholders and a preview.
- All alert() sites provide one “Any alert() function call” option. The script controls its message and frequency. Hide irrelevant controls. Mixed scripts expose both types.
- Allow an automatic or custom name, notification preferences, sound, existing webhook endpoints and optional expiration. Validate before saving. Warn about duplicates without preventing different rules on one script.
- Show price and script alerts in the same manager. Include search, status filters, pause/resume, edit, duplicate, delete, open chart, inspect failures and trigger history. Make execution availability and monitoring gaps visible.
- Save script source, inputs, selected signal, dependencies, market and construction independently of the chart. Chart, layout and library changes never silently alter a running alert. Offer explicit version updates, remap only unambiguous conditions and keep the previous alert on invalid edits. Preserve identity and history. Delivery-only edits should not reset calculations.

## Runtime and data

- Use a pure alert-core crate for portable policies. Keep Pine compilation and execution behind a host adapter. Keep UI, market access, SQLite, notification and webhook delivery outside the core. Use the same typed operations from every entry point. Keep existing price behavior.
- Evaluate independently of chart visibility. Prefer the GUI process while open so charts and alerts can share data. Use the embedded macOS login item while closed and a file lease for exclusive ownership. On Windows/Linux monitoring requires the app to run. No cloud execution or replay of missed triggers.
- Share network demand by canonical provider, market, series, timeframe, session and relevant request parameters. Multiplex where supported. Share concurrent history, polling, backoff and secondary request.security data. Release unused resources. Group identical executions and distribute signals per selector. Never let script work block drawing or price alerts.
- Use the existing Pine controller for bounded historical warm-up, realtime rollback, delayed feeds, confirmed closes, custom and constructed data. Suppress notifications on history, correction, restart and reconnect. Persist once-per-bar claims before delivery. Retain every legitimate freq_all execution.
- Store versioned definitions separately from local state and durable history. Use transactional mutations, stale revision checks, existing webhook secrets and delivery claims. No new sync behavior. Preserve legacy coverage with an all-sites selector. Preserve paused rows. Require review for dormant, ambiguous, missing or stopped configurations. Preserve original rows until verified.

## Delivery sequence and checks

1. Isolate worktree and establish baseline. Add policies and compiler signal metadata.
2. Persist snapshots, CRUD, migration, history and claims. Exercise concurrent writers and failed updates.
3. Prove a chartless two-condition alert fires only its selected signal, survives restart, and supports all lifecycle actions. Verify the app/agent handoff.
4. Confirm 100 alerts on one Binance BTCUSDT timeframe issue the same market requests as one. Check chart sharing, multiple timeframes, secondary symbols and final release. Measure 1/10/50/100 distinct and identical configurations.
5. Connect editor, manager, MCP and localized status. Check long labels, unsupported inputs, empty/error states, dark/light modes.
6. Remove chart rebinding. Run formatting, workspace builds and tests. Record any remaining limitations in the progress log.

TradingView references: [Pine alerts](https://www.tradingview.com/pine-script-docs/concepts/alerts/) and [dynamic calls](https://www.tradingview.com/support/solutions/43000597494-alerts-on-alert-function/). Cloud execution, watchlist-wide rules, visual rule builders, strategy fill alerts, additional notification transports and cross-device distributed evaluation are outside this change.
