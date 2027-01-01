# Runtime and data flow

## Startup and windows

`main` opens `Store`, builds `eframe::NativeOptions`, and starts `DegenViewApp` in a hidden root
viewport (the `degenview-eframe` crate never presents a viewport the app hid: on Wayland it never maps, so its
passes never wait on frame callbacks the compositor may withhold, and on Windows it no longer queues
behind the visible windows' frames; it also shows every other window only after its first painted
frame; see its README). Each visible deferred viewport renders one `TabWindows` entry: the app-owned tab strip and
its active `ChartWorkspace`, `PortfolioTab`, or `PineStudio`. `TabWindowHost` owns grouping and
dragging; the app's `TabState` owns the `TabSlot`s, and `DegenViewApp` routes Settings/Alerts window
actions to shared hosts.

`UpdateHost` is app-owned and projected into each window and Settings. It checks after launch and
every six hours, then exposes availability, byte progress, failure, and restart state.

## Concurrency

- UI and state coordination run on the app thread. Only `mcp/` has an async runtime.
- Blocking replaceable REST jobs use `service::work_queue`. A chart's and an overlay's candles go
  through a `workspace::chart::load::CandleLoad`: a newer request drops the `Pending` of the one
  before it, so a job that has not begun is skipped and a late answer reaches nobody.
- One-answer jobs started from a frame (searches, test connections, file dialogs, uploads) return a
  `work_queue::Pending<T>` (`PendingAll` for several providers at once) that the frame polls. The job
  calls its `Notify` (a repaint) when it ends. Picker searches go through `start_search` (CoinGecko and
  GeckoTerminal on their rate-limit lanes, the rest on search workers apart from candle fetches);
  other provider requests through `start_for`; dialogs and Keychain reads use `SNAPSHOTS`.
- `LiveFeed` (candle sockets), `WatchlistQuoteCoordinator` and its ticker sockets own reconnecting
  threads and channels. Hidden/occluded workspaces suspend feeds.
- App-wide state uses `Arc<Mutex<...>>`, held by the app's parts, which hand each window callback
  one cheap `Clone` handle (see [Modules](modules.md)); per-tab content is `Arc<Mutex<TabContent>>`.
  Hold the store lock only for short operations. Portfolio/paper compute candidates first, then transact.

## Market and chart flow

1. A market chart owns symbol/source, candles, fetch state, and `ChartCard`.
2. `service::for_source` selects the `Venue` (`degenview_market::venue`); results are cached by source/symbol/interval.
3. Binance streams replace the forming candle; five-second REST refresh covers other providers and
   recovery. `degenview_market_core::market::live` folds both: it drops an older kline and keeps live bars over a REST snapshot.
4. Indicators compute over full history, trim to the visible tail, then render through
   `egui::Painter`.

CoinMarketCap index cards keep typed index points rather than forcing them into OHLCV. Portfolio
cards are non-market charts and must be skipped by market-data paths.

## Persistence and domain ownership

- `Store` opens bundled-rusqlite `degenview.sqlite` in Application Support. Document tables are
  ordered `id/position/payload` JSON; `setting` and `window_group` are keyed tables. The schema is
  idempotent with no migrations. Serde defaults evolve nested models.
- `replace_documents` refuses to replace a collection containing undecodable rows. Swift data
  imports once through `store::import::run_once`, only into empty Rust tables.
- `PortfolioLedger` serializes mutations and persists one snapshot transaction. Pure accounting
  replays weighted-average basis/P&L; historical edits invalidate only the affected suffix. Live
  quotes and cached FX update reporting projections separately.
- `PaperTradingEngine` produces candidate snapshots. `PaperHost` persists and publishes every
  result, including rejected-order domain errors, and refuses writes after initial-load failure.
  `PaperPanel` (`ui::paper::panel`) is per-window presentation over the app-wide host.
- Paper converts no currency. `PaperInstrument::money_currency` reads the market's money
  (`DataSource::money_currency`; never stored) and an account books it only where
  `PaperCurrency::books` says it is the same money (dollar coins count as dollars). The engine
  refuses other orders and never fills them.
- A point of a price is worth the contract's size (`Contract::multiplier`), an option's hundred,
  else one. A price in US cents (`USX`: most grains) is written in cents and booked in dollars:
  the multiplier is what one cent is worth, and `price_unit` labels the price.
- Rows left by builds that priced everything in dollars, or booked every future at one a point, are
  retired on load, after a sync and on taking an account over (`retire_unbookable`): working
  orders canceled, positions removed with no P&L, both journaled. A mirror is left to its owner.
- `AlertHost` owns the pure crossing engine, persistence commands, and evaluated snapshot. Alert
  editors hold quote demand while open; banners project triggers into every workspace.
- Drawings store time/price anchors per chart. The interactive layer handles gestures/hit tests and
  reports commands; renderers project coordinates each frame
  ([drawing tools](../drawing-tools.md)).
