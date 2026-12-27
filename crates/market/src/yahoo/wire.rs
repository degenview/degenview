//! What Yahoo answers in, and what its HTTP statuses mean. Adapted from yfinance-rs (MIT), see
//! `NOTICE.md`.

use crate::error::{ErrorKind, ProviderError, Statuses};
use degenview_market_core::DataSource;
use degenview_market_core::market::yahoo_listing;
use degenview_market_core::market::{contract, index, option};
use serde_json::Value;

pub(super) const CHART_URL: &str = "https://query1.finance.yahoo.com/v8/finance/chart";
pub(super) const SEARCH_URL: &str = "https://query2.finance.yahoo.com/v1/finance/search";
pub(super) const QUOTE_URL: &str = "https://query1.finance.yahoo.com/v7/finance/quote";
pub(super) const OPTIONS_URL: &str = "https://query1.finance.yahoo.com/v7/finance/options";

/// The US exchanges of Yahoo's `exchange` codes: Nasdaq (`NMS` Global Select, `NGM` Global, `NCM`
/// Capital), NYSE (`NYQ`), NYSE American (`ASE`), NYSE Arca (`PCX`) and Cboe BZX (`BTS`). Some of
/// Yahoo's search servers write Nasdaq and NYSE as `NAS` and `NYSE` instead: the same search,
/// repeated, answered `COST` with `NMS` and then `NAS` (measured 2026-12-07, about one answer in
/// ten when four run at once).
const US_EXCHANGES: [&str; 9] = [
    "NMS", "NGM", "NCM", "NAS", "NYQ", "NYSE", "ASE", "PCX", "BTS",
];

/// The app's name for the market Yahoo calls `answered`. It answers some requests for a pair
/// quoted per dollar with its short name, `JPY=X` for `USDJPY=X` (measured 2026-12-31).
pub(super) fn listed_name(answered: &str) -> &str {
    answered
        .strip_suffix("=X")
        .filter(|code| code.len() == 3)
        .and_then(|code| contract::find(DataSource::Yahoo, &format!("USD{code}=X")))
        .map_or(answered, |contract| contract.symbol)
}

/// Whether the market Yahoo describes as `symbol`'s is one this venue charts: one of the indices
/// of [`index`], which must say it is an index in that one's currency, one of the futures and
/// currency pairs of [`contract`], which must say it is that kind of market in its own currency, an
/// option contract ([`option`]) in dollars, else a US stock or a supported listing abroad.
pub(super) fn is_charted(
    symbol: &str,
    exchange: Option<&str>,
    kind: Option<&str>,
    currency: Option<&str>,
) -> bool {
    if index::find(symbol).is_some() {
        kind == Some("INDEX") && currency == Some(DataSource::Yahoo.price_currency(symbol).as_str())
    } else if let Some(contract) = contract::find(DataSource::Yahoo, symbol) {
        contract.is_described_by(kind, currency)
    } else if option::parse(symbol).is_some() {
        kind == Some("OPTION") && currency == Some("USD")
    } else {
        is_us_stock(exchange, kind, currency) || is_listed_abroad(symbol, kind, currency)
    }
}

/// Whether a market Yahoo describes is a US stock or ETF on a US exchange, priced in dollars.
/// Yahoo serves much more (`VOD.L` is a London share priced in pence), and a symbol can reach the
/// venue from a watchlist, a script or a tool without passing the search that filters, so every
/// answer says what it is and is checked here, never taken for a dollar price on the New York
/// session.
pub(super) fn is_us_stock(
    exchange: Option<&str>,
    kind: Option<&str>,
    currency: Option<&str>,
) -> bool {
    matches!(kind, Some("EQUITY" | "ETF"))
        && exchange.is_some_and(|code| US_EXCHANGES.contains(&code))
        && currency == Some("USD")
}

/// A listing outside the US is accepted only when its Yahoo suffix is supported ([`yahoo_listing`]:
/// shares and ETFs in Europe, Toronto, Saudi Arabia, Colombia, India and Taiwan) and any reported
/// currency agrees with it.
pub(super) fn is_listed_abroad(symbol: &str, kind: Option<&str>, currency: Option<&str>) -> bool {
    yahoo_listing::find(symbol).is_some_and(|listing| {
        let charted = kind == Some("ETF") || (listing.shares && kind == Some("EQUITY"));
        charted && currency.is_none_or(|reported| reported.eq_ignore_ascii_case(listing.currency))
    })
}

/// The exchange as TradingView's legend names it ("NASDAQ"), from Yahoo's code. Arca and NYSE
/// American are both "AMEX" there, as for Alpaca.
pub(super) fn exchange_name(code: &str) -> &'static str {
    match code {
        "NMS" | "NGM" | "NCM" | "NAS" => "NASDAQ",
        "NYQ" | "NYSE" => "NYSE",
        "ASE" | "PCX" => "AMEX",
        _ => "BATS",
    }
}

/// A chart request names one market: Yahoo answers a 404 when it does not know it.
pub(super) const CHART_STATUSES: Statuses = &[(404, ErrorKind::UnknownSymbol)];
/// Search and prices: a list of markets, none of whose statuses names one.
pub(super) const LIST_STATUSES: Statuses = &[];

/// The characters Yahoo's tickers are made of (`BRK-B`, `BF.B`, `^GSPC`, `EURUSD=X`): anything
/// else is not a symbol and is not sent as a path segment.
pub(super) fn is_symbol(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text.chars().any(|c| c.is_ascii_alphanumeric())
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '.' | '-' | '_' | '=' | '^')
                // `M&M.NS`; [`path_segment`] and the query encoding keep it from splitting one.
                || (c == '&' && yahoo_listing::find(text).is_some())
        })
        && !text.split('/').any(|part| part == "." || part == "..")
}

/// The symbol as one path segment.
pub(super) fn path_segment(symbol: &str) -> String {
    crate::url::encode_component(symbol)
}

/// A price of `symbol` as Yahoo means it. Its numbers are single-precision (`351.114990234375`
/// for 351.115), so each is rounded to the places the market is quoted in: an index's two
/// (`7406.41015625` is 7406.41), else four, as no stock is quoted finer than a hundredth of a cent.
/// A Treasury's is put on its step ([`Contract::on_step`]) and left there: its quote, which Yahoo
/// cuts short, then reads as its candles do, and both are prices an order on that step can meet.
/// Five places would not hold a step of 1/64 or finer.
///
/// [`Contract::on_step`]: degenview_market_core::market::contract::Contract::on_step
pub(super) fn price(symbol: &str, value: f64) -> f64 {
    if let Some(contract) = DataSource::Yahoo
        .contract(symbol)
        .filter(|contract| contract.steps_per_point.is_some())
    {
        return contract.on_step(value);
    }
    let places = DataSource::Yahoo.quoted_decimals(symbol).unwrap_or(4);
    let scale = 10f64.powi(i32::from(places));
    (value * scale).round() / scale
}

/// The refusal Yahoo gives a chart request whose window holds no bar: older than the listing, or
/// across a closed stretch. It is a 400 with `Data doesn't exist for startDate = …` in a chart
/// error, and means the range is empty, not that the request failed.
pub(super) fn is_empty_range(status: u16, body: &str) -> bool {
    status == 400
        && serde_json::from_str::<Value>(body).is_ok_and(|value| {
            value
                .pointer("/chart/error/description")
                .and_then(Value::as_str)
                .is_some_and(|text| text.contains("Data doesn't exist"))
        })
}

pub(super) fn json(body: &str) -> Result<Value, ProviderError> {
    serde_json::from_str(body).map_err(|error| ProviderError::malformed(DataSource::Yahoo, error))
}

/// The refusal a `chart.error` / `finance.error` object says, in the words Yahoo gave.
pub(super) fn api_error(error: &Value) -> ProviderError {
    let code = error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let description = error.get("description").and_then(Value::as_str);
    match code {
        "Not Found" => ProviderError::new(DataSource::Yahoo, ErrorKind::UnknownSymbol),
        "Too Many Requests" => ProviderError::new(DataSource::Yahoo, ErrorKind::RateLimited),
        _ => ProviderError::refused_because(DataSource::Yahoo, description.or(Some(code))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_way_yahoo_writes_nasdaq_and_the_nyse_is_a_us_exchange() {
        for (code, name) in [
            ("NMS", "NASDAQ"),
            ("NAS", "NASDAQ"),
            ("NYQ", "NYSE"),
            ("NYSE", "NYSE"),
        ] {
            assert!(
                is_us_stock(Some(code), Some("EQUITY"), Some("USD")),
                "{code}"
            );
            assert_eq!(exchange_name(code), name);
        }
        assert!(!is_us_stock(Some("MEX"), Some("EQUITY"), Some("USD")));
    }

    /// What Yahoo says of each, 2026-12-27.
    #[test]
    fn an_index_is_charted_in_its_exchanges_currency_and_no_other() {
        for (symbol, exchange, currency) in [
            ("^GSPC", "SNP", "USD"),
            ("^NSEI", "NSI", "INR"),
            ("^N225", "OSA", "JPY"),
            ("^HSI", "HKG", "HKD"),
            ("^TWII", "TAI", "TWD"),
        ] {
            let charted = |kind, currency| is_charted(symbol, Some(exchange), Some(kind), currency);
            assert!(charted("INDEX", Some(currency)), "{symbol}");
            assert!(!charted("INDEX", Some("EUR")), "{symbol}");
            assert!(!charted("INDEX", None), "{symbol}");
            assert!(!charted("EQUITY", Some(currency)), "{symbol}");
        }
        assert!(!is_charted(
            "^N225",
            Some("OSA"),
            Some("INDEX"),
            Some("USD")
        ));
        assert!(!is_charted(
            "^KS11",
            Some("KSC"),
            Some("INDEX"),
            Some("KRW")
        ));
    }

    #[test]
    fn only_a_supported_foreign_share_or_etf_with_its_suffix_currency_is_charted() {
        assert!(is_charted("DCAM.PA", Some("PAR"), Some("ETF"), Some("EUR")));
        // What Yahoo calls each exchange, 2026-12-27.
        for (symbol, exchange, currency) in [
            ("ASML.AS", "AMS", "EUR"),
            ("MC.PA", "PAR", "EUR"),
            ("ABI.BR", "BRU", "EUR"),
            ("SAP.DE", "GER", "EUR"),
            ("ENI.MI", "MIL", "EUR"),
            ("SAN.MC", "MCE", "EUR"),
            ("VOE.VI", "VIE", "EUR"),
            ("NESN.SW", "EBS", "CHF"),
            ("2330.TW", "TAI", "TWD"),
            ("6488.TWO", "TWO", "TWD"),
        ] {
            let charted = |kind, currency| is_charted(symbol, Some(exchange), Some(kind), currency);
            assert!(charted("EQUITY", Some(currency)), "{symbol}");
            assert!(!charted("EQUITY", Some("USD")), "{symbol}");
            assert!(!charted("MUTUALFUND", Some(currency)), "{symbol}");
        }
        for (symbol, exchange, currency) in [
            ("VOD.L", "LSE", "GBp"),
            ("MOH.F", "FRA", "EUR"),
            ("MOH.MU", "MUN", "EUR"),
            ("NESR.DU", "DUS", "EUR"),
            ("7203.T", "JPX", "JPY"),
            ("0700.HK", "HKG", "HKD"),
            ("005930.KS", "KSC", "KRW"),
            ("247540.KQ", "KOE", "KRW"),
        ] {
            assert!(
                !is_charted(symbol, Some(exchange), Some("EQUITY"), Some(currency)),
                "{symbol}"
            );
        }
        assert!(!is_charted(
            "DCAM.PA",
            Some("PAR"),
            Some("ETF"),
            Some("USD")
        ));
        assert!(!is_charted(
            "UNKN.XY",
            Some("XXX"),
            Some("ETF"),
            Some("EUR")
        ));
        assert!(is_charted(
            "ECOPETROL.CL",
            Some("BVC"),
            Some("EQUITY"),
            Some("COP")
        ));
        assert!(is_charted("BVC.CL", Some("BVC"), Some("ETF"), Some("COP")));
        assert!(!is_charted(
            "ECOPETROL.CL",
            Some("BVC"),
            Some("EQUITY"),
            Some("USD")
        ));
    }

    #[test]
    fn only_a_ticker_is_a_symbol() {
        for text in [
            "AAPL", "BRK-B", "BF.B", "^GSPC", "EURUSD=X", "A_B", "M&M.NS",
        ] {
            assert!(is_symbol(text), "{text}");
        }
        for text in ["", "A B", "A/B", "..", "A?x=1", "A&B", "%41", "---"] {
            assert!(!is_symbol(text), "{text}");
        }
    }

    #[test]
    fn a_treasurys_quote_and_candle_read_alike() {
        assert_eq!(price("ZN=F", 105.859), price("ZN=F", 105.859_375));
        assert_eq!(price("ZT=F", 101.80078), price("ZT=F", 101.800_781_25));
        assert_eq!(price("ZN=F", 105.859), 105.859_375);
    }

    /// Orders and alerts are placed on the exchange's step, so a price off it by a rounding would
    /// pass a level without meeting it.
    #[test]
    fn a_treasurys_price_is_exactly_on_its_step() {
        for contract in &contract::CONTRACTS {
            let Some(steps) = contract.steps_per_point else {
                continue;
            };
            for step in 0..steps {
                let traded = 112.0 + f64::from(step) / f64::from(steps);
                let cut = (traded * 1e3).round() / 1e3;
                for sent in [traded, cut] {
                    assert_eq!(price(contract.symbol, sent), traded, "{}", contract.symbol);
                }
            }
        }
    }

    #[test]
    fn single_precision_noise_is_rounded_off_a_price() {
        assert_eq!(price("AAPL", 351.114_990_234_375), 351.115);
        assert_eq!(price("AAPL", 156.669_998_17), 156.67);
        assert_eq!(price("AAPL", 0.0001), 0.0001);
        assert_eq!(price("^GSPC", 7_406.410_156_25), 7_406.41);
    }

    #[test]
    fn a_ticker_with_a_caret_is_escaped_in_a_path() {
        assert_eq!(path_segment("^GSPC"), "%5EGSPC");
        assert_eq!(path_segment("BRK-B"), "BRK-B");
    }
}
