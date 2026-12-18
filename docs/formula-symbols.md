# Formula symbols

A formula such as `BTCUSDT/ETHUSDT`, `(BTC/ETH)-TOTAL2` or `1/OANDA:EUR_USD` is charted like any
market, as TradingView's spread charts are. It is an `InstrumentId` of `DataSource::Formula` whose
symbol is the formula's canonical text, so charts, Compare, watchlists, recents, drawings, price
alerts, Pine and the MCP tools take it with no case of their own.

| Part | Where |
| --- | --- |
| Reading, writing and detecting the text; the bar rule | `degenview_market_core::market::formula` |
| Names (`display`, `base_asset`) | `market::grammar::formula` |
| Candles and watchlist prices | `degenview_market::formula` (the venue) |
| The legs' candles | `ports::legs::Legs`; the app's is `service::wiring::legs`, which is `service::fetch_candles` |
| The typed formula in the symbol picker | `symbol_picker::lookup` (`Lookup::formula`) |

## Text

- `+ - * / ^`, parentheses and numbers, over at most 10 different markets (TradingView's limit).
  A leading minus is refused, as TradingView refuses it. At most 600 bytes, both as typed and as
  canonical text.
- A market is `PREFIX:SYMBOL` (`market::venue`'s prefixes). Written bare it is a crypto market cap
  (`TOTAL2`), a `^` index on Yahoo, a well-known US share or fund (`AAPL`, `SPY`:
  `market::well_known`), else a Binance market, a bare asset taking `USDT`.
- Not a leg: a prediction market or gauge (a line, no candles), and another formula.
- The user's own series (`CUSTOM:CODE`, `CUSTOM:CODE.FIELD`) are legs like any market: see
  [The user's data](#the-users-data).
- Canonical text, the id: a venue on every leg, parentheses only where the order needs them
  (`A+(B+C)` keeps its own, floating point being what it is), no
  spaces except where a `-` or `/` would otherwise be read as part of the symbol before it. The
  title is the same without the venues.
- Exchanges write `-` and `/` inside their ids (`COINBASE:BTC-USD`, `YAHOO:BRK-B`,
  `COINGECKO:wrapped-bitcoin`), so after a prefix the venue's naming decides. A space before the
  character always makes it an operator. Where a venue writes pairs with one, what follows it is
  the quote only if it is money, or an asset's name after what is no whole pair yet:
  `COINBASE:BTCUSD-1` and `KRAKEN:XBTUSD/ETHUSDT` are arithmetic, `COINBASE:ETH-BTC` a pair.
- A pair written joined after a prefix, as TradingView writes every exchange's (`COINBASE:BTCUSD`,
  `KRAKEN:XBTUSD`, `OANDA:EURUSD`), is spelled as that venue writes it
  (`venue::pair_from_tradingview`), in formulas and in a script's symbols alike. A token whose name
  ends like a quote (`WBTC`, `CBETH`) stays one: some are never a pair, and the rest are each
  venue's own list, taken from what it lists (checked 2026-12-10 against all 6,709 pairs of these
  venues; only KuCoin's `A-BTC` is not read). Where a venue lists both, the pair wins:
  `COINBASE:SUSD` is Sonic in dollars. The watchlist importer and the MCP market arguments still
  ask for the venue's own spelling.
- `detect` tells a formula from a name: `BTC/USDT`, its perpetual `BTC/USDT.P`, `BRK/B`, `coca-cola` and two assets' names
  (`SOL/BNB`, `OANDA:XAU/XAG`) stay what they were. Every place that reads symbols as text goes through it before the `PREFIX:` split:
  `venue::resolve` (Pine's `request.security`, script alerts), the watchlist import and the picker.

## Bars

TradingView's rule for a daily bar, measured on `BINANCE:BTCUSDT/BINANCE:ETHUSDT` on 2026-12-09
(299 of 299 bars exact), used for every candle of a day or shorter:

- open = the formula of the opens, close = the formula of the closes;
- `hh` = the formula of every leg's high, `ll` = of every leg's low;
- high = the largest of open, close, `hh`, `ll`; low = the smallest of them;
- volume = the sum over the different markets (a number adds none).

Legs are paired by bucket: a day or longer by its open four hours later (a currency's day opens
the evening before), a shorter candle by the bucket start nearest its open (a share's hour opens on
the half). Legs that stamp a bar differently give it the bucket's time, and a time range is applied
to those times.

A candle longer than a day is the formula's daily candles rolled up, as TradingView's is (measured
2026-12-10), not the formula of the legs' weekly candles, whose highs and lows come out narrower.
Each leg is asked for as many days as the wanted candles can hold; a leg that sent only part of the
first week or month is asked for the rest. A venue that keeps only so many days (Kraken, 720) is
not asked, and its history ends at the last whole one.

Bars of a day or longer pair by the UTC date of their open, four hours on: currency and futures
bars are stamped the evening before. Shorter ones pair by their middle.

Only times every leg has a candle for are kept, so `AAPL/BTCUSDT` has the share's sessions. A bar
whose open or close is not a number (a division by zero) is left out.

TradingView's documentation says it builds intraday spread bars from one-minute bars, which a free
account cannot show and this does not do: intraday highs and lows can differ from TradingView's.

## Venue

- Each leg is asked of its own venue for the same length and span, in parallel, through the app's
  series cache and that venue's pace.
- Candles are counted, not timed: on a weekend the newest hundred hours of a coin are all later
  than a share's newest. A leg holding under half of the count up to the stalest leg's end is paged
  back to there; then the legs reaching back least are asked for older candles, doubling, up to four
  times, until the formula has the count asked for.
- Formula fetches have workers of their own, which may wait for a venue's budget, as may the
  threads the legs are asked from (`Legs::inherit`). Those with a leg whose host spaces requests
  have separate ones (`work_queue::submit_for_market`), so they do not hold up the rest.
- A refresh costs a request for every leg (`DataSource::request_sources`): a formula with rationed
  legs is refreshed and retried as seldom as their requests together are earned.
- A leg's error is the formula's. A leg with no time range (`CRYPTOCAP`) has nothing older.
- No stream: charts poll.
- Hours are the legs' (`DataSource::hours_market`: the leg open the fewest hours of its week,
  `DataSource::open_week`, whether a session grid or a `Schedule` says them), so a formula with a
  share reads as closed with it and, where that share is a US one, its session statistics use New
  York days. Holidays are not counted: of two markets open equally long, such as a New York and a
  Toronto share, the last written gives the hours. It is as late as its latest leg, and counts down a bar only where every leg's bars close on the UTC clock and none is
  biquote's. Its volume is shown only where a leg has one.
- The watchlist price is the newest joined daily close against the one before it, for a coin too.
  It is asked outside the quote round (`Engine::claim_formulas`), which waits for every source it
  asks, and a failing formula backs off by itself, not with the other formulas.
- No tradable price (`DataSource::has_tradable_price`): paper trading takes no formula, and a
  portfolio cannot hold one (`portfolio::holdable`). No currency is written beside its values.
- A value of zero or less is a real value (`DataSource::takes_values_below_zero`): a row, the
  picker's preview and a new-tab row show how far it moved and no percentage, also where the move
  only crossed zero (`DataSource::move_has_share`). Price alerts still take levels above zero only, as everywhere: the
  sheet shows the value, and the chart's menu says why it offers none at or under zero.
  A percentage of such values is taken of their size (`/ before.abs()`), so up stays up: change
  figures, the measuring ruler, session gaps, compared markets (`overlay::scale::rebase`) and a
  strategy's `*_percent` and percentage commission. MCP
  drawings may be placed there, and a strategy's fixed quantity fills there.

## Not done

- Intraday bars from one-minute data (see above).
- A formula button row or editor; the text is typed.
- Bare symbols are not searched for: a share outside the well-known list needs its prefix.

## The user's data

A leg may be one of the user's series ([Custom data](custom-data.md)). What the app asks of a
market it asks of the formula's legs (`DataSource::own_series`):

- **Timing.** A series of candles is matched like a market: a bar needs a candle there, and a daily
  series has no hourly one to give. A series of values (figures, ticks, quotes) stands until its
  next value, as compared on a chart. It makes no bars beside legs that do, keeps none of the
  formula's hours, and gives nothing before its first value. A value is filed where it was
  published, so nothing is read early. Values alone have a bar wherever any of them has one.
- **Never held, read again.** Such a formula is not kept in the series cache, is asked for as much
  as is on screen, and is read again when any series in it changes (`changes::version_of`).
- **Permission.** An MCP client reaches it only with `data_sources.read`.
- **Scripts.** `lookahead_on` is ignored if any series in it is published late, and a strategy
  runs only if every series in it holds prices.
- **Freshness.** It is stale once a series in it is older than that series allows.
- **Alerts.** Its price is as new as its markets, so it also says which values of the user's data
  it was made from (`SourceQuote::own`). A value just published is judged like a market's move. An
  import of the past or a correction only sets where the alert starts from. The alert service reads
  the files behind a formula's series while the app is closed, as behind a series' own alert.
