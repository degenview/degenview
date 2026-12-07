# Live trading (brokers)

DegenView can trade for real through a broker, next to paper trading. All of the exchange-facing
work lives in a separate crate, [`degenview-brokers`](https://github.com/degenview/brokers),
pinned in `Cargo.toml` to one exact crates.io version. This page is about how the application uses
it. What was verified against each exchange, and what was not, is in the crate's own `docs/` (for
Coinbase: `docs/coinbase.md`).

Read this with [Market data](agent-guides/market-data.md) (the data a chart shows is not the
price an order trades at) and [iCloud Sync](icloud-sync.md) (nothing here syncs).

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
  if anything under `mcp/`, `pine/`, `pine_studio/` or the alert and Settings hosts mentions the crate
  or the host. A future automated-trading feature needs its own design and its own permission.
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
| Settings | Settings ▸ Brokers (`ui/settings/brokers.rs`): connect (the key is checked with reads only, then saved), permissions, Disconnect, and the IBKR statement's Flex query id and token (`ui/settings/ibkr.rs`). |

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
paper trading never uses. The paper account is only created while the venue is Paper, and paper
overlays on charts are hidden while it is live.

It draws what the venue last said (`TradingBackend`) and nothing else, so every window shows the same state.

* **Orders**: working orders and the ones that just finished (dimmed), plus *unconfirmed* sends. Pick
  rows to cancel several at once. A cancel marks the row "Cancel requested" and leaves it listed until
  the broker confirms; an order that filled during the cancel says so.
* **History** (finished orders, filterable, paged), **Fills** (the snapshot's recent fills, older ones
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
this order (not from the best prices the app last saw). A **market order, an edit and Cancel all always ask**; confirming a limit or stop-limit order, or a
single cancel, is a setting (Settings ▸ Brokers; the defaults ask for orders and do not ask for a
single cancel). The dialog starts with no button focused, so a stray Enter sends nothing. The order
is then handed to the runtime, which records it in the pending journal before it sends it, sends it
once, and shows it as *Sending* / *Unconfirmed* until the broker lists it.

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

## IBKR statements (read-only)

Nothing here trades. The Broker tab opens on a picker of the brokers the app can read a statement
from — Interactive Brokers is the one so far — and picking one shows its page: the open positions and
the fills of an Interactive Brokers **Flex statement**, which IBKR builds when asked, with the user's
own query id and Flex Web Service token. Both are entered in **Settings ▸ Brokers**, whose card says
where IBKR's site has both and wears the broker's own mark (`assets/broker_logos/`). Once both are
saved the app reads the first statement by itself; the Refresh button beside Remove token, and the
tab's bar, read it again. Removing the token forgets the statement too: the page returns to its empty
state and charts lose the account's cost-basis lines, fill arrows and option bands, since nothing can
be read again without it. The pages live in `ui/brokers/` (`picker.rs`, and `ibkr/` beneath it),
which is not `ui/broker/`, the live trading panel.

Above the tables the page states what the query carried: every section, its row count and the columns
under its header, including the sections this app does not read yet. The report behind it is the
statement as its delivery wrote it, kept beside the typed statement in the local-only settings
`ibkr.report` and `ibkr.statement`. Any section can be shown as a plain table under the panel: its
own column names and cells, exactly as the delivery wrote them, with a picker to switch between the
sections the query carried. The columns can be shown or hidden, reordered and renamed; a chosen
column the statement no longer carries is named under the table. A one-table query that concatenates
several tables is read table by table, and a Transaction Fees table that follows Trades is kept as
its own section by its tax columns. The page's own tables are a saved set of views: **Views** shows
or hides each one, moves it and renames it. Options sold stays the special table built from the typed
statement, since its break-even and days-to-expiry figures are derived from both positions and fills.
A statement written before the report existed still reads: the typed page is unchanged, and the
panel waits for the next refresh.

Each table takes the height its rows need, so the page scrolls as one and every row the statement gave
is there. The fills are listed newest first, sorted by their own moment: IBKR writes its Trades section
grouped by ticker, in no time order at all, so the section's order is never taken for a timeline.

The fills of the shares and those of the contracts are two tables, never one: an option fill's price is
the premium a share of the contract went for, which is no share's price, so the two cannot share a
column of figures. Under **Past trades** an **Option fills** table lists every option fill the section
carried — both sides of a trade, and the ones no band is drawn from — with the contract read out of its
symbol (`SOFI 15 Call · Jan 15, 2027`), the side, how many contracts and the premium. A statement of
shares alone draws no such table rather than an empty one. Every fill is listed, so the rows and the
caption that counts the fills no chart draws agree.

The bonds are a third table, **Bond fills**, for the same reason: a bond is quoted as a percentage of
its face value (`98.5156%`), which is no share's price. Its rows carry the bond's symbol, the side, the
face value the statement traded (`10,000`) and that price. A bond fill is neither drawn on a chart nor
counted among the rows that have no chart: the table is where it is read.

Under the positions, **Options sold** lists the contracts the account is still short, one row per trade,
soonest expiry first: the contract as the chart names it, how many days are left, the contracts, the
premium a share, the break-even, what the trade collected (the premium over the shares the contracts
stand for) and how far the underlying stands from the strike. That distance is the statement's own mark
of the shares, not a live price, so a market the account holds no shares of has none; and the table
states what the trades collected, not what buying them back would cost, since the app does not read an
option's own price from the statement. A contract the statement has closed is not a row: it is a band on
the chart and a fill in the table beside this one.

Above the positions the page states **what the account was worth**, from the statement's Equity Summary
in Base section: the statement's own figure in the account's currency (`€86,127.71`), and beside it,
smaller and grey, what the app's rates make of it (`≈ $93,327.99`) — the summary carries no rate of its
own, so the dollars are the app's own conversion at the market's rate, and are marked as an estimate
rather than stated as a figure the account holds. Under them stand the days the two figures belong to
(`as of Dec 2, 2026 · dollars at the Dec 2, 2026 ECB rate`) and the parts the summary splits the value
into, in the statement's own currency (`Cash €24,915.03 · Stock €48,205.19 · Options −€5,095.92 · Bonds
€1,230.44`). A part the summary does not split out is left out of the line rather than shown as none.
The section lists a row per report date, so the latest day is the one stated, and a statement carrying
several accounts is read for the one its positions are held in.

The conversion is worked out once, on the worker that reads the statement, and cached with it, so the
page waits for nothing and a rate is asked of the market once per statement. A rate that cannot be read,
or a currency the app does not convert — the summary is in the account's base currency, whatever it
is — costs the second figure and its caption, never the statement's own figure or the parts under it:
nothing is drawn in their place, and no banner says so, since a missing estimate is not a problem with
the statement. A query that does not ask for the section draws nothing here at all rather than a card
that says nothing.

| Piece | Where |
| --- | --- |
| Reading the CSV | `crates/broker-core` (`ibkr/flex.rs`, on `csv::parse_records`). Header-driven: every column is found by name in both spellings IBKR writes (`Cost Basis Price` and `costBasisPrice`), and a row that cannot be charted keeps its reason. Both shapes of the file read the same: several sections led by their name with `Header`/`Data` markers, and the one-section file whose first row is the column names. `parse_report` keeps every section, column and row in a `Report`; `parse` is the typed projection of it. |
| The statement's types | `degenview_broker_core`: `statement` (the positions, the fills, the rows not charted and why) and `option` (a short option's strike, expiry and premium, what a closed one was bought back for, and so what it made). The words are the app's — `model/statement.rs` says what a reason reads as — and the statement is stored as it comes back from the crate. |
| The account's value | `statement::Nav` holds the figure, the account's currency, what it splits into and the report date; `ibkr/flex.rs` keeps the latest day of the **Equity Summary in Base** section — or of `NAV in Base` / `NetAssetValue in Base` — for the account the positions are held in, and a row without a total is no figure at all. `host/ibkr/mod.rs` converts it to dollars with the app's own `FxRateService` on the worker and caches both with the statement (`nav_usd`), so a restart draws both figures without a fetch; `ui/brokers/ibkr/summary.rs` draws them. |
| The fetch | `host/ibkr/mod.rs`: the query id (the local-only setting `ibkr.flexQueryId`, entered in Settings ▸ Brokers), the token (the operating system's secret store, entered there too) and the statement last read (the local-only settings `ibkr.statement` and `ibkr.report`, the second the statement as its delivery wrote it), so a restart shows what the account held without asking IBKR again while the token is still saved. Never iCloud. |
| What a chart draws | `workspace/ibkr.rs` hands each market chart the cost basis of its holding, the fills of it and the options sold of it, gathered once per statement; `ui/chart/card/cost_basis.rs` draws the level, `ui/chart/card/ibkr_trades.rs` the arrows, `ui/chart/card/sold_options.rs` the option bands. Each kind is an eye-only row in the Object tree (**Cost basis**, **Trades**, **Options sold**) while the chart has data for it: hiding one keeps the statement's data, is per chart, and is saved with the layout. A chart shows all three until the user hides one. |

A **Trades** section is read at either level of detail. At `EXECUTION` level each row is a fill: the
price (`TradePrice`), the side (`Buy/Sell`) and the moment (`DateTime`, `yyyyMMdd;HHmmss` in New York
time, read with the offset in force that day). At `CLOSED_LOT` level a row names the lot a sale
closed, and its price and moment are that lot's **entry**, so it is read as the buy or the sell that
opened it rather than the exit. A lot's `CostBasis` is never used as a fill price.

A fill is an arrow that names it, `[100 x 187.40] --->` — the shares first, then the price: its head stands on the bar of the
moment, a buy under the price and a sell over it, pointing right either way and coloured with the
chart's up or down. On a bar shorter than a day the head sits at the fill's point inside the bar; a
fill before the open or after the close goes at the edge of the session's first or last bar, since
those hours are not drawn; on a daily or longer bar it goes at the middle. The price stands before
the arrow, or after its head where another price holds that place already, and is left out only
where neither side has room — at the plot's edges — so the arrow then marks the fill alone. A fill
of a currency is counted and named under the table rather than drawn — a bond's is not: it is listed
on the Broker page instead, as its price is a percentage of its face value — and a fill of a day
the chart has no bar of — data that lags it, or a replay that has not reached it — is not drawn at
all.

An **option the account has sold** is drawn on its underlying's chart instead of being counted. The
row is the `OPT` one whose quantity is negative, and its contract is read from the symbol
(`AAPL  260116C00200000`: the ticker, the expiry, the right and the strike in thousandths, the tail a
fixed width so a padded ticker and an unpadded one both read) or, where the query asks for the fields
instead, from `Strike`, `Put/Call`, `Expiry` and `UnderlyingSymbol`. On the chart: the strike as a
hairline, a band from the strike to where the trade breaks even — the premium on top of a call's
strike, under a put's — from the bar it was sold on to the close of the day it expires, that day's
hairline, and a dot at the price the shares stood at when it was sold, joined to its strike twice
over: a dashed hairline drops straight from the dot to the level at the bar it was sold on — how far
the trade's level lay from the shares that day — and a second, bent one runs out to the strike where
the band ends, since the premium is given back slowly at first and quickly as the day comes. A call's
band is drawn in the chart's up green and a put's in its down red, which is what tells the two apart
where they cross, and the label names the contract as it is sold: `3 × 265 Call · 6.50`. The day the
band ends is read beside that end — the option's expiry while it runs, in the language in use, and
held at the plot's edge when the option expires past it. An option whose day is past the chart's
newest bar ends where that day will stand, counted along the market's sessions, so the band stops at
the option's own expiry rather than running on to the plot's edge. The premium is the statement's
cost basis of the short, fees included, and the sale
is the fill that opened the short the account holds now — the last sale after the last time the
statement shows it flat, so a contract sold twice is marked at the sale that opened the second trade:
a statement without a Trades section draws the strike, the band and the expiry, and no sale.

Panning or zooming away from a trade's ends does not reshape it. The dot and the words beside it are
drawn only where the plot holds them; the two joins from the dot are drawn wherever they cross the
plot, so a trade sold left of the plot still drops its hairline to the level and still reaches the
strike where its band ends, and a band sold left of the plot holds the plot's own left edge. The end
of a band stays the trade's own — the day the option expires, or the day it was closed — even when a
pan carries that day off the right of the plot: the fill, the level and the curve are laid out to it
and the plot clips them, so the curve keeps its shape, leaving the plot on its way to the strike
instead of being bent to meet the plot's edge.

Nor does leaving the plot's height cost a trade its picture. The strike's own hairline, the band's
fill and its label are the plot's to cut: a zoom that carries the strike above or below the plot
draws none of them where the plot is not, while the dot, the hairline dropping from it and the curve
stay — laid out to the strike where it stands, they leave the plot through its edge, so a call
struck far above the shares still shows the curve climbing out of the top of the plot towards it.

An option the account has **closed** — bought back, or left to expire — is drawn too, faint, and its
band stops at the close of the day the trade did rather than the day the contract would have expired
on: the shares after that owe the contract nothing. No hairline runs down the plot there: the expiry
hairline marks a date the shares still have to meet, and the day a trade was bought back is only where
it stopped. The positions list holds only what is still open,
so these are rebuilt from the fills: `closed_options` in `option/mod.rs` walks each contract's fills
in order and splits them into trades (`short_trades`) — a sale while the account is flat opens one, a
sale while a short stands adds to it, and the buy that leaves it flat ends it — so a contract sold,
bought back and sold again is two trades of one contract each, never one band of two. A trade still
short with a fill of the account's own position left is the positions row's, not a second band; one
still standing past its expiry is closed at that day's open. Both prices come from the trade's own
fills — what its contracts were sold for, and what was paid a share to buy them back, a contract that
lapsed standing at nothing — since a closed trade has no cost basis of its own to read. What the
trade made is that difference over the shares its contracts stand for (a hundred a contract), and
that is what the closed label ends on: `3 × 265 Call · 6.50 → 2.10 · +$1,320.00`. The day beside its
band's end is the day the trade was closed, or the day it expired where it ran into its expiry; a
trade bought back for more than it was sold for reads its loss the same way. Commissions are not in
it: the two prices are the statement's
`T. Price` of each fill, so the figure is the premium kept, not the broker's realized P/L.

A label slides along its row to clear one already drawn there, and is left out only where neither
side of its level has room at all; the levels it names are not. The day at the band's end is placed
first, so the end keeps its date even where a long closed label fills the row. An option held long, and one whose
expiry and strike the statement leaves out, are listed with the rows that have no chart.

Not done: nothing is written to IBKR and its orders are not read. The page is not a live copy of the
account: a statement is as fresh as the last refresh, and the page says how old it is.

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
`gallery_of_chart_trading`, and `gallery_of_sold_options` for the bands in both themes). Not done:
the screens have not been driven in a real macOS window, and nothing has run against a real Coinbase
account. Both are needed before this ships; see the pull request descriptions for the checklist.

## Not done yet / not verified

* **The venue layer is the path for the panel and the chart.** What the screens *ask* a broker goes
  through `BrokerCommands` (`trading/broker/commands.rs`: retry, cancel, paged history and fills, and
  the edit: the crate's `edit_session::EditSession`, worded by `trading/edit/`); what they *read* goes through `TradingBackend`; a test
  fails if `ui/` or `workspace/` name a broker's runtime or the host (Settings ▸ Brokers excepted).
  Still on `BrokerHost`: Settings ▸ Brokers (it manages connections). The user's choices are
  `TradingHub::prefs`. The hub is handed to each window (`WindowEnv`), not read from a global.
  `trading/` does not import `ui` (a test checks). The findings, evidence and proposed fixes are in
  [reviews/broker-architecture-follow-ups.md](reviews/broker-architecture-follow-ups.md).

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
