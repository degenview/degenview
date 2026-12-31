<div align="center">

# DegenView: the free, open source TradingView alternative

Charts for crypto, stocks, forex and prediction markets, with Pine Script v6 that runs on your own machine.
No account. No subscription.

[![Latest release](https://img.shields.io/github/v/release/degenview/degenview?include_prereleases&label=release)](https://github.com/degenview/degenview/releases)
[![Downloads](https://img.shields.io/github/downloads/degenview/degenview/total)](https://github.com/degenview/degenview/releases)
[![Stars](https://img.shields.io/github/stars/degenview/degenview)](https://github.com/degenview/degenview/stargazers)
[![License](https://img.shields.io/github/license/degenview/degenview)](LICENSE.md)
![Platforms](https://img.shields.io/badge/macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)

[Website](https://degenview.app) · [Download](#download) · [Docs](https://docs.degenview.app) · [Compare with TradingView](https://degenview.app/tradingview-alternative/)

<p align="center">
 <a href="https://www.star-history.com/degenview/degenview">
  <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/badge?repo=degenview/degenview&type=trending&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/badge?repo=degenview/degenview&type=trending" />
   <img alt="GitHub Trending Repository of the Day" src="https://api.star-history.com/badge?repo=degenview/degenview&type=trending" />
  </picture>
 </a>
</p>

<br>

![DegenView showing a BTCUSDT candlestick chart with a volume panel, RSI, EMA, a Pine overlay and a MACD pane](assets/screenshots/hero.png)

</div>

## Why DegenView

- **Free and open source.** GPL-3.0, no paywalled features.
- **No account.** Install it and start charting.
- **Private.** Your scripts, alerts, watchlists and portfolios stay on your device.
- **Native and fast.** Built in Rust for macOS, Windows and Linux.

## Your broker, your data

Chart **MetaTrader 5**, **Interactive Brokers** and **Twelve Data** next to everything else, in watchlists, alerts and Pine. [How to set them up →](https://degenview.app/data-setup/)

| | What you get | What you need |
| --- | --- | --- |
| **[MetaTrader 5](https://degenview.app/data-setup/#metatrader-5)** | Your broker's forex, metals, indices and shares, under its own symbol names | A signed-in terminal. Windows reads it directly; macOS and Linux use the free [MT5 Bridge](https://github.com/degenview/mt5-bridge) |
| **[Interactive Brokers](https://degenview.app/data-setup/#interactive-brokers)** | US shares and funds, real-time where your account has the subscription, delayed otherwise | Trader Workstation or IB Gateway on the same computer. No key or password stored |
| **[Twelve Data](https://degenview.app/data-setup/#twelve-data)** | US stocks and ETFs, forex pairs, metals and coins | Your own API key; the free plan is enough to start |

## Features

### Markets

- **Crypto** from Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda (with a free API key), Robinhood, Hyperliquid, CoinGecko and on-chain DEX pairs, searchable side by side.
- **Crypto market caps**: `TOTAL`, `TOTAL2`, `TOTAL3`, `BTC.D`, `ETH.D`, `USDT.D`, `OTHERS` and `OTHERS.D` as candle charts, named as on TradingView (`CRYPTOCAP:TOTAL`), from CoinMarketCap's website data with no key. In search, watchlists, alerts, indicators and Pine.
- **Binance, Bybit, Bitget and BingX perpetual futures** (USDⓈ-M, linear, inverse and USDT-margined) next to spot, written `BTCUSDT.P`, with their own history and live candles, and on Binance and Bybit their order book.
- **US stocks and ETFs** through Yahoo Finance with no key, or through Alpaca with a free key for its feed and longer intraday history.
- **Russian shares and funds** from the Moscow Exchange (MOEX) with no key: charts, search by ticker or company name and watchlist prices, 15 minutes delayed as the exchange publishes them for free.
- **Forex, metals and index CFDs** through Oanda or Tiingo, in charts, symbol search and watchlists. Oanda needs your account ID and access token, of a live or a practice account; Tiingo needs your own free API token.
- **Vietnamese shares and indices** (HOSE, HNX and UPCOM) and the VN30 and VN100 index futures from Vietcap, with no key.
- **Forex, metals, oil, indices, US shares, crypto and Turkish bazaar gold** from [biquote](https://biquote.io), with no key and nothing to set up. Prices are indicative and the chart history is short.
- **Your own data** as ordinary markets: files, web APIs, streams and SQLite databases, or values pushed from a script, as `CUSTOM:` symbols.
- **Prediction markets** from Polymarket and Kalshi, charted as probabilities.
- **Market-wide gauges** such as Crypto Fear and Greed and Altcoin Season.
- **Live prices** streamed in real time, with watchlists and a quick symbol search on `⌘K` or `Ctrl+K`.

### Charting

- **18 chart types** including Candles, Heikin Ashi, Renko, Kagi, Line Break and Point and Figure.
- **80+ drawing tools**: trend lines, channels, Fibonacci, Gann, chart patterns, Elliott waves, position and forecast tools, notes and more.
- **25+ indicators** with a searchable picker and live previews.
- **Compare** any number of markets on one chart, in percent or log scale.
- **Flexible layouts**: grids of charts, colour-linked tabs, saved layouts and chart templates.
- **Bar replay**: step back in time and trade the market again with no lookahead.
- **Screenshot Studio** for sharp chart images you can copy, save or share.

### Pine Script

Write TradingView-style Pine Script v6 and run it locally. Nothing is uploaded.

- **Other markets by TradingView-style names**: `request.security` reads `CRYPTOCAP:TOTAL`, `NASDAQ:AAPL` or `BINANCE:ETHUSDT`.
- **Pine Studio** with a script library, a smart editor and a live preview chart.
- **Step debugger** and **profiler** to find bugs and slow lines fast.
- **20 bundled Pine indicators** such as Ichimoku Cloud, MACD, VWAP and Stochastic.
- **Vibe-code your indicators.** Describe what you want in plain English and the AI assistant writes, compiles and fixes the script for you, using your own API key.
- **Editor themes** to match your taste.

| Step debugger | Profiler |
| :---: | :---: |
| ![Pine Studio paused on a breakpoint, with variables, watches and the call stack](assets/screenshots/pine-debugger.png) | ![Pine Studio profiler showing per-line time bars and the hottest lines and blocks](assets/screenshots/pine-profiler.png) |

### Alerts

- **Price alerts** that cross above or below a level, once or repeating.
- **Pine alerts** fired by your own scripts.
- **Notifications** in the app and on your desktop, plus **webhooks** to reach other tools.
- **Background alerts on macOS**, even after you quit the app.

### Trading and portfolio

- **Paper trading** with market, limit and stop orders, shown right on the chart.
- **Portfolios** with a transaction ledger, profit and loss, allocation and history.
- **Multiple currencies**: USD, EUR, GBP, JPY, CHF and BTC.
- **CSV import and export**, including CoinMarketCap exports.

### MCP server

Let an AI assistant or automation tool work with DegenView through the [Model Context Protocol](https://modelcontextprotocol.io).

- **Read** charts, candles, indicator values, quotes, company fundamentals, watchlists and portfolios.
- **Change** charts, timeframes, indicators, drawings and watchlists.
- **Vibe-code from your own AI tool**: write Pine scripts, check them and put them on a chart.
- **Manage** price alerts and paper trades.
- **Stay in control**: off by default, local only and permission based. Deletes and orders wait for your approval in the app.

### Extras

- **Session statistics** that show how often gaps fill, prior-day levels break and weekdays behave, with sample sizes.
- **Light and dark themes**, and sessions that come back as you left them.

## Download

Get the latest build from the [releases page](https://github.com/degenview/degenview/releases) or pick your platform.

| Platform | Install |
| --- | --- |
| **macOS** (Apple Silicon) | Open the `.dmg` and drag DegenView to Applications, or use Homebrew |
| **Windows** (x64 and ARM64) | Run the `-setup.exe`, or unzip the portable `.zip` |
| **Linux** (x64 and arm64) | Use the `.tar.gz` or the Flatpak bundle |

DegenView updates itself from inside the app.

<details>
<summary>Homebrew</summary>

```bash
brew install --cask degenview/degenview/degenview      # latest final release
brew install --cask degenview/degenview/degenview@rc   # latest release candidate
```

</details>

<details>
<summary>Linux notes</summary>

Unpack the tarball and add a launcher and icon:

```bash
install -Dm755 degenview "$HOME/.local/bin/degenview"
install -Dm644 degenview.png "$HOME/.local/share/icons/hicolor/512x512/apps/degenview.png"
install -Dm644 degenview.desktop "$HOME/.local/share/applications/degenview.desktop"
```

Or install the sandboxed Flatpak:

```bash
flatpak install --user DegenView-<tag>-linux-<x64|arm64>.flatpak
flatpak run es.nico.degenview
```

Flatpak bundles do not update themselves, so download the next one from the releases page.
Linux needs glibc 2.35 or newer. On an older distro, use the Flatpak.

</details>

<details>
<summary>Windows notes</summary>

The installer needs no admin rights and keeps your data when you remove it. The installer and the app
are code-signed; SmartScreen may still ask you to approve the first launch.

</details>

Want to build it yourself? See [BUILDING.md](BUILDING.md).

## Learn more

- [User guide](https://docs.degenview.app) for markets, charts, Pine Studio, alerts and more
- [BUILDING.md](BUILDING.md) to build from source and package a release
- [Architecture](docs/architecture.md) for contributors

DegenView is an independent project and is not affiliated with TradingView.

## Star History

<a href="https://www.star-history.com/?repos=degenview%2Fdegenview&type=date&legend=top-right">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=degenview/degenview&type=date&theme=dark&legend=bottom-right" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=degenview/degenview&type=date&legend=bottom-right" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=degenview/degenview&type=date&legend=bottom-right" />
 </picture>
</a>

## License

DegenView is licensed under the [GNU General Public License v3.0 only](LICENSE.md) (`GPL-3.0-only`).
The fonts built into the app keep their own licences, see [Licensing](docs/licensing.md).
