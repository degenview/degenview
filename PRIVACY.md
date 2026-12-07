# Privacy policy

DegenView is a desktop app. The project runs no account system, no analytics and no telemetry, and
receives nothing about you or what you do in the app. Your charts, watchlists, portfolios, journal and
scripts stay on your computer. API keys, passwords and webhook secrets are kept in the system's secure
storage. A webhook's address and headers are stored with your other data.

The app does use the network. Each service it talks to sees your IP address and what is asked of it,
and handles that under its own privacy policy.

## Without being asked

- **Update check.** Shortly after start, then every few hours, the app asks GitHub for the newest
  release. The request names DegenView and its version. There is no setting to turn it off.
- **What is on screen.** To show charts, watchlists, portfolios and search results, the app requests
  prices, candles, symbol lists, icons and exchange rates from the data providers of those markets,
  for example Binance, Coinbase, Kraken, Yahoo Finance, CoinGecko, Polymarket or Frankfurter. A
  request names the markets concerned.

## Only when you set it up or ask for it

- **Your accounts** with data providers and brokers: your API keys are sent to the service they
  belong to.
- **AI assistant:** your messages, and the chart or script context they need, go to the AI provider
  you configured.
- **Alert webhooks:** alert messages go to the addresses you enter.
- **Sharing a chart:** the picture is uploaded to the image host you chose, after asking you the first
  time.
- **Links and posts** you put on a chart are fetched from the site they point to.
- **iCloud Sync** (macOS, off unless you turn it on) stores your data in your own iCloud account.
- **MCP server** (off unless you turn it on): programs on your computer that you give access to can
  read and change what you allow. What they then do with it is up to them.
- **Updating:** the new release is downloaded from GitHub.

## Questions

Open an [issue](https://github.com/degenview/degenview/issues).
