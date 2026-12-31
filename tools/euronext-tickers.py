#!/usr/bin/env python3
"""Rewrites the list that says where a Euronext ticker trades.

TradingView writes Paris, Amsterdam and Brussels as one exchange (`EURONEXT:ASML`), and Yahoo
Finance writes each with its own suffix. Euronext publishes its shares and funds with their
markets; only each ticker and its city are kept. Its lists name the wrong city for some funds,
so each ticker is then looked up on Yahoo, whose suffix is what is wanted: the city Euronext
names first where Yahoo has it there, else the one it does have, and no line where it has none.
That is one request a city asked, about half an hour in all. Run it to pick up new listings:

    tools/euronext-tickers.py

Two files already downloaded (shares, then funds) can be given instead of fetching them.
"""

import csv
import io
import json
import pathlib
import re
import sys
import time
import urllib.error
import urllib.request

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/market-core/src/market/euronext.txt"
SHARES = (
    "https://live.euronext.com/pd_es/data/stocks/download"
    "?mics=XPAR%2CXAMS%2CXBRU%2CALXP%2CALXB%2CALXL%2CXMLI%2CMLXB"
)
FUNDS = (
    "https://live.euronext.com/en/product_directory/data/etf-all-markets/download"
    "?mics=XAMS%2CXBRU%2CXPAR"
)
FORM = (
    b"args%5Bfe_type%5D=csv&args%5Bfe_layout%5D=ver&args%5Bfe_decimal_separator%5D=."
    b"&args%5Bfe_date_format%5D=d%2FM%2FY&iDisplayStart=0&iDisplayLength=10000"
)
SUFFIXES = {"Paris": "PA", "Amsterdam": "AS", "Brussels": "BR"}
# A security in two rows keeps one city, always the same one.
PREFERRED = ["AS", "PA", "BR"]
YAHOO = "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1mo&interval=1d"
# How much Yahoo has of a symbol.
NOTHING, NO_CANDLES, CANDLES = range(3)
# The header, the list's name, its date and a note come before the rows.
PREAMBLE = 4


def fetch(url):
    request = urllib.request.Request(url, data=FORM, headers={"User-Agent": "Mozilla/5.0"})
    with urllib.request.urlopen(request, timeout=120) as answer:
        return answer.read().decode("utf-8-sig")


def listings(text):
    """Each row's ticker and the suffix of the first city its market names."""
    rows = list(csv.reader(io.StringIO(text.lstrip("\ufeff")), delimiter=";"))
    symbol, market = rows[0].index("Symbol"), rows[0].index("Market")
    for row in rows[PREAMBLE:]:
        if len(row) <= max(symbol, market):
            continue
        ticker = row[symbol].strip().upper()
        city = re.search("Paris|Amsterdam|Brussels|Lisbon|Dublin|Oslo|Milan", row[market])
        if ticker.isascii() and ticker.isalnum() and city and city[0] in SUFFIXES:
            yield ticker, SUFFIXES[city[0]]


def on_yahoo(symbol):
    """What Yahoo has of `symbol`; `None` where it did not say."""
    request = urllib.request.Request(YAHOO.format(symbol), headers={"User-Agent": "Mozilla/5.0"})
    for attempt in range(5):
        time.sleep(0.25)
        try:
            with urllib.request.urlopen(request, timeout=30) as answer:
                result = json.load(answer)["chart"]["result"][0]
                return CANDLES if result.get("timestamp") else NO_CANDLES
        except urllib.error.HTTPError as error:
            if error.code == 404:
                return NOTHING
            time.sleep(30 * (attempt + 1))
        except (OSError, ValueError, KeyError):
            time.sleep(3)
    return None


def city(ticker, named):
    """The suffix to keep for `ticker`: of the cities Euronext names, then the others, the one
    Yahoo has the most of. `None` where it has the ticker in none; Euronext's where it could not
    be asked."""
    named = sorted(named, key=PREFERRED.index)
    best, kept, unsure = NOTHING, None, False
    for suffix in named + [other for other in PREFERRED if other not in named]:
        has = on_yahoo(f"{ticker}.{suffix}")
        if has == CANDLES:
            return suffix
        unsure = unsure or has is None
        if has is not None and has > best:
            best, kept = has, suffix
    return kept or (named[0] if unsure else None)


def main():
    if len(sys.argv) == 3:
        texts = [pathlib.Path(path).read_text(encoding="utf-8-sig") for path in sys.argv[1:]]
    else:
        texts = [fetch(SHARES), fetch(FUNDS)]
    found = {}
    for text in texts:
        for ticker, suffix in listings(text):
            found.setdefault(ticker, set()).add(suffix)
    if len(found) < 1500:
        sys.exit(f"only {len(found)} tickers: the list was not read, nothing written")
    lines = []
    for index, ticker in enumerate(sorted(found)):
        suffix = city(ticker, found[ticker])
        if suffix:
            lines.append(f"{ticker} {suffix}")
        if index % 200 == 199:
            print(f"{index + 1} of {len(found)} asked", flush=True)
    OUT.write_text("\n".join(lines) + "\n", encoding="ascii")
    print(f"{len(lines)} tickers written to {OUT}")


if __name__ == "__main__":
    main()
