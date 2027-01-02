# Changelog

What changed for people who use DegenView, release by release, newest first. `tools/release.sh` writes
each section from the fragments in `changes/` when it cuts the release, and the app shows the
sections between your version and the one on offer before it updates.

## 0.6.0-rc.64 (2026-12-31)

### New

- News beside your charts: headlines for the symbol, your watchlist or the whole market, with a bolt on the chart when a story is new.
- Hold Ctrl (⌘ on a Mac) and drag over empty chart to select every drawing the box touches, then move or delete them together.
- With several drawings selected, the toolbar above them changes their colour, line width and line style all at once.
- The floating toolbar of a selected drawing has a Templates button: apply one of the tool's saved templates, save the drawing's look as a new one, or reset it to the default style.
- Economic releases of medium importance can be marked on charts too, in amber: switch them on under Chart settings ▸ Events.
- Settings ▸ Custom Sources has a “Read all” button that asks every source that is switched on for new data at once. It sits above the list, next to “Add a source”.
- The object tree has a Settings button on the rows of indicators, compared markets and drawings, and Settings for a script or a compared market now opens its own settings.
- Saving a chart template under a name you already use now offers to replace it.

### Fixed

- Indicators and Pine scripts are back on the chart, with their settings, when you return to a market from a prediction market, the Fear & Greed index or another CoinMarketCap gauge.
- Crypto market cap charts (TOTAL, TOTAL2, TOTAL3, BTC.D and the rest) now load older candles as you scroll back, instead of stopping after the first 500.
- Picking a replay start after scrolling back now keeps the chart where you picked, instead of jumping far into the past.
- The Alerts window now keeps its prices and statuses up to date by itself: a new script alert no longer stays on “Loading market data…” until you move the mouse over the window.
- TOTAL2 and the other crypto market caps before mid-2017 now follow TradingView's values.
- A chart tab in the background loads its candles when a linked tab or an AI assistant changes its market or timeframe, not only once you open it.
- Settings ▸ Notifications and Settings ▸ MCP Server now update by themselves: new assistant activity and the alert service’s status no longer wait for the mouse to move over the window.
- The bold prices and dates on a chart's axes are sharp on standard-resolution screens, where they looked smeared.
- Removing an indicator pane while a drawing on it was half placed no longer stops the chart from answering the drawing tools.
- "Reset to the default style" on a drawing now gives it the tool's built-in look. Before, it often changed nothing.
- Holding Return no longer confirms a question the moment it opens.
- Cleared Pine logs no longer come back when you switch the timeframe or market.
- Undoing a drawing's style change no longer leaves the undone style on the next new drawing of that tool.
- Symbol search: when nothing is found, the list names only the venues that answered, not ones without a key or whose program is not running.

### Fixed in release candidates

- DegenView starts again on older versions of Windows, instead of stopping with "Entry Point Not Found".
- Yahoo Finance futures and currency pairs: the daily chart keeps the day that just finished after the evening session opens, and the new session gets a candle of its own.
- Yahoo Finance futures: today's daily candle no longer drops to zero when Yahoo sends only a last price for the day.
- USD/JPY, USD/CHF and USD/CAD charts no longer fail now and then as an unknown symbol.
- Yahoo Finance futures no longer miss candles or volume when only a few days of them are loaded.
- In the live order dialogs, long names and amounts no longer run into each other: the name wraps and the amount stays clear of it.
- Volume profiles with many thin rows no longer show white slits and dark lines between the rows.
- A theme you pick or change, or one iCloud Sync brings, shows in every open window at once, not only after you move the mouse over it.

## 0.6.0-rc.63 (2026-12-31)

### New

- Go to jumps a chart to any date and time, or fits a date range on screen. Press Alt+G or use the calendar button on the chart.
- Start typing over a chart and the symbol search opens with what you typed, ready for Return.
- A watchlist can show as a heatmap: a tile for each market, coloured by how far it moved today.
- A chart can mark the highest and lowest prices in view, with a label on the price axis and a line across the chart: turn them on in the price axis' right-click menu or in the chart's canvas settings.
- The strategy report explains every figure: point at the info icon beside it, or click to keep the explanation open. It also has new figures of risk and return, among them the Sortino, Calmar and Omega ratios, the yearly growth and the recovery factor.
- In Chinese, volumes, market caps and other large figures are abbreviated in 万 and 亿, as Chinese market apps write them, instead of K, M and B.
- You can pick the color of the last price's line and label, and how thick the line is, in the chart's canvas settings.

### Fixed

- Dragging a chart sideways no longer switches off "Auto (fits data to screen)", so prices keep fitting as you scroll and zoom. To move a chart up or down, turn Auto off first, or drag the price scale.
- Drawings stay on their candle when you change the timeframe: a point set on a daily candle is now on the weekly candle that holds that day, as on TradingView, not between two candles.
- Polymarket markets no longer show a long ID number: the paper order panel fits the window again, and watchlist tooltips name the market.
- A quick right-click on a drawing now keeps its menu open. Before, the menu could close as soon as it opened.
- The last price's line and tag, volume bars and values stay visible when candle bodies have the colour of the chart background: they take the colour of the border or wick.
- MCP tools and watchlist import now take every market the symbol search offers, such as open interest, dxFeed futures, coins with Chinese names, DEX pools and option contracts.
- Pine: counting in a map of whole numbers, such as m.put(key, nz(m.get(key)) + 1), no longer stops the script. nz() of a missing whole number now gives a whole number.
- Pine: a script that uses a whole number as a condition, such as if ta.change(bar_index) or if ta.barssince(x), is now refused, as on TradingView. Compare it instead, for example with != 0.
- Pine scripts that TradingView rejects are now refused with an error too: a variable or function used before it is declared or outside its block, wrong function arguments, and a name, object or list used as something it is not. Some scripts that used to run need fixing.
- Pine scripts with indentation TradingView does not accept, such as a line indented where no block begins or a continued line indented by four spaces, are now refused with an error.
- Post cards show the author's picture again. It now comes from unavatar.io, so the app asks you once more before fetching a preview.
- A chart that is loading or could not load can be read, and retried, on a dark chart in a light app and on a light chart in a dark one.
- MetaTrader 5 on a Mac can send its candles through the bridge's Expert Advisor: DegenView no longer refuses them.
- Pine strategies: strategy.netprofit and strategy.grossloss now count the commission paid to open the current position at once, as on TradingView, not only when the position closes.
- Showing a watchlist with thousands of markets no longer crashes DegenView.
- Selected drawings have light, clear handles that follow the chart's background, without the gray glow around them.
- A compared symbol's Settings…, picked from its menu with a quick click, now keeps the panel open. Before, the panel could close as soon as it opened.
- The toolbar of a selected drawing no longer covers windows that open over the chart, such as the question about fetching post previews.
- With linked charts, the empty space after a prediction market's newest point now lines up with the dates on the other charts.
- Pine: the history of the drawing lists, such as box.all[1] or line.all[1], holds the drawings there were as that bar ended. It was always na.
- In Pine scripts, timeframe.in_seconds("") now gives the length of the chart's timeframe instead of no value, so scripts with a timeframe setting left on the chart's work.
- Pine Logs write each message's time in the chart's time zone, with its offset from UTC, so it matches the bar on the time axis instead of always being UTC.
- Drawing: with Keep drawing on, a new Ruler measurement replaces the last one instead of piling up on the chart.
- Settings: the sizes on the Storage page appear at once, without a click in the window.
- On Windows, the title bar of Settings, Alerts and other windows is dark with the dark theme, instead of staying light with white text until the window was next activated.
- Pressing Escape to close a window over the chart no longer deselects the drawing underneath.
- The watchlist’s detail card writes a prediction market’s move once, not twice.
- The messages over Pine Studio's preview chart can be read in the light theme.
- The input you are typing is visible in Pine Studio's function hint with a light editor theme.
- With two windows open, copying, pasting and typing in a selected table cell stay in the cell.
- A strategy that never won a trade shows a profit factor of 0.00, not -0.00.

### Fixed in release candidates

- Import from TradingView brings drawings over again: it could find none, or miss the newest ones, after a change in how TradingView loads them.
- Import from TradingView no longer brings back drawings you have deleted there.
- Polymarket charts load on timeframes longer than a day, such as weekly and monthly.
- The OBV indicator writes large figures short on its scale instead of spelling out every digit.
- Indicators that come with DegenView now get their fixes and improvements on charts that already have them.
- Sub-pane legend rows no longer vanish while the legend is folded.
- Pine Studio's Report tab shows every figure in full: large amounts and long names are no longer cut off or left out.
- Paper trading: a Treasury futures price can be typed into an order as the app shows it, such as 112.01562, and is taken as its exact tick.
- A strategy that sets risk_free_rate no longer gets a warning that it is ignored: the Sharpe and Sortino ratios use it.
- Post cards: a post pasted as a link without a handle now shows the author's handle instead of just “Post”.
- Settings: the result of a proxy or DNS check, or of signing in with Alpaca, appears at once, without a click in the window.
- When saved watchlists can't be read, the app no longer says that saving them failed.

## 0.6.0-rc.62 (2026-12-28)

### New

- Alpaca accounts on the paid Algo Trader Plus plan now get US stocks from every exchange in real time: charts, watchlists and live prices. DegenView detects the plan by itself.
- BingX Futures can be connected to view your account: margin, open positions, orders and fills, with entry and liquidation prices on the chart. It only reads; no orders are placed. Experimental.
- Shares and ETFs of India's National Stock Exchange and the Nifty 50 and Nifty Bank indices can be searched, charted and watched through Yahoo Finance, with no key.
- Describe a trading strategy to Doji in your own words: it asks what is missing, shows the rules for you to confirm, then writes the script and backtests it.
- A strategy's report compares it with buying and holding, and shows its Sharpe ratio, commission and slippage.
- Binance open interest charts of 1 hour and longer no longer stop after 30 days: scroll back to see years of history.
- dxFeed can sign in with a tastytrade account: enter its OAuth client secret and refresh token once, and DegenView renews the daily quote token itself.
- Chart OTHERS and OTHERS.D as on TradingView: the crypto market without its ten biggest coins, in dollars and as a share.
- Drag the price scale of an indicator pane up or down to zoom its values, as on the chart. Double-click it to reset.
- Selecting a drawing now shows its exact prices and dates on the price and time axes, with the range between them highlighted.
- Pine script lines can now be drawn dashed or dotted instead of only solid.
- Switching a chart's timeframe back and forth, for example while replaying an old date, no longer downloads the older history again on most markets: it appears at once for a few hours, as long as the app stays open.

### Fixed

- With a free Alpaca plan, US stock charts of the regular session now show the volume of all exchanges, not of one. The newest 15 minutes show a smaller volume until the full figures arrive.
- dxFeed futures use their contract size: paper trading and Pine strategies count profit per point correctly (2 dollars for MNQ, 10 for MGC) and trade whole contracts. An open paper position or order on a dxFeed future from before is removed, with no profit or loss booked.
- dxFeed futures use their real price step: prices such as 28,247.25 keep their decimals, and Pine scripts read the correct tick size.
- OANDA candles now start at 17:00 New York, so 4h and daily charts match TradingView.
- Pine: request.security inside a function now computes its parameters and local variables on the requested symbol and timeframe, as on TradingView. Passing an object in no longer stops the script.
- Replay, drawing times, order history, alerts and other dates now follow the time zone chosen in Settings, not the system's.
- Crypto exchange markets use the exchange's own price step for scripts, orders and alerts.
- Pine: a function of an imported library now uses the library's own constants and methods, even when your script has a variable or method with the same name, as on TradingView.
- Pine: when a request.security expression changes an array or object, the chart's own array or object now changes too, as on TradingView.
- Pine: when a script has its own function named like a built-in one, such as nz, a call that uses the built-in's parameter names now runs the script's function, as on TradingView.
- Pine scripts that pass a function an argument it does not have now show a compile error, as on TradingView, instead of silently ignoring it.
- On the daily, weekly and monthly charts of a US or Canadian stock, the trades and alerts of a Pine script and the debugger now show the trading day, and Pine logs the time the market opened. Before, they showed midnight, in some time zones that of another day.
- Pine Studio's parameter hints now show the other ways to call a function, such as label.new() with a chart point, and appear for array.new<float>() and matrix.new<float>().
- Pine: nz() now gives a float when either of its two values is a float, as on TradingView. Putting such a result in an int variable is an error.

### Fixed in release candidates

- Crypto market-cap charts no longer miss days or hours, sometimes weeks at a time, when the data source sends an incomplete answer.
- Open interest charts follow TradingView more closely: Bybit counts both sides, not half, candles have their wicks, and the forming candle moves live.
- The history of the crypto market-cap charts (TOTAL, BTC.D, ETH.D and the rest) now stays close to TradingView's, and Ethereum's share before late 2020 is no longer zero.
- Session statistics on daily candles now give each day its own date on the Saudi, Vietnamese and Moscow exchanges, so the weekday filters pick the right days.
- Scrolling back to the first candle of a Twelve Data market no longer reports it as an unknown market.

## 0.6.0-rc.61 (2026-12-25)

### New

- The Windows app and installer are now code-signed.

### Fixed in release candidates

- On a US half day, the last hour of some stocks no longer includes trades from after the 13:00 close.

## 0.6.0-rc.60 (2026-12-24)

### New

- Live trading on Bitget spot (experimental): limit and market orders, changes and cancels, with your own Bitget API key. Needs a Unified Trading Account. Bitget Demo lets you try it with simulated money.
- dxFeed is now a market of its own: turn it on in Settings, under Market Data, and find its symbols in the search, or type DXFEED: before one.
- Open interest of Binance and Bybit perpetuals can be charted and read by Pine scripts: add _OI to the symbol, as in BINANCE:BTCUSDT.P_OI.
- Saving a Pine script updates the open charts that use it, keeping their settings.
- Options of US stocks and ETFs can be charted from Interactive Brokers, from the symbol picker's Options tab.
- Right-clicking a text field now opens a menu with Cut, Copy, Paste and Select All.

### Fixed

- Pine scripts that call request.security in a loop now get each symbol and timeframe’s own values instead of the first one’s.
- Pine scripts no longer stop on MetaTrader 5 charts with an incorrect time zone error.
- Interactive Brokers charts no longer stop updating when your account has no real-time market data.
- Indicators that shift lines forward with `offset`, such as an Ichimoku cloud, are now drawn past the latest candle.
- Bitstamp and MEXC charts and scripts no longer sometimes load only part of their history.
- In Pine scripts, a stock’s daily and weekly bars are now timed at the market’s open and close instead of midnight, as on TradingView. An intraday chart also no longer sees a stock’s new day before the market has opened.
- The market picker in Pine Studio and in script alerts now shows prices instead of staying on “Loading price…”.
- Pine scripts that set show_last on a line or a fill now draw only the last bars they ask for, instead of the whole history.
- Pine scripts that set editable = false on a plot, level, shape, fill or colour now keep it out of the Style settings.
- Pine markers, arrows, background colours and bar colours that use both offset and show_last now appear on the same bars as on TradingView.

### Fixed in release candidates

- A drawing or a measurement is no longer lost when the pointer crosses or places a point on what lies over the chart: the indicator legend, compared markets, the price axis's plus button, event markers, or alert and order lines.
- Editing a Pine editor theme no longer deletes a theme that iCloud Sync brought from another Mac at the same moment.
- Pine: while the chart's last bar is still forming, request.security() reads other OANDA markets instead of giving na, and no longer gets cut-off or empty history from MEXC, BingX perpetuals, Binance or DEX Screener.

## 0.6.0-rc.59 (2026-12-24)

### New

- Live trading on BingX spot (experimental): limit and market orders and cancels, with your own BingX API key.
- Live trading on Bybit spot (experimental): limit and market orders, edits in place and cancels, with your own Bybit API key.
- You can now draw on indicator panes (RSI, MACD and your own scripts): trend lines, horizontal lines, rectangles, text and the other drawing tools work in the pane's own values, follow the indicator when it moves, and go when you remove it.
- Chart and watch US shares and funds through Interactive Brokers: run Trader Workstation or IB Gateway with its API on, and DegenView draws the prices your account has. No key or password is stored; see Settings ▸ Interactive Brokers.
- BingX is a new market source: spot pairs and perpetual futures (written BTCUSDT.P), with history, live candles and prices, and stock, forex and commodity perpetuals too.
- On Windows, DegenView reads MetaTrader 5 itself: turn it on in Settings and your broker's symbols appear in the symbol picker, under their own names. Candles load as you open and scroll a chart, with no bridge app or token.
- A plus button beside the crosshair's price on a chart opens a menu to add an alert, place an order or draw a horizontal line at that price.
- Twelve Data is a market: add its API key in Settings and search, chart and watch US stocks and ETFs, forex pairs, metals and coins from one free key.
- The last price's label on the price axis and its dotted line across the chart can each be hidden: right-click the price axis, or open the chart's canvas settings.
- Vietnam's VN30 and VN100 index futures (such as VN30F1M) can be searched, charted and watched from Vietcap (VCI).
- A chart that cannot load now explains what went wrong and offers Open Settings (for a missing or refused key) or Try again, right on the chart.
- The DegenView menu in the Mac menu bar now has Check for Updates….
- With the pointer on a chart, Alt+H draws a horizontal line at its price right away, and Alt+A, Alt+Shift+B, Alt+Shift+S and Shift+T act there too (Option on a Mac).

### Fixed

- iCloud Sync: when a deleted layout or portfolio comes back, its drawings and transactions no longer go missing, and transactions you deleted after that stay deleted.
- The Strategy Tester now trades as TradingView does: whole shares and contracts, no entry the account can't afford, and margin calls. margin_long and margin_short work, so results of existing strategies can change.
- Paper trading values futures at their contract size (one E-mini S&P 500 is 50 dollars a point, not 1), and grain futures can now be traded. Paper positions and orders in futures booked the old way are removed with no profit or loss.
- The Strategy Tester now closes the oldest trades first, as TradingView does, and close_entries_rule="ANY" works, so results of existing strategies can change.
- A filled partial strategy.exit no longer fills again, and several exits now share the position as on TradingView, so results of existing strategies can change.
- On Windows, alerts, order updates and AI permission questions now show as Windows notifications, and script alerts set to notify and play a sound are no longer silent. Turn alert notifications off under Settings ▸ Notifications ▸ Windows Notifications.
- On futures and option contracts, the Long and Short position tools, Pine's syminfo.pointvalue and the Strategy Tester now count a point of the price at the contract's size (50 dollars for one E-mini S&P 500, not 1).
- A chart of your own data now scrolls back to history that arrived after the chart was opened.
- Pine scripts that read chart.bg_color and chart.fg_color get the background your chart is really drawn with, its own or the app theme's, and a text colour that reads well on it.
- In the Strategy Tester, strategy.close and strategy.exit called with nothing to close are ignored, as on TradingView, instead of closing a later position.
- In the Strategy Tester, orders fill on the market's price steps, a reversing order keeps the size it had when placed, and a fee per order is charged once per order, all as on TradingView. A limit or stop entry is checked against pyramiding when it is placed. Orders that fill at the same price fill in TradingView's order: market buys before sells, stops before limits. Some backtest results change.
- A watchlist now shows the same price as the market's chart beside it.
- iCloud Sync: something deleted on two Macs is no longer removed again after another Mac has put it back.
- strategy.close() and strategy.close_all() with immediately=true now close at the bar's own close, as on TradingView, instead of at the next bar's open.
- Clicking anywhere in the Amount and Limit price boxes of the trading panel now lets you type; before, only a click on the number itself did.
- In strategy scripts that process orders on close, a stop or limit order the closing price has already passed now fills at that close, as on TradingView, instead of at the next bar's open.
- In strategy scripts, a trade whose order had no comment now reports the order's ID from the entry_comment and exit_comment functions, as on TradingView, instead of an empty text.

### Fixed in release candidates

- A dxFeed account that wants the sign-in accepted first, such as Tastytrade's, now connects and receives candles.
- Futures from Yahoo Finance count in the exchange's own price step in scripts (syminfo.mintick), price alerts and paper trading, for example 0.25 for ES instead of 0.01. A tick of paper slippage is now that step too.
- iCloud Sync: drawings made on two Macs no longer end up sharing one identity, so deleting one can no longer remove the other.
- iCloud Sync: an item that was deleted and saved again no longer stays at its old version on a Mac that missed the deletion.
- dxFeed candles now follow the market within a tenth of a second instead of up to a second, and the empty marker after each history load is no longer reported as unreadable rows.
- Intraday charts of a formula pair the same span of time from each market. YAHOO:AAPL/BINANCE:BTCUSDT at 1h divided the share's 09:30 hour by Bitcoin's hour from 10:00, and showed a bar after the close.
- MCP: clients no longer refuse the answer about a paper account with no working orders, or about a portfolio with no closed positions.
- Pine: request.security() reads Binance and Hyperliquid markets on charts that begin before 1970, such as the S&P 500 by week.
- The sheets that add a data source say why they refused it right above their buttons, where it is seen without scrolling, and drop the message once you change what was refused.
- Prices of your own data sources use the decimal places of the smallest price step when no decimal places are set, so a future at 28,000 shows its quarters.

## 0.6.0-rc.58 (2026-12-21)

### New

- More app themes (Midnight, Dracula, Nord and Solarized), and your own: duplicate one in Settings, Appearance, change its colors, and share it as a file.
- Doji and connected AI apps can read the economic calendar: upcoming and past releases such as rate decisions and inflation, with their actual, forecast and prior figures.
- Type a number on a chart to change its timeframe, as on TradingView: 5 for five minutes, then Return. Add a letter for other units, like 2h, 1D or 1W.
- Pine Studio's preview chart shows the market's logo, name and change like the other charts, and its legend lets you hide the script and change its inputs and style.
- New charts follow the app's light or dark theme, and charts without colors of their own have the darker background.
- Doji and connected AI apps can read the pre-market, post-market and overnight prices of US stocks.
- Pine Studio's preview chart has the crosshair of the other charts, with the date, time and weekday on its time axis.

### Fixed

- Price and script alerts no longer fire late, or not at all, while DegenView is in the background on a Mac.
- Holding Ctrl or Cmd (or using the Magnet tool) now snaps the hover crosshair onto a candle's OHLC price before clicking while a drawing tool or handle drag is active.
- The symbol name and its star can be read on a light chart in a dark app, and on a dark chart in a light one.
- The color picker no longer loses a color when its opacity goes to zero, and changing the opacity no longer moves the chosen point.
- A strategy's daily risk limits now count the trading day of forex and futures, which starts at 17:00 New York time: Sunday evening is part of Monday, and a day is no longer split in two at midnight UTC.
- The color picker in chart settings no longer closes when you pick the first color of your own.

### Fixed in release candidates

- The chart's open, high, low and close no longer jump while the pointer is on a button over the chart, such as those of an indicator's legend row, the zoom arrows or the star.
- Doji and connected AI apps can work with Tiingo forex markets.

## 0.6.0-rc.57 (2026-12-20)

### New

- Live trading on Bitpanda Fusion (experimental): market, limit and stop-limit orders, with your own Fusion API key.
- Charts can mark important economic releases, such as inflation figures and rate decisions, with their actual, forecast and prior values. Turn them off or show past ones too in the chart settings under Events. Stock and stock index charts can switch them on there too. A release's popup opens a calendar listing the week's releases, filtered by importance, category and country.
- Robinhood can be connected for live trading of its crypto markets in Settings ▸ Brokers. Robinhood offers this to US customers only. It is marked experimental: it has not been tried with a real key yet.
- Bitpanda Fusion crypto markets: search, charts and watchlists. It needs a Bitpanda Fusion API key with the Read scope (Settings ▸ Bitpanda).
- Settings ▸ AI Assistant and Doji can now connect to OpenCode's Go gateway, with the model list loaded from your API key.
- Pine Studio tests scripts on any market a chart takes, such as a spread of two markets or a forex pair.
- Robinhood crypto markets: search, charts and watchlists, with no API key. Robinhood states no volume, and charts reach back about a month in 1-minute bars, a year in hourly ones and to 2018 in daily ones.
- Arrow keys move selected drawings: Left and Right by one candle, Up and Down by one price tick. Holding a key is one undo step.
- The AI assistant can use an OpenAI-compatible server on your local network over plain http://, at its IP address or .local name.
- AI tools connected over MCP can change the symbol of the selected chart, or of any chart they name.
- Searching for gold, XAU or XAUUSD now finds Hyperliquid's gold perpetuals, xyz:GOLD and PAXG.

### Fixed

- Fixed a crash when deleting a word in a text field that holds Hindi, Arabic, Persian or Hebrew text.
- Text in Arabic, Hebrew, Thai, Tamil, Bengali and many other writing systems now displays instead of empty boxes. In Arabic and Hebrew each word reads correctly, but the order of several words is still reversed.
- Drawing templates now also save the drawing's text, such as “Resistance” on a rectangle. Applying a template sets the text together with the style.
- The text of an arrow mark keeps the color you gave it when you open the drawing's settings or apply a template.
- DegenView keeps its Binance requests within Binance's limits, so a long history or many charts no longer get this computer refused. If Binance limits requests anyway, DegenView waits as long as Binance asks and says how long, instead of a vague error.
- In a chart grid, the crosshair's horizontal line now appears on the other charts too, at the shared price on each chart's own scale. Renko, Kagi and the other price-based charts share the vertical line too.
- Renko and Line Break bars now carry the date of the candle that completed them, as on TradingView. Drawings made on these charts may appear one bar earlier.
- Each tab remembers its selected watchlist when you restart DegenView, even if the sidebar is hidden.
- Daily charts of Yahoo indices now scroll back past 1970 instead of stopping there, for example the S&P 500 from 1927.
- Kraken's Luna Classic market, which Kraken lists as LUNA, now shows that coin's name and logo instead of Terra's, and searching Kraken for LUNC finds it.
- Pine scripts calling math.random now get a random number between its bounds instead of na, the same series every run when a seed is given.
- Pine scripts that use once as the name of a variable, parameter or function now compile, as they do on TradingView.
- Charts of markets without volume data no longer show a volume of 0 in the indicator legend.
- Undo pressed while dragging a drawing is no longer overwritten when you let go.

### Fixed in release candidates

- Attaching several files to a message in Doji no longer pushes the Send button out of the panel.
- Taker flow no longer mixes a stock with a coin of the same ticker, such as Caterpillar and Simon's Cat (CAT), or one coin with another of the same name (EDGE).
- Perpetuals of stocks and commodities no longer borrow the logo or name of a coin with the same ticker: Caterpillar's CAT no longer shows Simon's Cat.
- In the symbol search you can keep typing after pressing Tab or clicking a tab or a button, without clicking the search box again.
- Long messages from Doji, such as why a provider refused a request, now wrap instead of being cut off at the panel's edge.
- Taker flow adds up the right coin where exchanges name it differently: Nano, Luna Classic and the new Terra (Luna) no longer miss markets or take in each other's trades.
- Taker flow includes the markets of cheap coins such as PEPE, SHIB and Luna Classic that an exchange counts in thousands (1000PEPE).
- An unconfirmed order that turns out never to have reached the broker now says so instead of just disappearing.
- The order ticket now offers a stop-limit order only the time-in-force options the broker takes for it. It could offer ones the broker refuses, or leave out one it accepts.
- In a narrow Doji window or sidebar, the Ask and Act switch is no longer cut off in languages with longer words.
- A market buy placed as an amount to spend now shows that amount in the trading sheet's open orders, not a dash.
- Messages in the trading sheet no longer run under their button, and the button that checks an unconfirmed order is no longer cut off.

## 0.6.0-rc.56 (2026-12-18)

### New

- Meet Doji, an AI assistant that floats over your charts. Ask about any open chart, have it draw levels, set alerts and write Pine scripts; it edits scripts in Pine Studio too. It uses your AI key from Settings ▸ AI or your Claude subscription through Claude Code, and asks before deleting anything. Open it from the toolbar or with ⌘J (Ctrl+J).
- Deriv's synthetic indices (Volatility, Boom, Crash, Jump, Step and more) can now be charted, with search, history, live prices and watchlists, and no API key.
- Pick more AI providers for Doji in Settings ▸ AI: DeepSeek, Google Gemini, xAI Grok, Mistral, Groq and OpenRouter now come with their address and a suggested model, so you only paste your key.
- Settings ▸ Data Sources has a dxFeed card: type symbols, pick a candle length and chart dxFeed's candles from the public demo or your own account.
- "Countdown to bar close" now works on US and Toronto stocks, ETFs and indices. It follows the hours the chart shows (regular, extended, 24 or 23 hours), ends the last bar of a session at the close, and stays off on holidays and while the market is shut.
- In Settings ▸ AI Assistant you pick a provider, enter its API key, then choose from the models that key can use, with no model name to type.
- Colombian shares and ETFs on the Bolsa de Valores de Colombia, such as ECOPETROL.CL, can be searched, charted and watched through Yahoo Finance, priced in Colombian pesos. Type ECOPETROL.CL or BVC:ECOPETROL.
- Connected AI programs can now create a new Pine script in your library, not only edit the ones you have.
- A stream data source can send a message of your choice every few seconds, so servers that close a silent connection, such as dxFeed's, stay connected.

### Fixed

- Doji, the AI assistant, works again with OpenAI's GPT-5 models. It used to fail with "Function tools with reasoning_effort are not supported".
- The AI assistant now uses GPT-6.2 Sol for OpenAI. OpenAI shut down GPT-5, the old suggestion, and a saved GPT-5 moves to the new model by itself.
- The default webhook message of a price alert now contains the price that triggered it instead of the text {{close}}, and the alert's editor offers only the placeholders a price alert can fill.
- The labels of the left toolbar's buttons now always appear when you rest the pointer on them, even after another menu was opened or left open elsewhere.
- Text in a narrow rectangle, circle or ellipse keeps its words whole instead of stacking them letter by letter.

### Fixed in release candidates

- Pine Studio's market picker now has an Indices tab, so a script can be run on a crypto market cap, a dominance figure or a synthetic index.
- Formula charts now take their trading hours from the market in them that is open the fewest hours a week, whichever side of the formula it is written on.
- Moscow Exchange quotes, which arrive 15 minutes late, no longer read Market closed while the last prices of a session are still coming in.

## 0.6.0-rc.55 (2026-12-16)

### New

- Alpaca can be connected for live stock and ETF trading in Settings ▸ Brokers, and Alpaca Paper for trying it with simulated money. Both are marked experimental: they have not been tried with a real key yet. Alpaca keys cannot be limited to reading, so keep them private.
- Bitvavo can be connected for live trading of its euro and USDC markets in Settings ▸ Brokers. It is marked experimental: it has not been tried with a real key yet. Leave the Withdraw digital assets permission off when you create the key.
- DegenView is now available in Traditional Chinese.
- Settings ▸ Data Sources can set up MetaTrader 5 in one click: it makes the source, shows the token and says when prices start to arrive.
- The price axis menu has TradingView's "Scale price chart only", so an indicator far from the price no longer squeezes the candles, and an "Auto (fits data to screen)" check that pins the range or fits it again.
- Vietnamese dong is now a paper-trading and portfolio currency, so Vietcap shares can be traded on paper and held in portfolios.
- Pine script inputs marked as inline now sit together on one row in script settings and Pine Studio.
- When you zoom in or out with the mouse wheel, candles, indicators and the price scale now move smoothly together.
- Saving a drawing template under a name that is already taken now asks whether to replace it, instead of making you delete it first.

### Fixed

- After an update, alerts that run in the background now restart with the new version, so webhooks that use your secret and alert notifications keep working without a restart or logging out.
- Chinese, Japanese and Korean text, such as a watchlist or script name, now draws in every interface language instead of as empty boxes.
- Importing a long list of symbols into a watchlist no longer pushes the Import button out of view: the paste box now scrolls.
- In the live trading panel, History now lists orders as they fill, are cancelled or expire. It used to stay as it was when you first opened it until you changed its filter.
- Holding Command (Ctrl on Windows and Linux) while dragging out a drawing now flips the magnet for its first point too, not only for the rest.
- Pine script inputs without a group now appear under the group declared before them, as on TradingView, instead of all at the top.

## 0.6.0-rc.54 (2026-12-15)

### New

- With Alpaca keys, stocks update tick by tick on their intraday charts, and in a watchlist for the row you select. Charts stream whether or not their stock is in a watchlist.
- Russian shares and funds can now be charted from the Moscow Exchange (MOEX), with search by ticker or company name and watchlist prices. Its free data is 15 minutes delayed.
- OKX accounts registered in the US, Australia or the European Economic Area can now be connected for live trading: choose the account's region in Settings ▸ Brokers.
- Saudi Exchange (Tadawul) shares can be searched, charted and watched through Yahoo Finance, in riyals, on the exchange's own Sunday-to-Thursday week. Type 2222.SR or TADAWUL:2222.
- Price alerts can watch for a crossing in either direction: one alert fires when the price passes its level going up and when it passes going down.
- AI agents connected over MCP can now read CoinMarketCap's Crypto Fear & Greed Index: the current value, how it compares with yesterday, last week and last month, and up to a year of daily readings.
- A button at the bottom right of the chart scrolls back to the most recent bar once you have scrolled away from it, as on TradingView; Alt+Shift+→ (⌥⇧→) does the same.

### Fixed

- Text on trend lines, rays, horizontal lines and Fibonacci levels no longer gets struck through when alignment is set to Middle — the line now has a gap where the text sits.
- The CoinMarketCap Fear & Greed gauge now counts Yesterday, Last Week, Last Month and the 30D Range from today, as coinmarketcap.com does. They were a day off, so Last Month could differ from the website by a point or more.
- Fibonacci level labels set to Left or Right now sit outside the levels, beside their start or end, as on TradingView, instead of on top of the line.
- Kraken's Nano market, which Kraken lists as NANO, is now found when you search Kraken for XNO or when a TradingView Nano pair is looked up on Kraken.

## 0.6.0-rc.53 (2026-12-14)

### New

- Choose a Pine script condition and manage the alert in the Alerts window. It keeps running when you close the chart or remove the indicator.
- With Alpaca keys, the stock you select in a watchlist updates tick by tick, in the list and on its intraday chart.
- Indicators and script lines are now drawn behind the candles, as on TradingView. Point at one to bring it to the front, or click it to keep it there.
- Kraken spot accounts can be connected for live trading in Settings ▸ Brokers. It is marked experimental: it has not been tried with a real key yet.
- OKX spot accounts can be connected for live trading in Settings ▸ Brokers. It is marked experimental: it has not been tried with a real key yet. Only accounts registered on the global okx.com are supported.
- Vietnamese stocks and the VN indices can now be charted from Vietcap (VCI), with search by ticker or company name and live watchlist prices.
- Price alerts can play a sound when they fire: a chime, a bell or a tick, once, twice, three or five times. Turn on Sound alert in the alert's editor; until then alerts stay silent.
- 1h, 2h and 4h charts of Yahoo Finance stocks, futures and currency pairs now reach back about two years instead of two months. Extended-hours charts of stocks still reach two months.

### Fixed

- Polymarket charts load again.
- The alert banner at the top of the window shows again when a price alert fires.
- A chart that is slow to load now shows that it is loading instead of staying blank.
- Live trading requests now use your DNS over HTTPS setting. Before, they asked your system's DNS even when you had turned it on.
- A Pine script saved with a byte order mark (common from Windows editors) no longer fails with "Missing //@version=6", and a hidden character in a script is now named by its code point in the error.

## 0.6.0-rc.52 (2026-12-14)

### New

- Trade live on Binance spot from a chart. Connect an API key in Settings ▸ Brokers; orders, balances and fills update as Binance reports them.
- Sign in with your Alpaca account instead of pasting API keys. Keys you already saved stay as they are, and come back if you sign out.
- Option chains list calls and puts side by side, as on TradingView, with Delta, theoretical price, breakeven and the time left to expiry.
- DegenView is now available in Polish.
- A script's settings can apply as you change them (Auto apply), be dragged away from the chart by their title, and be pinned beside the charts, where they follow the script you open.
- The timeframe picker has a Customize panel: add any timeframe, remove the ones you never use and star favorites for the toolbar, including a typed one in a single click.

### Fixed

- Right-aligned labels on horizontal rays, horizontal lines and trend lines now end at the same distance from the line's end, whatever the text's length.

## 0.6.0-rc.51 (2026-12-11)

### New

- Chart your own data: add a CSV, JSON or Parquet file, a web API, a live stream, a SQLite or PostgreSQL query, or data your own programs send in Settings ▸ Data Sources and use it like any symbol.
- Drawings are picked and moved as on TradingView: closer to their lines, on the press, with a filled shape's inside grabbing only once a rectangle, circle or ellipse is selected. Ctrl/⌘-click selects several, and Ctrl/⌘-drag moves a copy. A long or short position has its target, stop and entry handles on the left and its width handle on the right.
- Opening an asset in a new tab now loads it into your most recently used layout, and the Layout menu adds New layout for starting fresh.
- Show another symbol in its own pane below the chart: add the "Symbol in a Pane" indicator, or move a compared symbol there from its menu.
- Watchlists can show only ticker symbols instead of company names. Switch between Company Name and Ticker Symbol under Symbol Display in the watchlist menu.

### Fixed

- Windows: importing and exporting files now opens the system's file dialogs.
- Just after the close, an Alpaca stock's price no longer shows an after-hours trade as if it were the closing price.

### Fixed in release candidates

- The right-click menu of a compared market stays open, so you can use it.

## 0.6.0-rc.50 (2026-12-11)

### New

- Chart a formula of markets, such as BTCUSDT/ETHUSDT or (BTC/ETH)-TOTAL2: type it into the symbol search, then chart it, compare it or add it to a watchlist.
- Canadian stocks and ETFs on the TSX and TSX Venture (such as RY.TO) can be searched, charted and watched through Yahoo Finance, with no key.
- Portfolios can hold stocks and ETFs priced in Canadian dollars, such as RY.TO, and can report in Canadian dollars.
- A watchlist row now shows a US stock's pre-market, after-hours or overnight price under the last price, with its move under the change column. An Ext column (Columns ▸ Extended hours) lines the moves up and can be sorted by.
- DegenView can look up host names through an encrypted DNS server (DNS over HTTPS): Cloudflare, Google, OpenDNS or your own, in Settings → Network.
- The floating favorites toolbar for drawing tools and cursors can now be rearranged by dragging its buttons.
- Bybit's inverse (coin-margined) perpetuals, such as BTCUSD.P, can be found in search and imported from TradingView, with live candles, watchlist prices and an order book.
- A script's settings have a Compact switch that lists inputs in smaller rows without their descriptions, which show on hover.

### Fixed

- A script that names a pair the way TradingView does, such as COINBASE:BTCUSD, KRAKEN:XBTUSD or OANDA:EURUSD, now gets that market instead of an error.
- A script that asks for a well-known US stock or fund by its ticker alone, such as AAPL or SPY, now gets that stock, as on TradingView, instead of looking for it on Binance.
- Bitvavo's weekly and monthly charts no longer miss or cut off candles when older history loads, and they now update live.
- Hyperliquid charts no longer lose days from before 2023 when older history loads.
- Charts of very small values, such as a coin priced in billionths, are no longer drawn as a flat line.

### Fixed in release candidates

- A Yahoo Finance stock with a share class (such as BRK-B) is no longer cut off at the hyphen, which could show another company's logo or name it by half its ticker.
- European ETFs from Yahoo Finance (such as DCAM.PA) are no longer refused as “Not a US stock ticker” when a watchlist is imported or when an AI app asks for them.
- The symbol search preview now draws a stock's chart as soon as its market opens, instead of saying there is none for the first 15 minutes.

## 0.6.0-rc.49 (2026-12-09)

### New

- The change of a crypto or forex market can be measured since the previous daily close, as TradingView does, instead of over the last 24 hours (Settings ▸ Appearance ▸ Watchlist).
- A chart's price scale can be inverted so prices grow downward (Alt+I, the price-axis menu or Settings ▸ Appearance), and the volume bars can have their own rising and falling colours.
- AI apps connected through the MCP server can now read a US stock's company data: latest figures, income statement, balance sheet, cash flow, ratios, earnings releases, dividends, splits and SEC filings. It needs the same Markets permission as quotes.
- Hold Shift to keep a line or channel level, upright or at 45° while you draw it or drag its end, and to move a drawing along one axis only.
- You can pick how charts write dates and times: TradingView's date formats, the weekday, and a 12-hour clock.
- The symbol picker has an ETFs tab, and funds no longer crowd the Stocks tab.
- A middle click removes the drawing or indicator under the pointer, as on TradingView.
- The ETFs tab includes funds listed on supported European exchanges.
- Volume profiles let you draw the point of control and the value area lines solid, dashed or dotted.

### Fixed

- AI apps connected through the MCP server now see every tool right away after you change their permissions, without reconnecting, and a refused call says which permission to turn on.
- Time cycles now always rise from one baseline, as in TradingView, instead of flipping under the line when the second point is lower.

## 0.6.0-rc.48 (2026-12-09)

### New

- Stock charts can show pre-market, after-hours and overnight candles: switch with the RTH / ETH button in the chart's bottom right corner. Overnight needs Alpaca.
- Options: the symbol picker has an Options tab with the calls and puts of US stocks and ETFs from Yahoo Finance or Alpaca. Pick a contract to chart it.
- Pine Studio can now backtest over 5,000, 20,000 or 99,000 bars instead of only 500, the report shows which dates it covered, and scripts may run for 40 seconds instead of 10.
- Chart the crypto market the way TradingView counts it: TOTAL, TOTAL2, TOTAL3 and the Bitcoin, Ether and Tether dominances (BTC.D, ETH.D, USDT.D) are in search and the Crypto and Indices tabs, built from CoinMarketCap's website data, which it does not document, and Pine scripts can ask for them by name.
- KuCoin spot markets: search, charts with history, live prices and watchlists, with no API key.
- A drawing tool now puts itself down after one drawing and the cursor comes back. Keep drawing, on the left toolbar, is now off for everyone; turn it on to draw several in a row.
- US stocks (Alpaca) show their night price, marked Overnight, since the exchanges began trading around the clock on weekdays.
- Pine scripts can ask for any market the symbol search lists by its exchange, such as NASDAQ:AAPL.
- You can close the Alpaca suggestion in symbol search, and it stays closed.

### Fixed

- With the symbol picker or the same dialog open in two windows, the list in one window no longer stops scrolling before its end, and what you type there no longer comes out backwards.
- Importing from TradingView now finds more pairs on OKX, Kraken, Gate.io and Coinbase, such as those priced in Turkish lira.
- Searching Kraken for pairs such as AIXBT or SNX/BTC now finds them.

### Fixed in release candidates

- On Windows PCs whose graphics card no longer supports DirectX 12, such as Intel HD 4600, DegenView uses the card through OpenGL instead of drawing on the processor, which made the cursor and charts lag.
- A stock named by its US exchange, such as NASDAQ:AAPL, is now found in symbol search and watchlist import without Alpaca keys, through Yahoo Finance.

## 0.6.0-rc.47 (2026-12-08)

### New

- A new toolbar menu lays a tab out as 1 to 6 charts and holds the Link charts switches, and a chart can be duplicated or removed from its right-click menu.
- A Setup Assistant walks you through the keys that unlock more markets and features, saying why each is needed, what you get and whether it is free. It opens on first launch and again only when something new needs setting up. Reopen it from Settings ▸ About, or Help ▸ Setup Assistant… on a Mac.
- Bitstamp is a new market: chart its spot pairs in dollars, euros and pounds, with history back to 2011 and live prices.
- Link charts can now sync the symbol: pick a market on one chart and the others in the tab follow, and one Undo takes them all back.
- DegenView is now available in Hindi.
- Charts in a tab can be resized by dragging the edges between them, and a column with fewer charts now fills the whole height.
- Pine Studio picks scripts in the same large picker as charts, with search, previews, favorites and the built-in indicators. Both now have a Recents list.
- Yahoo Finance now also charts stock index futures (ES=F, NQ=F, YM=F, RTY=F), US Treasury futures and grain futures (corn, wheat, soybeans, soybean meal and oil) under Futures, and every pair of the eight major currencies under Forex. Grains rest through the afternoon and show no volume on daily bars.
- Long position and Short position drawings shade the trade's profit or loss from where price reaches the entry, and count the target or stop only after that.

### Fixed

- Drawing on a saved layout with Autosave off now marks it unsaved, and DegenView asks before another layout opens instead of dropping the drawings.
- Adding, changing or removing an indicator or Pine script on a saved layout now marks it unsaved, so DegenView asks before another layout opens, and Autosave writes the change.
- Pine scripts that read back the position of a line, box or label placed by time now get the time, not a bar number, and drawings reaching into the future move to their bar once it appears.
- Importing from TradingView now matches US stocks on Yahoo Finance when no Alpaca key is saved, instead of leaving them unmatched.
- Pine drawings placed at a time ahead on a stock chart now land on the bar of that time: nights, weekends and market holidays no longer count as bars.
- Memory no longer keeps growing while you edit drawings and scripts. Undo now keeps the last 200 steps.
- On Windows, DegenView no longer flashes a small window in the top left corner of the screen when it starts, and a window's first frame is no longer white.
- A Pine script that moves a line, box or label to an empty (na) position, or builds it from a chart point without the position it needs, now leaves it undrawn, as on TradingView.
- After a restart, a new chart no longer takes over the script alerts of a chart you removed.
- Searching Yahoo Finance for a stock such as Costco no longer sometimes finds nothing.
- A dragged drawing no longer flashes back to its old place when you release the mouse.
- The date picker in Chinese now shows each weekday's own name above its column.
- The watchlist remembers your Show Details setting when you restart DegenView.
- A long or short position's stop handle stays on the box's right edge when you change the end time in Coordinates.

### Fixed in release candidates

- Yahoo futures are now marked 10 minutes delayed, and price alerts on them fire. Before, they never did.
- On Heikin Ashi, Renko and other price-based charts, position and forecast drawings no longer count prices that never traded as target or stop hits.
- Yahoo futures: 2, 3 and 4 hour candles now start when the market opens, as on TradingView.
- Yahoo futures: after a new session opens, the day before no longer shows a copy of an earlier day's volume.
- On Windows and macOS, a window you left maximized opens maximized right away instead of opening smaller and then growing.
- A window DegenView reopens maximized or full screen is no longer pulled back to its old size when you move or snap it out of that mode, and full screen is restored on Linux.
- On macOS, DegenView notices when you zoom or unzoom a window yourself, so it reopens the way you left it.

## 0.6.0-rc.46 (2026-12-07)

### New

- Drawings can be shared between charts as in TradingView: on every chart of the same market in a layout, or in every layout and on your other Macs. New drawings sync in their layout; the globe in the drawing toolbar and each drawing's menu change that.
- biquote is a new market source with no key: currencies, metals, oil, indices, US shares, crypto and Turkish bazaar gold. Prices are indicative and its chart history is short.
- Yahoo Finance now charts gold, silver, oil, natural gas, copper, platinum and palladium futures and the main currency pairs (GC=F, CL=F, EURUSD=X and more), found under Futures and Forex and by names like GOLD or EURUSD, with no account needed.
- Pasted drawings are placed as in TradingView: on another chart of the same market they keep their times and prices, instead of jumping to the mouse pointer. Locked and hidden drawings stay so.
- Pine `fill()` now honours `fillgaps`: with `fillgaps = true` a fill carries on across bars where a plot has no value, as on TradingView, and `fillgaps = false` no longer shows a warning.
- Settings has a Graphics page with a VSync switch, so you can turn it off if the mouse feels sticky inside the window but smooth outside it.
- Currency pairs, metals, oil, gas and stock indices have icons: flags, metal symbols and index numbers instead of letters.
- The TradingView import preview says how many drawings arrive hidden or are not shown on their chart’s interval.

### Fixed

- iCloud Sync: deleting something that another Mac has just edited now keeps the edited version on both Macs, instead of leaving them showing different things.
- Drawings and layout changes that were not saved when DegenView restarted are still unsaved afterwards, so they are saved or asked about instead of being lost later.
- With the same saved layout open in two tabs, saving one no longer erases drawings made in the other, and both tabs show them.
- iCloud Sync: a change that was sent along with a conflicting one is no longer left unsent for good.
- iCloud Sync: when a Mac learns that “Delete iCloud Data” was used on another, even if the data was uploaded again meanwhile, it keeps its items and asks what to do, instead of removing some of them or quietly uploading them again.
- iCloud Sync: a Mac catching up after a long break no longer removes items because the connection dropped or because they were added meanwhile, and quitting partway no longer leaves deleted items behind.
- Drawings imported from TradingView keep how they were synced, so they show on every chart of their market as they did there, not only on one chart
- Pressing Delete or Backspace on a chart, for instance to remove a drawing, no longer takes the chart's symbol out of your watchlist.
- On Windows, the app's hidden background window is no longer drawn on every tick, which could make the mouse feel sticky inside DegenView.
- iCloud Sync: after two Macs changed the same item at once, one of them no longer stays on the old version for good.
- iCloud Sync: when changes from iCloud keep failing to arrive, Settings now shows an error instead of looking up to date.
- Pine scripts can name their own variables and functions after built-in functions such as `fill` or `nz`, as on TradingView.
- Drawing settings such as the magnet and keep drawing now apply to every open tab, and changing one in a tab no longer undoes what you chose in another.
- Undo is no longer lost when drawings of the open layout change in another tab or on another Mac. It takes back your own edits and leaves the others' alone.

### Fixed in release candidates

- Paper orders on Tiingo pairs no longer fill on a price that is minutes old.

## 0.6.0-rc.45 (2026-12-06)

### New

- Oanda finds the markets it quotes without trading them, gold (XAU_USD) among them, beside the account's own pairs: they chart like a currency pair.
- The animation on a new tab can be paused with the button in its top right corner. This uses much less CPU on computers without graphics acceleration.

### Fixed

- Intraday charts of Alpaca stocks open with a full set of candles instead of only a few weeks of them.
- With Keep drawing on, a text or comment being typed is no longer lost when you click the chart to place the next one.
- Volume candles now look like TradingView's: a busy candle no longer thins the others to lines, they sit side by side, and a candle takes more room on the time axis the more it traded.
- The Fear & Greed Index and Altcoin Season Index cards show their score once, with the gauge clear of the card's title.
- DegenView uses less CPU while open charts sit idle.
- Saving paper trades or portfolio changes no longer fails with “database is locked” when another part of the app, such as background price alerts, is saving at the same moment.
- A volume profile or anchored VWAP on a market with no volume now says so where you drew it, instead of looking like nothing happened.
- Intraday charts from Yahoo Finance no longer show some candles with too little or no volume.
- In the date and time picker, “Now” no longer covers the minute arrows, so clicking them changes the minute instead of jumping to the current time.
- Pine scripts that read another timeframe or market no longer download the same candles again when older history loads or the chart's timeframe changes.
- A thinly traded share on Yahoo no longer shows, in some past stretches of a chart, a flat candle for a trade that did not happen.
- VIX charts load the full number of candles, no longer fewer when a market holiday falls in the history.

### Fixed in release candidates

- The VIX daily chart no longer fails with "HTTP 500" on some days.
- Bitvavo charts no longer end their history early where the exchange returns fewer candles than asked.

## 0.6.0-rc.44 (2026-12-05)

### New

- Indicators are now listed on the chart and in their panes, with their settings and live values, as on TradingView. Hover a row to hide, set up or remove it. Right-click a row to choose what the rows show.
- Bitget is a new market: chart its spot pairs and USDT perpetual futures (written BTCUSDT.P), with live candles and watchlist prices.
- Hyperliquid perpetuals and spot markets can be charted, with live candles and watchlist prices, and so can the markets other teams list there, such as trade.xyz's S&P 500 and Nasdaq 100.
- The charts of a tab can be on different timeframes: turn off Sync timeframe in Link charts.
- US stock market indices (S&P 500, Nasdaq 100, Dow Jones, Russell 2000, VIX and more) can be charted through Yahoo Finance, with no API key, and the symbol search has an Indices tab. Prices Yahoo publishes late, such as the VIX, are marked as delayed on the chart, in watchlists and in the search.
- The crosshair's vertical line now jumps from candle to candle and stands in the middle of each, as on TradingView.
- Drawing points now land on the candle under the pointer, a dragged drawing moves candle by candle, and brush strokes are smoothed, all as on TradingView.
- Scroll a chart past its newest candle and the time axis goes on with the coming dates and times, with grid lines and the crosshair's time tag, as on TradingView. A stock's coming dates skip market holidays, which drawings placed ahead now allow for too.
- Hold Shift and drag on a chart to measure the change in price, the bars and the time without picking the Ruler. Shift+click, move and click does the same, and the next click or Esc removes it.
- Open, high, low and close now stay on one line above the chart, also when the crosshair is away.
- Importing a TradingView layout keeps each chart's own timeframe.
- Option+R (Alt+R) resets the chart view, and “Reset chart view” is now in the chart’s right-click menu.
- The time under the crosshair now names the weekday, as in Fri 04 Dec '26, and daily and longer charts show the date alone.

### Fixed

- The price and time axes can be dragged while a drawing waits for its next point, and such a drag no longer places that point.
- With linked charts, pointing at a stock's Friday now shows Friday on the other charts too, not Saturday: each chart marks its own candle of that time.
- In Pine scripts, array.slice() now stays linked to the array it was taken from, as on TradingView: a change to one shows in the other.
- In Pine scripts, clearing a table cell now clears only that cell, not everything after it, as on TradingView.
- A Pine script that passes a time zone TradingView does not know, such as EST or an empty text, now stops with TradingView's error instead of reading it as UTC.
- Pine scripts can use any time zone name, such as Asia/Bahrain or Asia/Jerusalem, with that zone's own daylight saving and history.
- Pine scripts that read another symbol or a shorter timeframe now keep updating as you step through bar replay.
- As on TradingView, Pine now rejects assigning a field of a call's result, such as array.get(a, 0).v := 2 (put the object in a variable first), and accepts parentheses around part of the path.
- A script pane's price scale now follows the script's percent, volume or decimal-places setting.
- A Pine table placed at a position written as a word, such as "bottom_left", now appears there, and an empty (na) or unknown position stops the script, as on TradingView.
- Pine's timestamp() no longer ignores a time zone given as timezone = ….
- Pine time zones written as GMT+0530 or UTC+0530 are no longer read as UTC.
- In Pine scripts, an object kept with varip now rolls back its fields not declared varip on every live tick, as on TradingView.
- Undo now also takes back hiding a built-in indicator and changing the EMA period.
- Pine script alerts on stocks now use the New York trading session, as the same script does on a chart.
- A chart that showed a loading error no longer keeps showing it after you pick another market or timeframe.
- A script's table in a corner of the chart is no longer covered by the chart's navigation or pane buttons: they move beside it.
- In Pine scripts, syminfo.session is now "regular", as on TradingView, so a script that checks for that word takes the same path.

## 0.6.0-rc.43 (2026-12-04)

### New

- Drawings can be organized into groups inside groups in the Object tree, which now has its own toolbar button (Alt+O). Select several drawings to move, copy, hide, lock or delete them together, and give drawings names.
- DegenView for macOS now needs a Mac with Apple Silicon: new releases have no download for Intel Macs.
- Bybit perpetual futures can be charted next to spot, written BTCUSDT.P, with live candles, watchlist prices and their own order book.
- Forex pairs, metals and index CFDs from Tiingo's free plan, with price history kept on your computer and daily candles that start at 5 pm New York.
- Importing from TradingView now brings over drawing groups and the names you gave drawings.
- The gain or loss beside a chart's title now works like TradingView's: one bar's change from the previous close, following the crosshair, instead of the change across the bars on screen.
- On macOS, ⌃⌘F and View ▸ Enter Full Screen switch the window in front to full screen and back.

### Fixed

- OANDA forex prices show all their decimals on the price axis, in watchlists, on tabs, in price alerts and in paper trading, such as 1.08372 instead of 1.08.
- Pine scripts now write numbers as on TradingView: str.format and the logs group thousands (1,234.568), str.tostring rounds halves up (2.5 with "#" is 3), and a matrix shows its rows instead of NaN. Quotes in str.format templates also work as there, so an apostrophe must be doubled to show. A number format TradingView rejects, such as "0#", now stops the script with an error.
- Pine tables at the same position no longer pile up on top of each other: as on TradingView, a script shows only the newest one there.
- Pine indicators that meet missing values, such as highest, lowest, money flow or Hull moving averages, now show the same values as TradingView.
- An anchored VWAP in a Pine script now stays empty until its first anchor and after a missing price, as on TradingView.
- In Pine scripts, a var or varip named like a built-in value, such as second or minute, now keeps counting from bar to bar instead of starting over.
- Pine for loops now check their end before every pass, as on TradingView, so a loop whose end changes while it runs, such as over a growing array, runs the right number of times.
- Pine scripts now round to the tick as on TradingView: math.round_to_mintick takes a half such as 1.005 up to 1.01, not down.
- Pine indicators that run a calculation only on some bars, such as inside a condition, now show the same values as TradingView for moving averages, momentum and change, CCI, percent rank, pivots, highest or lowest values, Parabolic SAR, Williams %R and pivot point levels.
- Pine scripts now detect a crossover that happens across a missing value, as TradingView does.
- Pine pivot highs and lows are now found around missing values, as TradingView does.
- Pine ta.cross no longer reports a cross when two equal values separate on the side they came from, as on TradingView.
- Pine scripts can call methods on the lists of their drawings, such as table.all.size().
- Pine correlation is now 0, as on TradingView, when one of the two series does not move.
- Pine scripts that reuse a built-in value's name for their own variable or parameter and then read it, which TradingView accepts, are no longer refused with an error.
- Pine CCI now shows 0, as on TradingView, where its first values do not move.
- Pine pivot point levels now appear at the first anchor a script sees, as on TradingView.
- Pine scripts that declare a name like a built-in value and read that built-in in the same line, such as open = open * 2, are now refused with an error, as on TradingView.

## 0.6.0-rc.42 (2026-12-03)

### New

- US stocks and ETFs can now be charted, searched and watched with Yahoo Finance, no API key needed.
- The update window lists every version since yours, newest first, each in a fold you can open, in your language and with the most important changes first.
- A new drawing starts with the thickness and colour you last gave that kind of drawing, as on TradingView.
- Pine scripts can use a `for` or `while` loop as a value (`x = for ...`), as on TradingView.
- Chart axes label like TradingView: dates read as days, months and years that never overlap however far you zoom out, the boldest labels mark the biggest change, and price lines are spaced the same with the round prices in bold.

### Fixed

- Pine scripts that remove items from an array while looping over it with for…in now behave as on TradingView, so indicators that clean up their lists mid-loop (such as order-flow support and resistance zones) keep the same items.
- Pine scripts that call an input inside another expression, like `plot(ta.sma(close, input.int(3, "Length")))`, now show that input in their settings and plot instead of showing nothing.
- Pine scripts now write numbers and lists as on TradingView: format.volume shortens large values (551.083K, 1.235M), and str.tostring on an array shows its items instead of NaN.
- DegenView opens its window where you left it: same size, same screen, and still maximized or full screen if it was.
- A Pine bool read from past history, a new array or matrix, a missing map key or an unset field with no value is now `false`, as on TradingView, instead of `na`.
- Pine scripts can now loop over the rows of a matrix with for…in, as on TradingView, instead of stopping with an error.
- A Pine `if`, loop or function whose last line gives no value now gives `na` (`false` for a bool), as on TradingView, instead of the value of an earlier line.
- Stocks added to a watchlist from a chart, a typed list or an assistant now show the company's name instead of just the ticker, and newer listings such as Anthropic get their logo.
- Pine scripts can set the thickness of a horizontal line with the linewidth argument of hline().
- A Pine `var x = for ...` (or `while`) now runs only until its first full pass, as on TradingView.
- A Pine script with a value alone on a line inside a block compiles, as on TradingView, instead of reporting an invalid statement.
- A Pine `break` or `continue` inside an `if` or `switch` used as a value now leaves or continues the loop, as on TradingView, instead of being ignored.
- Pine `ta.change` of a bool now says whether it changed, instead of always giving `na`.
- Pine `map.put` now gives the key's previous value, and `matrix.remove_row` and `matrix.remove_col` the removed elements, as on TradingView, instead of nothing.
- A Pine function declared inside a block used as a value is now reported as an error, as in any other block.

## 0.6.0-rc.41 (2026-12-01)

### New

- Bitvavo markets can be charted and watched, with their order book, and Bitvavo trades count in the taker flow.
- The window can be moved by dragging any empty space in the top toolbar, not only in the tab bar.
- DegenView has a new app icon.
- US stocks (Alpaca) show their pre-market and post-market price outside market hours: a second price tag on charts, a badge by the name, and the extended price in the watchlist details. It comes from the consolidated tape, 15 minutes late.

### Fixed

- Pine scripts read the market's own currency in syminfo.currency, such as EUR on a euro market, instead of always USD.
- The window no longer jumps sideways when you drag it right after switching to the app.
- On Linux, dragging the window now works every time, not only every second time.
- While an indicator pane is maximized, the other panes show their name instead of a squashed chart
- the crosshair has its horizontal line and value tag in indicator panes below the price chart too
- Paper trading no longer books euro, yen and other non-dollar prices as dollars. A market now trades only in a paper account of its currency; working orders and positions that do not match their account are canceled or removed, with no profit or loss.
- `fill()` between two `hline()` levels is drawn, such as the shaded range of the RSI, Stochastic, CCI, Williams %R and Money Flow Index indicators.
- A script's shapes and `plotchar` characters are as large as on TradingView at every `size`, follow the zoom when the script names none, and the price axis makes room for large ones
- In an indicator's own pane, `abovebar` and `belowbar` signals sit at the candle's high or low price as on TradingView, not at the edges of the pane
- The price axis and indicator panes make room for a script's `label.new` bubbles at the highest and lowest bars, as on TradingView
- Text beside a script's shapes is no longer tiny: it is the size TradingView uses, and larger shapes stand further from their candle
- A script's shapes at `location.top` and `location.bottom` sit at the top and bottom of the chart, not on the candles
- Script text over several lines is centred, and a label's text follows its `textalign`
- A script's "Buy" or "Sell" labels placed above or below a candle are no longer printed on top of the arrow there
- Stock charts use far less of your Alpaca request limit while the market is shut.
- The mouse wheel and trackpad zoom a chart at the same speed as TradingView instead of several times faster.

### Fixed in release candidates

- Price alerts on markets quoted in euros, yen and other currencies show and check prices in that currency instead of calling them dollars.
- The order book writes what a trade or order is worth in the market's currency instead of dollars.
- Order book sizes in the millions and billions are shortened, so the columns of a very cheap coin no longer overlap.
- Prices in euros, pounds, yen and other currencies are no longer shown with a dollar sign.
- Maximizing an indicator pane no longer puts the chart header over the time labels and the pane

## 0.6.0-rc.40 (2026-12-01)

### New

- Charts can be panned further right, until two candles are left on screen
- Star timeframes in the timeframe picker for one-click access from the toolbar.
- A script with `confirm = true` inputs, such as a fixed range or an anchored study, now asks you to click its times and prices on the chart before it is added, as TradingView does
- "Reset points…" in a script's menu picks its times and prices on the chart again
- Hovering an indicator pane shows the crosshair's vertical line and time across the chart.
- A script that declares `scale = scale.none` on an overlay is drawn on a hidden scale of its own, so its values no longer stretch the price axis and flatten the candles
- Pine scripts now get TradingView's warnings when a function such as ta.sma, or a script function that keeps history, is called where a bar can skip it.
- A click on an indicator's name in the chart legend selects it, and a selected script's times and prices can be dragged on the chart; a double click opens its settings
- Dividends and stock splits are marked on the charts of US stocks; each chart can turn them off in its settings under Events.
- Earnings are marked on the charts of US stocks from SEC filings, once you add your email under Settings ▸ SEC EDGAR.
- A Financials window shows a US company's income statement, balance sheet, cash flow and filings; open it from the chart menu or an earnings marker.
- With a US stock selected in the watchlist, the panel below shows its key figures, quarterly earnings per share, dividends and statement charts.
- The watchlist's detail panel shows the market's own logo and the day's volume against its 30-day average.

### Fixed

- Before the US market opens, a stock's day change is now measured from the last close, not from the one before it.
- Older US stock candles no longer sit slightly below the traded prices; they are now adjusted for splits only, not dividends.
- On US half days, charts no longer draw trades after the 1 p.m. close or let them set the last candle's close.
- Scrolled back, the price axis and script panes fit the candles and script values on screen instead of the newest ones
- A script drawing far ahead of the last candle no longer squeezes the candles into part of the chart
- A colour picker now stays open while you use it, so its hex and opacity fields can be clicked and typed into; a click outside closes it.
- Esc with a colour picker or menu open in a dialog now closes only that, not the dialog and its unsaved changes.
- Dotted lines, including the current price line, show again on non-Retina displays.
- Esc in a number input, a colour's hex or opacity, the editor font size, a portfolio's name or a watchlist or debugger filter now drops the edit or clears the filter instead of keeping it
- A price or decimal input written with a whole number, such as `input.price(100)`, can be set to a decimal value
- An input declared inside an `if` or `switch` block now has its value instead of reading `na`, so scripts and alerts that use one may give different results
- The Pine debugger can open the past values of a variable that holds a function's result
- Scripts that use request.security with lookahead_on no longer slow down sharply as the chart gets longer.
- The app no longer crashes when a chart is squeezed too small for what is on it, such as many charts in a narrow window
- The price axis fits overlay markers placed at a price and fills between hidden plots, which could be drawn off the chart
- Script panes fit markers placed at a price and fills between hidden plots, which could be drawn off the pane
- Pine scripts that put a collection inside another collection (`array<array<float>>`, `array[]`) or use a reserved word as a name (`range`, `text`, `struct`, ...) now report the compile error TradingView reports, instead of running.
- A decimal Pine history offset such as `close[1.5]` now reads the same bar as on TradingView (`close[1]`) instead of giving no value.
- Pine scripts that divide by zero now behave as on TradingView: the result is an infinity that later arithmetic and comparisons carry on with (a formula like 100 - 100 / (1 + up / down) gives 100 when down is 0) instead of blanking the whole formula, and math.sqrt(-1) and similar are na. A division by a constant zero (1 / 0, close / 0, x /= 0) is a compile error, as on TradingView.
- Pine scripts compare decimal numbers like TradingView, so values that differ only by rounding noise count as equal.
- A Pine script no longer stops with "Field not found" when it reads the history of a function call that is guarded by a check for an empty object.
- Pine scripts that make new arrays, maps, matrices or objects on every bar no longer use more and more memory the longer the chart's history is.
- A script that repaints the candles no longer shows a second set of candles for a moment after you switch timeframe, market or chart type.
- Asking an agent for a script's report no longer returns the numbers of the previous timeframe, market or inputs before the chart has been redrawn.
- A script that stops partway, for example by running out of time on a long history, no longer draws its boxes, lines and plots far from the candles they belong to.
- Pine scripts that read another timeframe with lookahead on now show the finished higher-timeframe bar from its first chart bar, as TradingView does, so saved scripts and backtests that use it plot and trade differently.
- Pine scripts that read another symbol (or another timeframe of the chart's own) now get its candles for the whole chart on exchanges that can serve a time range, not just the newest 1,000, so older chart bars are no longer empty.
- Pine scripts that read a timeframe the chart's bars do not divide (a 45 minute candle on a 30 minute chart) now get the exchange's own candles instead of a fold that cut through the chart's bars.
- Pine scripts that read another timeframe now honour calc_bars_count, and a chart that starts in the middle of a higher-timeframe candle reads that first candle whole.
- When prices for an asset fail to load, the Portfolio value history now says it is incomplete and why, shows the whole history again once the prices load (even after a restart) and stops asking for markets a venue does not list, instead of leaving the asset out until the transactions are edited.
- Undo now reverts changing a script's settings, hiding or reordering it, removing it with its pane button, and adding it from Pine Studio or the chart settings
- A picture of a chart on another tab, or one whose chart type was just changed, colours volume and the price tag in that type's colours.
- On stock charts, times before or after the candles now skip nights and weekends, so a drawing already placed there may sit on another bar
- Screenshot Studio no longer shifts the chart sideways when Indicators are switched off
- The Table view lists a script plot sent to the chart with force_overlay once, and shows very small script values instead of 0.00
- On Windows, windows can be resized again by dragging their edges and corners.

### Fixed in release candidates

- The thickness field in a Fibonacci or Gann level's menu can be clicked without the menu closing.
- Time inputs in a script's settings are shown and read in the chart's time zone.

## 0.6.0-rc.39 (2026-11-29)

### New

- Choose the time zone charts show their times in, under Settings > Appearance.

### Fixed

- Candles and volume bars fill their space at every zoom instead of drifting far apart when you zoom in.
- Coinbase charts no longer run up to five minutes behind, and their script alerts no longer miss new bars.
- Script alerts no longer miss new bars on charts whose data arrives late, such as CoinGecko.
- CoinGecko candles show their own period; each one showed the price move of the period before it.
- Stock and forex symbols typed in lower case, such as aapl or eur_usd, now load, and alerts and webhooks name those markets the way the venue does (AAPL, EUR_USD).
- Pine scripts with a for [i, x] in loop whose names are also used outside the loop now give the same values as on TradingView.
- Pine scripts that use one variable name in several places, such as inside a block or function, no longer mix up their values or histories.
- Pine variables declared with var inside an if or other block of a function now get their starting value, instead of staying empty when the block did not run at first.

## 0.6.0-rc.38 (2026-11-27)

### New

- Binance USDⓈ-M perpetual futures can be charted, such as BTCUSDT.P, with live candles and their own order book.
- The symbol picker names each market's asset in its own column and shows a chart of its last day beside the price.
- Import your layouts, drawings, watchlists and Pine scripts from the TradingView desktop app; DegenView offers to when it first finds it.

### Fixed

- Delete, Backspace, Enter and the replay keys no longer act on what is behind an open dialog.
- A new script no longer replaces a script file whose name differs only in how its accents are stored.
- Binance and Bybit markets such as SUSDT, STRY or BTCMXN now load, with live prices.
- A Pine script that runs too long on a method call now says so instead of reporting an unknown function.
- A history (`[1]`) of `ta.tr`, `hlcc4`, `dayofweek` and the other builtin variables the engine computes now reads the requested series' previous bar inside `request.security`, as on TradingView, instead of `na`.
- Pine scripts can read objects stored in maps and matrices returned from another symbol or timeframe without losing their values.
- A script alert whose script no longer compiles, or stops with a runtime error, now says so, with the error, instead of showing as active and never firing.
- A script alert on a tab that is not on screen now fires, instead of showing as active while nothing reaches it.
- A script alert is no longer switched off by the charts of another tab.
- Re-arm on a script alert now arms it on the script as its chart has it now, instead of switching straight back to "Script changed".
- A script name with characters like | or ? is saved with - in their place instead of being refused or failing on Windows.
- A script that stops with a runtime error on a live bar stays stopped, instead of starting over on the next price update.
- A connection test in Settings no longer shows its result after you change what it tested.
- A Pine strategy that passes its own state (strategy.equity, strategy.position_size and the like), or anything computed from it, to request.security or another request is now refused with an error, as on TradingView, instead of silently reading an empty account.

### Fixed in release candidates

- The language list in Settings shows 简体中文 instead of empty boxes when the app is in another language.
- Oanda practice accounts connect: choose Live or Practice in Settings ▸ Oanda.

## 0.6.0-rc.37 (2026-11-27)

### New

- DegenView is available in German. Pick it, or leave it on the system's language, in Settings ▸ Appearance ▸ Language; a restart applies the choice.
- Charts, the symbol picker and watchlists can use Oanda forex, metals and index CFDs once an account ID and access token are saved in Settings ▸ Oanda.
- DegenView is available in Russian. Pick it, or leave it on the system's language, in Settings ▸ Appearance ▸ Language; a restart applies the choice.

### Fixed

- Pine boxes that extend left or right now reach the edge of the chart however far back they start, and their text stays by the box.
- Fills between Pine lines that both extend now run on with them.
- Pine lines drawn from right to left, and upright ones, now extend the same way as on TradingView.
- An unfilled market order shows “Market” as its price in Spanish and Chinese, not a dash.
- The CoinMarketCap Fear & Greed and Altcoin Season cards name the reading in the interface language, not in English.
- Two, three and four week candles (and unusual month lengths such as 5M) now start where TradingView's do, counted from the start of each year. Existing charts on these timeframes show different candles.
- Shortened Russian footer hints in the timeframe picker so the popover stays compact.
- On Windows and Linux, settings and messages no longer call your computer a Mac or mention the Keychain.
- Pine's timeframe.change now matches TradingView on stock charts (also around holidays and inside request.security of another market), when the timeframe differs from one bar to the next, and with an empty timeframe.

### Fixed in release candidates

- On a stock chart, barstate.islastconfirmedhistory inside request.security is true again on the last finished week or month, as on TradingView.

## 0.6.0-rc.36 (2026-11-26)

### New

- The last price on the axis can show how long the current bar has left before it closes. Turn it on or off with Countdown to bar close, in the price axis menu or in the chart settings.
- Drag rows in the object tree up and down to change the order of drawings, compared symbols and scripts on the chart.
- DegenView is available in Simplified Chinese. Pick it, or leave it on the system's language, in Settings ▸ Appearance ▸ Language; a restart applies the choice.
- DegenView is available in Spanish (Spain). Pick it, or leave it on the system's language, in Settings ▸ Appearance ▸ Language; a restart applies the choice.

### Fixed

- A Pine script that reads a built-in function without calling it (`plot(ta.sma)`, `x = nz`) now shows a compile error on that line, as on TradingView, instead of stopping at run time with "Undefined variable".
- A history (`[1]`) of a call inside a ternary, `and`/`or`, `switch` or `if` operand in a Pine script now reads the value the call has on every bar, as on TradingView.
- Pine scripts can loop directly over a map’s keys and values without a runtime error.
- Pine `map.put_all` copies the pairs of the other map instead of failing with "requires a map".
- request.security to a finer timeframe than the chart now returns the first intrabar of each chart bar with lookahead_on, and its barstate.islast, islastconfirmedhistory and isrealtime follow the requested series as on TradingView.
- A request.security to a finer timeframe on a stock or monthly chart now reads the candles that end inside each chart bar, so the last candle of a day or of a 31-day month is no longer counted in the next bar.
- barstate.islast inside request.security is now true for the series' latest candle on every chart bar that reads it, not only on the chart's last bar.
- On a monthly, quarterly or yearly chart, request.security to the chart's own timeframe is no longer treated as a finer timeframe when the latest month has 31 days, so its values match TradingView.
- On a monthly chart with a live bar, last_bar_time is now the live bar's real open, a quarterly request no longer marks the finished quarter as the last one, and time_close of a month is the start of the next month as on TradingView.
- Scripts that request a finer timeframe on a monthly chart now receive the last day of a 31-day month.
- Inside request.security, bar_index now starts at 0, so barstate.isfirst is true on the first requested candle, as on TradingView.
- barstate.ishistory, barstate.isrealtime, barstate.islast, barstate.isnew and barstate.isconfirmed inside request.security now follow the chart bar being drawn, as on TradingView, so scripts that act on the last or latest bar of a request behave the same.
- On a monthly chart, request.security to a quarterly or yearly timeframe now returns the finished quarter or year on its last month, as on TradingView, instead of one month late.
- Right-clicking a chart while a drawing tool or Zoom In is selected switches back to the cursor; right-click again for the menu.
- Searching for a name with spaces, symbols or non-English characters (比特币, café, "a & b") no longer fails on DEXScreener, CoinGecko and Polymarket.
- US stock charts of 1h and longer intraday timeframes now cut their candles on the regular session like TradingView does: 4h is 09:30 and 13:30 New York, the last candle of a day closes at 16:00, and pre-market and after-hours candles are no longer drawn.
- Pine scripts on a stock that request a higher timeframe (a 4h, a day, a week) now get that candle when the session closes, where TradingView gives it, instead of at midnight.
- `[line, direction] = ta.supertrend(3, 10)` in Pine scripts no longer reads na on every bar; it matches TradingView from the first bar. Scripts that saved the old result may plot and trade differently.
- Pine scripts that use `ta.supertrend`, `ta.macd`, `ta.bb`, `ta.dmi` or `ta.kc` as a single value, or name the wrong number of values, now show a compile error as on TradingView instead of silently plotting nothing.
- ta.cmo, ta.cci, ta.mfi and ta.stoch now give TradingView's values when the price has not moved over their window, and ta.mfi starts one bar earlier. Saved scripts that use them plot and trade differently.
- ta.percentile_linear_interpolation and array.percentile_linear_interpolation now interpolate like TradingView, and never go beyond the lowest and highest value. Saved scripts that use them plot and trade differently.
- ta.pivot_point_levels with the Woodie type and developing = true now stops the script with an error, like on TradingView, instead of drawing levels.
- `ta.stdev(source, length, false)` and `ta.variance(source, length, false)` in Pine scripts now give the sample figure (divided by n - 1) instead of ignoring `biased`, as on TradingView.
- `ta.bbw` is now in percent, `ta.iii` is the value of each bar instead of a running total, and `ta.obv`, `ta.pvt` and `ta.cum` start on the first bar that has a value, as on TradingView. Scripts that use them may plot and trade differently.
- ta.ema, ta.rma, ta.rsi, ta.wma, ta.stdev, ta.variance, ta.median, ta.range, math.sum and Bollinger bands now treat a missing (na) bar in the source like TradingView, instead of going blank for a whole window or restarting. Saved scripts that use them plot and trade differently.
- ta.tr, ta.tr(false), the Keltner bands and DMI start one bar later, like on TradingView, and ta.tr(true) and a conditional ta.atr, ta.supertrend, ta.kc or ta.dmi measure the range against the chart's previous close. Saved scripts that use them plot and trade differently.
- Pine's timeframe.change now compares with the last bar its own call ran on, so a call inside an if, a condition or a function counts the same changes as TradingView, and the very first call is false.
- A tool button on the left strip now arms its tool on a click and opens its sub-tool menu only from its arrow, or on a click when its tool is already selected, as on TradingView; Escape shuts an open menu first.
- `ta.vwap` can be read as a variable in a Pine script (`plot(ta.vwap)`) instead of stopping the script with "Undefined variable"; it equals `ta.vwap(hlc3)`, as on TradingView.

### Fixed in release candidates

- Charts no longer crash when formatting some prices just below 1.

## 0.6.0-rc.35 (2026-11-24)

### New

- Charts can use second timeframes (1s, 15s, 30s and 45s in the timeframe menu, or any 1-59s you type) on Binance and OKX, and 10s and 30s on Gate.io.

### Fixed

- Binance markets were missing from search, which showed "Binance could not be searched" instead.
- Pine scripts that change a line, label or box drawn at a time (xloc.bar_time) no longer corrupt its price, width or size when they set them as whole numbers.
- Pine labels, boxes and table cells set in a monospace font are now drawn in one, and bold or italic label text is warned about instead of silently ignored.
- Pine tables and labels are drawn at TradingView's sizes: large and huge text was far too small, and a label's bubble now grows with its text size.
- RSI now gets a pane of its own with its own scale, like MACD, instead of being drawn over the candles. Charts that already had RSI open with it in a pane.
- With Keep drawing off, clicking after a Ruler measurement now puts it away and returns to the crosshair.
- Scripts on a chart now run over up to 5,000 candles of history, as on TradingView, so levels, sessions and crossovers that need days of data are no longer missing.

### Fixed in release candidates

- One click on the cursor tile in the chart's left toolbar picks the cursor again; its menu opens from the tile's corner or a right-click, like the other tiles.

## 0.6.0-rc.34 (2026-11-23)

### New

- Drag the line above a script pane to resize it, as in TradingView; pane heights are saved with the chart.

### Fixed

- The app no longer fails to open without a message on some Windows PCs; it starts with DirectX 12 and switches to another graphics mode by itself if a start does not work.

### Fixed in release candidates

- Text no longer looks tall and stretched on screens that are not Retina.
- The update sheet no longer says its release notes are complete when it stopped reading the release list early.

## 0.6.0-rc.33 (2026-11-21)

### New

- The Update button now shows what is new and what was fixed before you install.

### Fixed

- Closing the last window on Linux or Windows no longer deletes your tabs and drawings
- Pine scripts with loops now show the right values when a loop runs a different number of times from bar to bar.
- On Wayland (GNOME, KDE), closing Settings and opening new tabs no longer wait until the window is shown again, and no empty extra DegenView window appears in Alt+Tab

### Fixed in release candidates

- US stock charts on Alpaca's free plan load the latest bars again instead of showing a data error.
