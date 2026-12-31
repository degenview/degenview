# iCloud Sync

Keeps watchlists, layouts (with their drawings), chart and drawing templates, Pine scripts, price
alert definitions, portfolios with their transactions, paper-trading accounts and a few
preferences the same on every Mac signed in to one Apple Account.

**Status.** The sync engine, merge rules, account protection, UI and Swift bridge are written and
tested against an in-memory CloudKit stand-in, and have been run against real CloudKit. The
[release checklist](icloud-sync-release-checklist.md) is the record of what, and is what decides
whether a release enables the feature; this page does not repeat its results. In short:

* **Proven on real hardware:** a notarized Developer ID build launches and syncs in the Production
  environment on two Macs, with the entitlements, profile and schema below; the first-sync choices
  (A1 to A5); account-change protection, simulated by rewriting the stored account; a large library
  against the Development environment ([Performance](#performance)).
* **Not yet proven:** a second genuine Apple Account, signing out and back in, sleep and wake, a
  dropped network, the release path and CI, and the unchecked scenarios in the checklist. CloudKit
  pushes rarely reach the app, so none of this relies on them. See
  [What is not verified](#what-is-not-verified) for design-level gaps.

Do not describe the feature as production-ready until the unchecked items there have passed.

SQLite stays the source of truth. CloudKit is a transport: every read and write the app makes is
against SQLite, and every sync problem leaves the app fully usable.

## What syncs

| Syncs | Record | Notes |
| --- | --- | --- |
| Watchlists | one per list; Favorites is one shared record | entries merge individually |
| Watchlist flags | one record, `watchlist.flags` | colour marks per market; follows the Watchlists switch and merges key by key |
| Saved layouts | one per layout | without drawings, `last_opened`, `autosave` (per Mac) |
| Drawings | one per drawing, keyed `layout.chart.drawing` | only inside saved layouts, never the tab session |
| Shared drawings | one per drawing (`syncdrawing`) | shown on every chart of their market, in one layout or in all; see [Shared drawings](#shared-drawings) |
| Pictures | one per distinct picture, keyed by the hash of its bytes (`drawingasset`) | see [Pictures](#pictures); never deleted |
| Chart / drawing templates, custom editor themes, custom app themes | one each | built-in presets and themes live in code; both kinds of theme follow the Templates switch ([Editor themes](editor-themes.md), [App themes](app-themes.md)) |
| Pine scripts | one per script, content inline | no drafts, no revisions; unmodified bundled examples are skipped |
| Price alert definitions | one per alert | arrive **switched off** on other Macs, see below |
| Portfolios | one per portfolio, and one per transaction | valuation history is not synced; it is rebuilt on each Mac |
| Paper trading | one record per account holding the account, its orders, fills, positions, events, closed trades and journal, and which Mac runs it | see [Portfolios and paper trading](#portfolios-and-paper-trading) |
| Preferences | `appTheme`, `app.themeSlots` (the app theme of a light and of a dark appearance), `drawing.defaults`, `drawing.prefs`, `drawing.favorites` (the starred drawing tools and cursors, in the order starred; an older build keeps the cursors' names it does not know), `snapshot.prefs` (which provider is on, each provider's non-secret settings merged per provider, scale, include-trading only), `editor.prefs` (which editor theme, the editor font, size and line height), `indicatorPicker.favorites`, `timeframePicker.pinned` (the custom timeframes pinned in the picker), `chart.defaultTemplate` (the id of the chart template new charts start from, `0` or nothing for the app's look; a Mac that does not have that template yet starts them from the app's look until it arrives) | |

Never synced: market and icon caches, portfolio valuation history, which paper account or
portfolio is selected, live paper quotes, webhook endpoints and their Keychain secrets, API keys, **live trading** (broker credentials, orders sent and not yet confirmed, and how to trade: a Mac must never act on another Mac's live orders, and a trading credential never leaves the Mac it was entered on), MCP clients/tokens/port and the MCP activity log, Pine alert subscriptions
(they bind device-local chart ids), the open tabs and windows, alert runtime state and history,
snapshot consent and the snapshot providers' API keys and tokens, `content.prefs` (whether a Post card may fetch a preview from X and its picture from Unavatar), `drawing.favoritesBar` (where the favorite tools' bar sits and whether it is hidden: it suits one screen), `chart.timezone` and `chart.dateTime` (the chart time zone and how charts write dates and times), `chart.keptTimeframes` (this Mac's record of unlinked chart timeframes, against older builds), `indicatorPicker.recents` (what was used last on this computer), `indicatorPicker.chartSection` and `indicatorPicker.editorSection` (the sidebar section each picker was left on), and `setup.seen` (which [Setup Assistant](setup-assistant.md) steps were shown on this Mac: a key or an account belongs to one computer). Every document table and `setting` key is classified in
`src/sync/record/policy.rs`, and a test fails when one is added without a decision; unclassified means
local.

The decision applies in both directions: a `setting.<key>` record for a key this version keeps local
(or does not know) is refused when it arrives, kept in the inbox as `invalid`, and neither applied nor
deleted from iCloud, so a stale or foreign record cannot change MCP, consent or update settings.

## Design

```
SettingsPage ← SyncView ← SyncHost (app thread: apply, actions)   ──mpsc──  worker thread
                                                                          SyncCore (pure state machine)
                                                                              │ SyncTransport
                                                         MockCloud (tests) ───┤
                                                         NativeTransport ─ C ABI ─ Swift CKSyncEngine
```

* **Outbox.** `Store::replace_documents` and `set_setting` queue the upload intent in the *same
  SAVEPOINT* as the write (`src/store/sync/track.rs`). A change can never commit without it, and a crash
  right after a save still uploads after restart. Rows are projected to sync entities first
  (`src/sync/record/project/`): alert runtime fields, per-Mac layout fields and snapshot consent are
  dropped, drawings are split out of layouts. That equality is what makes the alert engine's
  once-a-second rewrite and the apply of a remote change queue nothing.
* **Core** (`src/sync/engine/core.rs`) has no threads or network. It stages due outbox entries in bounded
  batches tagged with the account they belong to, clears an entry only when the cloud accepted
  that exact `seq`, retries with backoff per failure kind (honouring server retry-after), and
  saves the engine checkpoint only after a fetched batch was applied.
  A custom zone saves a batch whole, so one failing record fails the rest with
  `batchRequestFailed`: those are sent again, with nothing shown. A change blocked as too large is
  tried once more by each new app version.
* **Apply** (`src/sync/engine/apply/`, one file per record kind) writes one fetched batch in one transaction. Each remote row is
  checked against this version's own model first; a table holding a row this version cannot read
  is never rewritten; what cannot be applied is kept in `sync_inbox`, never dropped.
  A batch that cannot be saved at all (a full disk, a locked or damaged database) is **not
  acknowledged**: the host keeps it, shows the error, retries it after a growing pause (up to a minute),
  and holds every later batch behind it, so the engine checkpoint never moves past data this Mac does not
  have and an older batch is never applied after a newer one. After a relaunch nothing was saved, so
  iCloud sends it again.

  Database failures are not swallowed. The core reports them as `ErrorKind::Storage` ("This Mac could not
  save sync data"; each clears when the same operation next works): a checkpoint that cannot be saved is
  kept and retried; fetched data that cannot be set aside in the inbox holds the checkpoint for the rest
  of the session, so it is fetched again on the next launch; an unreadable outbox is an error, not an
  empty queue. The host acts on a user's choice (turn off, agree to an account, categories, switching
  accounts, deleting iCloud data) only after it was written, and says why when it was not. Upload
  acknowledgements and retry bookkeeping stay best effort: the entry remains queued and is sent again.
* **Bridge** (`native/swift`, `src/sync/transport/native/mod.rs`) moves records between `CKSyncEngine` and the
  core as JSON over a four-function C interface. It never throws across the boundary and refuses
  to stage data for any account other than the one the data is bound to.
* **Linking.** `build.rs` compiles the Swift only with `--features icloud` and only for macOS
  targets, and links it into the `degenview` binary alone. No file is added to the bundle, so
  the updater's bundle checks are unchanged, and the alert agent never links Swift.

### SQLite tables

`sync_state` (singleton: device identity, account binding, engine checkpoint, category switches),
`sync_entity` (per-entity revision, last-synced hash, CloudKit change tag and server time, tombstone),
`sync_outbox`, `sync_inbox`, `sync_conflict`, `sync_device`, `price_alert_local` (per-Mac
"watch here" flag), `paper_account_local` (which Mac runs each paper account; absent means this
one). `sync_state.id_tag`, `sync_entity.local_hash` and the `server_modified_ms` of `sync_entity`
and `sync_inbox` are added to older databases by a guarded `ALTER`. All are created by one
idempotent `create_sync_schema`; older builds ignore them, and `reconcile_stored` finds changes an older build (or an older alert agent) made: when
sync starts, every five minutes and on **Sync Now**.

### Record schema

Private database, zone `DegenViewZone`, **one record type `DegenViewSyncRecord`** so new kinds of
entity never need a manual schema deploy. `recordName = <kind>.<id>`, deterministic from the
entity's identity, so repeated uploads and downloads hit the same record. Plain fields:
`schemaVersion`, `entityType`, `revision`, `originDevice`, `payloadSize`. Encrypted
(`encryptedValues`): `payload` (JSON), `modifiedAtMs`. A Mac that saves over a cloud
version it conflicted with numbers its save above that version's `revision`, because a Mac holding
the higher number discards a lower one as stale. That also holds for a record deleted and uploaded
again, which starts from a lower number than a Mac that missed the delete may hold: that Mac keeps
its own version until it next changes the item. A record this build cannot read when it
arrives (a kind it does not know, `unknown_type`, or a schema above its own, `newer_schema`) is kept
untouched in the inbox. An update that teaches it to read the record applies it: `apply_batch` looks at
those entries again on every apply, and a launch with any waiting (after the first sync) asks for one
empty apply, so nothing waits for new changes. A record that passes validation but makes no row
this build can read (`invalid`: often a newer build's value under the same schema number, such as a
data source this one lacks) is kept too, and looked at once by each later version
(`sync.invalid_seen_by`). A newer copy of any record replaces what was kept of it, and before any
retry a kept record is dropped if this Mac and iCloud have agreed on that entity since it arrived
(`sync_entity.cloud_modified_ms` past its `received_ms`), so nothing replaced comes back. Revision
numbers do not decide this: a local edit raises them before anything is sent.
A *deletion* is kept just as carefully: when iCloud deletes a record this version set aside, the copy
is removed by name even though the kind cannot be parsed (and during the first-sync wait, a copy held
as `initial_pending` goes too), so an update cannot bring a deleted record back. A deletion that
cannot be applied because its table holds a row this version cannot read is filed as `delete_pending`
(empty payload, the name only) and carried out by the first apply that can write the table; a record
filed as `local_unreadable` is retried the same way. Not covered: a deletion that arrives *before* the
record it deletes. What it still cannot read stays put, byte for byte. See
[Newer versions](#newer-versions). A payload over ~900 KB as written (in practice a long paper-trading
history) is deflated behind a `DVZ1` marker (`record::to_wire` / `from_wire`, applied in the core's
`build` and `RawRecord::into_record`, so nothing else sees the difference); a paper account
built by the real engine shrinks about 30 times. A payload that is still over ~900 KB deflated is blocked and
reported (asset upload is not implemented). A deflated record cannot unpack past 24 MB.

### Identity

Entity ids are nanosecond timestamps (watchlists, layouts, templates, alerts) or random 128-bit
(scripts), so they do not collide across Macs. Chart ids are stable inside a layout. A chart's own
drawing is keyed `layout.chart.drawing`, and its id is random, between 2^24 and 3 × 2^30
(`model::drawings::own`), unique per chart across the markets it showed (a drawing names its market
inside its body, `{"Shape": {"market": "BINANCE:BTCUSDT", "since": 2, …}}`). Each Mac's Favorites
list has a different local id, so it syncs as the singleton `watchlist.favorites` and keeps its own
id.

**Counted drawing ids (builds up to 0.6.0-rc.58).** Those gave a new drawing the highest id the
chart held plus one, so two Macs could draw under one record name, and a deleted drawing's name
could be used again. Their records and layouts are read as they are. What still happens with them:

* Two Macs that have not synced yet give different drawings one id: the local one is renumbered so
  both survive. So is an unsaved local drawing whose id another arrives with (`separate_ids`, in the
  tab's merge of an adopted layout).
* A name used again counts its changes from one. Versions are ordered by the server's time, so a
  Mac holding the earlier drawing under it takes the new one.

## Pictures

An Image drawing names its picture by the sha256 of the stored bytes and carries nothing else, so the
drawing record stays small and a layout never embeds pixels. The picture is its own record
(`EntityKind::DrawingAsset`, prefix `drawingasset`, category Layouts, table `drawing_asset`),
`{ id, mime, width, height, data }` with the bytes base64 in `data`.

* **Limits.** A stored picture is at most 600 000 bytes (`annotation::ingest` re-encodes and shrinks until it
  fits), so its record stays under `MAX_PAYLOAD_BYTES` (900 000) after base64. No `CKAsset` is used.
* **Validation** (`sync/record/validate/`): a record is accepted only if its name is 64 lower-case hex
  digits, the mime is PNG or JPEG, the bytes are within the limit, start with that format's signature
  and hash to the name. A record that is anything else is refused, not stored.
* **Merge.** A picture is immutable (its name is its hash), so there is nothing to merge: last writer
  wins is moot, and a copy that arrives is the copy. It is reconciled by name only; the picture table is
  not read for fingerprints.
* **Order.** A drawing may arrive before its picture. It is stored as usual and paints a placeholder
  ("Image unavailable (waiting to sync)") until the picture arrives, which the host asks the store for
  every two seconds while it is visible.
* **No deletion.** A picture is never deleted or tombstoned, locally or remotely: layouts sync but tab
  sessions do not, so one Mac cannot know another still draws a picture, and a remote delete is ignored
  (and the row sent again). Deleting a drawing, undo, replace and deleting a layout all leave the
  picture. Cost: at most 600 kB per distinct picture, for good. A scan across devices before deleting is
  the way to fix this; it is not built.
* **What uses a picture:** Image drawings, and the author's picture on a fetched Post card (named in
  its preview). The same rules apply to both: stored once by hash, synced as their own record, never
  deleted.
* **Writes** go through `Store::put_asset` (idempotent, one outbox entry in its own savepoint); a picture
  that arrived from iCloud is written with `put_asset_from_cloud` (no entry back).

Tested on `MockCloud` (`sync/tests/asset.rs`: upload, a second device receiving it, a picture arriving
after its drawing, a remote delete, a layout that stops using a picture, and all twelve text, note and
content drawings reaching the other Mac exactly as drawn; `sync/record/validate/tests.rs`: damaged and oversize
records). Not verified: a real CloudKit transfer of a
picture, and a record near the size limit.

## Shared drawings

A drawing that is not tied to one chart is its own row in `synced_drawing` and its own record
(`EntityKind::SyncedDrawing`, prefix `syncdrawing`, category Layouts):
`{ id, scope, market, z, drawing }`, `scope` being `"global"` or `{"layout": id}`
(`model::drawings::synced`). The id is random, from 2^32 up, so it never meets a chart's own ids.

* **Rows one at a time.** Store and apply read and write single rows. A row a newer version wrote
  (a scope this one does not know) is not shown, not written over, and blocks no other row; a record
  like it waits in the inbox.
* **Merge.** The later edit wins; an edit beats a delete.
* **Layouts.** Deleting a layout removes what is shared within it, on every Mac. A layout that comes
  back because it was edited brings them back. A drawing for a layout this Mac does not hold yet is
  stored and waits.
* **Deletes are not held** for confirmation however many go at once (removing every drawing is an
  ordinary action), except those that go with layouts whose delete is held.
* **Older builds** keep the records in their inbox and do not show the drawings.

Tested on `MockCloud` (`sync/tests/synced.rs`). Not verified: a real CloudKit round trip.

## Newer versions

What an older build does with data a newer one wrote, and the rules a change has to follow so that
stays safe. (Read from the code; it has not been tried between two real builds.)

| A newer build writes | An older build |
|---|---|
| A new drawing tool (a new `Geometry` variant in the existing drawing record, same schema number) | Accepts the record and stores it. The drawing decodes as `Drawing::Unreadable`: it is not drawn, selected or edited, is listed in the Object tree as "From a newer version" (deletable, nothing else), and is written back and synced byte for byte. |
| A new field on an existing tool, marked `"since": N` above the older build's `DRAWING_FORMAT` | The same: kept whole as `Unreadable`, never re-saved without the field. |
| Drawings that name their market (`"market"`, `"since": 2`; every drawing from this version on) | The same: every such drawing is kept whole as `Unreadable`, so the build shows no drawing of this layout until it is updated, and never strips the market. |
| A drawing on an indicator's pane (`filing.pane`, `"since": 4`) | Kept whole as `Unreadable`: not drawn until the app is updated, so a pane value is never shown as a price. Other drawings are unchanged. |
| A drawing with a name or in a group (`"filing"`, `"since": 3`) | Kept whole as `Unreadable`: that drawing is not drawn until the app is updated. Drawings never named or grouped stay `"since": 2` and show as before. |
| A new field on an existing tool **without** the marker | The older build decodes the drawing, ignores the field and re-saves it without it, and the stripped copy syncs back over the newer one. Not allowed: see the rule below. |
| A new kind of paper journal note (`order_retired`, `position_retired`, `order_resized`, `position_resized`: [currency and contract size checks](architecture/runtime.md)) | The paper account holding it does not decode there, so the record is kept in the inbox as `invalid` and the mirror stays as it was until the app is updated. A downgrade on the same Mac cannot read paper trading at all. |
| A sound on a price alert (`sound_choice`, [alert sounds](../assets/sounds/README.md)) | The older build does not know the field: it reads the alert as silent and its next upload of that alert carries no `sound_choice`, which every other Mac then applies, because a definition is what the cloud holds. Downgrading one Mac and editing any alert there turns the sound off on **every** Mac until an upgraded build saves that alert again. Nothing else is lost. No `"since"` marker exists for alerts, so this is accepted, like the compared markets of a layout. |
| Text saved with a drawing template (`text`) | The older build does not know the field. Any template it saves, renames or deletes rewrites the whole table without it, and every template that had text is uploaded without, so it is gone on **every** Mac until each is saved again. Styles and names are kept, and so is the text of the drawings themselves: a template that lost its text applies only its style. The field is left out of the row of a tool without text. No `"since"` marker exists for templates, so this is accepted, like the sound of an alert. |
| A market on a venue the older build lacks, in a watchlist, price alert, portfolio or paper account | The record from iCloud is kept in the inbox as `invalid` and applied after an update. A **downgrade on the same Mac** cannot read that whole table (`documents_strict`): for watchlists, none of the lists, and nothing is overwritten. Every venue added has this effect. |
| A currency the older build lacks (`cad`) on a portfolio or a transaction | The same as a venue it lacks: the record is kept in the inbox as `invalid`, and a downgrade on the same Mac cannot read portfolios. |
| A market of the user's own data (`CUSTOM:CODE`, [custom data](custom-data.md)) | As for any venue it lacks, above. A current build on another Mac reads it and says "No series of this name is set up on this computer": data sources and their observations never sync, so one code can name different data on two Macs. |
| A new record kind (as pictures were), or a higher `SCHEMA_VERSION` | Kept in the inbox, applied by the first launch that reads it (see above). |
| A new tool, magnet or cursor value in `drawing.prefs` (and the values-tooltip switch) | That one option falls back to its default; the others are kept. (A save writes only the options changed, so what this build cannot read stays stored.) An older build that re-saves the setting leaves out the `cursor` it does not know, and that copy syncs back. |
| A default style (`drawing.defaults`) or a template for a new tool | **Not read at all**: both are read whole, so one entry for a tool this build lacks leaves them unreadable. The build then refuses to change defaults or templates ("Default styles could not be read ...") and leaves them as written. Drawings are unaffected. Every new tool has this effect, once a default or a template is saved for it. |

Groups have no record of their own. Every drawing record carries the claims about its groups, and
records are last-writer-wins one by one, so a merge can leave drawings disagreeing. Which claim
counts is the one with the highest `rev` ([Object tree](chart-context-menu.md#groups)); every Mac
holding the same records reads the same groups.

The rule: **a new tool is a new `Geometry` variant. A change to an existing tool's stored form that an
older build would lose (a new field it ignores) must write `"since": N` in the drawing's body, with
`DRAWING_FORMAT` in `model/drawings/mod.rs` raised to N.** A field that only some drawings use can be left
out of the row while it holds its default (as the style fields are) and needs no marker until it is
set. Nothing tells a person on the older build that a drawing is hidden except the Object tree row;
a count elsewhere would be easy to add.

A chart's compared markets (`overlays` in the layout's chart rows, [chart overlays](chart-overlays.md))
are the same: no marker, dropped by an older build that re-saves the layout, which makes a "conflict
from" copy. The field is left out of a row while it is empty, so a layout that compares nothing is
unchanged for older builds.

So are the chart grid's sizes (`sizes` in a layout, `width` and `heights` in a column): an even grid
writes none, and an older build that re-saves a resized layout makes it even again.

Sync symbol (`sync.symbol`, written only while on) is dropped the same way.

A watchlist's extended hours column and its sort are not entries of `display.columns` or
`display.sort`, which an older build decodes strictly (it would refuse every list). They are
`display.shows_extended_hours` and `display.extended_hours_ascending`, written only while in use; an
older build skips them and turns the column off when it re-saves that list. A new watchlist column or
sort key has to be stored the same way.

A watchlist's symbol display choice (company name vs. ticker symbol) lives in its own synced setting
(`watchlist.symbolDisplay`, under Watchlists with `ThreeWay` merge), not in the `watchlist` table's
JSON, so an older build that re-saves watchlists on launch never strips it.

A chart's own timeframe (`timeframe` in a chart row, `sync.timeframe` false) is also dropped by an
older build. The newer build that wrote it restores it, in what the app reads, from its local
`chart.keptTimeframes` record, also when the stripped copy arrived from another Mac. The stored and
synced row stays as it arrived until the app next saves layouts ([linked charts](chart-sync.md#timeframes)).

A chart's countdown to the bar's close (`canvas.bar_countdown`, [chart canvas](chart-canvas.md)) is
written only while it is off. A build that predates it drops the key when it re-saves the layout, which
turns the countdown back on and, by changing `layout_structure_hash`, can make a "conflict from" copy.
The default is part of the format: changing it later would silently change every row that has no key.
The last price's label and line (`canvas.last_price_label`, `canvas.last_price_line`) are stored the same way.

A chart's price-scale mode (`scale_mode` in the layout's chart rows) is not a drawing field and has no
such marker. A layout field an older build does not know is dropped when that build re-saves the
layout, which changes `layout_structure_hash` and can make a "conflict from" copy. The mode is written
next to the `log_scale` switch older builds require, so those builds still decode the layout and keep
a logarithmic chart logarithmic; a Percent or Indexed chart opens as Regular there. See
[price scale modes](price-scale.md).

## Portfolios and paper trading

**Ids.** Portfolios, transactions and everything in a paper account are numbered 1, 2, 3… by each
Mac on its own, so every Mac has a "portfolio 1" and an "order 1". Nothing local is renumbered.
At the sync boundary a counter id below 2^24 is tagged with a random 31-bit number stored once in
`sync_state.id_tag` (`2^55 | tag << 24 | id`), and the tag is stripped again when this database's
own record comes back (`src/sync/record/ids.rs`, a pure function with no table to lose). Ids at or above
2^24 (nanosecond ids, other Macs' tagged ids) pass through. The engines mint counters from ids
below 2^24 only, so a record that arrived from another Mac never moves the counter into the shared
range. Portfolio cards in layouts and watchlists (`card.portfolio_id` and the `portfolio:<kind>:<id>`
key) are translated the same way, so a card follows its portfolio and never points at a different
one on another Mac.

**Portfolios.** A portfolio and each transaction are their own record, merged by last writer, so
adding or editing transactions on two Macs merges. A deleted portfolio takes its transactions with
it unless the portfolio was edited here, or a transaction was added or changed here that iCloud
has not confirmed yet or that this Mac uploaded in the last 30 seconds (edit beats delete, and it
keeps its ledger). Older transactions go with the portfolio. A transaction whose portfolio has not
arrived waits in the inbox as `orphan`. A transaction or layout drawing that goes with its deleted
portfolio or layout here while iCloud still holds it (the Mac that deleted the parent did not have
it, or its upload was still on the way) is kept there the same way: the parent's return brings it
back, and the record's own deletion drops the copy. So does a catch-up from scratch that no longer
lists the record.

A merged ledger can be impossible: a sale whose purchase has not arrived, or a purchase deleted
elsewhere that a sale needs. Each batch is checked once per portfolio with the portfolio screen's
own accounting (`portfolio_accounting::holdings`). A transaction that would break it is **held in
the inbox** as `ledger_invalid` with a notice, and tried again whenever more arrives (the notice
closes by itself once the transaction applies, which is routine during a large import that arrives
in several batches); a delete that would break it is not applied and the transaction goes back to iCloud. The
order records arrive in does not matter. Valuation history after any changed transaction is
dropped and marked stale so it is rebuilt.

**Paper accounts: one active Mac.** An account is a live state machine (working orders fill from
quotes), so it is never merged field by field. The Mac that last placed or changed an order
**owns** it (`owner` in the bundle) and is the only one that fills its working orders; the others
show a mirror and `PaperHost` skips those accounts when quotes arrive. Acting on a mirrored
account (placing, cancelling or modifying an order, changing settings, resetting, deleting) takes
it over in the same save. A burst of fills uploads once, five seconds after the first change.
If both Macs changed an account before seeing each other, the later edit keeps the account and the
other version survives whole as a **paused copy** (`Name (conflict from <Mac> <date>)`) with ids
of its own and no owner, so nothing runs it until the user acts on it.

An account whose bundle is over ~900 KB as written is deflated to fit one record. Measured with
round trips made by the engine (a limit buy and a limit sell, both filled), one round trip is about
9.2 KB as written and 0.3 KB deflated, growing linearly (checked to 400 round trips, 800 fills). The
24 MB unpack limit therefore binds first, at about 2,600 round trips (some 5,000 fills); the 900 KB
wire limit would come at about 7,600. One that is still too large is blocked (the "too large" notice
applies) and stays on its Mac, and multi-record accounts are future work. A mirror shows the account as of the owner's last upload.

## Merge rules

Every rule is symmetric (merge(a, b) = merge(b, a)), so two Macs resolving the same conflict
converge. Randomized tests exercise this. Ordering ties break on `(revision, edit time, device id)`.

Which of two versions of a record iCloud saved last is told by the time its server saved each
(`CKRecord.modificationDate`, passed by the bridge as `server_modified_ms`), not by revision: a
record deleted and uploaded again counts its revisions from the start, below what a Mac that missed
the deletion holds. Server times are only ever compared with each other, never with a Mac's clock.

* A record saved before the version this Mac holds, or before one waiting in `sync_inbox`, is a
  late copy (`Store::is_late_copy`). So is the last version this Mac held of something deleted, or
  one before it (below). It is dropped before anything else looks at it: it is no edit
  that could withdraw a queued delete, nothing to merge a waiting edit with and nothing to replace
  what waits. An upload's answer that arrives that late is not recorded either; the entry is sent
  again.
* A save with the content already held still moves the held change tag and time on (changed, then
  changed back), or a copy from in between would pass for newer.
* Otherwise a record meeting a copy nobody has edited here replaces it
  (`EntityMeta::holds_newer`).
* Builds before server times were kept stored the change tag only. It carries the time, which is
  read from it when sync starts (`Store::date_cloud_versions`, `dv_sync_server_modified`).

A conflict between two real edits is still decided as the table below says.

| Entity | Rule |
| --- | --- |
| Watchlist | three-way: a market is its `InstrumentId::key` (`BTC` and `btcusdt` on Binance are one market), so the same market added on two Macs is one row; edit beats delete; order follows whichever side reordered; concurrent inserts ordered by key; a list holding a row this build does not know (a newer shape) is rejected into the inbox rather than merged, and a list stays within the shared 5,000-row / 200-character bounds |
| Layout | revision-aware; if only cosmetic fields differ, last writer; if charts/columns differ, the loser is kept as a copy named `Name (conflict from <Mac> <date>)` |
| Drawing | per record last writer; a delete never touches other drawings (stacking order is deliberately **not** synced: it would make one deletion look like an edit of every later drawing) |
| Pine script | the loser always survives as a conflict-copy script; text being typed is never overwritten (the update waits until it is saved); a name taken here is suffixed and the suffix is not uploaded |
| Portfolio, transaction | last writer; a change that would make the ledger impossible is held (see above) |
| Paper account | the changed side wins; both changed: later edit keeps the account, the other becomes a paused copy |
| Templates, editor and app themes, alerts, scalar settings | last writer |
| Object-valued settings | per key three-way |

### Deletion

A delete leaves a tombstone (`sync_entity.deleted`, a small metadata row), so a Mac that was
offline cannot resurrect the item: it learns of the deletion when it returns. Tombstones are not
purged in this version; they cost a few bytes each, and compacting them safely needs the device
list that is not built yet.

A tombstone keeps when iCloud saved the last version held here, and with it a late copy of that
version, or of an older one, is told from an item uploaded again, which is always saved later. The
time is forgotten where the item may still be in iCloud:

* when a catch-up from scratch starts, which lists what is there;
* when the deletion may be older than the version held. A deletion carries no time, and one from a
  fetch that was out while an upload was answered can be from before it (`SyncCore::answered`).

A version this Mac never saw, saved between the one it held and the deletion, still passes for new,
and so does a late copy that arrives after an edit here has beaten a delete and before the item is
uploaded again. A record waiting in `sync_inbox` was judged when it arrived and is not judged by the
tombstone when it is applied: a transaction or drawing that went with its portfolio or layout is
still in iCloud.

**Edit beats delete**: if the stale Mac changed the item, the item comes back everywhere, and a
layout brings its drawings back with it. Deleting at least five items and over half of a kind in
one write is *held* for explicit confirmation instead of propagating.

The rule holds for a delete still queued on this Mac too:

* A delete is sent only after a fetch asked for *after* it was queued has been applied, with no
  other fetch still unanswered, so an edit made elsewhere is seen first. The queue asks for that
  fetch itself. Each `fetch` carries an id that its answer returns, so a late answer from before
  an account change, a new engine or the delete does not count. A checkpoint the replaced engine
  reports is not saved. Uploads still on their way when the
  core stops waiting for them (a new engine, an account change) get new queue positions, so a late
  answer cannot be taken for the next send's.
* Another Mac's deletion of the same item, applied while the delete waits, gives it a new queue
  position. It is sent after one more fetch, so something uploaded again in between is kept.
* Only a fetch that succeeded counts. The bridge reports `fetch_complete` after `fetchChanges`
  returns without an error, not on `didFetchChanges`, which `CKSyncEngine` also sends for a failed
  fetch. A failed one is `fetch_error`, apart from every other error. While no fetch succeeds,
  deletes stay queued and a Mac that has not joined is not asked to; uploads go on. Settings shows
  the error for a cause that cannot pass by itself at once, and for others (not a lost network,
  which reads "Waiting for the network") after three failures in a row.
* The engine fetches every zone of the database. The bridge takes records and deletions from its
  own zone only.
* A fetched record that this Mac has a delete queued for is compared with what was last synced.
  Unchanged, the delete stands (a catch-up from scratch hands back records nobody touched).
  Changed, or written by a newer version, the delete is withdrawn and the record applied.
* A layout brought back this way also brings back its drawings, and a portfolio its transactions.
  This Mac no longer holds them, so it drops their deletes and fetches everything again from the
  start. That fetch stays owed (`sync.refetch`, with `sync.revived_portfolios` naming the
  portfolios) until it has been applied, across quits, and no delete is sent meanwhile. A drawing
  or transaction deleted on its own just before its layout or portfolio comes back with it; a
  transaction deleted after the portfolio is back stays deleted (`sync.revived_deletes`). A
  drawing or transaction edit alone does not bring back a deleted layout or portfolio.
* If a delete that was already on its way is confirmed for something that is back, it is uploaded
  again.

iCloud does not replay old deletions to a device whose checkpoint is too old. So a Mac whose
checkpoint expired, or that has not fetched for 60 days, starts from scratch, and once that
catch-up succeeds, anything it holds that iCloud no longer lists is treated as deleted elsewhere
(removed if unedited, kept and uploaded again if edited). If that would remove more than 20 items
and over a quarter of what is synced, it removes nothing and says so: that looks like a problem,
not a clean-up.

A catch-up keeps everything this Mac knows iCloud holds: what a fetch listed, what this Mac's own
upload put there, and what a refused upload returned. An upload made during a catch-up is not
necessarily listed by any fetch. The catch-up is owed (`sync.refetch`, as above) until its removals
are applied, so after a quit it starts over, and no delete is sent meanwhile.
What to remove is worked out only once everything fetched before it is applied, and an upload
confirmed while a removal waits to be applied keeps the item. Nothing from an engine being replaced
counts as listed.

### Alerts

Only the **definition** syncs (condition, asset, frequency, note, webhook endpoint ids, sound,
paused or active). Armed state, previous value, triggered state, history and health never do, so firing
never uploads. Remote changes reach the alert owner (the app or the background agent) through the
same command queue as the UI, never a table write the owner would overwrite. An alert that
arrives from another Mac starts **switched off** on this one (`price_alert_local`), so one alert
notifies from one Mac; the Alerts window offers *Watch on This Mac* / *Stop Watching on This Mac*.
Switching it on re-baselines it so it cannot fire from a stale comparison. Webhook endpoints do
not sync, so a synced alert's endpoint ids simply have no target on another Mac. The sound an
alert plays (`sound_choice`: which one and how often, absent for none) syncs with it, and plays on
whichever Mac watches the alert.

When two Macs upload before either has fetched, the cloud refuses the second upload. For
watchlists, settings, layouts, scripts and paper accounts that refusal is not resolved by saving the
newer edit over the other: the cloud's version goes to the same merge as a fetched one, the edit
stays queued, and the result uploads once it has been applied (five attempts at most, then the newer
side is kept). Drawings, templates, alerts, portfolios and transactions are last-writer-wins, so for
them saving the newer edit is the merge.

## First sync and accounts

1. The user turns sync on; an Apple Account must be signed in. Nothing is read or sent until the
   user agrees to use that account.
2. The first fetch is **held in the inbox** and summarised ("iCloud has 12 watchlists… this Mac
   has…"). The user chooses **Merge** (everything from both), **Use iCloud's data** (this Mac's
   watchlists, layouts and templates are replaced after a recoverable database copy is saved in
   `SyncBackups/`; scripts, alerts, portfolios and paper accounts are always merged) or **Don't sync**. An empty iCloud never
   deletes local data. The step is idempotent after an interruption.
3. Uploads begin only after that step.

*Use iCloud's data*, and the account-change choices that reset or replace data, are each one database
change: clearing this Mac's collections, resetting the sync tables, applying iCloud's records and
binding the account commit together or not at all (the file copy in `SyncBackups/` is made first and
stays either way). Script files are the exception: they cannot join the database change. A script
conflict therefore saves the losing version as a copy *first*, under an id derived from its contents,
and fails the batch if it cannot; the same batch applied again finds that copy instead of making a
second one, and the winner is only written after the loser is safe. A failure after a script file was
deleted or written is repaired by the same replay (the operations are idempotent); a full
prepare/commit/finalize journal for script files is not built.

A database is bound to one account (a hash, never the identifier). If a different Apple Account is
signed in, sync **pauses with nothing uploaded** and the user chooses: keep local only, use that
account's data (copy saved first), or merge. Signing out only waits. Staging carries the bound
account's hash and the bridge refuses a mismatch. A database copied to another Mac (Migration Assistant, a restored
backup) is noticed when the app starts, before anything loads it, and again before the sync worker
starts: it gets a new device identity, no engine checkpoint, a new id tag, and it asks the first-sync
question again. The counter ids it holds (portfolios, transactions, paper accounts, and the cards in
layouts and watchlists that point at them) are rewritten to the form the old tag gave them in iCloud
(`store::identity`), so they stay the same records on both Macs and the two never mint the same ids
(one savepoint: all or nothing). If this Mac's hardware identifier cannot be read, nothing is compared
(a failed `ioreg` must not look like a new Mac); an identifier stored from the computer's name
(`name:` prefix) is replaced by the real one without a new device. A paper account that the copy
was running now names another Mac, so it waits for the user to take it over. Not verified on two real
Macs; open tabs' portfolio cards may fall back to All Portfolios after the move. *Delete my iCloud data* is a separate, typed-confirmation action that only
targets the bound account and forgets the binding only after iCloud confirms; other Macs pause and
offer to upload again. The question is kept (`sync.cloud_data_deleted`) until answered, because
iCloud reports a deleted zone only once per checkpoint, and a catch-up from scratch in progress is
dropped: an empty zone is not every item deleted one by one. A joined Mac whose upload finds no zone
fetches first, which may bring a deletion or an encrypted-data reset it had not heard. Then, if it
still counts items as confirmed in iCloud, the data was deleted and it pauses with the same question
(this covers a Mac that already fetched past the news); otherwise the zone is made. A fetch or an
error reporting the zone missing is judged the same way at once. Zone changes are sent as soon as
they are asked for, dropped whatever comes of it, and one found in the engine's saved state at start
is dropped too: carried out later, it would remake deleted data, or delete it.

Data deleted and then uploaded again before a Mac looks. On CloudKit such a Mac is told nothing of
the deletion and is only listed the new records, so on its own it would see ordinary changes, and a
catch-up from scratch (60 days away, or an expired checkpoint) would remove what the new data lacks.
The data therefore carries an identity: one record, `setting.sync.dataset` (`DATASET_RECORD`), whose
payload is `{"id": ...}`. A Mac that is joined and has no `sync_state.dataset_id` uploads one after a
fetch has completed (`dataset_change`, staged under the reserved `DATASET_SEQ`, create-only, so two
Macs that make one at once end with the first: the other gets a conflict and adopts that id). A Mac
that finds a marker adopts its id when it has none; when it knew another id it pauses with the
"iCloud data was deleted" question (`pause_for_deleted_data`) and removes nothing, and what the rest of that
fetch brings is dropped (every batch that arrives while the question is open). Answering "upload again" clears the id (`reset_sync_data`), so the Mac takes up
whatever is there and makes a marker if there is none; "Use iCloud's data" does the same. A reset of
encrypted data also clears the id: what is uploaded after it is new data.

The marker is not an item: it is taken out of a fetch before the items are applied, its deletion is
ignored, and an older version keeps it as one unreadable inbox row that is not counted as needing
attention. It needs no CloudKit schema change. No marker is no evidence, since data uploaded by a
version without markers has none: such a re-upload, onto a Mac that has an id, is not noticed (test
`data_uploaded_again_by_a_version_without_ids_is_not_noticed`), and when a Mac of a newer version later
makes a marker for that data, the Mac that knew an older id is asked then. Records of that data
that arrive in a batch before the marker's are applied as ordinary changes. A database with no id yet does not
pause on a missing marker either; it makes one.

## Privacy

Data is stored in the user's **private** CloudKit database; the public database is never used.
Payload content uses `CKRecord.encryptedValues`. Record names, entity types, sizes and timestamps
are visible to Apple. Do not claim more than Apple documents for `encryptedValues` (the app makes
no end-to-end claim), and tell users that Pine scripts sync as written, so secrets pasted into
them sync too. Webhook secrets, API keys and MCP credentials are never in a synced record.

## One-time Apple Developer setup

Needed once, by the account holder, before a build can use iCloud:

1. Identifiers → `es.nico.degenview`: enable **iCloud (CloudKit)** and **Push Notifications**.
2. Create the container `iCloud.es.nico.degenview` and assign it to the App ID.
3. Regenerate the **Developer ID provisioning profile** for the app; base64 it into the
   `MACOS_PROFILE_APP` secret. The helper's profile is unchanged (it has no iCloud).
4. For development: an Apple Development certificate and a Mac Development profile (register the
   test Macs) that includes iCloud. Development-signed builds use CloudKit's **Development**
   environment.
5. Run a development-signed build once so CloudKit creates `DegenViewSyncRecord` in the
   Development environment, check the fields in the CloudKit Dashboard, then **Deploy Schema
   Changes to Production**. Repeat after any schema change. Production data is not recoverable
   from a missed deploy, so do this before every release that touches the record.
6. Check it: `tools/check-cloudkit-schema.sh` exports the Development and Production schemas with
   `xcrun cktool`, fails if Production lacks `DegenViewSyncRecord` or one of the five plain fields the
   bridge writes (`schemaVersion`, `entityType`, `revision`, `originDevice`, `payloadSize`; the
   payload and `modifiedAtMs` are encrypted values with no schema entry), and fails if the two
   schemas differ. It needs a CloudKit management token saved once with `xcrun cktool save-token`
   (CloudKit Dashboard, Settings, Tokens & Keys). Run it before every release and after every deploy.
   Without a token, a Production build that uploads a field that was never deployed has every upload
   of that field refused, so also keep an eye on the "Something went wrong syncing" status after the
   first release build is installed.

## Build and release

```
DEGENVIEW_ICLOUD=1 ./tools/bundle.sh          # + the usual DEGENVIEW_CODESIGN_IDENTITY, … variables
tools/verify-icloud.sh target/DegenView.app Production
```

`DEGENVIEW_ICLOUD=1` builds with `--features icloud`, signs the *app* (never the helper) with
`tools/entitlements-app.plist`, and runs `tools/verify-icloud.sh`, which checks the app's
entitlements, the container and environment, that the embedded profile grants them, that the
helper has none, and that no library or machine-specific path was bundled. Without the variable
nothing changes: no Swift is compiled and the entitlements stay as before. The Release workflow
passes the variable when the repository variable `DEGENVIEW_ICLOUD` is `1`; set it only after the
profile above is in `MACOS_PROFILE_APP`. A signed build whose profile does not grant its
entitlements is **killed by macOS at launch**, so ship the first iCloud build as a hyphenated
prerelease (the updater ignores those) and install it on a clean Mac first.

At run time the app reads its own signature before touching CloudKit (calling CloudKit without
the entitlement raises an exception Swift cannot catch): a release build must be signed for
**Production** and a debug build for **Development**; any other combination is "unavailable".
Without `--features icloud` the Settings page is hidden.

## Tests

* Automated, no Apple account needed: `cargo test` (outbox atomicity, echo-proofing, coalescing,
  mass-delete hold, merge convergence over randomized edits, core retry/backoff/state machine,
  two-Mac convergence through a mock cloud, first-sync and account-change flows, crash recovery at
  six points, portfolios and paper accounts across two Macs with colliding small ids, the wire format against a fake bridge, host end to end with real worker threads).
  `cargo build --features icloud` (macOS) additionally compiles and links the Swift bridge.
* Random, three Macs (`src/sync/tests/fuzz.rs`): edits, deletes, offline spells and faults against
  the mock cloud, then the Macs must agree and no delete may have taken a version its Mac never had
  on screen. `cargo test` runs ten seeds each of lists, layouts and portfolios. A long run takes
  `SYNC_FUZZ_SEEDS` and `SYNC_FUZZ_KIND` (`lists`, `layouts` or `portfolios`):
  `SYNC_FUZZ_SEEDS=3000 cargo test -p degenview --lib long_random_sync -- --ignored`.
* Manual, two Macs on one Apple Account and a second Apple Account, with a Development-signed
  build, then a notarized Developer ID build: **A** enable on Mac 1 then join from Mac 2 (merge and
  use-iCloud); **B** concurrent edits to a watchlist, a layout and a script (conflict copies and
  the conflict notice); **C** edit on both while offline, delete versus edit; **D** sign out,
  switch Apple Account, sign back in; **E** turn off and on, delete iCloud data and watch the
  other Mac; **F** a synced alert arrives switched off, the toggle works, delete propagates; an
  autosave-layout drawing edit appears on the other Mac; the alert agent running with the app
  closed. Also: restart, update in place, wake from sleep, network drop.

The results of the manual scenarios live in the
[release checklist](icloud-sync-release-checklist.md), next to each item, not here.

## Performance

Measured in a release build on an Apple Silicon Mac with an in-memory database
(`cargo test --release --lib sync::tests::perf -- --ignored --nocapture`; ignored by default as
timings are machine-specific). The write hook only projects rows whose text changed.

| Operation | Sync off | Sync on | Added |
| --- | --- | --- | --- |
| Save 30 layouts × 20 drawings, nothing changed | 0.55 ms | 0.54 ms | ~0 |
| …one drawing edited | 0.55 ms | 0.79 ms | 0.25 ms |
| Save 20 watchlists × 50 entries, nothing changed | 0.77 ms | 0.74 ms | ~0 |
| Alert engine rewrites 100 alerts (every row's runtime fields differ) | 0.32 ms | 1.54 ms | 1.2 ms, about once a second while alerts run |
| Apply 200 fetched records in one transaction | | 5 ms | |
| Reconcile 30 layouts (600 drawings) + 20 watchlists | | 7 ms | |
| Save a 5,000-transaction ledger, nothing changed | 7.8 ms | 14.6 ms | 6.9 ms |
| Save a paper account with 2,000 fills, nothing changed | 3.0 ms | 16.5 ms | 13.5 ms (the bundle is rebuilt and hashed on every save; a quote only saves while a working order exists for it) |

Nothing here runs on the render thread except the SQLite write hook itself, and no CloudKit call
is ever made from it.

A large library over real CloudKit (Development environment, a Development-signed release build on one Mac Studio): 5,632 records (26 watchlists, 12 layouts with 300 drawings, 80 templates, 60 scripts,
150 alerts, 3 portfolios with 5,000 transactions, one paper account whose journal is 1.6 MB as written).

| Step | Time | CPU (peak / idle) | Memory (peak / idle) |
| --- | --- | --- | --- |
| First upload from the Mac that has the data | 155 s (about 36 records a second) | 64% / 2% | 198 MB / 144 MB |
| Download on a second, empty Mac | 48 s | 40% | 218 MB |
| Apply them (*Use iCloud's data*) | 6 s | 82% | 349 MB peak, 130 MB after |

The paper account uploaded deflated and arrived complete: 2,500 journal rows, the same text. The
upload is limited by CloudKit (batches of about 200 records), not by this app. Not measured: CloudKit operation counts, and a slow or interrupted network.

One slowness this run found is **not** sync's: every frame of the main window reads and parses all saved
layouts (`Workspace::show_toolbar` calls `load_saved_views`). With 8 MB of layouts that takes 60 ms a
frame, and the app sat at 90% CPU with sync off; the author's own layouts (46 KB) cost about 0.3 ms.
It is on `main` too.

## What is not verified

* Whether a **Developer ID** profile can carry `icloud-container-identifiers`, `icloud-services`,
  `icloud-container-environment` and `aps-environment` on macOS, notarize, and launch, and which
  CloudKit environment such a build uses. Forum evidence is old and ambiguous. Prove this with a
  throwaway signed and notarized build before relying on anything else here. If it fails, the
  fallback is fetching with manual CloudKit operations instead of `CKSyncEngine`.
* Whether CloudKit pushes reach the app (winit owns the app delegate). Measured on a Developer ID
  build: rarely. The engine runs with `automaticallySync = false` because, with it on, a covered or
  background app's `fetchChanges()` returns at once without a network call (the engine hands it to
  the system's background scheduler). The worker asks for changes itself every 20 seconds (and
  scans for rows an older build wrote without queuing them every five minutes) and on **Sync Now**,
  so a change reaches a covered window in about 20 seconds. Pushes are not relied on at all.
* Asset (`CKAsset`) upload for records over ~900 KB, and whether assets get the same encryption.
* A send that `CKSyncEngine.sendChanges()` throws before it reports any record (offline, account,
  service, cancellation). The bridge now reports it as `send_error`; the core frees the staged
  entries (they stay in the outbox) and sends again after a pause that grows with each repeat, instead
  of leaving them "in flight" until the next launch. Covered against the test cloud
  (`Fault::SendThrows`); which errors the real engine actually throws, versus handles internally and
  reports per record, has not been observed. Run it against a Development container with the network
  off, a signed-out account and a cancelled send before relying on it.
* Pictures between two real Macs ([Pictures](#pictures)): only `MockCloud` has carried one.
* Behaviour with all windows hidden: remote changes are applied on the app thread while windows
  draw. When it has not ticked for 3 seconds (a covered or hidden window draws nothing) the sync
  worker applies them itself and the app reloads what it holds from the reports on its first frame
  back. Measured with a covered instance: a change arrived within one 20-second poll.

## Known limitations

* The first-time merge replaces only watchlists, layouts and templates in *Use iCloud's data*;
  scripts and alerts always merge.
* A delete reaching iCloud before another Mac's concurrent edit of the same item is seen can still
  lose that edit (CloudKit deletes are unconditional); the delete-after-fetch rule narrows the
  window, it cannot close it.
* A drawing added on one Mac to a layout another Mac deletes at the same time stays in iCloud as a
  record without a layout. Nothing shows it.
* If another Mac deletes a layout while this one has edited it, the layout returns; but a drawing
  deletion that reached this Mac in an earlier batch than the layout deletion has already removed
  that drawing locally.
* No device list, and Macs do not tell each other their names: a conflict copy made from another
  Mac's version says "another Mac", not which one. `sync_device` exists but nothing writes to it, so
  it is a reserved table, not a feature; naming Macs needs a record that carries each Mac's name.
* Webhook endpoints and Pine alert subscriptions are excluded by design.
* A paper account over the limit above (about 5,000 fills) does not sync yet. Two Macs acting on one account within a sync
  interval produce a paused copy rather than a merge. A Mac that made its own default paper account
  and had *used* it (an order, a changed balance) before joining keeps it next to the synced ones;
  an untouched default is dropped at the first-time merge when iCloud has paper accounts. A card
  pointing at a portfolio that has not arrived yet shows All Portfolios until it does.
