# Storage and sync guidance

See [iCloud Sync](../icloud-sync.md) and [Tabs and state](tabs-state.md) for feature details.

- **SQLite.** All user data through `store::Store` with bundled `rusqlite`. Market data kept for good (a
  rationed provider's downloaded history) is not user data and has a file of its own,
  `candle-archive.sqlite` beside the store (`store::candle_archive`, reached by venues through
  `degenview_market::ports::archive`); it is neither synced nor cleared with the caches. It is kept across builds, so its layout is stamped in `PRAGMA user_version` and a newer layout is refused untouched. Settings ▸ Tiingo shows its size and deletes its candles (`service::archive::delete_history_in_background`), keeping the record of requests. Document tables hold ordered `id/position/payload` JSON rows; `setting` and `window_group` hold keyed values.
- **Schema.** `Store::create_schema` is idempotent. No versioned migrations or legacy readers. Never overwrite a collection with empty data if any row fails to decode.
- **Derived state.** Decode entries individually with `Store::setting_entries`. Keep user-entered
  data strict. For an unreadable portfolio mark or stale-day entry, request a rebuild from
  its known start or first transaction. For an unreadable map, mark every portfolio with stored
  points stale from its first transaction. An unreadable entry must trigger work.

- **iCloud classification.** Classify every document table and `setting` key in `sync::record::policy`; unclassified data is local-only. Write via `replace_documents` / `set_setting`, which atomically queue sync uploads; never bypass with raw SQL. See [iCloud Sync](../icloud-sync.md).
- **Writes a click must not wait for.** A write waits up to the 5 s busy timeout for another
  writer's lock, and holding the `SharedStore` mutex meanwhile stalls every reader of it.
  `store::deferred` (`set_setting_deferred` / `pending_setting`) applies a setting in memory at once
  and saves it on a thread with its own connection. Only the new tab's animation pause uses it so
  far; other settings are still written on the UI thread. A quit while a write waits loses it.
- **Cross-Mac IDs.** Portfolio and paper-trading IDs use per-Mac counters tagged per database (`sync::record::ids`). Engines must mint IDs below `2^24` (`model::ids::LEGACY_LIMIT`). Persist through `save_portfolio_ledger` / `save_paper_trading` or their hosts. `PaperHost` must never fill another Mac's orders until the user takes ownership.
- **Per-frame reads.** Use `store::frame_cache` accessors (`ChangeCached` or `ChangeCachedMap`).
  `ChangeStamp` combines `total_changes` and `PRAGMA data_version` to catch all writers,
  including sync and raw SQL. Reads inside transactions are never cached. A host caches
  higher-layer types (e.g. `net.proxy`) with `Store::change_stamp`; the store stays independent.
  Read the uncached form before editing and writing back.
- **Derived writes.** Only write marks, stale days or rebuilt points for a portfolio still in
  the store. A stale background ledger must never revive one deleted by sync.
  `move_to_new_device` preserves unreadable derived settings.
