# Live trading (brokers)

DegenView can trade for real through a broker, next to paper trading. All of the exchange-facing
work lives in a separate crate, [`degenview-brokers`](https://github.com/degenview/brokers),
pinned in `Cargo.toml` to one exact crates.io version. This page is about how the application uses
it. What was verified against each exchange, and what was not, is in the crate's own `docs/` (for
Coinbase: `docs/coinbase.md`; for Binance spot: `docs/binance.md`).

Read this with [Market data](agent-guides/market-data.md) (the data a chart shows is not the
price an order trades at) and [iCloud Sync](icloud-sync.md) (nothing here syncs).

Venues that hold positions on margin (BingX Futures, read only, and Hyperliquid Perps, which takes
orders) are described in [Futures trading](futures-trading.md).

## The rules

* **Real money.** Correctness and secrecy come before convenience. Live trading is visibly
  different from paper trading everywhere it appears.
* **The exchange is the source of truth.** Balances, orders and fills are what the broker last
  said. Nothing in the app invents or removes one: a cancel is a *request*, an order leaves the
  working set only when the broker reports it finished.
* **No broker is named in the app's broker layers.** `host/broker/mod.rs`,
  `service/keychain/broker_secrets.rs` and `ui/settings/brokers.rs` draw everything from the
  crate's registry and each broker's descriptor; a test fails if one names an exchange. Adding a
  broker is a change to the crate (see its `docs/adding-a-broker.md`), plus enabling its Cargo
  feature here.
* **No side doors.** Pine scripts, alerts, webhooks and MCP have no path to a broker: a test fails
  if anything under `mcp/`, `pine_studio/`, `model/alert/` or the alert and MCP hosts mentions the crate,
  its host, the trading hub or `trading/` (the Settings host only passes the hub on, for the choices about
  paper trading). A future automated-trading feature needs its own design and its own permission.
* **No funds movement.** The app asks for no permission that moves funds, and warns when a key has
  it.

## Where things live

| Piece | Where |
| --- | --- |
| Credentials | Operating system secret store, app-only group `es.nico.degenview.broker`: `service/keychain/broker_secrets.rs` (the crate's `SecretStore`). Read when connecting, never at startup for a user who has none. **Every read, write and removal runs on one secrets thread owned by `BrokerHost`** (a queue, so a save followed by a removal cannot swap), never on the interface thread: the OS store may prompt or hang. `connection()` reads only what that thread last learned (a key shows as saved once the store has answered). A removal waits behind an unanswered Keychain prompt on the same queue; the connection itself stops at once. Never SQLite, never iCloud, never a log. |
| Unconfirmed orders | Local-only setting `broker.pending` (`host/broker/mod.rs::store_journal`: the crate's `BlobJournal` over that one setting): written **before** an order is sent, so a restart cannot lose an order that may be live. An unreadable record is an error, never "nothing pending". Every record carries the **account** (the portfolio) that sent it and is keyed by `(broker, account, client order id)`; only a session on that account shows, looks up, settles, retries or deletes it. Records of another account, and records from before they carried one, are left untouched and counted ("1 unconfirmed order belongs to a different account"); they are checked when that account connects again. |
| Choices about trading | Local-only setting `broker.prefs`. |
| Connections | `host/broker/mod.rs::BrokerHost`: one per process, shared by every window, **outside the paper-trading lock**. Each connection's runtime runs on its own thread and publishes `Arc` snapshots; the UI never calls the network. Every request for a connection (a new key, the saved key at startup, Disconnect) takes a number, and a start may publish its runtime only if its number is still the broker's current one, so a Disconnect, or a newer key, always has the last word over a start that was still waiting on the Keychain prompt or the store. |
| Which venues are on | `host/trading/mod.rs::TradingHub` is the **only owner of a venue's lifecycle**: `enable`, `connect(id, credentials)` (save the key, connect, remember the venue as enabled) and `disable` (forget the choice, stop the connection, remove the key). Settings calls these, not `BrokerHost`: disconnecting only the host left a key-less broker (the sandbox) in `trading.enabled`, so it reconnected at the next start. `connect` and `disable` return a polled `Operation` (the answer of the secret store), shown as "Saving the key…" / "Removing the key…". |
| Proxy | Live trading follows Settings ▸ Network like every other connection: `host/broker/mod.rs::production_env` gives the crate `Env::with_network(BrokerNetwork)` (`service/net/proxy/broker.rs`, see [Network proxy](network-proxy.md)). The crate asks for the route before every request and reconnects its account stream when the route changes; a loopback mock exchange stays direct. |
| Redraws | `BrokerHost::revision()` is compared once a frame in `TabState::tick_quotes`, which repaints every tab window. |
| Settings | Settings ▸ Brokers (`ui/settings/brokers.rs`): connect (the key is checked with reads only, then saved), permissions, Disconnect. |

## Connecting

Settings ▸ Brokers shows a card per broker. The broker's own setup steps say how to create a key
(and to leave Transfer off). **Connect** checks the key by connecting with reads only: nothing is
placed or changed. If it works, the key is saved to the secret store, the connection starts, and the
fields are emptied; a pasted private key is never left on screen (the field shows only its length).
A key that can move funds gets a warning; a key that can only view says so, and orders are not
offered. **Disconnect** removes the key from this Mac and stops the connection. It does not revoke
the key at the broker, and orders already placed stay live there; the dialog says both. If the
operating system refuses to remove the key, Disconnect still stops the connection but says plainly
that the key is **still stored** and will connect again when the app starts (it is never reported as
removed). Removing a key that is not stored counts as removed.

## The panel

The Paper Trading panel is the trading panel: when a broker is connected, a "Trade on" switch
(Paper | Coinbase...) appears above it, per tab (the workspace's `TradeSide`, never saved: a tab
starts on paper). On a live venue the panel is `ui/broker/panel.rs`, with an amber rule and a
`LIVE · NAME` badge (`ui/broker/badge.rs`; amber is not the buy/sell colour and never blue) that
paper trading never uses. A test venue wears a `TEST · NAME` badge and has no amber rule, and its
questions are not amber either: that colour is for real money alone. The paper account is only created while the venue is Paper, and paper
overlays on charts are hidden while it is live.

It draws what the venue last said (`TradingBackend`) and nothing else, so every window shows the same state.

* **Orders**: working orders and the ones that just finished (dimmed), plus *unconfirmed* sends. Pick
  rows to cancel several at once. A cancel marks the row "Cancel requested" and leaves it listed until
  the broker confirms; an order that filled during the cancel says so.
* **History** (finished orders, filterable, paged; read again when the tab is opened and whenever an order
  starts or stops working, so it never lags the Orders tab, and the list stays on screen while the new
  first page loads), **Fills** (the snapshot's recent fills, older ones
  on request) and **Balances** (available and held, never a dollar value that was not read from the
  broker).
* A banner says when the connection is down (what is shown may be out of date and new orders are
  paused), when the key was revoked, and when it can view but not trade.

## Ordering

**New order** opens the ticket for the focused chart's market, if the chart's data source is the
broker's: `Broker::resolve_market` maps it, and a chart whose data comes from anywhere else is
refused with a sentence, never traded on a similar market. The order sheet (`ui/trade/order_sheet.rs`, rules in the crate's
`model::ticket`, words in `model/broker/ticket.rs`) takes the market's rules and the best bid and ask from the broker, not the
chart, and says so. It offers only what the market allows. Text is parsed exactly (`0.001` stays
`0.001`); a value off the market's increment is reported with the nearest valid value and **never
rounded**. The broker's own preview (fees, total, warnings, refusals) replaces the estimate when it
arrives.

An order that the broker's preview refuses is asked about again by itself, after 5 seconds and then less
and less often (at most every 30 seconds), because the reason may pass; the refusal stays on screen until
the next answer. A preview that *failed* is asked again only by "Try again".

**The broker's preview is required.** Review is enabled only on a *fresh, accepting* preview of the
order exactly as it stands (the crate's `model::preview::preview_gate`): no answer yet, a failed preview, a
preview that lists problems, or one older than a minute all leave it off. A failed preview says so
and offers "Try again". The broker's create endpoint does not require a preview, so this is this
application's rule, not Coinbase's. Orders are also paused while the record of unconfirmed orders
cannot be read (below).

**An order goes to the account it was reviewed against.** The sheet reads the account and the
connection once (`TradingBackend::binding`: the portfolio id and the runtime's generation) and uses it for
the preview, the review and the send. If either changes while the dialog is open (another key, another
portfolio) the review closes, "The account changed... Nothing was sent", and the venue refuses the old
review should anything still send it; the crate's runtime checks the account again on its own thread
before recording or sending anything. The account is shown with the last characters of its id, so two
"Default portfolio" accounts read differently. A review whose preview has aged past a minute while
the dialog was open is dropped too.

Review opens a confirmation with the account, market, side, type, size, price and **the broker's
estimated total, fee and average price and any note it attached**, taken from the preview of exactly
this order (not from the best prices the app last saw). A **market order, an edit and Cancel all always ask**, and on margin **every order and every change of
leverage does**, whatever the settings say and on a test network too; elsewhere confirming a limit or stop-limit order, or a
single cancel, is a setting (Settings ▸ Brokers; the defaults ask for orders and do not ask for a
single cancel) and holds for every cross beside an order: in the panel, in the order sheet and on a chart. The dialog starts with no button focused, so a stray Enter sends nothing. The order
is then handed to the runtime, which records it in the pending journal before it sends it, sends it
once, and shows it as *Sending* / *Unconfirmed* until the broker lists it. A lost order the broker still does not
list after two minutes is removed and announced as not placed (`NoticeKind::NotPlaced`), once. "Check" on an
unconfirmed row looks it up now and never sends it: an order that did not arrive was approved for another moment,
so it is set up again, with a new check and its question.

## Editing and cancelling

The pencil edits an open limit or stop-limit order's price and size **in place** (the broker's edit).
"Review change" follows the same rule as the ticket: only a fresh, accepting `edit_preview` of the
exact change enables it, and the confirmation shows the broker's total and fee. The sheet always
shows the order as it is **now** (a fill or an edit made elsewhere while it is open updates it), the
preview is asked for again when the order changes, and the amend carries the fingerprint of the order
that was reviewed: if the order changed in between, nothing is sent and the order is read again. The pencil is
disabled, with the reason, for anything else. Cancel-and-replace is not
offered anywhere. The confirmation says the order can still fill at its old terms until the change
is applied and that a new price may lose its place in the queue.

## When the record of unconfirmed orders cannot be read

Orders sent and not yet confirmed are kept in the local `broker.pending` setting. If it cannot be
read (damaged data, a locked store), orders that may be live could be missing from every list, so the
runtime publishes `journal_error`, the panel shows it, and **no new order is accepted** (the ticket,
the chart's buttons and the runtime all refuse, each with the reason). Reading, cancelling and editing
keep working, so a user can always get out. The runtime tries to read the record again on every
reconcile round and lifts the block by itself. An order the broker accepted stays on screen and on
record even if the record cannot be closed, and is closed on a later round. A cancel whose answer was
lost shows as "not confirmed" and the order is read again.

## Notifications

Orders placed, partly filled, filled, cancelled, expired or rejected produce a message at the foot of
the focused tab and a system notification, once each (the crate's book deduplicates replays, and the
orders already open when a connection starts are not announced). Settings ▸ Brokers turns them off
(`broker.prefs`, local to this Mac).

The foot of a tab shows one message at a time (`workspace/chart/context/notices.rs`). News of orders is
told in turn, each piece for as long as it takes to read, and a repeat of the same news (its
`identifier`) takes the place of the first. The answer to a command shows at once; a problem, and
whatever came of an order, comes back after it. Only time on the screen counts, and news that waited for
more than a minute is dropped. A position that the exchange took away (`NoticeText::urgent`) comes before
everything, nothing covers it, and it is told however late. The panel shows each answer on a line of its own, for four seconds at
least when others follow. An order's answer is told on the tab, with its market, when the sheet has moved
on to another market or is closed, and a cancel's with its broker when the panel is closed.

## Trading from a chart

With a broker as the tab's venue, a chart whose data comes from **that broker's own source** (the
descriptor's `market_source`: a Coinbase chart for Coinbase) gets live controls; every other chart is
left alone, and the menu says why instead of trading a similar market. The rules are pure
(`model/broker/chart.rs`); `workspace/trade/broker.rs` fills each card each frame.

* **Header SELL / BUY** show the broker's own best bid and ask (read for as long as a card shows them,
  every two seconds, never for a chart nobody is looking at: `BrokerHost::want_quote`, which hands it to
  the connection's `BrokerRuntime::want_quote`; the cache and the freshness rule are the crate's
  `model::quotes`), never the
  chart's last price, which is another feed's. A price is shown only if it is fresh both here (ten
  seconds since it arrived) and by the exchange's own time on it: a price that sat on the way is not
  stamped as new (a time in the future, from a clock that is behind, is not hidden; a price with no
  time at all is an error). A clock more than ten seconds ahead of the exchange's hides prices. They open the ticket; nothing is placed from them.
  Greyed, with the reason as the tooltip, when orders are not possible (reconnecting, view-only key,
  market not tradable, replay).
* **Order lines**: one per working order, on the chart's price scale, tagged `LIVE`. A line is the
  order *as the broker has it*. ✕ asks to cancel (the single-cancel setting decides whether it asks
  first) and the line stays, marked "cancel requested", until the broker confirms. Clicking the pill
  opens the edit sheet. **Dragging** shows where the line would land (on the market's price step) and,
  on release, opens the edit sheet with that price: the broker is asked nothing until the user has
  seen the preview and approved the change. Escape drops the proposal; the line only moves when the
  broker's order changes. A line that cannot be edited (not open, a stop-limit the broker will not
  edit, a cancel in progress) cannot be dragged.
* **Right-click** adds "Live · Buy / Sell … at market / limit @ price / stop-limit @ price" entries in
  place of the paper ones. They open the ticket filled in from the click (the price is put on the
  market's price step, exactly), never place an order. Greyed with the reason when it could not be
  placed from this chart, and the price entries are greyed on a Renko, Kagi, Heikin Ashi... chart,
  whose prices are constructed, not traded.
* **Replay** refuses all of it: the pills and menu entries are greyed, a ticket that is open when a
  replay starts is closed unsent, and a line cannot start an edit. Cancelling stays possible.
* The ticket, the edit sheet and the cancel question are drawn by the workspace even when the trading
  panel is closed, so starting an order from a chart does not need the panel.
* Live orders are **never** drawn into a shared snapshot of the chart.
* Every window showing the market draws the same lines from the same snapshot; an order placed in
  one appears in all of them, once, and a cancel updates every one.

## Trying it without an account

The broker crate ships a mock exchange (the stateful fake its own tests use, built from the
exchange's published specification). To drive the whole flow in a real window with no account and no
money:

```bash
cd ../degenview-brokers && cargo run --example mock_exchange --features testing
```

It prints a throwaway key and the two addresses. Then start the app with those and the
`dev-mock-broker` feature (never enable it for a distributed build: it compiles the mock in and reads
the variables; the crate honours loopback addresses only, so a stray variable cannot redirect a signed
request):

```bash
DEGENVIEW_MOCK_BROKER_URL=http://127.0.0.1:<port> DEGENVIEW_MOCK_BROKER_WS_URL=ws://127.0.0.1:<port> \
  DEGENVIEW_NO_KEYCHAIN=1 cargo run --release --features dev-mock-broker
```

and paste the printed key in Settings ▸ Brokers. Place, edit and cancel orders from the panel and the
chart; the mock keeps its own state, so nothing leaves the machine.

## Verification

Automated (all against the mock; none can place a real order): the crate's tests (including its
conformance suite and the two-account tests), and the app's tests of the host, the screens (confirm-then-send, edit, cancel,
drag, Escape, the ✕), the workspace and the menu. Pictures for review are written by
`DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib gallery_of_live_trading -- --ignored` (and
`gallery_of_chart_trading`). Not done: the screens have not been driven in a real macOS window, and
nothing has run against a real Coinbase account. Both are needed before this ships; see the pull
request descriptions for the checklist.

## Not done yet / not verified

* **The venue layer is the path for the panel and the chart.** What the screens *ask* a broker goes
  through `BrokerCommands` (`trading/broker/commands.rs`: look-up, cancel, paged history and fills, and
  the edit: the crate's `edit_session::EditSession`, worded by `trading/edit/`); what they *read* goes through `TradingBackend`; a test
  fails if `ui/` or `workspace/` name a broker's runtime or the host (Settings ▸ Brokers excepted).
  Still on `BrokerHost`: Settings ▸ Brokers (it manages connections). The user's choices are
  `TradingHub::prefs`. The hub is handed to each window (`WindowEnv`), not read from a global.
  `trading/` does not import `ui` (a test checks). The findings, evidence and proposed fixes are in
  [reviews/broker-architecture-follow-ups.md](reviews/broker-architecture-follow-ups.md).

* **Binance spot** (the crate's `binance` feature) has never run against a real account either: its
  mock is built from Binance's documentation, and the crate's `docs/binance.md` lists what is inferred.
  It has no in-place edit (`can_edit` is false for its orders, so only cancel is offered), no paged history, and
  shows fees paid in BNB as 0. Its settings words (`ui/settings/broker_words.rs`) are translated here
  like Coinbase's.
* **Kraken spot** (the crate's `kraken` feature) is marked **experimental**: the descriptor's
  `experimental` flag puts an "Experimental" chip on its card in Settings ▸ Brokers and says so in
  the connect list. Nothing that needs a key has run against Kraken; the mock is built from its
  documentation and the recorded traffic of other clients. The crate's `docs/kraken.md` lists what
  is verified and what is inferred. The flag goes in the crate once a read-only key has been run
  through it. Its settings words are translated in `ui/settings/broker_words.rs` like the others.
* **OKX spot** (the crate's `okx` feature) is experimental like Kraken: same chip, same wording. The
  key has three secrets (API key, secret key and a passphrase the user chose), so its card has three
  fields. Only the global `www.okx.com` works; accounts registered in the US or the EEA live on other
  servers and are not supported (the setup steps say so). OKX has no test-order endpoint, so the
  order preview is an estimate. Nothing that needs a key has run against OKX; the crate's
  `docs/okx.md` lists what is verified and what is inferred. Its demo trading mode (a header and a
  `wspap` host) is not offered. Its settings words are translated in `ui/settings/broker_words.rs`.
* **Bitvavo** (the crate's `bitvavo` feature; euro and USDC spot markets such as `BTC-EUR`) is
  experimental like Kraken: same chip, same wording. A key is an API key and its secret; the setup
  steps ask for View and Trade and say to leave **Withdraw digital assets** off, because Bitvavo's
  API withdrawals need no second factor. Nothing that needs a key has run against Bitvavo (it has no
  sandbox for REST; its UAT environment is for FIX clients and needs credentials from Bitvavo); the
  crate's `docs/bitvavo.md` lists what is verified (only keyless calls) and what is inferred. Bitvavo
  needs an `operatorId` on every order request: the crate sends the constant `1`, so these orders
  look the same as the account's own. Orders, history and fills are listed per market, so a full
  list reads at most the eight markets seen with the account (recent orders and holdings), and a
  finished order placed elsewhere is found by its id only when the market is known. Changing an
  order is Bitvavo's own in-place update. Its words are translated in
  `ui/settings/broker_words.rs`.
* **Alpaca** (the crate's `alpaca` feature) is two venues on one adapter: **Alpaca** (US stocks and ETFs, real
  money) and **Alpaca Paper** (the same account type with simulated money, `real_money: false`, so it
  wears the `TEST` pill and is the way to try the adapter with a free key). Both are experimental
  like Kraken. A key is a key ID and a secret; Alpaca's keys **cannot be limited to reading**, which
  the setup steps and the permission note say plainly. Orders last the day (`TimeInForce::Day`) or
  until cancelled; a fractional order, or one sized in dollars, is day only. Changing an order is
  Alpaca's replace: the order gets a new id and the old one ends as "replaced" (no cancelled notice).
  The balances are the account's cash and its long positions (shorts are not shown or traded);
  Alpaca has no preview endpoint, so the preview is an estimate that also says when the market is
  shut and when buying power is short. Prices come from the IEX feed on a free account. The crate's
  `docs/alpaca.md` lists what is verified (only keyless refusals) and what is inferred. Its words
  are translated in `ui/settings/broker_words.rs`. Sign-in with Alpaca (OAuth) is for market data
  only and does not trade.
* **Bitpanda Fusion** (the crate's `bitpanda` feature; the `bitpanda` source's markets such as
  `BTC-EUR`) is experimental: same chip, same wording. One Fusion API key (Read, and Trade to
  trade; never Transfer), separate from the market-data key of Settings ▸ Market Data ▸ Bitpanda. Fusion keeps no
  client order id, so a lost order is looked for by its terms (`Connection::find_pending`); two
  identical orders sent within two minutes, one from elsewhere, cannot be told apart. Market, limit
  and stop-limit orders, good til cancelled; no edit; the preview is an estimate from the order
  book and the account's fee tier; no account stream (orders are polled every 5 seconds); no
  sandbox. Nothing that needs a key has run against Bitpanda; the crate's `docs/bitpanda.md` lists
  what is inferred. Its words are translated in `ui/settings/broker_words.rs`.
* **Bybit** (the crate's `bybit` feature; the `bybit` source's spot markets such as `BTCUSDT`, never
  its perpetuals) is experimental: same chip, same wording. A key is an API key and its secret
  (System-generated HMAC; Read-Only, or Read-Write with Spot Trade; never Withdrawal or a transfer
  permission). Only the global `api.bybit.com` works: the accounts of Bybit's regional sites live on
  other servers, and the setup steps say so. Limit orders (good til cancelled, immediate or cancel,
  fill or kill, post only) on every account; market orders only on a unified account (classic
  accounts get limit orders only). Changing an order is Bybit's own in-place amend. Bybit has no
  order-test endpoint, so the preview is an estimate from the book, the market's rules and the fee
  rate. Finished orders and fills are read for the newest 7 days only; a fee paid in a third coin
  shows as 0. Nothing that needs a key has run against Bybit; the crate's `docs/bybit.md` lists what
  is verified (only the public market endpoints) and what is inferred. Its words are translated in
  `ui/settings/broker_words.rs`. The first run with a real key should be Read-Only.
* **BingX** (the crate's `bingx` feature; the `bingx` source's spot markets such as `BTCUSDT`, never
  its perpetuals) is experimental: same chip, same wording. A key is an API key and its secret. BingX
  makes a new key read-only; spot trading is switched on to place orders, and futures, withdrawals
  and universal or internal transfers stay off. Limit orders (good til cancelled, immediate or cancel,
  fill or kill, post only); a market
  buy is sized in the quote asset (a buy by quantity is refused before sending) and a market sell by
  quantity. There is no stop-limit and no change in place (cancel and place again), and BingX has no
  order-test endpoint, so the preview is an estimate. Client ids go out with underscores where the
  app's have dashes and come back as dashes. An unfiltered fills read covers at most 8 known markets
  and has no cursor. BingX blocks an endpoint for a fixed 300 seconds when a rate limit is passed, so
  the connection keeps well under it (a gap of 250 ms). Nothing that needs a key has run against
  BingX; the crate's `docs/bingx.md` lists what is verified (only the public market endpoints) and
  what is inferred, and its specification is BingX's own `api-ai-skills` repository, because the
  documentation site is a script-rendered page. Its words are translated in
  `ui/settings/broker_words.rs`. The first run with a real key should be read-only.
* **Bitget** (the crate's `bitget` feature; the `bitget` source's spot markets such as `BTCUSDT`, never
  its perpetuals) is experimental: same chip, same wording. A key is an API key, its secret and a
  passphrase the user chose. Only a **Unified Trading Account** works (Bitget's v3 API); a Classic
  account is refused with a message to upgrade it. Limit orders (good til cancelled, immediate or
  cancel, fill or kill, post only); a market buy is sized in the quote asset and a market sell by
  quantity. There is no stop-limit; changing an order is Bitget's in-place modify. The preview is an
  estimate. Finished orders and fills go back 90 days. Nothing that needs a key has run against
  Bitget; the crate's `docs/bitget.md` lists what is verified (only keyless calls) and what is
  inferred. Its words are translated in `ui/settings/broker_words.rs`. The first run with a real key
  should be read-only. **Bitget Demo** is the same adapter on Bitget's demo trading with a Demo API
  key: `real_money: false`, so it wears the `TEST` pill and is the way to try the adapter.
* **Hyperliquid** (the crate's `hyperliquid` feature) is a decentralised exchange, so there is no API
  key: orders are signed with the private key of an **API wallet**, which the user's own wallet
  approves on Hyperliquid's site and which can trade but not withdraw. The card asks for the account's
  public address and that key; the wallet's own key is recognised and refused. Four venues, all
  experimental: **Hyperliquid** trades the spot markets of the `hyperliquid` source (`PURR/USDC`,
  `@107`); **Hyperliquid Testnet** is the same with play money (`TEST` pill), from the `PURR/USDC`
  chart only, as the test network numbers its other pairs differently; **Hyperliquid Perps**
  trades the perpetuals, builder-deployed markets such as `xyz:TSLA` included, with positions, closing,
  stop loss and take profit, and leverage ([Futures trading](futures-trading.md)); **Hyperliquid Perps
  Testnet** is the same with play money, for Hyperliquid's own markets only. Limit orders (good
  til cancelled, immediate or cancel, post only) and market orders sized in the asset; a market
  order goes out as an immediate limit order at most 5% from the middle of the book, at the price the
  preview says; that price goes back with the order (`OrderDraft::approved`), so it is sent no worse
  than what was confirmed, and a book too wide for that refuses it. On spot there are no stop orders, and
  nowhere a change in place: Hyperliquid's own change is a cancel and a new order that may then be refused. A price has at most five significant digits, so its step depends on the
  price: `ProductSpec::price_figures` carries the rule, and a click on a chart, a dragged line and the
  sheet's arrows use the step at the price they are at (`model::broker::ticket::PriceStep`). Both real venues
  were tried by hand with small amounts, the test network was not; the crate's `docs/hyperliquid.md` lists
  what was tried, what is verified otherwise and what is inferred. Its words are translated in
  `ui/settings/broker_words.rs`.
* **Robinhood** (the crate's `robinhood` feature; US dollar crypto markets such as `BTC-USD`, the
  `robinhood` source's charts) is experimental: same chip, same wording. A key is the API key
  Robinhood shows and the private half of an Ed25519 pair the user generates, plus which order action
  was enabled (with fee tiers or without). There is no stream (the runtime's refreshes do the
  following), no edit, and the preview is an estimate from Robinhood's `estimated_price`, not an
  exchange preview. Without fee tiers the ticket offers good til cancelled only: it has one list of times in
  force, and Robinhood's limit order there takes none. Nothing that needs a key has run against Robinhood; the crate's
  `docs/robinhood.md` lists what is verified and what is inferred. Its words are translated in
  `ui/settings/broker_words.rs`. Its card also wears a **US only** chip (`Descriptor::us_only`):
  Robinhood offers the API to US customers; its charts work anywhere the public endpoints answer.
* Two Coinbase portfolios have not been tried together against the real service. The account id is
  the key's `portfolio_uuid`; a key without one is the account `default`, which two such keys would
  share. The two-account behaviour is tested against two fake exchanges sharing one journal.
* A key the operating system would not let go of (a failed Keychain, Credential Manager or Secret
  Service removal) is reported, not worked around; the real failures could not be provoked here.
* The AI-key, snapshot-secret and webhook stores still remove their secrets best-effort.
* Nothing here has been run against a real account by the author of the change. The mock
  exchange is built from Coinbase's published specification; see the crate's `docs/coinbase.md` for
  what could not be verified.
* The ticket offers good-til-cancelled and fill-or-kill, not good-til-date (it needs a date picker).
  Brackets, TWAP and scaled orders are not implemented.
* A chart's lines show the working orders of *its* market only; a position-style summary does not
  exist (spot balances are not positions).
* Figures use `.` for decimals and `,` for thousands whatever the system locale; typed numbers accept
  `.` or `,` as the decimal separator but never a thousands separator.
* The shared widgets of the paper ticket were not extracted: the live ticket builds from `kit`
  controls, so paper trading is untouched. The one shared change is the pill's hit testing in
  `paper_chart_trading::marker`, which now also reads a click on the ✕ that lands on the pill's body.
