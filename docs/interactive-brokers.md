# Interactive Brokers (Trader Workstation / IB Gateway)

`DataSource::Ibkr` charts and prices **US shares, funds, their options and CME Group futures** from the person's own Trader Workstation
(TWS) or IB Gateway, through its API socket. The program holds the sign-in to Interactive Brokers, so
the app keeps **no key, token or password** for it, and it never places an order (market data only;
live trading is Settings ▸ Brokers). What the person sees is what their market data subscriptions
allow: real-time where they subscribe, delayed otherwise (the connection asks for
`DelayedFrozen`, which is real-time when subscribed and delayed when not).

## Shape

| Piece | Where |
| --- | --- |
| The source, its natives (1m 5m 15m 30m 1D), grid (`Grid::UsEquities`), grammar (`BRK.B`) | `crates/market-core` (`source.rs`, `natives/mod.rs`, `grammar/ibkr.rs`) |
| Futures products, ids, roll rule | `crates/market-core/src/market/cme.rs`; venue `crates/market/src/ibkr/futures.rs`; client `service/wiring/gateway/futures.rs` |
| The port: `Gateway { check, bars, search, prices }` and its typed answers | `crates/market/src/ports/gateway.rs`; `FakeGateway` in `ports::fakes` |
| The venue: candles (paged by `kline_endpoint`), search, quotes, the program's error codes → `ErrorKind` | `crates/market/src/ibkr/` |
| The real client (`ibapi`, blocking, no async runtime), connection, pacing, kept bars | `src/service/wiring/gateway/` |
| The one setting, `ibkr.connection` (host, port; this computer only) | `service::ibkr`, Settings ▸ Market Data ▸ Interactive Brokers (`ui::settings::ibkr`) |

The market crate has no network: a venue test gives it a `FakeGateway`. Only `service::wiring::gateway`
names `ibapi`.

## What it serves

- **Stocks and ETFs on SMART, in USD, regular session only.** No pre or post market (`has_extended_hours`
  is false), no non-US listings or forex yet. Options are those of US shares and funds (see Options).
- **CME Group futures** on CME, CBOT, NYMEX and COMEX, their whole session (see Futures).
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
  last trade and the previous close, read for up to 3 s. The watchlist asks every 15 s.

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

## Futures

36 products (`cme::PRODUCTS`): equity index (ES NQ YM RTY, micros), Treasuries (ZT ZF ZN ZB), metals
(GC MGC SI SIL HG PL PA), energy (CL MCL BZ NG HO RB), grains (ZC ZW KE ZS ZM ZL) and currencies (6E
6B 6J 6A 6C). Livestock (other hours), crypto futures (now around the clock) and everything else the
exchanges list are not. A product is a table row: name, exchange, the program's symbol and
multiplier, tick, contract size, decimals, grid, month cycle, roll rule and mark.

- **Ids** are TradingView's. `ES1!` is the front month; `ESZ2026` is December 2026 (month codes
  `FGHJKMNQUVXZ`, four digit year). A search takes `ES`, `/ES`, `ES1!`, `ESZ6`, `ESZ26`, `ESZ2026`
  and the names (`gold`, `corn`, `treasury`). A root lists the front month and the four coming ones.
- **Rollover** is decided here, not by the program. Its own continuous contract (`CONTFUT`) serves no
  page older than the newest and streams no updates, so `ES1!` is cut from dated months, each kept
  for the days it was in front. **Nothing is adjusted**: a roll shows the gap between the two
  contracts. The rule per product (`cme::Roll`) is what TradingView's `1!` daily charts did in
  2025-2026: the next month takes over a fixed number of sessions (NYSE holiday calendar) before

  | Products | Sessions before | Of |
  | --- | --- | --- |
  | ES, NQ, YM, MES, MNQ, MYM | 3 | last trading day |
  | RTY, M2K, CL, BZ | 2 | last trading day |
  | MCL, currencies | 1 | last trading day |
  | NG | 0 (on the day) | last trading day |
  | ZC | 10 | last trading day |
  | HO, RB | 11 | last trading day |
  | ZL | 16 | last trading day |
  | GC, MGC, SI, SIL, HG, Treasuries | 2 | 1st of the contract month |
  | PL | 3 | 1st of the contract month |
  | PA | 0 (first session) | 1st of the contract month |
  | ZW, KE, ZS, ZM | 10 | 1st of the contract month |

  All 36 were compared with TradingView's `1!` daily bars over 2025 and 2026, matching each day to
  the contract with the same bar: the front month agrees on every day matched. Months outside a
  product's cycle are skipped (GC: G J M Q Z; ZS: F H K N X; ZM and ZL: F H K N Z, never August,
  September or October).
- **Requests.** A front month asks its older months again on every refresh, and the program refuses
  repeats, so past futures bars are held for ten minutes. A thin month is asked again until it
  reaches the day it took over.
- **History** is paged month by month (`Ibkr::continuous_page`). The program keeps expired futures for
  two years; two months in a row with no bars end the paging. A monthly-cycle product (CL, NG) on a
  daily chart is some 24 requests, spaced 450 ms like all history.
- **Sessions** are `Grid::Globex` (18:00 to 17:00 New York; index, Treasuries, metals, energy,
  currencies) or `Grid::Grains` (20:00 to 08:45 and 09:30 to 14:20), the trading day named by its
  close. Exchange holidays are not modelled. Bars are asked with `useRTH=false`, so hourly bars fold
  from half hours including the night.
- **Days** are the program's trade bars. IB documents that their close can be the settlement price,
  published hours after the session (not measured).
- **Price and size.** Decimals, tick and contract size come from the table. Grains are quoted in US
  cents. The program says its own unit per contract (`price_magnifier`, 100 for cents) and the
  gateway converts where it differs from the table's. Treasuries are written to five places.
  Volume is in contracts.
- **Countdown** follows the grid's hours; a contract month that is past (`cme::month_is_over`) is
  shut. Its last trade day is not known without the program, so within the expiry month an expired
  contract still counts. **Delay** is not marked: it depends on the account, as for shares.
- **Logos** are emblems (index numbers, metal symbols, oil, flags). Grains and Treasuries show letters.
- Paper trading books them as futures with their contract size. No live order is sent from this source.
- IB needs a CME, CBOT, NYMEX or COMEX market data subscription for real-time. Without it quotes are
  delayed (the connection asks for `DelayedFrozen`). IB documents that history needs a live Level 1
  subscription, so a chart may be refused (shown as not in the account's plan); `ibapi`'s
  measurements on a paper account without one were served `ES` bars about ten minutes old and no
  updates, which the kept request's re-ask every minute covers.
- IB leaves some trades (blocks, combos) out of its volume, so it can be below the exchange's.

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
- The newest bars of a chart come from **one `keepUpToDate` request per chart and bar size**
  (`bars::Live`): the first ask sends it and waits for the bars; later asks (the chart refreshes every
  5 s) are served from what it streamed since. At most 6 are kept, each dropped after 150 s unasked;
  asking for more bars than it holds replaces it.
- TWS updates a kept request every 5 s while its market trades. Without real-time permission it
  sends the first bars and then nothing, with no error, so a request that has been silent for 60 s
  while the market is open is replaced (`bars::Patience`).
- Older pages are one request each, `ending` where the chart's oldest bar begins.
- No question waits without end: contract details and history give up after 40 s of silence
  (`TwsGateway::answer`, in 2 s slices that check the link), where the library waits without limit
  or 30 minutes.
- A product's months are listed again every six hours. If the program then refuses or says nothing,
  the list held stands and is asked for again a minute later, so an open chart keeps working.
- Duration is asked as whole days with two to spare for holidays (`bars::duration`); the venue keeps
  the newest `count`.

## Trying it without an account: the fake Trader Workstation

`service::wiring::gateway::fake_tws` is a TCP server that speaks the part of the API protocol the
gateway uses (`ibapi` 6.2, protobuf frames, server version 228): handshake, client ids, symbol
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

## Not verified against a live program

`ibapi`'s live measurements (`docs/wire-facts`, paper TWS) confirm for futures: `6E` is asked as
`EUR`; `CL`'s contract month is the delivery month (the one after its last trade); `ZC`, `ZS`, `ZW`
and `ZL` prices are in cents and `ZM`'s in dollars.

**Futures were built and tested against the fake only.** Check on the first live run with a CME
subscription: the contract details of each exchange (symbols, especially `6E`'s `EUR`, `SIL`'s `SI` at
multiplier 1000, `KE` and `HG` (their price units are not in `ibapi`'s measurements), the trading
classes; `real_expiration_date`); whether delayed history is served to every account; that history of an expired month
answers by contract id with `include_expired`; the dates of intraday bars in the evening session; the
daily close against the settlement; the last trade days the program reports against TradingView's;
`6J` price units.

This was written from `ibapi`'s documented wire facts and its source; no TWS or IB Gateway was
available when it was built (the fake above stands in for the wire). **Check on first live run:** volume units against TradingView (shares,
not lots, as the server version implies); the open of a daily bar; that the `DelayedFrozen` switch returns delayed prices without a
subscription; history depth for 1m/5m; whether 1h/1W/1M could be native; the previous close tick
(`Close`) before the open; the connection prompt wording; pacing under a long paged history.
Compare candles with TradingView (`NASDAQ:AAPL`) before calling it done, as for any new market.
