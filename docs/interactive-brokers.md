# Interactive Brokers (Trader Workstation / IB Gateway)

`DataSource::Ibkr` charts and prices **US shares, funds and their options** from the person's own Trader Workstation
(TWS) or IB Gateway, through its API socket. The program holds the sign-in to Interactive Brokers, so
the app keeps **no key, token or password** for it, and it never places an order (market data only;
live trading is Settings ▸ Brokers). What the person sees is what their market data subscriptions
allow: real-time where they subscribe, delayed otherwise (the connection asks for
`DelayedFrozen`, which is real-time when subscribed and delayed when not).

## Shape

| Piece | Where |
| --- | --- |
| The source, its natives (1m 5m 15m 30m 1D), grid (`Grid::UsEquities`), grammar (`BRK.B`) | `crates/market-core` (`source.rs`, `natives/mod.rs`, `grammar/ibkr.rs`) |
| The port: `Gateway { check, bars, search, prices }` and its typed answers | `crates/market/src/ports/gateway.rs`; `FakeGateway` in `ports::fakes` |
| The venue: candles (paged by `kline_endpoint`), search, quotes, the program's error codes → `ErrorKind` | `crates/market/src/ibkr/` |
| The real client (`ibapi`, blocking, no async runtime), connection, pacing, kept bars | `src/service/wiring/gateway/` |
| The one setting, `ibkr.connection` (host, port; this computer only) | `service::ibkr`, Settings ▸ Market Data ▸ Interactive Brokers (`ui::settings::ibkr`) |

The market crate has no network: a venue test gives it a `FakeGateway`. Only `service::wiring::gateway`
names `ibapi`.

## What it serves

- **US stocks and ETFs on SMART, in USD.** Intraday charts default to Regular. Extended asks
  for trades with `useRTH=0` and keeps 04:00–20:00 New York (17:00 on half days), including
  volume. Options and daily or longer charts stay regular. The **23 hours** session
  uses SMART from 21:00 the previous evening. **24 hours** adds EARLY from 20:00 to 21:00.
  On API 228 the Gateway rejects the old OVERNIGHT exchange with error 10375 and names
  EARLY as its replacement. Each feed contributes only its own interval, before folding.
  A period with no EARLY data keeps the available SMART bars. Other errors are reported.
- **Natives** 1m, 5m, 15m, 30m, 1D. Hours, weeks and months fold from half hours and days on the
  session grid. IBKR's own `1 hour`, `1 week` and `1 month` bars are **not** used: how they align with
  `Grid::UsEquities` was not measured.
- **Ids.** The program writes a share class with a space (`BRK B`); the id is `BRK.B` (`wire::ticker`,
  `wire::id`).
- **Days** are dated by the program as `YYYYMMDD`; the venue puts them on the UTC midnight of their
  trading date (`Stamp::Day`). Intraday bars are epoch seconds.
- **Search.** `matching_symbols`, then `contract_details` (once per share, kept) for the company name
  and whether it is an ETF (`stockType`). Only USD listings on US primary exchanges are kept
  (`US_EXCHANGES`); OTC and Pink are not.
- **Prices.** One short market data stream per share (not a snapshot: snapshots can be charged), the
  last trade and the close tick. Each group of up to 16 streams shares a three-second deadline
  so a slow symbol does not add a separate timeout to every row. The watchlist asks every 15 s.
  A live or delayed last-trade timestamp identifies pre-market, post-market and overnight trades. The close
  tick has no date, so the venue reads the two regular daily closes in the background once
  per share and break. A regular chart can show the timestamped trade on the first poll.
  The watchlist shows the comparison once a poll has the matching dated close.
  Each close lookup runs separately on one background worker, sharing the gateway's history
  pacing with charts. A failed lookup waits a minute before retrying. Work that has waited
  past the next regular open is discarded.
- **Delayed quotes.** The gateway's reported market data type and delayed tick IDs identify
  delayed US quotes per symbol. The watchlist, price alert editor, alert centre and MCP report a 15-minute delay. Price alerts
  allow that delay plus the usual minute of tolerance, retaining the original trade time.
  Live quotes still have a one-minute limit. A missing trade time never becomes the poll time
  for alerts.

## Options

Contracts are named by their OCC symbol, as for Yahoo Finance and Alpaca (`DataSource::lists_options`);
to the program that is its local symbol with the root padded to six (`bars::contract`).

- **Chain** (`crates/market/src/ibkr/options.rs`): dates from the program's option parameters
  (standard multiplier 100 only), one date's contracts from `contract_details` (adjusted roots such as
  `AAPL1` are left out). Only the 40 contracts nearest the share's price are marked (bid, ask, last,
  volume, open interest), one short stream each, as the program limits streams; the others list
  their strike alone. No implied volatility is read: the app solves it from bid and ask.
- **Bars.** The program has no end-of-day bars for options, so a contract's natives are 1m to 30m
  and its days fold from half hours. History is asked three times further back than a share's, as a
  thin contract has bars missing. A request is never longer than 365 days (the program wants years
  past that).
- Contracts carry no delay mark, as shares carry none.
- A share class (`BRKB` in a contract's root) does not reopen its chain from a chart.

## Connection

- With no port saved the app tries `127.0.0.1` on **7496** (TWS live), **7497** (TWS paper),
  **4001** (Gateway live) and **4002** (Gateway paper), in that order. A saved host and port are the
  only address tried. The connection is direct (no proxy), as it is a program on the same computer.
- Client ids 4300 to 4309, the first the program does not refuse as in use.
- A failed connection is believed for 4 s, so a picker search without TWS running does not retry at
  every key press. Nothing reaches the person unless they asked for Interactive Brokers: the picker
  reports `NotListening` and `SignedOut` only for a search naming it (`notice::empty_list_failure`);
  a chart says `ErrorKind::NotListening` ("Start Trader Workstation…") or `SignedOut`.
- `ibapi` reconnects a lost connection by itself (twenty attempts, up to 30 s apart) and a request made
  meanwhile waits for that. The gateway therefore drops a connection that is not up
  (`Client::is_connected`) and connects afresh, which answers "not running" at once or finds the
  program again; the wait for a first answer is in 2 s slices that check the link. Without this a
  chart whose program was closed spun for minutes (found with the fake, 2026-12-23). The program's
  calls run on a lane of their own (`work_queue`, as MetaTrader's), so waiting for it never holds
  the general workers other providers' charts use.
- The program asks the person to accept a new API client the first time (unless 127.0.0.1 is a trusted
  IP). Leave **Read-Only API** on.

## The program's limits (kept by the gateway, not the venue)

- History requests are spaced 450 ms apart (the program refuses identical requests inside 15 s, more
  than 6 per contract in 2 s, and 60 small-bar requests in 10 minutes).
- The newest bars of a chart come from **one `keepUpToDate` request per symbol, feed and bar size**
  (`bars::Live`): the first ask sends it and waits for the bars; later asks (the chart refreshes every
  5 s) are served from what it streamed since. Up to six primary subscriptions and six
  EARLY companions are kept, each dropped after 150 s unasked. A larger request reuses
  the subscription if both counts translate to the same duration.
- TWS updates a kept request every 5 s while its market trades. Without real-time permission it
  sends the first bars and then nothing, with no error, so a request that has been silent for 60 s
  while that feed is open is replaced (`bars::Patience`). History has no entitlement flag of its
  own. For a request that never streamed an update, keep asking while the clock 15 minutes
  behind is inside the feed's session. Refresh once more after that clock passes the close
  if the last successful request could still have held a partial bar. Each feed follows
  its own calendar, including early closes.
- An EARLY latest request that returns no data keeps SMART bars available. Calls for the same
  ticker, bar size and history duration share one attempt. A longer window can still
  find older trades. Wait a minute before retrying, then double the wait
  up to five minutes. The next EARLY open can shorten the wait after the 15-second pacing
  window. Success and reconnection clear the backoff. Dated pages are independent.
- Older pages are one request per feed, `ending` where the chart's oldest bar begins.
- Duration is asked as whole days with two to spare for holidays (`bars::duration`); the venue keeps
  the newest `count`.

## Trying it without an account: the fake Trader Workstation

`service::wiring::gateway::fake_tws` is a TCP server that speaks the part of the API protocol the
gateway uses (`ibapi` 6.3.1, protobuf frames, server version 228): handshake, client ids, symbol
search, contract details, history with `keepUpToDate`, market data with delayed and refused cases,
the program's error codes, a dropped connection. Its prices are a function of time, so every bar
size is exactly made of the 1 minute bars it holds, in shares. `fake_tests.rs` runs the real
`TwsGateway` against it on loopback in `cargo test`; `cargo run --example fake_tws -- 7497` runs
the same server as a program, for a person or a virtual machine to point Settings ▸ Interactive
Brokers at (`--delayed`, `--refuse-data`, `--pacing=SECONDS`, `--now=UNIX_SECONDS` change what it
does; `--start=UNIX_SECONDS` starts the clock there and lets it run, for watching a session go by).

What it proves: the client and the gateway agree on the wire, the pacing and the kept live bars
work, errors reach the venue typed. What it cannot prove: anything about Interactive Brokers' own
data or behaviour. Its sessions are New York's with the full holidays but no half days; it was
written from `ibapi`'s decoders, so a protocol detail the real program does differently would be
copied into both. The first run it was used on found one real bug (a last price sent with its size
reaches the client as `TickTypes::PriceSize`, which the price reader ignored).

Volumes are in shares: `ibapi` pins the program's `MARKET_DATA_VOLUMES_IN_SHARES` at server version
220, and the client asks for 213 to 228, so a current program sends shares (lots only on older ones).

## Windows Gateway check, 2026-12-30

A read-only Windows harness used the app's gateway and market venue on a separate client ID.
The Gateway returned numeric history end markers. With `ibapi` 6.2.0 this ended the
subscription with a parse error after the initial bars, failed older pages and left
the watchlist without its regular closes. The fake now sends Unix seconds for intraday
bars and `YYYYMMDD` for days, the formats the 6.3.1 decoder accepts.

With 6.3.1, NVDA, AAPL and SPY each returned all 192 five-minute candles for December 29,
from 04:00 through 19:55 New York, with volume in both extended periods. On December 30
all 78 regular candles per symbol matched the same candles in Extended, including volume.
An older NVDA page returned 400 candles. Post-market quotes for all three showed the
dated regular close on the next round. The last trades were about 15 minutes delayed. On the delayed NVDA chart,
the forming five-minute bar updated its high, close and volume at the 60-second retry.

With a second login on the same Gateway, all three symbols reported `Realtime`
both for an explicit live request and for the app's `DelayedFrozen` request. The
watchlist received post-market prices and dated closes. NVDA's forming five-minute
bar gained volume at each of three five-second checks.

On December 30 the NVDA 24-hour session held 1,440 minutes with 127,451,607 shares.
Five-minute, half-hour, hourly and four-hour bars covered the same span with the same total
volume. The 23-hour, extended and regular sessions had 276, 192 and 78 five-minute bars.
During the following night EARLY updated the newest bar while SMART stopped at the post-market
close. NVDA, AAPL and SPY overnight quotes referenced December 30's regular close.

Still to verify: pre-market quote ticks,
volume units against TradingView, depth of 1m and 5m history, whether 1h/1W/1M could
be native, connection prompts and pacing under a long paged history.
