# Cache architecture

Regenerable data lives in `paths::cache_dir`, never the user-data folder: macOS
`~/Library/Caches/es.nico.degenview`, Windows `%LOCALAPPDATA%\es.nico.degenview\Cache`, and Linux
`$XDG_CACHE_HOME` or `~/.cache`. `DEGENVIEW_CACHE_DIR` overrides it. Missing, unreadable, or invalid
files are misses.

| Path | Data | Owner |
| --- | --- | --- |
| `images/<prefix>/<url-hash>` | Logo bytes | `image::loader` |
| `lookups/<namespace>.json` | Icon URLs, CoinGecko index, provider catalogs | `cache::lookup` |
| `fx/*.json` | Fiat and BTC history | `service::fx` |

- `CachedImageLoader` serves memory → disk → dedicated network workers. After 30 days it shows stale
  data while refreshing; downloaded bodies must identify as images; failures retry after three
  minutes.
- `icon` caches resolved artwork for 30 days, clean misses for one day, and never caches failures.
  CoinGecko's top 250 and names last one day.
- Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Robinhood, Hyperliquid, Alpaca and Oanda catalogs refresh daily, search locally, and serve stale on error. A `Catalog` is built from the `MarketContext` of its venue: it reads and writes the lookup cache through the context's `CacheStore` port (a venue's tests give it an in-memory one) and adds its memory to the context's `catalog::registry::Registry` as it is built, so clearing the cache (`wiring::catalogs().clear_memory()`) empties every list held in memory without any list of venues to keep.
- Ten seconds after launch, `cache::disk::prune` removes images older than 90 days, then oldest files
  until below 75% of 128 MB. Lookup entries expire after 90 days.
- Settings ▸ Storage clears only these cache areas, increments the write generation, drops all
  in-memory layers, and forgets egui textures off the UI thread. In-flight old-generation writes
  are discarded.
- Candle cache (`service::cache`) is memory-only (not persisted, so a restart refetches), keyed by
  source/symbol/interval, at most 64 series, and holds only the slow providers (`cache::policy`:
  CoinGecko, DexScreener, Coinbase, OKX (300 candles a request), Alpaca; Binance answers in one request and has a live feed).
  Fresh candles are served as held (CoinGecko 120 s, DexScreener 30 s); older ones are patched by
  fetching the last four candles (`TAIL_LIMIT`) instead of the whole series, and a tail that leaves
  a gap falls back to a whole fetch. A series' age counts on the wall clock from when its request
  was sent, so it grows while the computer sleeps and no candle that closed later counts as known.
  Calls for one series share one request. `cache::control::clear` empties it.
- Older candle pages (`service::chart_series::store`) are memory-only too, keyed by market (with
  session) and timeframe, so a timeframe switch and back, or a replay start years back, does not
  page the history down again. A series holds sorted candles and the time ranges known complete:
  a page of the newest candles before `E` is complete from its first candle to `E` (an empty page
  marks the venue's start; a short one proves nothing), the newest window from its first candle to
  its last closed one (the forming candle is never kept). Ranges that touch join, so the sliding
  newest window keeps joining the older pages. `chart_series::page` serves the kept run before `end`
  (up to the caller's cap, at most 10,000) once it holds a page of it or the venue's start. At most
  300,000 candles in all (least recently used series go whole); a range is believed 4 hours. Never
  kept: errors, a market that cannot page back or restates history (the user's data, formulas
  over it), MetaTrader (the terminal fills its history as asked), a venue that keeps its own
  archive (Tiingo), Yahoo (unadjusted before a split), and formulas over any of these. A change to
  the user's data, or a closed candle whose open has moved (a split), drops the series.
  `cache::control::clear_memory` empties it.
- CoinGecko and GeckoTerminal share per-host rate limiters and each has a one-worker lane in
  `work_queue::submit_for`, so a request waiting for its slot never holds a general worker. Their
  charts refresh every 15 s (45 s after an error) rather than every 5 s. A pool's GeckoTerminal
  network is remembered 30 days in the `geckoterminal_networks` lookup namespace.
