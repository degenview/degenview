# dxFeed

A market source (`DataSource::DxFeed`, `DXFEED:`) read over dxLink, dxFeed's JSON protocol on a
WebSocket: the public demo (`wss://demo.dxfeed.com/market-data/dxlink-ws`) or the user's own
account. Off until turned on in Settings ▸ Market Data ▸ dxFeed; `DXFEED:` in the picker asks even
then, so that the answer says it is off.

## Shape

| Part | Where |
| --- | --- |
| Port: the connection in force, and one conversation with a deadline | `degenview_market::ports::dxlink` |
| Venue: candles, live candles, quotes, live quotes, search | `crates/market/src/dxfeed/` |
| Ids, what kind of market one is | `degenview_market_core::market::grammar::dxfeed` |
| Settings (`setting` table), token (password storage, kept for the host it was typed for), socket | `src/model/dxfeed.rs`, `src/store/dxfeed.rs`, `src/service/dxfeed.rs` |

## Protocol

SETUP, then for an account AUTH; CHANNEL_REQUEST `FEED`, FEED_SETUP, FEED_SUBSCRIPTION. An
account's server takes the last three only after `AUTH_STATE` `AUTHORIZED` (`venue::socket::Gate`);
the demo takes all at once. A KEEPALIVE goes every 20 s (the server closes a silent client after 60).

- **Candles**: `AAPL{=5m}` with `fromTime`. The answer is everything since, newest first, its last
  event flagged `SNAPSHOT_END` or `SNAPSHOT_SNIP`; there is no end time to ask, and about 8,000
  candles of a length are within reach. Shares' intraday candles are asked with `tho=true,a=s`
  (regular session, cut from its open). Indices are asked plainly and sit on the UTC clock: the demo
  answers `SPX{=5m,tho=true}` and `SPX{=5m,a=s}` with nothing, though `VIX` takes both. A count of
  one is left out (`{=d}`), as dxFeed writes it back.
- **Silence**: dxFeed says nothing of a symbol it does not know, so a deadline passing with nothing
  heard is "no data".
- **Quotes**: a `Trade` subscription streams the watchlist's prices
  (`dxfeed/quote_stream.rs`). A poll beside it (one conversation a round) reads `Trade` and the
  daily candles: the close before the trade's day, and whether the market is trading. A US id's day
  is New York's; an index with a venue after its colon (`HSI:HK`) counts UTC days.
- **A rejected token**: the server says `AUTH_STATE` `UNAUTHORIZED` on connecting and again after a
  token it does not take, or an `ERROR` `UNAUTHORIZED` (`wire::Refusals`). Read from the dxLink
  specification; not seen against a real account.
- **A settings change** reopens the candle and quote sockets and forgets the cached candles.
- **Older history**: a snapshot cut off by the deadline with less than a page before the wanted
  time is an error, not the end of the history.
- **Search**: the demo's instrument list (`https://demo.dxfeed.com/ipf?TYPE=…`, its published
  `demo`/`demo` login), kept a day, plus a `Profile` lookup of the exact symbol typed, which finds
  anything else the connection serves. An account's own instrument list is not read. The same list
  names chart headers and watchlist rows (`stock_listing`); it gives no exchange.
- **Not set up**: an account without its address or a token saved for that address's host
  (`Settings::token_host`) is `MissingKey`, not "off".

## Futures' terms

dxLink states no tick or contract size: `Profile` has no field for them, and only the demo's
instrument list is read, which holds `/ES` alone of the futures. The ticks, point values and
currencies of the usual CME, CBOT, COMEX, NYMEX and CFE
products are written in `degenview_market_core::market::dxfeed_futures`, matched by product and
exchange, so every expiry has its own (`DataSource::min_tick`, `quoted_decimals`, Pine's
`syminfo.mintick` and `pointvalue`, paper orders in whole contracts). An index is written to two places. A product not listed there
has decimals by the price's size, a tick inferred from the bars and a point value of 1. Add it to
the table.

## Ids

As dxFeed writes them: `AAPL`, `SPX`, `BTC/USD:CXDXF`, `/ES:XCME` (a leading slash is a future).

## Limits of the demo

About 15 minutes late, roughly 90 listed instruments; forex and futures candles answered nothing
when probed. Not verified: an account's endpoint and token (the sign-in order follows what
Tastytrade's users reported and a fake server).

## Before dxFeed was a source

The card added a custom stream source (series `CUSTOM:DX_…`). Those sources keep working as
ordinary streams on Settings ▸ Custom Sources.
