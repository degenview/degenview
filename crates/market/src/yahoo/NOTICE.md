# Third-party notice

The Yahoo Finance venue (`auth.rs`, `wire.rs`, `klines.rs`, `search.rs`, `quotes.rs`) adapts what
it needs of the request flow and wire formats of
[yfinance-rs](https://github.com/gramistella/yfinance-rs) 0.9 (cookie and crumb handling, the
chart, search and quote response shapes, the rules that tell a valid crumb from an error page).
It is rewritten for this crate's ports; no code is linked from the crate.

The EGX listings in `crates/market-core/src/market/egx_listings.rs` are the active companies on
the Egyptian Exchange as listed on [esthmr.com](https://esthmr.com/en/companies) (ticker, name
and sector), measured 2026-12-27; the 14 companies that page marks delisted are left out. Their
ISINs are matched to the TradingView EGX scanner, and each listing's chart symbol is matched to
Yahoo Finance's Cairo chart metadata (exchange `CAI`, a fund or equity): `TICKER.CA` where
Yahoo has daily history, else its ISIN symbol `EGS…CA`. 26 active tickers have no Yahoo chart
yet and keep `TICKER.CA`. Companies renamed or delisted on the exchange since are not listed. It
is a snapshot (2026-12-27), not an official exchange list or a guarantee that every listing
remains active.

yfinance-rs is licensed under the MIT License:

    MIT License

    Copyright (c) 2025 Giovanni Ramistella

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.
