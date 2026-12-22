# Source logos

The marks in `assets/source_logos/` identify the provider a market's data comes from, in the symbol
picker, on chart cards and in watchlists. Each belongs to its owner and stands for that owner only:
Binance, Coinbase, OKX, Kraken, Bybit, Bitget, KuCoin, BingX, Gate.io, MEXC, Bitvavo, Bitstamp, Bitpanda, Twelve Data, Robinhood, Hyperliquid, CoinGecko, CoinMarketCap, DEXScreener, Alpaca, Yahoo Finance, Interactive Brokers, Tiingo, biquote, Vietcap, the Moscow Exchange, Deriv, Polymarket and Kalshi. They are
not licensed under the application's GPL-3.0-only terms.

The crypto market caps (`CRYPTOCAP`) are CoinMarketCap's website data and wear its mark (`coinmarketcap.svg`) in the venue column; their rows have artwork of their own (a mark for a cap, a coin's logo for a dominance).

A new provider adds its mark here (one file named after the provider, `.svg` where the owner publishes one),
an arm in `ui::kit::source_logo::source`, and a line in this list. The OKX, Kraken, Bybit, Bitget,
Gate.io, MEXC, Bitvavo, Bitstamp and Tiingo files redraw the owners' marks as vectors. `kucoin.svg` is the owner's published compact mark with square corners. `bingx.svg` is a plain stand-in (a white X on BingX blue), not the owner's artwork: replace it with the published mark. `yahoo.svg` is a plain stand-in (a white Y on Yahoo's purple), not the owner's artwork: replace it with the published mark. `robinhood.svg` is a plain stand-in (a black R on lime), not the owner's artwork: replace it with the published mark. `bitpanda.svg` is a plain stand-in (a white b on green), not the owner's artwork: replace it with the published mark. `twelvedata.svg` is a plain stand-in (a white 12 on green), not the owner's artwork: replace it with the published mark. `biquote.svg` is a stand-in too (a white `bq` on near-black). `deriv.svg` is a plain stand-in (a white d on red), not the owner's artwork: replace it with the published mark. `moex.svg` is a plain stand-in (a white M on near-black), not the owner's artwork: replace it with the published mark. `vci.svg` is the symbol Vietcap publishes on its own website (`vietcap.com.vn/assets/icons/logo-symbol.svg`), its path unchanged (the view box is padded so the corners are not cut). `ibkr.svg` is a plain stand-in (a white I and B on Interactive Brokers' red), not the owner's artwork: replace it with the published mark.
