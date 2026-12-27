//! TradingView's `EXCHANGE:TICKER` names and how each exchange DegenView serves writes the same
//! market. A pair is split only at a known quote currency; a venue no provider serves, and a
//! derivative, are reported as such and left for the user to map.

use degenview_market_core::DataSource;
use degenview_market_core::exchange::Market;
use degenview_market_core::market::crypto_cap;
use degenview_market_core::market::grammar;
use degenview_market_core::market::grammar::perpetual::split_market;
use degenview_market_core::market::venue;
use degenview_market_core::market::yahoo_listing;
use std::fmt;

/// What a chart, drawing or watchlist row names, upper-cased: usually `COINBASE:BTCUSD`. Anything
/// is kept, so that a formula or a name without an exchange holds its place and is reported.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TvSymbol(String);

impl TvSymbol {
    /// `None` only for blank text.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| Self(text.to_uppercase()))
    }

    /// A chart whose symbol could not be read at all.
    pub fn unknown() -> Self {
        Self("?".to_owned())
    }

    /// A formula over markets (`A:B/C:D`, `1/FX:EURUSD`) or something else that is not one market.
    pub fn is_expression(&self) -> bool {
        self.0 == "?"
            || self
                .ticker()
                .contains([':', '+', '*', '(', ')', ' ', '|', ',', '{', '='])
            || self
                .exchange()
                .contains(['+', '*', '(', ')', ' ', '/', '{', '='])
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn exchange(&self) -> &str {
        self.0.split_once(':').map_or("", |(exchange, _)| exchange)
    }

    pub fn ticker(&self) -> &str {
        self.0.split_once(':').map_or(&self.0, |(_, ticker)| ticker)
    }

    /// The provider that serves this exchange, if one does. A US stock's is Alpaca; without a
    /// key the matcher goes on to [`keyless_stock_name`].
    pub fn source(&self) -> Option<DataSource> {
        venue::source_for_ticker(self.exchange(), self.ticker(), DataSource::Alpaca)
    }

    /// A perpetual or a dated future. The only ones a provider here lists are Binance's,
    /// Bybit's and Bitget's perpetuals (and Hyperliquid's, whose names are not matched), which
    /// [`native_name`] names.
    pub fn is_derivative(&self) -> bool {
        let ticker = self.ticker();
        if ticker.ends_with(".P") || ticker.ends_with("PERP") || ticker.ends_with('!') {
            return true;
        }
        // A dated contract ends in a month code and a year: `BTCUSDZ2026`.
        let year = ticker.len().saturating_sub(5);
        ticker.get(year..).is_some_and(|tail| {
            let mut chars = tail.chars();
            chars
                .next()
                .is_some_and(|month| "FGHJKMNQUVXZ".contains(month))
                && tail[1..].starts_with("20")
                && tail[1..].chars().all(|c| c.is_ascii_digit())
        })
    }

    /// The traded asset and what it is priced in, a perpetual's `.P` aside. Where a quote ends the
    /// ticker depends on the exchange: Kraken's `XBTUSD` is XBT in dollars, not XB in TrueUSD,
    /// which only exchanges that list that coin are read with.
    pub fn pair(&self) -> Option<(&str, &str)> {
        if self.is_expression() {
            return None;
        }
        // TradingView writes `.P` after the pair on every exchange.
        let ticker = split_market(self.ticker()).0;
        let split = match self.source() {
            Some(source) => grammar::of(source).split_pair(ticker),
            None => grammar::split_at_known_quote(ticker),
        };
        let (base, quote) = split?;
        let base = base.trim_end_matches(['-', '/', '_']);
        (!base.is_empty()).then_some((base, quote))
    }
}

impl fmt::Display for TvSymbol {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The exchanges a pair missing from its own venue is looked for on, in order: the ones that
/// trade real currencies first for a pair priced in one.
pub fn substitutes(quote: &str) -> [DataSource; 12] {
    use DataSource::{
        Binance, BingX, Bitget, Bitstamp, Bitvavo, Bybit, Coinbase, Gate, Kraken, KuCoin, Mexc, Okx,
    };
    if matches!(quote, "USD" | "EUR" | "GBP" | "CHF" | "CAD" | "AUD" | "JPY") {
        [
            Coinbase, Kraken, Bitstamp, Bitvavo, Binance, Okx, Bybit, Bitget, KuCoin, BingX, Gate,
            Mexc,
        ]
    } else {
        [
            Binance, Coinbase, Okx, Kraken, Bybit, Bitget, KuCoin, BingX, Gate, Mexc, Bitstamp,
            Bitvavo,
        ]
    }
}

/// How `source` writes the pair `base`/`quote`; `None` for a provider that has no pair names.
pub fn pair_on(source: DataSource, base: &str, quote: &str) -> Option<String> {
    grammar::of(source).pair_symbol(base, quote)
}

/// The name `symbol`'s own provider would give the market, when it can be told from the ticker.
pub fn native_name(symbol: &TvSymbol) -> Option<(DataSource, String)> {
    let source = symbol.source()?;
    // Hyperliquid's names are its own (`BTC`, `@107`) and cannot be told from a ticker.
    if source == DataSource::Hyperliquid {
        return None;
    }
    // Binance, Bybit, Bitget and BingX write a perpetual here as TradingView does, `BTCUSDT.P`.
    let ticker = symbol.ticker().to_uppercase();
    if grammar::of(source).market(&ticker) == Market::Perpetual {
        return Some((source, ticker));
    }
    if symbol.is_derivative() {
        return None;
    }
    match source {
        DataSource::Alpaca => Some((source, symbol.ticker().to_owned())),
        // The ticker of an exchange Yahoo names by suffix is Yahoo's with that suffix after it.
        DataSource::Yahoo
            if yahoo_listing::suffix_for(symbol.exchange(), symbol.ticker()).is_some() =>
        {
            venue::parse(&symbol.0, source).map(|query| (source, query.symbol))
        }
        // TradingView's own exchange for them: the list is TradingView's tickers, so a name it
        // has and this list lacks (`USDC.D`) is no market here.
        DataSource::CryptoCap => {
            let cap = crypto_cap::find(symbol.ticker())?;
            Some((source, cap.symbol.to_owned()))
        }
        _ => {
            let (base, quote) = symbol.pair()?;
            Some((source, pair_on(source, base, quote)?))
        }
    }
}

/// Whether the market `source` names for a TradingView symbol of its own exchange is the same as
/// TradingView's. Not the crypto market caps: TradingView's `CRYPTOCAP:TOTAL`, `TOTAL2`, `TOTAL3`
/// and the dominances are made of its top 125 coins, which ours count too (from CoinMarketCap's
/// unofficial website data: today's figures agree within a tenth of a percent), but TradingView
/// recalculates its past when its list changes and ours scales the past by today's share, so an
/// older level can differ by a few percent and a drawing placed on one lands a little off on the
/// other. They are the nearest market there is, offered as a substitute, not as the same.
pub fn is_the_same_market(source: DataSource) -> bool {
    source != DataSource::CryptoCap
}

/// The name Yahoo Finance, which needs no key, gives a US stock whose own provider is Alpaca
/// ([`venue::us_ticker`]).
pub fn keyless_stock_name(symbol: &TvSymbol) -> Option<(DataSource, String)> {
    if symbol.source() != Some(DataSource::Alpaca) || symbol.is_derivative() {
        return None;
    }
    let name = venue::us_ticker(DataSource::Yahoo, symbol.ticker());
    Some((DataSource::Yahoo, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(text: &str) -> TvSymbol {
        TvSymbol::read(text).expect(text)
    }

    #[test]
    fn each_exchange_gets_the_pair_the_way_it_writes_it() {
        for (tv, source, name) in [
            ("BINANCE:BTCUSDT", DataSource::Binance, "BTCUSDT"),
            ("coinbase:btcusd", DataSource::Coinbase, "BTC-USD"),
            ("OKX:OMIUSDT", DataSource::Okx, "OMI-USDT"),
            ("KRAKEN:XBTUSD", DataSource::Kraken, "BTC/USD"),
            ("GATEIO:PEPEUSDT", DataSource::Gate, "PEPE_USDT"),
            ("KUCOIN:KCSUSDT", DataSource::KuCoin, "KCS-USDT"),
            ("BITVAVO:BTCEUR", DataSource::Bitvavo, "BTC-EUR"),
            ("BITVAVO:PEPEEUR", DataSource::Bitvavo, "PEPE-EUR"),
            ("BITVAVO:ETHUSDC", DataSource::Bitvavo, "ETH-USDC"),
            ("BINANCE:BTCFDUSD", DataSource::Binance, "BTCFDUSD"),
            ("COINBASE:ENAUSD", DataSource::Coinbase, "ENA-USD"),
            ("BITSTAMP:ETHUSD", DataSource::Bitstamp, "ETHUSD"),
            ("NASDAQ:AAPL", DataSource::Alpaca, "AAPL"),
            ("TSX:RY", DataSource::Yahoo, "RY.TO"),
            ("TSX:BBD.B", DataSource::Yahoo, "BBD-B.TO"),
            ("TSXV:DEF", DataSource::Yahoo, "DEF.V"),
            ("XETR:SAP", DataSource::Yahoo, "SAP.DE"),
            ("EURONEXT:ASML", DataSource::Yahoo, "ASML.AS"),
            ("SIX:NESN", DataSource::Yahoo, "NESN.SW"),
            ("TWSE:2330", DataSource::Yahoo, "2330.TW"),
            ("TPEX:6488", DataSource::Yahoo, "6488.TWO"),
            ("TWSE:TAIEX", DataSource::Yahoo, "^TWII"),
            ("TWSE:IX0001", DataSource::Yahoo, "^TWII"),
        ] {
            assert_eq!(
                native_name(&symbol(tv)),
                Some((source, name.to_owned())),
                "{tv}"
            );
        }
    }

    #[test]
    fn a_kucoin_pair_is_read_at_every_quote_kucoin_trades() {
        for (tv, name) in [
            ("KUCOIN:BTCUSDT", "BTC-USDT"),
            ("KUCOIN:ETHUSDC", "ETH-USDC"),
            ("KUCOIN:BTCUSD1", "BTC-USD1"),
            ("KUCOIN:BTCUSDG", "BTC-USDG"),
            ("KUCOIN:SHIBDOGE", "SHIB-DOGE"),
            ("KUCOIN:KCSBTC", "KCS-BTC"),
            ("KUCOIN:KCSETH", "KCS-ETH"),
            ("KUCOIN:XRPKCS", "XRP-KCS"),
            ("KUCOIN:BTCEUR", "BTC-EUR"),
            ("KUCOIN:WINTRX", "WIN-TRX"),
        ] {
            assert_eq!(
                native_name(&symbol(tv)),
                Some((DataSource::KuCoin, name.to_owned())),
                "{tv}"
            );
        }
        // Not traded on KuCoin, but still a pair to look for elsewhere.
        assert_eq!(symbol("KUCOIN:BTCUSD").pair(), Some(("BTC", "USD")));
    }

    #[test]
    fn a_pair_priced_in_a_venues_own_quote_is_read_as_it_lists_it() {
        use DataSource::{Coinbase, Gate, Kraken, Okx};
        for (tv, source, name) in [
            ("OKX:BTCTRY", Okx, "BTC-TRY"),
            ("OKX:BTCAED", Okx, "BTC-AED"),
            ("OKX:BTCPLN", Okx, "BTC-PLN"),
            ("OKX:USDCSGD", Okx, "USDC-SGD"),
            ("OKX:OKSOLSOL", Okx, "OKSOL-SOL"),
            ("GATEIO:BTCUSD1", Gate, "BTC_USD1"),
            ("GATEIO:BTCGUSD", Gate, "BTC_GUSD"),
            ("GATEIO:BTCRLUSD", Gate, "BTC_RLUSD"),
            ("COINBASE:BTCINR", Coinbase, "BTC-INR"),
            ("COINBASE:BTCSGD", Coinbase, "BTC-SGD"),
            ("COINBASE:BTCDAI", Coinbase, "BTC-DAI"),
            ("KRAKEN:ETHXBT", Kraken, "ETH/BTC"),
            ("KRAKEN:XBTAUSD", Kraken, "BTC/AUSD"),
            ("KRAKEN:XRPRLUSD", Kraken, "XRP/RLUSD"),
            ("KRAKEN:ADAUSD", Kraken, "ADA/USD"),
            ("KRAKEN:PEARLUSD", Kraken, "PEARL/USD"),
            ("KRAKEN:ETHEURC", Kraken, "ETH/EURC"),
        ] {
            assert_eq!(
                native_name(&symbol(tv)),
                Some((source, name.to_owned())),
                "{tv}"
            );
        }
    }

    #[test]
    fn the_crypto_market_caps_are_served_under_tradingviews_exchange_for_them() {
        for (tv, name) in [
            ("CRYPTOCAP:TOTAL", "TOTAL"),
            ("cryptocap:total2", "TOTAL2"),
            ("CRYPTOCAP:TOTAL3", "TOTAL3"),
            ("CRYPTOCAP:BTC.D", "BTC.D"),
            ("CRYPTOCAP:ETH.D", "ETH.D"),
            ("CRYPTOCAP:USDT.D", "USDT.D"),
            ("CRYPTOCAP:OTHERS", "OTHERS"),
            ("CRYPTOCAP:OTHERS.D", "OTHERS.D"),
        ] {
            let symbol = symbol(tv);
            assert_eq!(symbol.source(), Some(DataSource::CryptoCap), "{tv}");
            assert!(!symbol.is_derivative() && !symbol.is_expression(), "{tv}");
            assert_eq!(
                native_name(&symbol),
                Some((DataSource::CryptoCap, name.to_owned())),
                "{tv}"
            );
        }
        // Dominances of other coins and the indices TradingView has more of are not in the list.
        for text in ["CRYPTOCAP:USDC.D", "CRYPTOCAP:TOTALDEFI"] {
            assert_eq!(symbol(text).source(), Some(DataSource::CryptoCap));
            assert_eq!(native_name(&symbol(text)), None, "{text}");
        }
    }

    #[test]
    fn only_the_crypto_market_caps_are_not_the_same_figure_as_tradingviews() {
        for source in DataSource::ALL {
            assert_eq!(
                is_the_same_market(source),
                source != DataSource::CryptoCap,
                "{source:?}"
            );
        }
    }

    #[test]
    fn an_index_listed_beside_an_exchanges_shares_is_served_by_none() {
        for text in ["XETR:DAX", "SIX:SMI", "VIE:ATX", "BME:IBC"] {
            assert_eq!(symbol(text).source(), None, "{text}");
            assert_eq!(native_name(&symbol(text)), None, "{text}");
        }
    }

    #[test]
    fn a_us_stock_is_also_named_as_yahoo_writes_it() {
        for (tv, name) in [("NASDAQ:AAPL", "AAPL"), ("NYSE:BRK.B", "BRK-B")] {
            assert_eq!(
                keyless_stock_name(&symbol(tv)),
                Some((DataSource::Yahoo, name.to_owned())),
                "{tv}"
            );
        }
        for text in ["BINANCE:BTCUSDT", "XETR:SAP", "CME_MINI:ES1!"] {
            assert_eq!(keyless_stock_name(&symbol(text)), None, "{text}");
        }
    }

    #[test]
    fn a_euro_pair_missing_elsewhere_is_looked_for_on_bitvavo_before_the_dollar_exchanges() {
        let euro = substitutes("EUR");
        let at = |source| euro.iter().position(|candidate| *candidate == source);
        assert!(at(DataSource::Bitvavo) < at(DataSource::Binance));
        assert_eq!(substitutes("USDT").last(), Some(&DataSource::Bitvavo));
    }

    #[test]
    fn a_listed_perpetual_keeps_its_name_and_is_still_a_derivative() {
        for (text, source) in [
            ("BINANCE:BTCUSDT.P", DataSource::Binance),
            ("BYBIT:BTCUSDT.P", DataSource::Bybit),
            ("BITGET:BTCUSDT.P", DataSource::Bitget),
            ("BINGX:BTCUSDT.P", DataSource::BingX),
        ] {
            let perp = symbol(text);
            assert!(perp.is_derivative(), "{text}");
            assert_eq!(native_name(&perp), Some((source, "BTCUSDT.P".to_owned())));
        }
    }

    #[test]
    fn a_perpetuals_pair_is_read_without_its_suffix_on_every_exchange() {
        for (text, pair) in [
            ("BYBIT:BTCUSD.P", ("BTC", "USD")),
            ("BINANCE:BTCUSDT.P", ("BTC", "USDT")),
            ("OKX:BTCUSDT.P", ("BTC", "USDT")),
            ("KRAKEN:XBTUSD.P", ("XBT", "USD")),
            ("MEXC:ENAUSDT.P", ("ENA", "USDT")),
            ("PHEMEX:BTCUSDT.P", ("BTC", "USDT")),
        ] {
            assert_eq!(symbol(text).pair(), Some(pair), "{text}");
        }
        assert_eq!(
            native_name(&symbol("BYBIT:BTCUSD.P")),
            Some((DataSource::Bybit, "BTCUSD.P".to_owned()))
        );
    }

    #[test]
    fn hyperliquids_own_names_are_not_made_from_a_ticker() {
        for text in ["HYPERLIQUID:BTCUSDC.P", "HYPERLIQUID:HYPEUSDC"] {
            assert_eq!(
                symbol(text).source(),
                Some(DataSource::Hyperliquid),
                "{text}"
            );
            assert_eq!(native_name(&symbol(text)), None, "{text}");
        }
    }

    #[test]
    fn derivatives_and_unserved_venues_are_not_translated() {
        for text in ["OKX:BTCUSDT.P", "CME_MINI:ES1!", "BYBIT:BTCUSDZ2026"] {
            assert!(symbol(text).is_derivative(), "{text}");
            assert_eq!(native_name(&symbol(text)), None, "{text}");
        }
        assert_eq!(native_name(&symbol("BITFINEX:ETHUSD")), None);
        assert_eq!(symbol("BITFINEX:ETHUSD").pair(), Some(("ETH", "USD")));
    }

    #[test]
    fn formulas_are_kept_and_known_for_what_they_are() {
        for text in [
            "BINANCE:BTCUSDT/BINANCE:ETHUSDT",
            "A:B+C",
            "1/FX:EURUSD",
            "={\"symbol\":\"A:B\"}",
        ] {
            assert!(symbol(text).is_expression(), "{text}");
        }
        for text in [
            "BINANCE:BTCUSDT",
            "KRAKEN:XBT/USD",
            "CRYPTOCAP:BTC.D",
            "BTCUSD",
        ] {
            assert!(!symbol(text).is_expression(), "{text}");
        }
        assert_eq!(TvSymbol::read("  "), None);
    }

    #[test]
    fn a_ticker_that_is_only_a_quote_is_not_a_pair() {
        assert_eq!(symbol("NASDAQ:EUR").pair(), None);
        assert_eq!(symbol("CRYPTOCAP:BTC.D").pair(), None);
    }
}
