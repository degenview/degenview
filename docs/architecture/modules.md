# Modules

The important boundary is ownership, not a complete file list. Use `rg --files src` for the current
inventory.

## Coordinators

| Module | Owns |
| --- | --- |
| `main.rs`, `lib.rs` | Binary entry, and the library root: store opening, native options, and app startup |
| `app/` | Hidden coordinator: `mod.rs` holds `DegenViewApp`, its constructor and per-frame update; children hold the rest (see `app/` layout below) |
| `workspace/mod.rs` | One chart tab: grid, charts, drawings, fetches, and replay |
| `host/tab/window.rs` | Window grouping, active tabs, drag/reorder/detach |
| `native_bridge.rs` | AppKit menus, window behavior, cursor, Keychain/accessibility boundaries |
| `host/update/mod.rs` | Update checks, install progress, and restart state; `review` holds which window shows the update review sheet |
| `host/portfolio/import_flow.rs` | CSV/CoinMarketCap import orchestration |
| `graphics/` | Which wgpu backends the renderer starts with, per platform, and how a start that never drew a frame moves the next launch (and a start with no renderer, the same launch) to the next one: `ladder`, `record` (pure state), `persist` (`graphics.json`), `session` (one launch), `presentation` (frames that reached the screen), `prefs` (Settings ▸ Graphics: present mode, frame queue and preferred API, saved by `host::settings::graphics`); see [Releases and updates](../agent-guides/releases-updates.md#graphics-backend). A leaf: it imports only `paths`, `build_info`, `lock` and `crash_report` |
| `format.rs`, `platform.rs`, `paths.rs`, `build_info.rs`, `clock.rs` | Leaf helpers every layer imports: number/price/date text (a sum in its currency: `format::headline`, `in_currency`) and plurals, per-platform wording, the data and cache folders, the build's version and commit, and the wall clock in milliseconds (`clock::now_ms`, the one copy). `layout_tests.rs` keeps them free of the app's other modules |
| `i18n/` | Leaf: the interface language in use, `tr!` messages, their gettext `.po` catalogs, and dates in the language's own form via ICU4X ([Localization](../localization.md)); `host/language` chooses the language, `store/language.rs` saves it |

Feature hosts in `host/` (one directory per domain, see `host/` layout below) bridge pure engines,
persistence, workers, and UI. `host/alert/runtime.rs` is the alert loop shared by the GUI fallback and
the login-item agent (`bin/degenview-alert-agent.rs`).

## Inside a workspace

`workspace/mod.rs` keeps `ChartWorkspace`'s state, constructors and the per-frame `ui` entry point.
Every other concern is a child module in `workspace/` that adds an `impl ChartWorkspace` block; a
child sees the root's private fields, and anything another child calls is `pub(in crate::workspace)`.

The root holds the charts and their grid (charts, columns, focus, timeframe, sync), shared handles
(store, watchlist store, quote book and coordinator, card environment, snapshot settings), and the
state of views that already have a type of their own (the pickers and popovers, the chart menu's
`ContextState`, `SnapshotState`, `EmptyPageCache`, Tab Linking's `LinkState`). Each other concern is
an owned part, a struct whose fields only its own module (or directory) sees; the rest of the
workspace calls its methods:

| Part | Field | Module | Owns |
| --- | --- | --- | --- |
| `DrawingTools` | `tools` | `drawing/tools` | The armed tool and Zoom In, the strip's options (`DrawingPrefs`) and the templates store, hiding, the selection, the copied style, the properties dialog and Remove all's question |
| `LayoutSession` | `layout` | `layout/session` | The open layout's id and name, the saved fingerprint and drawings (dirty state, merging another Mac's edit), the name prompt, the pending open, the error alert, the autosave debounce |
| `UndoHistory` | `history` | `undo` | The undo and redo stacks, and the runs (a drawing's restyles, an overlay's colour drag) that collapse into one step; `record` is the one way to take a step |
| `ReplayState` | `replay` | `replay` | The replay clock, its step timer, the rebase after a timeframe change, the date sheet |
| `PanelState` | `news_panel` | `news` | The news panel while it is open: the story being read and what has newly arrived |
| `WatchlistPane` | `watchlist_pane` | `watchlist` | Whether the sidebar shows, its view state, notices, import report and export, the list the symbol picker adds to, a row's open-in-new-tab request |
| `TradeSide` | `trade` | `trade/` | The trading hub, the order sheet and orders panel and whether they show, the venue, the broker and paper panels |
| `AlertUi` | `alerts` | `alerts` | The bell's unseen count, the requested and open price-alert sheet, its FX rates |

`DrawingTools` and `LayoutSession` keep their fields `pub(super)`, visible to their directory
(`drawing/`, `layout/`) and nowhere else. An operation that spans parts (opening a layout clears the
undo history; an edit bumps the layout's drawings version) stays on `ChartWorkspace` and calls each
part. The children are grouped by domain, like `model/` and `ui/`:

| Directory | Owns |
| --- | --- |
| `chart/` | `mod.rs`: one chart's market data, fetching, refresh cadence, older-history paging; `collection` (add, replace, focus, remove, summaries for MCP), `live` (the live Binance feed), `settings` (the chart settings window), `symbol_picker`, `snapshot/` (the snapshot jobs, plus `select`: Select portion, and `studio/`: the Screenshot Studio's session, actions, previews and export), `context/` (the right-click menu), `session` (the hours a stock chart shows), `studies` (the indicators and scripts that wait while the market takes none) |
| `overlay/` | Compared markets: their candles fetched once per market (`mod.rs`) and the undoable add, edit and remove (`actions`) |
| `drawing/` | `mod.rs`: drawing properties, templates, locking, merging another Mac's drawings; `tools` (`DrawingTools`), `content` (where a placed picture comes from), `links` (Post cards), `tool_rail` (the tool rail and its grouped tiles) |
| `layout/` | Saved layouts: persisted form, dirty state, open/save/rename/delete (`mod.rs`), the tab's `LayoutSession` (`session`) and the autosave debounce (`autosave`) |
| `trade/` | The tab's trading side: `TradeSide` and its panels (`mod.rs`), `broker`, `paper` (quotes, portfolio cards, chart orders) and `sheet` (the order sheet's venue and actions) |
| `pine/` | Scripts and indicators on a chart, and the views the app and MCP take (`mod.rs`); the Pine Logs pane (`logs/`) |
| `tab_link/` | A tab's side of Tab Linking |
| `empty_page/` | The new-tab page's slow reads (recents, layouts, Alpaca key) and the week of closes behind its sparklines (a `service::discovery::trend` loader) |
| `grid/` | The chart grid: the cards at their places (`mod.rs`), the moves (`arrange`) and a card being dragged (`drag`). Where a card lies, its size and the drop rules are `degenview_chart_core::grid`; the frame, drop cues and resize edges are `ui/workspace/grid/` |
| root | `undo` (drawing and indicator edits as steps), `replay`, `alerts`, `watchlist`, `toolbar`, `input` (shortcuts), `test_support` (test fixtures) |

## Feature directories

| Directory | Contents |
| --- | --- |
| `model/` | Alerts, charts/canvas/types, drawings, indicators, instruments, layouts, paper/portfolio engines, replay, tabs, watchlists, and webhooks |
| `pine_studio/` | The script library (script picker, demos), editor operations/diff/completion/symbols/multi-cursor, preview, inputs, reports, preferences, and demos |
| `host/` | The stateful seams: one host per feature, bridging engines, stores, workers, and views (one directory per domain, see below) |
| `service/` | Market providers, HTTP/WebSocket work, updater, caches, images/icons, FX, notifications, files, Keychain, quotes, webhooks, and login-item registration (see the layout below) |
| `store/` | Schema/helpers plus watchlist, layout/template, portfolio, paper, alert, Pine, webhook persistence, and the file-backed script library (`scripts/`, with `registry`, the libraries the compiler resolves) |
| `ui/` | egui screens, one directory per domain (see `ui/` layout below), plus the shared `kit/`, `theme/` and `icons` |
| `mcp/` | Loopback HTTP transport, auth, shared permission state, app bridge, tools, and wire types |
| `sync/` | iCloud Sync: policy (what syncs), records, merge, outbox, id tagging and the CloudKit transport (bridge in `native/swift`); no UI |
| `trading/` | Order entry for every venue (paper account and connected brokers) behind `TradingBackend`: drafts, previews, confirmation, valuation; no drawing code |
| `bin/` | `degenview-alert-agent`, the login-item alert agent |

## `model/` layout

`model/` holds one directory per domain, and nothing but `mod.rs` at its root. A module sits in the
directory of the domain it belongs to, one concern per file, with the domain left out of the file's
name: `model::paper::engine`, not `model::paper_engine`. The domain's own types live in its
`mod.rs` (`model::paper::PaperOrderSide`); a file with tests keeps them in a `tests.rs` beside it
(`foo/mod.rs` + `foo/tests.rs`, never `foo.rs` + `foo/`).

| Directory | Holds |
| --- | --- |
| `alert/`, `webhook/` | Price and Pine alerts (engine, feed, line, messages, notifications, the `draft` the sheet and MCP build) and webhook endpoints and policy |
| `paper/`, `portfolio/`, `watchlist/`, `broker/` | Paper trading, the portfolio ledger and its statistics, watchlists, and the shared live-trading values |
| `chart/` | One chart: appearance, canvas, viewport, price scale, kind, countdown to the bar's close (`countdown/`), layout, templates, context menu, linked-chart sync, how a trading session is named and carried in a Pine ticker (`session_choice`), snapshots (`snapshot/`: limits, file names, hosting and prefs, plus the Screenshot Studio's `studio`, `framing`, `composition` and `selection`), replay (the clock and what an agent asks of it), constructed bars (`synthetic/`) |
| `drawings/`, `annotation/`, `pattern/`, `fib/`, `forecast/` | Drawings and their tools: the shared model and styles, text/image/post/table content, patterns and Elliott waves, Fibonacci and Gann, positions and measurers |
| `indicators/`, `overlay/`, `pine/` | Built-in indicators and the catalog, markets compared on a chart, Pine instances and logs on a chart, script value types (`script`) and the Pine indicators bundled with the app (`bundled/`) |
| `mcp/`, `tab/`, `session_stats/`, `editor_theme/` | MCP activity, tabs, windows and Tab Linking, session statistics, editor themes |
| `setup/` | The Setup Assistant's rules: the steps (`StepKey`, with their stable saved names), which of them a person has been shown (`Seen`), when it opens by itself (`on_launch`, `opened`) and the pages of one run (`Plan`). Pure; the words are `ui/setup/` ([Setup assistant](../setup-assistant.md)) |
| `labels.rs` | The words for the market types in the language in use (a listing's and an exchange market's name, a candle length's description, Oanda's environments, the liquidation size filters), so the market crates import no `i18n` |
| `chart/events/` | Where corporate events sit on a chart: the bar a date belongs to (`bar_of`), `EventMarkers` (what a chart marks) and how close markers share a place (`arrange`). Pure |
| `fundamentals/` | Rules about company figures more than one view applies (`as_released`: the figure a results release's own report stated). Pure |
| `changelog/` | The release notes the update sheet shows: `ReleaseNotes::read` reads a release's notes file (`DegenView-<tag>-notes.json`, bounded) into one `Group` of ranked, translated `Change`s per version, folding candidates into the stable release for a stable build; `Version` is the SemVer tag type the updater shares. `body.rs` (tests only) is the parser of apps up to 0.6.0-rc.41; `tools/changelog.sh` writes the file and the release page |
| `ids/` | The id space engines mint into (`LEGACY_LIMIT`, `GLOBAL_BASE`); sync tags it in `sync::record::ids` |
| `encoding/` | Standard base64 (`base64_encode`, `base64_decode`) for MCP images, the CloudKit bridge, stored pictures and proxy sign-in |

Flat re-exports for the most used types are in `model/mod.rs` (`model::ChartType`, `model::PriceFormat`); the market types are re-exported at the root of `degenview_market_core` (`degenview_market_core::Kline`).
A new module goes in the matching directory; a new domain gets its own directory and a row here.

## The market crates (`crates/`)

The market code is two workspace crates ([Architecture](../architecture.md#the-market-crates)), laid out
by the same rules as `model/` (a directory per domain, `foo/mod.rs`, tests in `tests.rs`);
`layout_tests.rs` checks that for them too. Their paths below are under `crates/market-core/src/` and
`crates/market/src/`; the app reaches them as `degenview_market_core::` and `degenview_market::`.

`degenview-market-core`, pure:

| Directory | Holds |
| --- | --- |
| `market/` | Instruments, sources, timeframes (`timeframe/`), candle buckets on the UTC or the US session grid, folds and gap filling (`bucket/`), which quotes are dollars (`currency`), the regular US equity session in New York time (`session/`), candles, live-kline folding (`live`), history paging, prediction-market series, how each venue names its markets (`grammar/`: `SymbolGrammar`, one file per venue, `grammar::of(source)` the one match; it decides the identity of saved markets, pinned by `grammar/pinned.rs`), what a venue says of one market's price (`quote`: `SourceQuote`, `VolumeKind`), CoinMarketCap chart keys and titles and the reading a Latest chart draws (`cmc`), the text rule that makes `btc/usd` and `BTC-USD` one query (`search_text`), asset and company names (`asset_name`), the coins and stocks offered before anything is searched (`well_known`) |
| `exchange/` | `Exchange`, `Market` and `ExchangeMarket`: the exchange and market that liquidations, taker flow and the order book each name their feed by |
| `liquidation/`, `taker_flow/` | Forced liquidations (`Liquidation`, the rolling `Tape` and its `Snapshot` of totals and rows) and taker flow (`Trade`, the per-second `Flow` and its `Snapshot`, `asset_of`). Pure |
| `depth/` | One market's order book and trades as a `DepthSnapshot { link, tick, ladder, tape }` (a `Ladder` of the `View`'s `rows` and a `TapeView` of trades) for a panel: `DepthRecord` (the one door: `apply`, `link`, `snapshot`) over the `Book`, the `Tape` of trades, the `PullStack`, the exact `Price` key (written by the order book panel, not here), the row `group` sizes and `Side::of_taker` / `row_of`, where a trade and a resting order fold; `sync/` holds one `BookSync` per exchange protocol (`binance`, `bybit`), which judges updates and leaves the `Book` to the record; `market_of`. Pure |
| `calendar.rs`, `lock.rs` | The calendar and ISO-8601 arithmetic (`format` writes dates with it in the app, the venues read them with it) and locks that survive a poisoning panic (`lock::{lock, read, write}`) |
| `lib.rs` | The modules above, and the root re-exports of the types a caller names most: `DataSource`, `InstrumentId`, `Kline`, `Listing`, `PmSeries`, `Section`, `TimeUnit`, `Timeframe`, `TimeframeParseError`, `VenueSymbol` |

`degenview-market`, the venues on top of the core:

| Directory | Holds |
| --- | --- |
| (root) | One directory per provider (`alpaca binance bingx bitget bitstamp bitvavo bybit coinbase coingecko dexscreener gateio hyperliquid kalshi kraken kucoin mexc oanda okx polymarket robinhood bitpanda twelvedata`; `cmc` and `geckoterminal` have nothing but REST candles and search and stay one file): `mod.rs` holds the venue, built with the ports it uses, its `Venue` impl and its `INFO`, and one file per concern it has, named for it (`klines`: candles and their rows; `catalog`: a downloaded market list and its search, or `search` where the venue searches remotely; `wire`: the envelope its answers come in and what its statuses mean; `quotes`, `candle_stream`, `quote_stream`, `depth`, `liquidations`, `taker_flow`; Binance, for one, has all but `quote_stream`), each with its own tests; a venue's `tests.rs` holds what spans its files (Oanda's and Alpaca's saved login), and the `#[ignore]` live tests, which need the app's network, are `service::wiring::live_tests`. `ports/` (the traits a venue is given instead of reaching for a global: `http` (`Http`, whose `post_json` is for a venue that takes its queries as a POSTed body, `Request`, `Pace`), `clock`, `credentials`, `cache` (`CacheStore`), bundled in `context::MarketContext`, and `fakes`, the stand-ins venue tests run on), `url` (`encode_component`, for a request built from typed text) and `venue/` (the `Venue` trait and what a venue can do: `info` (`VenueInfo`: id, `Caching` and the `Pace` its host keeps, if it keeps one), `candles` (`CandleSource` for a venue that serves any span, `NewestCandles` for one that takes a count only, `Candles` which says which, `CandleRequest`, `Span`, `TAIL_LIMIT`), `search` (with the types of a hit: `SearchResult`, `EventInfo`, `EventStats`), `socket` (`Session`, `Keepalive` and `Frame`: how a venue describes a socket; `service::net::ws` runs it), `quotes` (with `QuoteRequest`, `Fetched`, `Outcome` and `Background`, `PoolChains`), `streams`, `depth` (`DepthVenue`, `DepthError`), `flows`, `exchange` (`ExchangeVenue`: an exchange's book, liquidations and trades together, answered by `Venue::exchange` and, for a given `Exchange`, `Venues::exchange`), and `coins` (`CoinDirectory`: the market-cap ranking and the coins' artwork), and the pieces venues share, `ticker` and `prediction`; each capability is `None` where a venue lacks it) and `venues` (`Venues`, every venue built from one context, and `venue(id)`, the one match on a `DataSource`), their `error` (`ProviderError { venue, kind: ErrorKind }`, no wording: that is `service::provider_message`), `candles` clean-up (`normalize`, `downsample`), `paging` (a venue's page size and the pager) and `kline_endpoint` (the orchestration of the venues that page candles back by cursor: OKX, Bybit, Bitget, KuCoin, MEXC, Gate.io, Oanda, Robinhood), symbol `catalog/` (`Catalog`, `search` the shared search over a venue's list, which leaves the hits unordered and says what it looked for and how many to keep, `registry` the `Registry` of a context, which every `Catalog` built from it joins and which is cleared together with the cache). Search is answered as `Found { hits, order, cut }` (`venue::search`): a venue whose own service searches hands its order over (`Order::Answered`), one that searches a list says what it looked for (`Order::Ranked`) and leaves the ranking to `service::discovery::rank`; the cut is `Cut::All`, `Cut::First(n)` or `Cut::OfEachMarket(n)` for every venue. CoinGecko's market-cap ranking and its coins' artwork are the `coins` capability (`CoinDirectory`), which `discovery` and `service::image` ask through the registry. Nothing here can name an engine that runs on the venues (`watchlist_quotes`, `live`, `depth`, `liquidation`, `taker_flow`, `stream`, `discovery`): the crate does not depend on the app |

## `service/`, `host/`, `store/`, `sync/`, `mcp/`, `workspace/` and `trading/` layout

They follow the rule `model/` does: a directory per domain, children named without the directory's
name, `foo/mod.rs` and never `foo.rs` beside `foo/`, no three files with one prefix. The domains reuse
the names `model/` and `ui/` already use (`alert`, `webhook`, `portfolio`, `paper`, `broker`, `chart`,
`market`, `annotation`, `editor_theme`, `mcp`, `pine`, `tab`, `sync`); only plumbing gets a new word
(`net`, `cache`, `keychain`, `system`). `layout_tests.rs` fails the build on the two mechanical
mistakes, on an import that points up a layer, and on drawing code outside the view layers.

`service/` (external I/O; root: `mod.rs` with `SearchResult` and `fetch_*`, `wiring`, `work_queue` and `notify` (what a job calls to ask the frame loop for a repaint: the service layer names no egui to draw, `layout_tests.rs`), and `provider_message`, the words of a provider failure in the language in use):

| Directory | Holds |
| --- | --- |
| (the venues) | In their own crate, `degenview-market`: see [The market crates](#the-market-crates-crates) |
| `wiring/` | What the app's venues run on: the implementations of the ports over `net::http`, the system clock, `keychain::api_keys` and `cache::lookup`, and `venues()`, the one `Venues` built from them on first use (what `for_source` answers from). The only place that names them, and private to `service`; the venues' crate has no way to name any of them |
| `discovery/` | What the app offers before a market is chosen, over every venue and above them: `rank` (which hit comes first, one rule for one venue's list and the merged lists of the picker: `settle` orders and cuts what a venue `Found` as it says, `merge_ranked` merges several), `names` (what a market's assets are called: the `Directory` and the names the exchanges list), `coin_index` (the top 250 coins by market cap: artwork and names, asked of CoinGecko's `CoinDirectory` once a day and kept in the `coin_index` lookup namespace) and `trend` (recent closes: days for sparklines, the last day for the symbol picker's chart; a `TrendLoader` keeps the fetch it is given). Imports the venues; no venue imports it (`layout_tests.rs`) |
| `fx/` | Currency conversion for the portfolio and the alerts, which is no venue: it keeps a transport and a retry schedule of its own (`transport`, `request`), the rates it keeps on disk (`cache`), Frankfurter's fiat rates now (`current`) and on a day (`historical`, `frankfurter`), Bitcoin's daily closes from Bitstamp (`bitcoin`), and `rate` (`Conversion`, `cross_rate`), `day` and `error`. `FxRateService` in `mod.rs` serialises its callers |
| `net/` | Shared transport: `http`, `rate_limit`, `ws`, `multipart`, `agent` (where every HTTP agent is built; `FollowingAgent`), `current` (the settings in force), `proxy/` (the proxy setting, its resolution, OS readers and the live-feed tunnel) and `dns/` (host-name lookups, DNS over HTTPS) |
| `cache/` | `mod.rs` the candle cache; `disk`, `lookup` and `control` (what Settings ▸ Storage does) |
| `annotation/` | What drawings' pictures and Post cards need: `asset_host`, `ingest`, `link_fetch` |
| `image/` | Artwork: `icon` resolver and the remote-image `loader` |
| `keychain/` | Secrets by kind (`ai_keys api_keys broker_secrets mcp_seal proxy_password snapshot_secrets webhook_secrets`) on the shared `cached_secret` and the platform stores (`secret_service`, `windows_credentials`) |
| `update/` | `check`, `download`, `archive`, `tag_signature`, `code_signature`, and `install/` (the per-platform self-update) |
| `snapshot/` | `export`, `job`, `raster`, `upload` and `providers/` |
| `portfolio/`, `webhook/`, `alert/`, `editor_theme/` | Portfolio history, performers, quotes and ticker mapping; webhook delivery; macOS notifications and the login item; theme files and the font catalog (`fonts/`) |
| `system/` | `activity` (a macOS activity held while alerts run), `entitlements`, `file_dialog`, `sandbox`, `timezone` |
| `sound/` | Short sounds through a player the platform already has, no audio crate: `Sounder` is the seam tests replace and `SystemSounder` the one the app and the login-item agent use. A price alert's chime, bell or tick, repeated as chosen, plays through `afplay` on macOS, `PlaySoundW` on Windows and the first of `pw-play`, `paplay` and `aplay` that actually plays on Linux; `host/alert` starts it in whichever process owns the runtime, so it is heard with the app quit. Alert sounds wait in one queue with its own player thread (`sound/queue.rs`): they play one after another, never over each other, and a request identical to one still waiting is dropped. The WAVs in `assets/sounds` are generated by `tools/make-alert-sounds.py`; see `assets/sounds/README.md`. The paper-fill sound, from the system's own chime (`NSSound` on macOS, `PlaySoundW` on Windows, `canberra-gtk-play` on Linux): `PaperHost` counts fills this Mac made (`drain_fills`, never a reload or a mirrored account), `app/background.rs` plays one sound per frame, and the Notifications page's "Fill sound" switch is the local setting `paper.prefs` |
| `live/` | The forming candle of a chart's markets: `LiveFeed` runs a venue's `CandleStream` sockets on threads of its own (reconnecting with backoff) and leaves what they receive in a `LiveInbox` for the workspace to apply. `hub/` shares the sockets of every reader of the same markets. `trades/` is the one stock trade socket of a venue whose account allows a single connection (Alpaca's IEX feed): watchlist rows and charts name the markets they want and share one connection for the union. An engine on the venues, like the feeds below |
| `news/` | The news feeds' requests: Alpaca and Yahoo through their venues, the publishers' RSS (`rss`), and Alpaca's socket (`stream`). `host/news` holds what was answered; see [Market news](../news.md) |
| `llm/`, `watchlist_quotes/` | The AI providers; the quote engine (`engine`, `book`, the one `quote_stream` socket and `provider`, which asks the venues for a round of prices and runs what they leave for the background on their lane); each venue's prices and ticker protocol are in its own directory of `degenview-market` |
| `fundamentals/` | The app's one `degenview_fundamentals::Fundamentals`: its transport over `net`, the saved Alpaca keys, `keys_changed` and `clear`. `host/fundamentals/` is what views read it through |
| `liquidation/`, `taker_flow/`, `depth/`, `stream/` | The feeds over the exchanges' public liquidation, trade and order-book sockets, filling one `Tape`, `Flow` or `DepthRecord`. An exchange's sockets and parsers are not here: they are files of its venue (`crates/market/src/binance/depth.rs`, `liquidations.rs`, `taker_flow.rs`, likewise `bybit`), found through `Venue::exchange` (an `ExchangeVenue`: `depth`, `liquidations`, `taker_flow`), and the feeds depend on those traits (`market::venue::depth`, `flows`), never the reverse. `depth/` asks the exchange's `ExchangeVenue::depth` for a `DepthVenue` (`for_venue`, which also supplies the exchange's `BookSync`) and `new_record` makes a market's record; `stream` is the lease, watchdog, thread runner and the wait-and-try-again until shutdown (`Worker::retry`) the three share |

`host/` has only `mod.rs` at its root (it also holds how a `service::notify::Notify` is made from an egui `Context`, `Notify::from(ctx)`: what the feed hosts hand their sockets and the views hand a job to repaint; it wakes the window it was made in and the main one, `main_window_notify` wakes the main one alone for feeds that stay, and `host::wake` does the same for a window named by its id and `host::wake_all` for every open window, for a change they all show, like the themes). One directory per domain, the host in `mod.rs` and its helpers
beside it: `alert/` (with `runtime` and `activity`), `broker/`, `depth/` (the order-book feeds), `editor_theme/`, `lease_map/` (the lease and entry bookkeeping that `taker_flow` and `depth` share: one feed, record and lease per key), `memo/` (one value kept while its key holds, for their per-frame snapshots), `mcp/` (with `confirmation`), `paper/`,
`pine/` (with `chart/`, the runs of a chart's scripts and their workers; `batch`, scripts run once
each; `subscription`), `portfolio/` (with `card` and `import_flow`), `settings/` (the Settings
window's controller: each frame it reads what the pages show, has them drawn and applies what they ask; one file per page that saves something, each with its `refresh`, `input` and `apply`; `forms`: the one instance of the key and address forms that Settings and the Setup Assistant both draw), `setup/` (the Setup Assistant: its launch look and states, `survey` for what is set up, on a worker and live), `snapshot/`, `sync/` (with
`scripts`, the script sink over the file store), `tab/` (`window`, `title`, `link`), `trading/` (the
hub), `update/`. Hosts draw nothing: the views that sit on them live in `ui/` (`ui::portfolio::tab`,
`ui::paper::panel`), and views run nothing: the chart card hands its bars to `host::pine::chart` and
draws what comes back.

`store/` has one file per single-table domain store (`alert`, `asset_store`, `drawing_template`,
`identity`, `paper`, `pine`, `webhook`) and a directory once a store has a second file (its
`tests.rs` counts): `chart/` (`template/`, `saved_view`), `editor_theme/`, `mcp/` (with `audit`),
`portfolio/`, `watchlist/`, `scripts/` (the user's Pine scripts as `.pine` files with their metadata
beside them, not SQLite) and `sync/`. `sync/` keeps one file per table or concern: `schema`, `state`
(the identity singleton), `track` (the write hooks), `outbox`, `entity`, `inbox`, `conflicts`,
`alert`, `paper`, `raw` (remote applies) and `reconcile`, with the queueing primitives they share in
`mod.rs`.

`sync/`:

| Directory | Holds |
| --- | --- |
| `engine/` | The state machine and what it does: `core`, `initial` merge, `merge/`, `outbox`, `account`, `scripts` (the library scan that queues script files), and `apply/` (the batch and dispatch in `mod.rs`, one file per record kind: `simple`, `asset`, `script`, `alert`, `layout`, `drawing`, `paper`, `portfolio`; inbox retries in `retry`) |
| `record/` | What goes over the wire: `mod.rs` the envelope; `ids`, `policy`, `project/`, `validate/`, `paper`, `scripts` (the script sink). The store builds on it, so it imports nothing from `store/` (`layout_tests.rs`) |
| `transport/` | The CloudKit boundary: `mod.rs` the trait, its factory, the event sink and events, `native/` (the Swift bridge), `mock` (tests) |
| `tests/` | End-to-end sync tests, one file per concern |

`mcp/` keeps `mod.rs`, `bridge` (the queue and `McpCommand`, one variant per domain), `state`,
`types` (results and their word enums), `confirm`, `audit`, `tools` (names, permissions, the `Caller`
extractor, the routers put together and the handler that guards them), `replay`, `snapshot` and
`tests/` at its root. Tools are grouped by domain: `alert/`, `chart/` (`control`, `data`, `drawings`),
`indicator/`, `market/`, `paper/`, `pine/`, `portfolio/`, `session_stats/`, where `mod.rs` holds the
domain's command enum (what it hands the app thread and whether each command asks first) and its
pure result types, and `tools.rs` the tool router (`pine/` also keeps `scripts`, `edit`, `inputs`
and `apply`, the script views the tools run on a worker). `transport/` holds the HTTP surface
and what guards it: `auth`, `cancel`, `limits`, `seal`, `tls`, `tls_protect`.

`app/` splits `impl DegenViewApp` by concern, each child adding an `impl` block (like `workspace/`):
`startup` (`DegenViewApp::new`, one function per part it starts), `tabs` (open, close, show, tab quotes, Tab Linking),
`tab_factory` (`TabFactory`: makes each kind of tab, new or restored), `window` (the tab windows and Doji's, and their
viewports), `settings_window` (the Settings window: what it shows of the other hosts, and what it asks of them),
`commands` (native menu commands, the windows' queued actions, quit), `mcp` (the MCP command loop, which routes each command to its domain, and confirmation), `pine` (Pine Studio and
scripts), `alert/` (the alert coordinator and the Alerts window), `background` (broker notices,
editor themes, sync), `session` (the saved session) and `tests`. A helper used by one child stays
private to it; what two children share is `pub(super)`.

The root keeps the shared hosts every window is handed (store, watchlist store, quote book and
coordinator, portfolio, broker host, Settings, editor themes, updates, sync, Pine subscriptions), the
notifier, `ChartHosts` (`chart_hosts`: what every chart tab reads and trades through, attached to each
workspace as it draws) and the `ActionQueue` the window callbacks push to. Each other concern is
an owned part whose fields only its module sees. A deferred viewport callback must be `'static`, so
what a window shares with the app is a part's cheap `Clone` handle, not the app's fields:

| Part | Field | Module | Owns | Handle the windows hold |
| --- | --- | --- | --- | --- |
| `TabState` | `tabs` | `tabs` | The open `TabSlot`s, the next tab id, Tab Linking's hub, what the tab windows were last repainted for (quotes, title style, broker, links); opening, closing, showing and the per-frame quote and link ticks | `SharedTabs`: the window host, the id→content registry, the focused tab, the title and link hosts |
| `AlertCoordinator` | `alerts` | `alert/` | The alert host, the runtime this window runs, the FX feed (`alert/fx`), the banner, the Alerts window (`alert/window`: its open flag, and the centre, editor, Webhooks… sheet and chart datasets behind one lock) | `AlertRegistration` (`alert/registration`: notifier, background service, runtime control; commit an alert, retry), `SharedFxRates` |
| `McpState` | `mcp` | `mcp` | The MCP host, the clients' questions, the orders placed and pictures being made between requests | `McpQuestions` |
| `SessionState` | `session` | `session` | When the session was last written, what was written, why the write failed | `SessionSaveError` |

Cross-part work (a tick that reads the tabs and runs the alerts, an MCP command on a chart) stays on
`DegenViewApp` and calls each part.

**Lock order of the app and its windows.** Take them from left to right, and only one of a group:

1. the Alerts window's state
2. the Settings host, or the MCP host
3. the store
4. the alert host, the script alerts (`PineSubscriptionHost`), the key forms, or the
   alert registration (its runtime control, then the background service)
5. the `ActionQueue`, which takes nothing while it is held

- The Settings window copies what it shows of the other hosts first (`SettingsWindowEnv::snapshot`),
  each under its own lock alone. `SettingsHost::show` then reads the store, draws **with the store
  free**, and takes it again to apply what was asked; what only the app can do comes back as
  `SettingsHostAction`s, carried out with the Settings host let go too. The key forms stay locked
  while a page draws, so a page returns an action instead of taking the store.
- `McpHost` saves its settings, clients and activity through the store it holds, under its own lock:
  never call it with the store held.
- The Alerts window draws its lists under its state, the store and the alert host, whose rows they
  show. It lets the store go before it draws an editor, which reads the store for its picker.
- One place goes the other way: the alert runtime, when this app runs the alerts itself, writes to
  the store while it holds the alert host (`AlertRuntimeRunner::tick`). The alert host is only ever
  locked on the app's thread, so this cannot meet the other order. Never lock it from a worker.

Never take one of these locks again while holding it: the frame and every window callback run on the
main thread, so that deadlocks at once.

`host/mcp/` keeps `McpHost` (listener lifecycle, settings, credentials, activity log) and the
`McpTabs` view of the app's tabs in `mod.rs`. What the app thread runs for a tool is grouped by domain
like `mcp/`: `chart`, `pine`, `alert`, `paper`, `portfolio`, `watchlist`, `replay`, `snapshot`, each with
a `run` for its commands and a `describe` for the confirmation step, plus `confirmation` (the
questions and the summaries); its tests are in `tests/`.

`trading/` keeps the trait, drafts and previews at its root and one directory per backend family:
`broker/` (`backend`, `commands`) and `paper/` (`backend`, `stats`).

## The Pine engine (`crates/pine`) and `pine_studio/` layout

Both follow the rule `model/` does: one directory per concern, children named without the directory's
name, `foo/mod.rs` + `foo/tests.rs` rather than `foo.rs` + `foo/`, whole-window or end-to-end tests
beside the code they exercise.

`degenview-pine` (`crates/pine/src`, the engine: lexer → parser → compiler → session, builtins, strategies, alerts, drawings, libraries, `request.*` and the corpus tests; pure and egui-free):

| Directory | Holds |
| --- | --- |
| `syntax/` | `token`, `lexer`, `parser`, `ast`, `traversal` |
| `check/` | The type checker and the rules that need no types: names, structure, declarations, identifiers, ignored features, `callables` |
| `compiler/` | `compiler` (source → `CompiledProgram`), `program`, the builtin `registry`, `symbol_catalog`, `signatures` (parameter names and results of the builtins) |
| `runtime/` | The interpreter: `session/` (`build`, `running`, `expressions`, `statements`, `calls`, `scalar`, `hooks`, `bookkeeping`), `state`, `value`, `support`, `containers`, `execution`, call routing and binding, user methods, `request.security` |
| `builtins/` | Constants and colour math (`mod.rs`), then one child per namespace: `alert`, `array`, `map`, `matrix`, `math`, `strings`, `number_format`, `regex_lite`, `ta`, `misc`, `market_values` |
| `outputs/`, `inputs/` | Chart output types with `visuals`, `drawings/` (dispatch and binding in `mod.rs`; `names`, `coordinates`, `create`, `table`, `mutate`), `style_overrides`; how an `input.*` call is read |
| `strategy/`, `footprint/`, `logs/`, `time/` | The strategy model, `broker` and `strategy.*`; `request.footprint()`; Pine Logs; calendar, time zones, sessions |
| `debug/`, `profile/`, `tests/`, `corpus/` | The debugger, the profiler, end-to-end and benchmark tests, the corpus data |

`pine_studio/`:

| Directory | Holds |
| --- | --- |
| `ai/`, `debug/`, `profiler/` | The assistant, the debugger and the profiler: their state, host, panel, gallery pictures and `studio_tests` |
| `editor/` | The text editor and everything that edits or reads text: `edit_ops`, `multi_cursor`, `completion`, `signature`, `symbols`, `find`, `syntax/`, `diff`, `call_sites`, `color_sites`; the view itself is `mod.rs` (`show`, the find bar, undoable edits) with `state`, `text_view`, `completion_view`, `signature_view`, `gutter/` (`breakpoints`, `changes`, `profile`), `indent_guides`, `assists`, `navigation` (go to definition, the right-click menu, rename), `edit_actions` (`EditAction`: what the Edit menus ask for, and running it), `menu_state` (what the Edit menu may do) and `status` |
| `library/` | The script library around its file store (`store::scripts`): `picker`, `script_actions` (the rows of a script's menu, shared by the picker and the File menu), `prefs`, `demo` and `demos/`, `unsaved`, `external/` |
| `drawer/` | The drawer under the preview: `problems/`, `logs/`, the intro, `bottom_bar`, `tab_chrome` |
| root | `mod.rs` (the manager) with `commands` (`Cmd` and running it), `bar` (the top bar), `rail` (the editor's right rail), `menu_bar/` (File, Edit and View over the editor: `entry`, `file`, `edit`, `view`), `open_script`, `migrate_swift`; `preview/` (`state`, `source`, `fetch`, `chart`, `market_picker`), `inputs`, `workspace`, `sheets`, `theme_preview/` |

## `ui/` layout

`ui/` follows the same rule as `model/`: one directory per domain, children named without the domain
(`ui::broker::panel`, not `ui::broker_panel`), `foo/mod.rs` + `foo/tests.rs`. A screen's gallery or
picture test sits beside it (`broker/panel_gallery.rs`). A helper used by several domains belongs in
`kit/`, not in the domain that happened to write it first.

| Directory | Holds |
| --- | --- |
| `chart/` | The chart card (`card/`, one child per concern: `header`, `body` and `frame`, `paint`, `crosshair`, `price_scale`, `view`, `scripts`, ...), canvas and series rendering, the DegenView mark in a pane's corner (`brand_mark/`), chart menus, scale menu, session menu (`RTH`/`ETH`), indicator legend (`legend/`) and what its controls ask (`indicator_action`), table view, object tree, session stats, the snapshot scene builder (`snapshot_scene`), chart settings with templates and overlays (`settings/`, one child per page: `appearance`, `indicators`, `scripts/`, `canvas`, `compare`, ...), the symbol and indicator pickers, and the pieces the symbol picker shares with the portfolio pickers (`picker_kit/`: recents, suggestions, artwork, result rows, search box, header art) |
| `drawing/` | Drawings: pure geometry (`geometry/`, with `fib`, `line`, `annotation`, `pattern`), the interaction layer (`layer/`), the properties panel (`properties/`, one child per page plus the shared `rows` and the saved `templates`), `render`, and the text/note/table content tools (`content/`) |
| `news/` | The news panel (`panel`, the story view) and the popover of a chart's news marker |
| `market_flow/` | The market-flow panel: Liquidations and Taker flow bodies, and `book/` (the Order book mode: `toolbar`, `ladder`, `tape`, `state`) |
| `alert/`, `webhook/`, `mcp/` | Alert center, editors, banner and chart lines; webhook editor, picker and settings; MCP activity and confirmation |
| `paper/`, `broker/`, `trade/` | Paper trading screens (the panel under a chart in `panel/`), live trading screens, and what both share (the order sheet and its fields) |
| `portfolio/`, `watchlist/`, `replay/` | The Portfolio tab (`tab/`: its bar, pages and import sheets), its Overview (`overview/`) and Statistics (`statistics/`) pages and the blocks both draw with (`blocks`), and its cards; the watchlist sidebar (`sidebar/`: `header`, `content`, `detail`, `menus`, `modals`); the replay bar, date sheet and overlay |
| `pine/` | Pine output on a chart, report, style view, settings popover, Pine Logs (`logs_view/`), how a bar's time is written (`bar_time.rs`) and the script catalog |
| `settings/` | The Settings window (`window`, run by `host::settings`) and one file per page, a directory for a large one (`mcp/`: `server`, `security`, `credentials`, `clients`, `permissions_sheet`, `controls`); the Pine Studio page owns the font picker and theme editor; `forms` holds the key and address forms Settings and the Setup Assistant share (`KeyForms`, `FormAction`, `FormInputs`), and the pages expose their form as `pub(in crate::ui)` pieces (`api_keys::credentials`, `api_keys::how_to`, `sec_edgar::contact_section`, `sync::setup`) |
| `setup/` | The Setup Assistant's sheet, run by `host::setup`: `welcome_page`, `step_page`, `finish_page`, `progress` (the strip), `rows`, `art` and `words` (every step's copy), over Settings' own form pieces |
| `workspace/`, `window/` | Workspace chrome (toolbar, tool rail, layouts, the new-tab page in `empty_state/`, chart linking, snapshot menu, the grid's card frame, drop cues and resize edges in `grid/`) and window chrome (tab strip in `tab_bar/`: `geometry`, `menu`, `rename`, `paint`; tab-link menu, update indicator and the sheet it opens) |
| `snapshot_studio/` | The Screenshot Studio: `capture` (a chart or layout frozen at the moment of capture, with its base view) and `compose/` (the one paint function the preview and the export share: `background`, `surround` for the shadow and rounded corners, `styled` for the title block and mark, `layout`, `chart`), `window/` (the Studio's modal: `toolbar`, `swatches`, `preview`, `footer`; immediate mode, answers with actions) and `previews/` (the picture pipeline: generations, one raster job in flight, one reused texture) |
| `kit/`, `theme/` | Shared widgets, one file per family and all re-exported from `kit` (`kit::push_button`, not `kit::button::push_button`): `text` (type scale, galleys), `palette`, `pill`, `ticker_icon` (market logos, monograms), `outline` (the look segmented controls, tab bars and pickers share), `tab_bar`, `menu/` (rows, `fit`, `picker`), `button`, `field`, `form` (switch, segmented, `segments` with tooltips and disabled choices, stepper, colour well), `card` (frame, divider), `page` (empty state, footer bar, notice card), `confirm`, `autosave`; plus the modules called by path: `bar` (the flat top bar every tab kind shares, and `show_column`, its vertical icon-only form), `dialog`, `sheet`, `popover`, `ruler` (a dial of sliding ticks), `icon_tabs`, `color_picker`, `date_picker`, `split`, `source_logo`, `sparkline`, `time_text`, `art`, ... And colours and fonts (`theme`) |
| root | `mod.rs` and the three single-file foundations: `icons`, `shortcut`, `accessibility` (plus `editor_appearance/`) |

A new screen goes in its domain's directory; a new domain gets a directory and a row here.

## Boundaries

- `model/` and `pine/` stay pure and egui-free.
- UI renders supplied state; it does not own network or persistence.
- `service/` performs external I/O; `store/` alone owns SQLite details.
- Hosts in `host/` are the stateful seams. Do not bypass them from workers or views.
- **Lock order** of the app and its windows: see
  [above](#service-host-store-sync-mcp-workspace-and-trading-layout). The Setup Assistant takes
  its state, then the store, then the key forms (`SharedForms`); `SharedForms::with` never takes the
  store, so a view drawing under the store's lock can draw a form. See
  [Setup assistant](../setup-assistant.md#shared-forms).
- `tools/bundle.sh` builds the macOS app; `tools/pine-corpus/` holds the optional corpus runner.
