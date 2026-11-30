# Source logos

The marks in `assets/source_logos/` identify the provider a market's data comes from, in the symbol
picker, on chart cards and in watchlists. Each belongs to its owner and stands for that owner only:
Binance, Coinbase, OKX, Kraken, Bybit, Gate.io, MEXC, Bitvavo, CoinGecko, CoinMarketCap, DEXScreener, Alpaca, Yahoo Finance, Polymarket and Kalshi. They are
not licensed under the application's GPL-3.0-only terms.

A new provider adds its mark here (one file named after the provider, `.svg` where the owner publishes one),
an arm in `ui::kit::source_logo::source`, and a line in this list. The OKX, Kraken, Bybit, Gate.io,
MEXC and Bitvavo files redraw the owners' marks as vectors. `yahoo.svg` is a plain stand-in (a white Y on Yahoo's purple), not the owner's artwork: replace it with the published mark. `tiingo.svg` is not Tiingo's mark: it is a plain
"Ti" monogram drawn for this app, which stands in until Tiingo's own mark is added with its
permission.
