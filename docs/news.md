# Market news

A panel of headlines beside the charts, and a lightning bolt on a chart's newest bar when a story
about its market is new. It follows TradingView's news, measured on its site on 2026-12-30.

## Where it shows

- **Panel** (`workspace/news/`, `ui/news/`): the toolbar's News button, docked like the economic
  calendar. Whether it is open is saved with the tab.
  - Scope: **Symbol** (the focused chart), **Watchlist** (the list the sidebar shows, at most
    `Query::MARKETS` markets) or **All**.
  - Publishers can be hidden. Scope and hidden publishers are the `news.filters` setting, this Mac
    only.
  - A row is the markets' logos, the age and publisher, and the headline. A story opens in the
    panel with Previous and Next, a link to the publisher and Copy link.
  - A story that arrives while the list is on show is lit twice, in gray.
  - Older pages load when the end of the list comes into view (Alpaca only; the other feeds have
    no pages).
- **Chart marker** (`EventKind::News`, `EventMarkers::latest_news`): on the newest bar while the
  newest story is at most a day old. A click opens "Latest updates". No marker during a replay.

## Feeds

| Feed | Markets | Key | Stream | Older pages |
| --- | --- | --- | --- | --- |
| Alpaca `/v1beta1/news` | US stocks and ETFs by ticker, and everything | The Alpaca login | `wss://stream.data.alpaca.markets/v1beta1/news` | `next_page_token`, 50 a page |
| Yahoo search `news` | Stocks, indices, futures, pairs, coins by name | None | No | No |
| Cointelegraph, The Block, Decrypt RSS | Coins, and everything | None | No | No |

Measured 2026-12-30:

- Alpaca had no crypto, forex or ETF stories (`BTC/USD`, `BTCUSD`, `EURUSD` and `SPY` empty), named
  `fiscal.ai` as the source, and reached back to about April 2026. The limit is 50 a page and 200
  requests a minute.
- The news search is sent without Yahoo's session crumb: with it, `bitcoin` answers no stories.
- Yahoo finds nothing under `BTC-USD` or `SIE.DE`, so a coin is asked for by name and a share
  listed abroad by its company. It answers a browser-like client only.
- biquote's `/api/news/market` passes Google News and Hacker News through and ignores the symbol:
  not used.
- Finnhub and Tiingo refused keyless requests; Tiingo's news is a paid add-on. dxLink has no news
  events. Interactive Brokers' news needs a subscription in Trader Workstation. None of them is used.

A story shows the text its feed gives and links to its publisher: Alpaca's `content` (else its
`summary`), and of an RSS item only the publisher's summary (`description`, never
`content:encoded`).

## How a list is made

1. `model::news::subject` says what the feeds can be asked about a market. Prediction markets,
   formulas, user series, open interest and line charts have no news.
2. `host::news::NewsHost`, shared by all windows, asks each feed when its answer is stale and
   somebody looks: Alpaca every 5 minutes (its socket fills the gap while the panel is open), the
   others every 3, a failure after 1, twice as long after each one more in a row (15 minutes at
   most). Requests run on `work_queue::NEWS`.
3. `model::news::feed` keeps what is about the query (a publisher's feed names no markets, so a
   coin is found in the headline by name or by a ticker of three letters or more that is no common
   word; `$S` and `(S)` count. A name is capitalised where the name is, and one of up to four
   letters does not end a compound (`Quantum-Safe`); currencies named `…coin` are written small), lists each story once, and orders them. The host dates a story its feed puts in the future by when it was first had. A Yahoo answer to a
   coin's name is kept only where Yahoo tags it `<TICKER>-USD`: `sui` also finds Sun Communities.

## Limits

- The panel lists live news during a replay; only the chart marker is hidden.
- Not asked about (no news rather than the wrong news): DEX pools, Hyperliquid's builder markets,
  a CoinGecko coin outside the loaded ranking, a foreign share with neither a company name nor an
  exchange suffix.
- A stock perpetual on a coin exchange (`TSLAUSDT.P`) is read as a coin, and finds news only if a
  coin of that ticker is known.
- No category chips and no "Key facts": no feed used here classifies stories, and Key facts is
  TradingView's own AI summary.
- No news notifications and no flash or urgency styling.
- MCP and Doji have no news tool.
