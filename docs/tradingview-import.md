# Import from TradingView

Brings layouts, drawings, watchlists and the user's own Pine scripts over from the TradingView
**desktop app** on the same computer, when the person asks. Entry points: the toolbar's layout menu, the new-tab page,
File ▸ Import from TradingView on macOS, and the last step of the Setup Assistant.

## The welcome

The import's first page (`ui::tradingview::welcome`): a moving picture of the move, one card per
kind that was found (how many, how much is in them, the first names), and what the import never
does (`kit::promises`). "Choose What to Import" leads on to choosing. The data is read and its symbols matched behind
it. When there is nothing to read, the page that says why takes its place.

## When the data is read

**Only after the person asked for the import, and never at launch.** Antivirus software flags a
program that opens files in another app's Chromium cache (`Cache/Cache_Data`) unasked: it looks like
what credential and session stealers do. So the app reads TradingView's data (`service::tradingview::scan`,
the only reader; `cache::read` is reached through it) in exactly one place: a `TradingViewImport`
opening, which a click causes (`host::tradingview`, `read`):

| Click | Import starts |
| --- | --- |
| File ▸ Import from TradingView… (macOS), the toolbar's layout menu, the new-tab page's link | `Start::Welcome` (reads behind the welcome) |
| Setup Assistant ▸ Choose What to Import | `Start::Choose` (reads behind the waiting page) |
| Reload, Choose Folder… on the import itself | reads again |

Nothing else reads: not the launch, not a timer, not showing the new-tab page or the layout menu
(they only offer the entry), not the Setup Assistant's survey.

What the app may do on its own is `service::tradingview::installed()`: whether a TradingView data
folder exists on this computer, from one metadata check per candidate path (`Path::is_dir`). It
opens no file and lists no folder (the one listing is on Windows, which has to name the entries of
`%LOCALAPPDATA%\Packages` to find the packaged app's folder, and never looks inside TradingView's).
The check goes through the same candidate list as the import, minus the folders the system guards
with a question of its own. Keep it that way: anything new that wants to know what TradingView
holds belongs behind a click. `host::setup::survey` has a test that it names nothing of the service
but `installed`.

## The Setup Assistant's last step

The import is the last step of the [Setup Assistant](setup-assistant.md) (`StepKey::TradingView`,
saved as `tradingview`). It is how the app offers the import at launch.

- It is available when TradingView's app is on this computer (`host::setup::Survey`:
  `tradingview::installed()`, a data folder that exists). Nothing is read, so the page cannot say
  what there is to bring over, and an installed app with nothing cached still gets the step; the
  import says so once it has read (the page that says why). Without the app the step is not in the
  list at all.
- Unasked, no folder is checked that the system guards with a question of its own: on macOS the App
  Store build's container is left alone (`locate::guarded`). A Flatpak cannot see
  TradingView's folder at all. Neither gets the step; the menu still works.
- The page is the import's moving picture, the headline, a card of the three kinds that come over
  (layouts and drawings, watchlists, scripts) with no numbers, a line saying DegenView reads
  TradingView's data only when you choose to import, and the promises. **Choose What to Import**
  closes the assistant and opens the import over the focused chart tab, past the welcome
  (`Outcome::ImportTradingView`, `AppAction::ChooseTradingViewImport`, `Start::Choose`): the import
  reads then, behind its waiting page. **Not Now** goes on to the summary.
- The step is an action, never "done", so it is always worth a page when it is available and unseen.
  Like every step of a sheet it counts as seen once the sheet is on screen (the local setting
  `setup.seen`), so closing the assistant never asks again.
- Opening the import by hand (File ▸ Import from TradingView, the toolbar's layout menu, the new-tab
  page) marks the step seen and puts away an open assistant (`SetupAssistant::step_aside`).
- Like the rest of the assistant it appears unasked, so Enter does nothing until a button is reached
  with Tab, and a click beside it does nothing. Esc closes it.
- There is no separate offer sheet and no setting of its own for it: a person who had already seen
  the old offer sees this step once.

## Choosing

Layouts, watchlists and scripts are cards that are their own switch, each with a picture drawn from
what it holds (the layout's grid, the list's logos, the script's lines); a kind can be taken or left
as a whole. Symbol matching follows, with the rows still to match listable on their own. The footer
says how many that is and leads down to them.

## Preview and done

The preview draws each layout as the grid it will open as, and lists under each item what is left
out and, apart from that, what comes over changed (`LeftOut::is_change`). The last step names what
was added, says where each kind is now and opens any of the layouts.

## What runs where

Nothing slow runs on the frame. Reading the app's data, reading what the preview is planned against
(names in use, chart look) and writing the import each run on `service::work_queue` and are polled
through `Pending`; the sheet shows which it is waiting for, and an import being written cannot be
closed. A job that dies ends the wait: the preview returns to choosing, an import says that some of
it may have been added. Writing reads the names again first, so one taken since the preview is not
taken over.

Matching and post prices are many small requests. Each goes to its provider's own workers
(`start_search`, `start_for`), a few at a time (`PendingMap`), and only for what is chosen then.
`matcher::Resolution` holds one symbol's search between its requests.

Watchlists are added together (`WatchlistStore::add_lists`), in one save.

## Where the data comes from

TradingView keeps charts on its servers and has no export for drawings or layouts. The desktop app
is a Chromium shell, so what it last loaded sits in its HTTP cache. We read that: offline, read-only,
no sign-in, no TradingView API.

Consequences, which the sheet says in words:

- Only what the app opened recently on this computer is there. Chromium evicts old entries.
- A cached response can be older than the server: a drawing deleted since TradingView last loaded
  its chart is still there.
- The format is TradingView's own and undocumented. Any update can change it. Parsers treat every
  field as optional, and a document that no longer has the expected shape contributes nothing.

### Privacy

`service::tradingview` opens only responses whose address `route()` accepts: chart pages, a layout's
drawing sources, the globally synced drawings, the account's own watchlists, its own Pine sources and the saved-script list.
Cookies, tokens, profile and billing responses are never opened. Addresses carry a JWT in their
query: they are not logged, stored or shown. `route()` is tested both ways; widen it with care.

### Folders and formats

| Platform | Data folder | Cache format |
| --- | --- | --- |
| macOS | `~/Library/Application Support/TradingView` (App Store build: under `~/Library/Containers/com.tradingview.tradingviewapp.desktop`) | simple |
| Windows | `%LOCALAPPDATA%\Packages\TradingView.Desktop_*\LocalCache\Roaming\TradingView` (MSIX), else `%APPDATA%\TradingView` | blockfile |
| Linux | `~/snap/tradingview/current/.config/TradingView`, `~/.config/TradingView` | simple |

The cache is `Cache/Cache_Data` inside it. "Choose Folder…" reads any other folder, which is also how
a sandboxed (Flatpak) DegenView gets access: through the portal, and the sheet says so there
(`ScanError::Sandboxed`). Bodies are gzip, brotli or zstd
(Windows is mostly zstd). Both formats are read while TradingView runs.

## What is read

| Response | Gives |
| --- | --- |
| Chart page (`/chart/` or `/chart/<id>/`) | `initData.uid` (layout id: Windows opens `/chart/` with none in the address) and `initData.content`: name, grid, per chart symbol, interval, style, price step, comparisons, indicators |
| `charts-storage …/layout/<id>/sources` | Drawings (`sources`) and their Object Tree groups (`drawing_groups`) of one set. Applied oldest first |
| `charts-storage …/layout/<id>/sources/batch/symbol` | The same for one market, in several sets: `payload.<set>`, where a set is a chart id, `_shared` (synced in the layout) or `UserSync` (synced globally) |
| `charts-storage …/layout/<id>/sources/batch/base` | Drawings without a market and on indicators: `payload.mainSeries.<set>` and `payload.studies.<chart id>` |
| `charts-storage …/get/user/sources` | Globally synced drawings, same shape |
| `/api/v1/symbols_list/{all,custom,active}` | Watchlists (`###` entries are sections). Colour-flag lists are skipped |
| `pine-facade/get/USER;…`, `…/list?filter=saved` | Script sources (newest version) and saved names |

A drawings answer lists everything there was of what was asked for, so a drawing it leaves out was
deleted (TradingView sends no marker for that; a `null` is honoured if there is one). What was asked
for is in the address (`service::tradingview` `scope`): a market in one set (`symbol` and
`chart_id`), in a batch also the layout's shared set and the global one, or the indicator panes of
some charts (`excludeOwnerSource`, `ownerSourceCharts`). An answer about a market speaks only for
drawings on the price chart. An address that says neither, a failed answer, one with any part in a
shape not known here (`parse::is_whole`) and another data folder's drop nothing. A group is the same:
a whole answer describes every group of what it lists, so one it names and does not describe is no
group, whatever an older answer said of it. Two accounts in one folder can: one's global drawings on a market are dropped by the
other's newer answer about it.

A newer `symbols_list/all/` or saved list that no longer names a list or script means it was deleted.
An empty or failed answer says nothing (a signed-out account's), and a listing speaks only for its
own data folder. Two accounts used in one installation cannot be told apart.

A layout whose page is not cached is rebuilt from its drawings: one chart per symbol, at the interval
most of its drawings were made on.

## How it maps

- **Symbols** (`service::tradingview::matcher`): the same market on its own exchange, else the same
  base **and quote** on another (badge "Other exchange"). Only an exact name matches. Binance's, Bybit's and
  Bitget's perpetuals (`BINANCE:BTCUSDT.P`, `BYBIT:BTCUSDT.P`, `BYBIT:BTCUSD.P`, `BITGET:BTCUSDT.P`) match as themselves and nothing stands in for one;
  TradingView's `CRYPTOCAP:TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`, `USDT.D`, `OTHERS` and `OTHERS.D` are found as the same names
  of the `CRYPTOCAP` source (`symbol::native_name`; another of its tickers, `CRYPTOCAP:USDC.D`, is not
  found) but offered as a **substitute**, badge "Not the same figure" (`Match::Substitute`,
  `symbol::is_the_same_market`), with a note that says so once: ours count the same 125 coins from other
  data (today's figures agree within a tenth of a percent) and scale the past by today's share, so an
  older level can differ by a few percent and a drawing's levels can land a little off; other
  derivatives and formulas are never mapped. An exchange that does not answer is not replaced by another: the symbol
  stays unmatched, with Search Again. A match the search made can be changed or skipped, one the
  user made changed or reset (`ui::kit::matching` draws these rows and the CoinMarketCap import's).
  Nothing is dropped for being unreadable: every stored chart keeps its grid place.
  TradingView writes a pair joined (`BTCTRY`), so each venue's grammar says what it prices in beyond
  the shared quotes (`SymbolGrammar::extra_quotes`); check it against the venue's listing when a
  pair is not found. A quote that would misread other pairs is named by whole pair instead
  (Kraken's `AUSD`, `RLUSD`).
  A US stock (`NASDAQ:AAPL`, `NYSE:BRK.B`) goes to Alpaca first; when Alpaca has no key, or does not
  list the ticker, the same ticker is asked of Yahoo Finance (badge "Other provider"; a share class is
  written with a hyphen there, `BRK.B` is `BRK-B`: `symbol::keyless_stock_name`). Alpaca not
  answering (a key that is saved but the network fails) is not replaced: the symbol is unreachable.
  Only when Yahoo does not list it either, and Alpaca had no key, does the row read "Not on Yahoo Finance; try an Alpaca key" (`Unmatched::NeedsKey`). The list says once that stocks were matched on Yahoo for want of a key.
- **Grids** (`model::tradingview::grid`): the web app's own arrangement table; `h` is side by side,
  `v` stacked. DegenView grids are columns, so a chart spanning columns sits in the first. Every
  column fills the grid's height, and an import starts with equal widths and heights.
- **Layouts** become saved layouts. Each chart opens on its TradingView interval: the first chart's
  is the layout's shared timeframe, a chart on another holds its own, and the layout then comes with
  **Sync timeframe** off ([linked charts](chart-sync.md#timeframes)). An interval with no timeframe
  here, or none the mapped market serves (`Listing::serves`: Alpaca has no seconds candles), is
  listed and replaced: by one of the layout's other intervals those markets all serve, or a day.
  The preview offers the choice. Position and zoom stay linked, DegenView's
  default; TradingView's own sync switches are not read. Charts TradingView keeps but its grid hides
  are not imported.
- **Drawings**: `model::tradingview::convert::TOOLS` is the one table. TradingView stores placement
  points, which our tools are built from. A time is `time_t + offset × bar`.
- **Sync modes** (`state.sharingMode`: 0 not synced, 1 in the layout, 2 globally) are kept
  ([shared drawings](drawing-tools.md#shared-drawings)):
  - **In the layout** becomes a synced row of the new layout and the matched market.
  - **Globally** becomes a global row. They come along when any layout is imported. Their id is made
    of TradingView's drawing id and symbol (`plan::drawings::global_id`), and an id that is here, or
    was deleted while iCloud Sync was on, is not added again. Layout-synced and unsynced drawings
    are added with every import.
  - **Not synced** goes to a chart: the first showing its symbol (of several, the first whose
    interval shows it), else the first opening on that market, else the first chart, under its own
    market.
  - A drawing found both in a layout and globally is where the newer response has it.
  - Stacking: TradingView's `zorder` gives each its place (`z`), the same across layouts and global.
  - The preview says when drawings are on a market no chart opens on.
- **Groups and names**: a drawing's source names its innermost group (`groupId`, beside `state`);
  `drawing_groups` maps an id to `{name, parentId?, symbol}`. They become DegenView groups, nested
  as they were, each with an id of our own. A `groupId` no `drawing_groups` entry describes (a
  deleted group a drawing still names) is no group, as in TradingView.
  Groups are kept together in the stack even where TradingView's stacking numbers separate them. A
  drawing's name (`title`) is kept. Format read from the web app's code, its save requests and the
  `get/layout/<id>/sources` load responses (December 2026).
- **Settings** (`convert/style.rs`) carried over beyond colour, width and text: line and box labels'
  side (TradingView's `vertLabelsAlign` names the edge of the words that meets the line, so `bottom`
  is *above* it), line and arrow measurements, parallel channel lines (`level1`…`level7`) and label,
  pitchfork kind (`style`), median and levels, regression trend, measurements' contents, volume
  profile, anchored VWAP (percentage bands have no counterpart), fib levels where TradingView numbers
  them as DegenView does, Elliott degree, table alignment, and the tools that name a setting their own
  way (`arrowColor`, `flagColor`, `bordercolor`, `lineStyle`). The speed fan's and the Gann tools'
  levels are DegenView's own, and the preview says so. To list a tool's settings, open the public
  embed widget (`s.tradingview.com/widgetembed`), take webpack's `require` from
  `webpackChunktradingview`, and call `getLineTool(name).createProperties().state()`.
- **Posts** have no price. TradingView sets one beside its bar: `position` percent of the way from
  the high (low when negative) to the chart's edge; the stored point price means nothing.
  `model::tradingview::placement` applies that to the candles 75 bars either side, fetched from the
  matched market, and the preview says the height is estimated. Without those candles the post is
  left out (Reload or Search Again asks again). A provider with no time-range endpoint (CoinGecko)
  cannot place them.
  A post's card shows the author and words TradingView stored with the drawing, so nothing is asked
  of X; the author's picture, which would take a request, is not brought over.
- **Pinned** drawings (`anchored: true`) sit at a place on the screen and are left out.
- **Script names** are made into file names every system accepts, and numbered past those in use,
  by the library's own rules (`model::pine::script_name`: `portable`, `key`, `numbered`), so the
  preview says the name that is saved. Names that differ in case or in how an accent is spelt are
  one name. A watchlist none of whose symbols
  has a market is not added.
- **Positions** store distances in price steps. The step comes from a chart's `pricescale`; without
  one the distance follows from the drawing's own risk figures `(accountSize − amountStop) / qty`;
  otherwise the position is left out.
- **Order**: cached responses are applied by the response time stored with each, so a newer delta
  deletes what an older one added.
- **Choices** survive Reload and Choose Folder. Choose Folder shows only where the app has file
  panels (`platform::has_file_dialogs`: macOS, Linux and Windows).
- **No chart with a market** (a dated future, say) while drawings have one: the first chart opens on
  the market most of the drawings are on, keeping its place, interval and indicators, and the preview
  says so.
- **Indicators**: Volume, one EMA at a length the app offers, and Bollinger are native; others map to bundled Pine ones or to the
  user's own script, with default settings.
  A chart takes those its market can feed (`BuiltIn::works_on`, `DataSource::takes_scripts`); the
  others are listed as left out, by the name DegenView has for them.
  A saved chart holds only an indicator's id, never its name (`metaInfo` is a bare string; seen in
  the charts published script pages embed, December 2026). `parse::study_name` reads the name from it:

  | Id | Named |
  | --- | --- |
  | `RSI@tv-basicstudies-274`, `CumulativeVolumeDelta@…` | The name DegenView has for it, else the id in words; `CODES` holds those that are codes (`hullMA`) |
  | `Script$STD;Ichimoku%1Cloud@tv-scripting-101[v.33.0]` | TradingView's own Pine: the id, with `%1`, `%` and `_` as spaces |
  | `Script$USER;<hex>@…` | The account's own: its title from the saved list or its source, else "scripts of your own" |
  | `Script$PUB;<hex>@…` | "Community scripts". Invite-only ones look the same |
  | `Script$STD;Fund_…`, `Internal$STD;Fund_…`, `STD;CryptoFund_…`, `Script$EDGR;…` | "Financial metrics" (`EDGR` was not seen) |

  The service in front (`Script$`, `Internal$`) can be missing: `library::script_part` reads the id
  either way. Text that does not read as a name (empty, or a long number) is never shown: that
  indicator is counted as one whose name is not known.

  Those without a name are counted by kind (`LeftOut::UnnamedIndicators`), those with one by name.
  An indicator counts once however many charts have it, by its id, so two scripts of one title are
  two. No line of a layout's list repeats, and charts of one unmatched market are counted. Dividends, splits, earnings
  and roll dates (source ids `ESD$TV_…`) are on every chart and are no indicators: they are not listed.
- **Nothing is replaced.** A taken name gets a number.

Everything left out is listed per item in the preview (`LeftOut`). So are drawings that come over
but are not on the screen when the layout opens: those hidden in TradingView (`visible: false`) and
those it limits to other intervals than the chart's.

## Not built

- Shares and ETFs on non-US exchanges other than Toronto's are not matched by this importer to
  Yahoo's suffixed tickers (`SAP.DE`, `VOD.L`; `TSX:RY`, `TSXV:`, `TADAWUL:2222` and `BVC:ECOPETROL` tickers are): the importer does not resolve those exchange prefixes to Yahoo ticker suffixes, so such a ticker would never be listed.

## Layering

`model::tradingview` (pure: parse, convert, plan) ← `service::tradingview` (cache, folders, matcher)
← `host::tradingview` (flow, apply) → `ui::tradingview` (sheets, returns `Action`s).

## Verified and not

Seen on TradingView (December 2026, Basic plan): the three `sharingMode` values, `get/user/sources`
and its shape, and that switching a drawing to global deletes it from the layout (`null`) and writes
it to the user's sources. A real import of a globally synced drawing was not made.

The batch addresses replaced most single `sources` requests between December 20 and 23, 2026
(seen on macOS, app 3.4.1). The web app has them behind a feature flag, so both kinds are read. Symbol
batches with chart-id and `_shared` sets were seen in a real cache; the `UserSync` set and a base
batch with drawings in it were not, and their shape is read from the web app's code.

That an answer is the whole list was checked in one real cache (macOS): every drawing in an answer
about a market was on that market (83 of 83), and of 51 drawings, 24 were left out by a later answer
and none of those came back.

Verified on real data: macOS (31 of 32 cached drawings; the one left out is an emoji) and Windows 11
ARM64 with the MSIX app 3.5.1 signed in.

Verified against the web app's own code (3.5.1, from the cached bundles): drawing class names (its
tool registry; note `schiff_pitchfork` is `LineToolSchiffPitchfork2` and the *modified* one is
`LineToolSchiffPitchfork`), series style numbers, the grid arrangement table, built-in indicator ids,
and the Fibonacci level layout `[coeff, color, visible, text]`. To check a later version, search the
cached `static.tradingview.com` scripts for `["LineTool…",async`, `"2h":["h",0,1]` and
`@tv-basicstudies`.

Verified on every drawing in real data (34, 12 tool types): each stored setting checked against
TradingView's code, the imported layout looked at in the app, and both real scripts compile. Every
grid code, interval string and mapped indicator opens as written. TradingView itself was not open
beside it for a side-by-side comparison.

Verified in a Flatpak sandbox (Fedora, aarch64; this build run with the installed app's permissions,
on X11, Secret portal off): picking a folder in the XDG portal, including a hidden one under
`~/snap/tradingview/current` (a symlink), and a whole import through the document portal. The packaged
bundle itself was built by CI but not run.

Verified with a made-up data folder: a whole import on Linux (Fedora, aarch64, a bare X server),
including picking the folder in the `zenity` panel `rfd` falls back to without a portal. Also: sync
accepts everything an import writes (a test holds it), and mutation fuzzing of the cache readers,
document parsers and drawing conversion found no panic.

**Not verified** — check against a real drawing before trusting:

- Nested groups from a real account: TradingView's Basic plan cannot make them, so `parentId` is
  taken from the web app's code.
- Picking a folder in the macOS panel.

- How each tool's stored points and settings map, for tools never seen in real data. Seen:
  TrendLine, Brush, Highlighter, RiskRewardLong, AnchoredVWAP, Text, TextNote, Note, PriceLabel,
  Table, Tweet, Emoji. TradingView's Basic plan saves one layout, so no scratch layout could be
  made to draw the rest in.
- Seen side by side with TradingView 3.5.1 (BTC, 1h): anchored VWAPs with their bands, a long
  position, a highlighter line and post cards sit where TradingView has them. A post looks
  different: our card's corner is near the anchor where theirs is centred on it, and our line to
  the candle is straight, in the card's colour, where theirs is a gray elbow.
- Left out: ellipse, signpost and Three drives (stored shape unknown), arrow marks left and right,
  bars pattern, ghost feed, images, emoji, icons, stickers, and text or notes pinned to the screen.
- The settings of tools never seen in real data are read from TradingView's defaults, not from a
  drawing the web app saved.
- Linux: the folder (`~/.config/TradingView`) and cache format were seen on an unpacked snap run
  under FEX; the app could not connect there, so no real Linux data has been read.
