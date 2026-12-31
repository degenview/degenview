//! Venue prefixes: `BINANCE:BTCUSDT`, `nasdaq: aapl`. One reading for the watchlist import, the
//! symbol picker and the symbols of Pine scripts ([`resolve`]), so a line that imports also finds
//! its market when typed and a script can ask for it.
//!
//! A prefix is a provider's watchlist slug ([`DataSource::watchlist_slug`]), a US stock exchange
//! or one abroad that Yahoo Finance charts by suffix (`TSX`, `XETR`, `NSE`, `TWSE`:
//! `yahoo_listing`). A US exchange names a listing, not a provider: the caller says who the
//! user's US stocks come from (`us_stocks`: Alpaca once its keys are saved, else Yahoo Finance,
//! which needs none).
//! Anything else (POLONIEX, BITFINEX, HKEX) names a venue no provider
//! here lists; the parse keeps the prefix so callers can say so.

use crate::DataSource;
use crate::market::{crypto_cap, formula, grammar, index, well_known, yahoo_listing};

/// The US stock exchanges, whose listings Alpaca and Yahoo Finance both serve.
pub const US_EXCHANGES: [&str; 7] = [
    "NASDAQ",
    "NYSE",
    "AMEX",
    "ARCA",
    "NYSEARCA",
    "BATS",
    "NYSEAMERICAN",
];

/// What `PREFIX:SYMBOL` says.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VenueQuery {
    /// The text before the first colon, trimmed and upper-cased.
    pub prefix: String,
    /// The provider that serves the prefix; `None` for a venue none does.
    pub source: Option<DataSource>,
    /// What follows the colon, trimmed. May be empty while the user is still typing.
    pub symbol: String,
}

fn is_us_exchange(prefix: &str) -> bool {
    US_EXCHANGES
        .iter()
        .any(|exchange| exchange.eq_ignore_ascii_case(prefix.trim()))
}

/// The provider a venue prefix names, in any case and with stray spaces: a watchlist slug, or
/// `us_stocks` for a US stock exchange.
pub fn source_for_prefix(prefix: &str, us_stocks: DataSource) -> Option<DataSource> {
    if is_us_exchange(prefix) {
        return Some(us_stocks);
    }
    if yahoo_listing::is_exchange(prefix) {
        return Some(DataSource::Yahoo);
    }
    DataSource::from_watchlist_slug(prefix.trim())
}

/// The provider that lists `ticker` of the venue `prefix` names: [`source_for_prefix`]'s, and none
/// where the ticker is no listing there ([`yahoo_listing::names_no_listing`]).
pub fn source_for_ticker(prefix: &str, ticker: &str, us_stocks: DataSource) -> Option<DataSource> {
    source_for_prefix(prefix, us_stocks)
        .filter(|_| !yahoo_listing::names_no_listing(prefix, ticker))
}

/// A US exchange's ticker as `source` writes it: Yahoo Finance puts a share class after a hyphen
/// (`BRK-B`) where the exchanges and Alpaca write a dot.
pub fn us_ticker(source: DataSource, ticker: &str) -> String {
    if source == DataSource::Yahoo {
        ticker.replace('.', "-")
    } else {
        ticker.to_owned()
    }
}

/// The ticker of an exchange Yahoo Finance names by suffix, as it writes it: a hyphen before a
/// class or unit (`BBD-B.TO`) and the exchange's `suffix` after a dot (`2222.SR`). Empty stays empty, and a ticker already
/// written with the suffix keeps one.
fn suffixed_ticker(suffix: &str, ticker: &str) -> String {
    if ticker.is_empty() {
        return String::new();
    }
    let bare = ticker
        .rsplit_once('.')
        .filter(|(_, last)| last.eq_ignore_ascii_case(suffix))
        .map_or(ticker, |(bare, _)| bare);
    format!("{}.{suffix}", bare.replace('.', "-"))
}

/// The National Stock Exchange's tickers with a hyphen.
const NSE_HYPHENATED: [&str; 7] = [
    "BAJAJ-AUTO",
    "BOSCH-HCIL",
    "CAMLIN-RE1",
    "HCL-INSYS",
    "KLBRENG-B",
    "MCCHRLS-B",
    "NAM-INDIA",
];

/// An NSE ticker as the exchange writes it. TradingView puts `_` for both a hyphen
/// (`BAJAJ_AUTO`) and an ampersand (`M_M`): the hyphenated ones are few and listed, every other
/// `_` stands for `&`.
fn nse_ticker(ticker: &str) -> String {
    let name = ticker.split('.').next().unwrap_or(ticker);
    let hyphenated = NSE_HYPHENATED
        .iter()
        .any(|listed| listed.replace('-', "_").eq_ignore_ascii_case(name));
    ticker.replace('_', if hyphenated { "-" } else { "&" })
}

/// A ticker written after `prefix`, as the provider that prefix names lists it: a stock
/// exchange's tickers are spelled for the source and its index named as the source names it, any
/// other venue's and a ticker the exchange does not list ([`source_for_ticker`]) are kept as
/// written.
pub fn listed_ticker(prefix: &str, source: DataSource, ticker: &str) -> String {
    if is_us_exchange(prefix) {
        us_ticker(source, ticker)
    } else if yahoo_listing::is_index_ticker(prefix, ticker) {
        ticker.to_owned()
    } else if let Some(suffix) = yahoo_listing::suffix_for(prefix, ticker) {
        match index::listed_on(prefix, ticker) {
            Some(index) => index.symbol.to_owned(),
            None if suffix == "NS" => suffixed_ticker(suffix, &nse_ticker(ticker)),
            None => suffixed_ticker(suffix, ticker),
        }
    } else {
        ticker.to_owned()
    }
}

/// A ticker of a symbol written as TradingView writes it (a script's, a formula's), which joins
/// a pair's parts on every exchange, as `source` writes that pair
/// ([`grammar::SymbolGrammar::joined_pair`]). A name a person or a list file gives a venue is not
/// read this way: the picker searches for it and the importer asks for the venue's spelling.
pub fn pair_from_tradingview(source: DataSource, ticker: String) -> String {
    grammar::of(source).joined_pair(&ticker).unwrap_or(ticker)
}

/// The inverse of [`us_ticker`]: a stock source's ticker as the exchanges and SEC EDGAR write it,
/// a share class after a dot (`BRK.B`).
pub fn exchange_ticker(source: DataSource, ticker: &str) -> String {
    if source == DataSource::Yahoo {
        ticker.replace('-', ".")
    } else {
        ticker.to_owned()
    }
}

/// Splits `text` at its first colon into a venue and a symbol. `None` when there is no colon.
pub fn parse(text: &str, us_stocks: DataSource) -> Option<VenueQuery> {
    let (prefix, symbol) = text.split_once(':')?;
    let symbol = symbol.trim();
    Some(VenueQuery {
        source: source_for_ticker(prefix, symbol, us_stocks),
        prefix: prefix.trim().to_uppercase(),
        symbol: listed_ticker(prefix, us_stocks, symbol),
    })
}

/// The market a symbol names, wherever symbols are written as text (a Pine script's
/// `request.security`, a script alert's key): a formula (`BINANCE:BTCUSDT/BINANCE:ETHUSDT`,
/// [`formula::detect`]) is that formula's market, `PREFIX:REST` is `REST` on the provider the prefix
/// names ([`source_for_prefix`]), a pair written joined spelled as that provider writes it
/// ([`pair_from_tradingview`]), and bare text is what [`bare`] says. `None` for a prefix no
/// provider serves: it is never guessed.
pub fn resolve(text: &str, us_stocks: DataSource) -> Option<(DataSource, String)> {
    let query = parse(text, us_stocks);
    // A formula's own key, as a script alert stored it.
    if let Some(query) = &query
        && query.source == Some(DataSource::Formula)
    {
        return Some((DataSource::Formula, query.symbol.clone()));
    }
    if let Some(Ok(formula)) = formula::detect(text, us_stocks) {
        return Some((DataSource::Formula, formula.canonical()));
    }
    if let Some(query) = query {
        let source = query.source?;
        return Some((source, pair_from_tradingview(source, query.symbol)));
    }
    Some(bare(text, us_stocks))
}

/// The market a symbol written without a venue names, alone or in a formula: one of the crypto
/// market-cap indices (`TOTAL`, `BTC.D`), a `^` index on Yahoo, a well-known US share or fund
/// (`AAPL`, `SPY`, as TradingView reads them), else a Binance symbol as written, the chart's
/// default source. A share's ticker comes back in capitals, as the stock sources list it.
pub fn bare(symbol: &str, us_stocks: DataSource) -> (DataSource, String) {
    if let Some(cap) = crypto_cap::find(symbol) {
        (DataSource::CryptoCap, cap.symbol.to_owned())
    } else if symbol.starts_with('^') {
        (DataSource::Yahoo, symbol.to_owned())
    } else if well_known::company(symbol).is_some() {
        (
            us_stocks,
            us_ticker(us_stocks, &symbol.to_ascii_uppercase()),
        )
    } else {
        (DataSource::Binance, symbol.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With Alpaca's keys saved; the keyless reading has its own tests.
    fn parse(text: &str) -> Option<VenueQuery> {
        super::parse(text, DataSource::Alpaca)
    }

    fn resolve(text: &str) -> Option<(DataSource, String)> {
        super::resolve(text, DataSource::Alpaca)
    }

    #[test]
    fn an_exchange_abroad_is_yahoos_ticker_with_a_suffix() {
        for (text, symbol) in [
            ("TSX:RY", "RY.TO"),
            ("tsx: RY.TO", "RY.TO"),
            ("TSX:BBD.B", "BBD-B.TO"),
            ("TSXV:DEF", "DEF.V"),
            ("TSX:", ""),
            ("TADAWUL:2222", "2222.SR"),
            ("NSE:RELIANCE", "RELIANCE.NS"),
            ("NSE:M&M", "M&M.NS"),
            ("NSE:NIFTY", "^NSEI"),
            ("nse:banknifty", "^NSEBANK"),
            ("NSE:M_M", "M&M.NS"),
            ("NSE:J_KBANK", "J&KBANK.NS"),
            ("NSE:BAJAJ_AUTO", "BAJAJ-AUTO.NS"),
            ("nse:nam_india.ns", "nam-india.NS"),
            ("tadawul: 1120.SR", "1120.SR"),
            ("BVC:ECOPETROL", "ECOPETROL.CL"),
            (" bvc : ECOPETROL.CL ", "ECOPETROL.CL"),
            ("bvc:ecopetrol.cl", "ecopetrol.CL"),
            ("XETR:SAP", "SAP.DE"),
            ("MIL:ENI", "ENI.MI"),
            ("BME:SAN", "SAN.MC"),
            ("VIE:VOE", "VOE.VI"),
            ("six: nesn", "nesn.SW"),
            ("TWSE:2330", "2330.TW"),
            ("TPEX:6488", "6488.TWO"),
            ("tpex:6488.two", "6488.TWO"),
            ("TWSE:TAIEX", "^TWII"),
            ("twse: ix0001", "^TWII"),
        ] {
            let query = parse(text).expect(text);
            assert_eq!(query.source, Some(DataSource::Yahoo), "{text}");
            assert_eq!(query.symbol, symbol, "{text}");
        }
        // An index TradingView lists beside the shares is no listing of the exchange.
        for text in ["XETR:DAX", "xetr: mdax", "SIX:SMI", "VIE:ATX", "BME:IBC"] {
            let query = parse(text).expect(text);
            assert_eq!(query.source, None, "{text}");
            assert!(!query.symbol.contains('.'), "{text}: {}", query.symbol);
            assert_eq!(resolve(text), None, "{text}");
        }
        assert_eq!(
            resolve("SIX:DAX"),
            Some((DataSource::Yahoo, "DAX.SW".to_owned()))
        );
        // Tokyo's shares are not charted.
        assert_eq!(parse("TSE:7203").and_then(|query| query.source), None);
    }

    #[test]
    fn a_euronext_ticker_says_which_of_its_cities_it_trades_in() {
        for (text, symbol) in [
            ("EURONEXT:ASML", "ASML.AS"),
            ("euronext: mc", "mc.PA"),
            ("EURONEXT:ABI", "ABI.BR"),
            // A fund is listed too, and a suffix already written stays.
            ("EURONEXT:CW8", "CW8.PA"),
            ("EURONEXT:ASML.AS", "ASML.AS"),
        ] {
            assert_eq!(
                resolve(text),
                Some((DataSource::Yahoo, symbol.to_owned())),
                "{text}"
            );
        }
        // A ticker the list does not have is not guessed at.
        let unknown = parse("EURONEXT:NOSUCH").expect("a prefix");
        assert_eq!((unknown.source, &*unknown.symbol), (None, "NOSUCH"));
        assert_eq!(resolve("EURONEXT:NOSUCH"), None);
        // Nor is a suffix with no ticker before it a symbol.
        assert_eq!(resolve("EURONEXT:.AS"), None);
        // The prefix alone, while the ticker is still being typed, is Yahoo's.
        assert_eq!(source("EURONEXT:"), Some(DataSource::Yahoo));
    }

    #[test]
    fn a_share_class_is_spelled_per_source_and_back() {
        assert_eq!(us_ticker(DataSource::Yahoo, "BRK.B"), "BRK-B");
        assert_eq!(exchange_ticker(DataSource::Yahoo, "BRK-B"), "BRK.B");
        assert_eq!(exchange_ticker(DataSource::Alpaca, "BRK.B"), "BRK.B");
        assert_eq!(exchange_ticker(DataSource::Yahoo, "AAPL"), "AAPL");
    }

    fn source(text: &str) -> Option<DataSource> {
        parse(text).and_then(|query| query.source)
    }

    #[test]
    fn every_provider_slug_names_its_provider() {
        for (slug, expected) in [
            ("BINANCE", DataSource::Binance),
            ("COINBASE", DataSource::Coinbase),
            ("OKX", DataSource::Okx),
            ("KRAKEN", DataSource::Kraken),
            ("BYBIT", DataSource::Bybit),
            ("BITGET", DataSource::Bitget),
            ("KUCOIN", DataSource::KuCoin),
            ("BINGX", DataSource::BingX),
            ("GATEIO", DataSource::Gate),
            ("MEXC", DataSource::Mexc),
            ("MOEX", DataSource::Moex),
            ("BITSTAMP", DataSource::Bitstamp),
            ("BITPANDA", DataSource::Bitpanda),
            ("ROBINHOOD", DataSource::Robinhood),
            ("DERIV", DataSource::Deriv),
            ("HYPERLIQUID", DataSource::Hyperliquid),
            ("COINGECKO", DataSource::CoinGecko),
            ("DEXSCREENER", DataSource::DexScreener),
            ("ALPACA", DataSource::Alpaca),
            ("OANDA", DataSource::Oanda),
            ("TIINGO", DataSource::Tiingo),
            ("TWELVEDATA", DataSource::TwelveData),
            ("DXFEED", DataSource::DxFeed),
            ("POLYMARKET", DataSource::Polymarket),
            ("KALSHI", DataSource::Kalshi),
            ("CMC", DataSource::CoinMarketCap),
            ("CRYPTOCAP", DataSource::CryptoCap),
            ("FORMULA", DataSource::Formula),
        ] {
            assert_eq!(source(&format!("{slug}:X")), Some(expected), "{slug}");
        }
    }

    #[test]
    fn every_us_exchange_is_served_by_alpaca() {
        for exchange in US_EXCHANGES {
            assert_eq!(
                source(&format!("{exchange}:AAPL")),
                Some(DataSource::Alpaca),
                "{exchange}"
            );
        }
    }

    #[test]
    fn without_alpaca_keys_a_us_exchange_is_served_by_yahoo() {
        for exchange in US_EXCHANGES {
            assert_eq!(
                super::resolve(&format!("{exchange}:AAPL"), DataSource::Yahoo),
                Some((DataSource::Yahoo, "AAPL".to_owned())),
                "{exchange}"
            );
        }
        // Yahoo writes a share class after a hyphen, only for what an exchange named.
        assert_eq!(
            super::resolve("NYSE:BRK.B", DataSource::Yahoo),
            Some((DataSource::Yahoo, "BRK-B".to_owned()))
        );
        assert_eq!(resolve("NYSE:BRK.B").unwrap().1, "BRK.B");
        // A prefix that names its provider is that provider's, whoever serves the exchanges.
        assert_eq!(
            super::resolve("ALPACA:AAPL", DataSource::Yahoo),
            Some((DataSource::Alpaca, "AAPL".to_owned()))
        );
    }

    #[test]
    fn a_formula_is_one_market_and_a_pair_written_apart_is_not_one() {
        let ratio = "BINANCE:BTCUSDT/BINANCE:ETHUSDT";
        for text in [ratio, "BTCUSDT/ETHUSDT", &format!("FORMULA:{ratio}")] {
            resolved(text, DataSource::Formula, ratio);
        }
        resolved("BINANCE:BTC/USDT", DataSource::Binance, "BTC/USDT");
        resolved("BTC/USDT", DataSource::Binance, "BTC/USDT");
    }

    #[test]
    fn a_prefix_is_read_in_any_case_and_with_spaces() {
        let query = parse("  Binance : btcusdt ").unwrap();
        assert_eq!(query.source, Some(DataSource::Binance));
        assert_eq!(query.prefix, "BINANCE");
        assert_eq!(query.symbol, "btcusdt", "the symbol keeps its case");
        assert_eq!(source("nYsE:ibm"), Some(DataSource::Alpaca));
    }

    #[test]
    fn a_venue_no_provider_serves_keeps_its_prefix() {
        for prefix in ["POLONIEX", "BITFINEX", "HKEX", "SSE", "CME", "FX"] {
            let query = parse(&format!("{}:BTCUSDT", prefix.to_lowercase())).unwrap();
            assert_eq!(query.source, None, "{prefix}");
            assert_eq!(query.prefix, prefix);
            assert_eq!(query.symbol, "BTCUSDT");
        }
    }

    /// TradingView joins a pair's parts on every exchange, and scripts are written there.
    #[test]
    fn a_scripts_joined_pair_is_the_venues_own() {
        resolved("COINBASE:BTCUSD", DataSource::Coinbase, "BTC-USD");
        resolved("KRAKEN:XBTUSD", DataSource::Kraken, "BTC/USD");
        resolved("OKX:BTCUSDT", DataSource::Okx, "BTC-USDT");
        resolved("KUCOIN:BTCUSDT", DataSource::KuCoin, "BTC-USDT");
        resolved("GATEIO:BTCUSDT", DataSource::Gate, "BTC_USDT");
        resolved("BITVAVO:BTCEUR", DataSource::Bitvavo, "BTC-EUR");
        resolved("OANDA:EURUSD", DataSource::Oanda, "EUR_USD");
        // A stored key is already written apart, and a venue that joins them keeps its own.
        resolved("COINBASE:BTC-USD", DataSource::Coinbase, "BTC-USD");
        resolved("BINANCE:BTCUSDT.P", DataSource::Binance, "BTCUSDT.P");
        resolved("BYBIT:BTCUSDT.P_OI", DataSource::Bybit, "BTCUSDT.P_OI");
        resolved("BTCUSDT.P_OI", DataSource::Binance, "BTCUSDT.P_OI");
        // A token on its own, though it ends like a pair.
        resolved("COINBASE:WBTC", DataSource::Coinbase, "WBTC");
        // A typed name is not a script's: the importer and the picker keep what was written.
        assert_eq!(parse("COINBASE:BTCUSD").unwrap().symbol, "BTCUSD");
    }

    fn resolved(text: &str, source: DataSource, symbol: &str) {
        assert_eq!(resolve(text), Some((source, symbol.to_owned())), "{text}");
    }

    /// As TradingView does: `request.security("AAPL")` is Apple, and `DIA` the Dow fund, not the
    /// coin of that name, which is asked for by its pair or venue.
    #[test]
    fn a_well_known_share_or_fund_written_bare_is_the_stock() {
        resolved("AAPL", DataSource::Alpaca, "AAPL");
        resolved("spy", DataSource::Alpaca, "SPY");
        resolved("DIA", DataSource::Alpaca, "DIA");
        resolved("DIAUSDT", DataSource::Binance, "DIAUSDT");
        resolved("BINANCE:DIA", DataSource::Binance, "DIA");
        resolved("^GSPC", DataSource::Yahoo, "^GSPC");
        resolved("ETH", DataSource::Binance, "ETH");
        resolved("ZZZZ", DataSource::Binance, "ZZZZ");
        assert_eq!(
            super::resolve("MSFT", DataSource::Yahoo),
            Some((DataSource::Yahoo, "MSFT".to_owned()))
        );
    }

    #[test]
    fn a_prefix_names_its_provider_in_any_case_and_a_us_exchange_is_alpaca() {
        resolved("BINANCE:ETHUSDT", DataSource::Binance, "ETHUSDT");
        resolved("coinbase: BTC-USD", DataSource::Coinbase, "BTC-USD");
        resolved("NASDAQ:AAPL", DataSource::Alpaca, "AAPL");
        resolved("yahoo:MSFT", DataSource::Yahoo, "MSFT");
        // Only the first colon splits.
        resolved(
            "hyperliquid:xyz:SP500",
            DataSource::Hyperliquid,
            "xyz:SP500",
        );
    }

    #[test]
    fn a_venue_nothing_serves_resolves_to_nothing_and_is_never_guessed() {
        for text in ["NOPE:X", "POLONIEX:BTCUSDT", "CME:ES1!", ":BTC"] {
            assert_eq!(resolve(text), None, "{text}");
        }
    }

    #[test]
    fn a_bare_ticker_is_a_crypto_market_cap_or_else_a_binance_symbol() {
        for (text, symbol) in [
            ("TOTAL", "TOTAL"),
            ("total3", "TOTAL3"),
            ("BTC.D", "BTC.D"),
            ("btcd", "BTC.D"),
            ("ETH.D", "ETH.D"),
        ] {
            resolved(text, DataSource::CryptoCap, symbol);
        }
        for text in ["ETHUSDT", "BTC", "ethusdt", "TOTALX"] {
            resolved(text, DataSource::Binance, text);
        }
    }

    #[test]
    fn the_exchange_of_the_indices_resolves_with_its_ticker_as_written() {
        resolved("CRYPTOCAP:TOTAL3", DataSource::CryptoCap, "TOTAL3");
        // The venue's grammar names the market, not this: it files `btc.d` as `BTC.D`.
        resolved("cryptocap:btc.d", DataSource::CryptoCap, "btc.d");
    }

    #[test]
    fn every_provider_a_prefix_names_is_a_source_that_resolves_back() {
        for source in DataSource::ALL {
            let text = format!("{}:X", source.watchlist_slug());
            assert_eq!(resolve(&text).map(|found| found.0), Some(source));
        }
    }

    #[test]
    fn text_without_a_colon_is_no_venue_query() {
        assert_eq!(parse("BTCUSDT"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn only_the_first_colon_splits() {
        let query = parse("POLYMARKET:Fed: cut").unwrap();
        assert_eq!(query.source, Some(DataSource::Polymarket));
        assert_eq!(query.symbol, "Fed: cut");
    }

    #[test]
    fn a_prefix_with_nothing_after_it_has_an_empty_symbol() {
        let query = parse("binance:").unwrap();
        assert_eq!(query.source, Some(DataSource::Binance));
        assert_eq!(query.symbol, "");
        assert_eq!(parse(":BTC").unwrap().source, None);
    }
}
