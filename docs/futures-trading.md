# Futures trading (reading on BingX, trading on Hyperliquid)

A position model for perpetual futures and a first, read-only stage on BingX USDT-M perpetuals.
On BingX, stage 1 (read only) is built and **has not been run with a key**; stages 2 and 3 are not. On
Hyperliquid all three are built ([below](#trading-as-built)) and were tried by hand on the real exchange
with a small amount; the crate's `docs/hyperliquid.md` says what was tried and what was not. It extends [Live trading](broker-trading.md), and the rules there all
apply: real money, the exchange is the source of truth, no side doors from Pine, alerts, webhooks or
MCP, no funds movement.

## Stages

| Stage | The user can | Real money at risk |
| --- | --- | --- |
| 1. Read-only | See margin, open positions and working orders, and each position's entry and liquidation price on its chart | No: nothing is sent except reads |
| 2. Demo orders | Open, close and protect positions on BingX's demo (VST) | No |
| 3. Real orders | The same on the real account | Yes |

Stage 3 starts only after stage 2 has been run through with a real BingX key. This document designs
stage 1 in full and lists what stages 2 and 3 must solve, so that stage 1 does not box them in.

## What existed before

* The app charts BingX perpetuals (`BTCUSDT.P`) from public data.
* `degenview-brokers` 0.14.0 trades spot only. `AccountKind::Derivatives` is declared and unused; its
  comment says derivatives bring their own position and margin models instead of reusing spot
  balances.
* The BingX spot adapter has never run with a key. It refuses `.P` symbols.
* Paper trading has positions (`PaperPosition`, `ui/paper/tables.rs`), tied to the paper engine's
  types. The live side has none: `TradingBackend` offers balances, orders and fills.

## Venues

Two new venues, as Bitget and Bitget Demo are two today:

| Id | Name | Host | `real_money` | Products |
| --- | --- | --- | --- | --- |
| `bingx-perp` | BingX Futures | `open-api.bingx.com` | `true` | USDT and USDC perpetuals |
| `bingx-perp-demo` | BingX Futures Demo | `open-api-vst.bingx.com` | `false` (wears `TEST`) | VST perpetuals |

Both name `bingx` as `market_source`. The futures venues resolve only `BTCUSDT.P` (to the product
`BTC-USDT`); the spot venue keeps resolving only `BTCUSDT`. Neither substitutes the other.

A venue is one account to the runtime (it takes the session's first), which is why futures is not a
second account kind inside the spot venue.

**The demo shares the live key.** BingX has no demo-only key: the same key and permissions work on
both hosts. So the demo venue's host is fixed in the adapter, never a setting, the client never
follows a redirect (already true), and a test fails if the demo descriptor can reach the live host.
Its setup steps recommend a sub-account key with an IP allow list, as BingX's own reference does.

The `.pro` fallback hosts BingX documents for reads are not used, as the spot adapter does not use
them.

## Model (`degenview-brokers`)

New, in `model/position.rs`. Money is `Decimal`, as everywhere.

```rust
pub enum PositionSide { Long, Short }
pub enum MarginMode { Cross, Isolated }

pub struct Position {
    pub account: AccountId,
    /// The broker's id for the position, where it has one.
    pub id: Option<String>,
    pub product: ProductId,
    pub side: PositionSide,
    /// Base asset, always positive.
    pub size: Decimal,
    pub closable_size: Option<Decimal>,
    pub entry_price: Decimal,
    pub mark_price: Option<Decimal>,
    pub liquidation_price: Option<Decimal>,
    pub leverage: Option<Decimal>,
    pub margin_mode: Option<MarginMode>,
    pub margin: Option<Decimal>,
    pub unrealized_pnl: Option<Decimal>,
    pub realized_pnl: Option<Decimal>,
    pub settle_asset: String,
}

pub struct MarginSummary {
    pub account: AccountId,
    pub asset: String,
    pub wallet_balance: Option<Decimal>,
    pub equity: Option<Decimal>,
    pub available_margin: Option<Decimal>,
    pub used_margin: Option<Decimal>,
    pub unrealized_pnl: Option<Decimal>,
}
```

Rules:

* A value the venue did not send is `None` and draws as `—`. The app never computes a liquidation
  price, a margin or a P&L of its own: each venue's formula differs, and a wrong liquidation price is
  worse than none.
* A position is identified by `(account, product, side)`. Hedge mode can hold a long and a short in
  one market; one-way mode holds one of them.
* A venue that reports a signed size (one-way mode elsewhere) is turned into side and size by its
  adapter.

### Traits and runtime

`Connection` gains, with defaults so that no spot adapter changes:

```rust
fn positions(&self) -> Result<Vec<Position>> { Ok(Vec::new()) }
fn margin(&self) -> Result<Vec<MarginSummary>> { Ok(Vec::new()) }
```

`BrokerSnapshot` gains `positions`, `margin` and `positions_ms`. `Descriptor` gains
`positions: bool` (the venue has positions) and `read_only: bool` (this adapter sends nothing).

* The list of positions is replaced whole by each read. It does not go through the `Book` reducer: a
  position has no lifecycle to order.
* The stream says only that something changed (`StreamEvent::Gap`), and the runtime reads the
  account again. BingX's `ACCOUNT_UPDATE` has no liquidation price and no leverage, and one source of
  truth is simpler than a merge.
* Positions are read apart from orders and fills, so a row that cannot be read leaves the rest of the
  account working.
* P&L and liquidation price move with the market while the stream says nothing. So the runtime also
  re-reads while something on screen wants positions (`want_positions`, like `want_quote`), every
  5 seconds, and at the usual safety poll otherwise.
* A failed read keeps the last list and its `positions_ms`. The app shows the age once it is over
  30 seconds, and says the connection is down when it is.

`read_only` is needed because blocking the ticket through `Capabilities` is not enough: cancelling is
offered whatever the capabilities say. With `read_only` the runtime answers `place`, `cancel` and
`amend` with `Unsupported`, and the app offers none of them.

## BingX adapter, stage 1

`bingx/perp/` in the crate. The endpoints, and what to check with a key, are listed in the crate's
`docs/bingx.md`. Amounts that arrive as JSON numbers go through their shortest text form into
`Decimal`, exact to about 15 significant digits.

Stop and take-profit orders show as what they are: `OrderType` gained `StopMarket`, `TakeProfit` and
`TakeProfitMarket`. Position mode is not read, and `LiveOrder` has no position side or reduce-only
flag: both belong to stage 2.

## App, stage 1

* `trading/model.rs`: `PositionRow`. `TradingBackend::positions()` with an empty default. The app
  still names no broker; it goes by the descriptor's flags.
* Panel: a **Positions** tab on venues that have positions, first and selected by default: market,
  side, size, entry, mark, liquidation, leverage and margin mode, margin, unrealized P&L. The account
  strip shows equity, available and used margin. The Balances tab is not shown for these venues.
* Chart (`BTCUSDT.P` from BingX only): an entry line with side, size and P&L, and a liquidation line.
  Neither can be dragged or closed. They are hidden with the chart's trading overlay. Working orders draw as today, without ✕ or pencil on a read-only
  venue. Positions, like live orders, never appear in a shared snapshot; replay hides nothing that is
  drawn but still refuses actions.
* `futures_account_gallery` draws the account against the crate's fake BingX.
* A read-only venue has no New order button, no SELL / BUY pills and no live context menu entries.
  A note above the panel says the venue only reads.
* Settings ▸ Brokers: the cards come from the descriptors; setup steps say to grant reading only.
  Words go in `ui/settings/broker_words.rs` and every catalog.
* One key, entered again on each venue (spot, futures, demo). Sharing one stored key between venues
  would change the credential store and is not part of this stage.
* A changelog fragment and a page on the documentation site.

## Testing

* The crate's fake BingX futures (`bingx/perp/fake.rs`) is built from the reference, not captured.
* With a key: a demo position opened on BingX's own site is enough to check stage 1 against the real
  service, with no order sent by us. This is the gate for calling stage 1 done.

## Trading, as built

The model is `degenview-brokers`' `docs/margin-trading.md`; no exchange is named in the app.

* **The order says that it only reduces.** Closing and protecting always send a reduce-only order on
  the other side, so neither can open a position. The crate reads the position again right before it
  sends, and sends nothing if the order would no longer do what the preview said
  (`OrderDraft::approved`). An order that opens or increases a position is also held to the leverage
  and margin mode the preview named: changed in the panel, in another window or on the venue's own page,
  the order is not sent, and the sheet checks it again.
* **Reduce only is on by itself** in the order sheet for an order that would reduce or close a position,
  until the user turns it off; then the sheet and the review say that it can open a position the other
  way. A limit order next to a stop loss is the case it is for. An order that trades at once and would only
  reduce is refused with the switch off: it gains nothing, and could open a position if this one is closed in
  the same moment.
* **Every order on margin is confirmed**, resting ones too, whatever Settings says, and on a test
  network as with real money (`trading::confirm::needs_review`).
* **`trading/position.rs`** is what the screens hold: `PositionVenue`, reached through
  `TradingBackend::position_venue()`, which is `None` at a venue without positions or one that is only
  read. `trading/broker/positions.rs` answers it for every broker.
* **Positions tab**: each row has three buttons where the venue takes orders: leverage, protect, close.
  `ui/broker/position_sheet.rs` closes at market or at a limit and places a stop loss or take profit,
  whole or in part; it asks the venue what the order does, then asks the user once more. The columns
  *Stop loss* and *Take profit* count only orders that the venue says can do nothing but close the
  position (`LiveOrder::closes`), and a chart calls only those `SL`: in hedge mode a stop on the same side
  may open the other leg. Where the venue does not say, the column reads *Not known* and its tooltip
  names the price, so the position looks neither protected nor as if nothing waited, and the chart
  says `STP`.
* **Leverage** (`ui/broker/leverage_sheet.rs`) opens from a row and from the order sheet. It reads what
  is in force, shows from what to what, and is one request of its own. An order never changes it.
* **Order sheet** on margin: a Reduce only switch, what the order does to the position and the margin
  it needs instead of a total, no share-of-balance buttons. The review names the position now, the
  effect, value, leverage and mode, and margin. What the venue did not say is a dash.
* **Notices** for a liquidation and for an auto-deleveraging, once for each of the exchange's orders
  (a later part replaces the notice with the whole). One that happened while the app was closed gives
  none: it is in Fills, and the position is gone.
* **Not there**: protection attached to an entry, isolated margin added or removed, dragging or closing
  a position's lines on the chart, and any way for Pine, alerts, webhooks or MCP to reach a broker.
* `position_gallery` draws the sheets against the crate's fake exchange.

## What stages 2 and 3 must solve

For BingX; Hyperliquid's answers are above.

* **Unknown outcomes of stop orders.** BingX accepts `clientOrderId` on `MARKET` and `LIMIT` only, so
  a stop or take profit whose answer was lost cannot be looked up by our id. It needs `find_pending`
  by terms, as Bitpanda's adapter does, or attaching both to the entry order.
* **Client ids are lower-cased** by BingX. Ours are lower-case hex already; whether dashes are
  accepted is unknown (the spot adapter sends underscores).
* **Hedge and one-way** differ in what an order sends (`positionSide`, and `reduceOnly` only in
  one-way). The app follows the account's mode and does not switch it.
* **Leverage and margin mode** are settings of the market on the account, not of the order, and change
  open positions. They need their own confirmation, not a field quietly applied on send.
* **Closing** must be reduce-only in one-way mode, or a close larger than the position opens the
  opposite one.
* **Liquidation orders** need their own notice.
* **No automated orders.** Unchanged from spot.

## Other venues

The model is meant to fit Bybit, Bitget and Binance USDT perpetuals too: side plus positive size,
one-way or hedge, cross or isolated, everything optional that a venue may not report. This is from
general knowledge of those APIs; their references have **not** been checked for this design and
should be before the model is published.

**Hyperliquid Perps** (`hyperliquid-perp`) is the second venue, and its reference was checked. What it
says about trading:

* Positions are one-way, never hedged. An order has `r` (reduce only), which a close needs, or one
  that is too large opens the opposite position.
* Leverage and margin mode are set per market with an action of their own (`updateLeverage`), as on
  BingX, and some markets allow isolated margin only.
* Stop and take profit orders take a client id like any other, so a lost answer can be looked up.
* An account has one of several modes. In a unified or portfolio margin account the money is in the
  spot balances and each perpetuals exchange's own margin figures mean nothing; its equity is not
  stated, so `MarginSummary::equity` is `None`.
* Margin is kept per exchange (Hyperliquid's own and each builder's) and settles in USDC or another
  dollar token.

## Sources and confidence

BingX endpoints and fields come from BingX's
[`api-ai-skills`](https://github.com/BingX-API/api-ai-skills) repository (2026-12-27), compared with
ccxt and BingX.Net and with the public and unsigned answers of the live and demo hosts (2026-12-28).
Where they differed, the live answer won: the book ticker writes `bid_price` and `ask_price`, not the
documented camel case. The reference pages themselves
([`docs-v3`](https://github.com/BingX-API/docs-v3), 2026-12-28) mark every endpoint the adapter reads as
**API Key Permission: Read**, and their example replies parse as written. Nothing was called with a
key, so private answers are unconfirmed.

The fake follows these, including what they say about fills: at most a week back, oldest first, one
settlement currency per request (USDT and USDC live; the demo names none, as the reference lists only
those two here), `startTs` exclusive. Order and fill
lists stop at 1000 rows, so the adapter halves the time window while an answer comes back full.

## Open questions

All need a real key.

1. Does a key with only **Read** read futures, as the reference says? The setup steps say to enable
   futures trading only if BingX refuses, and then "read-only" rests on our code alone.
2. Do live replies match the reference, fills most of all?
3. Is `liquidationPrice` `0` or absent when a cross position has none?

Not read yet: fills older than a week. `trade/allFillOrders` lists up to 90 days, a week per request.
