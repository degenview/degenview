//! Which country a stock listing trades in, for the symbol picker's country filter.
//!
//! A listing's country is a fact of the listing, like its currency: a Yahoo symbol with a suffix
//! takes it from that market ([`yahoo_listing`]), a US symbol (no suffix) is the United States,
//! and the providers that chart one market's shares name that market's country.

use super::yahoo_listing;
use crate::DataSource;

/// The country `symbol` of `source` is listed in, as an ISO 3166-1 alpha-2 code in lower case.
/// `None` for a source that lists no stocks.
pub fn of(source: DataSource, symbol: &str) -> Option<&'static str> {
    match source {
        DataSource::Yahoo => Some(yahoo_listing::country(symbol).unwrap_or("us")),
        DataSource::Alpaca | DataSource::Ibkr | DataSource::TwelveData | DataSource::DxFeed => {
            Some("us")
        }
        DataSource::Vci => Some("vn"),
        DataSource::Moex => Some("ru"),
        _ => None,
    }
}

/// The countries the picker's stock tabs can show listings from: the United States, Vietcap's
/// Vietnam, the Moscow Exchange's Russia, and every country a Yahoo suffix names.
pub fn stock_countries() -> Vec<&'static str> {
    let mut codes = vec!["us", "vn", "ru"];
    for code in yahoo_listing::countries() {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::market::egx::EQUITIES;

    #[test]
    fn a_stock_listing_names_its_country() {
        assert_eq!(of(DataSource::Yahoo, "COMI.CA"), Some("eg"));
        assert_eq!(of(DataSource::Yahoo, "EGS305I1C011.CA"), Some("eg"));
        assert_eq!(of(DataSource::Yahoo, "AAPL"), Some("us"));
        assert_eq!(of(DataSource::Yahoo, "RY.TO"), Some("ca"));
        assert_eq!(of(DataSource::Yahoo, "2222.SR"), Some("sa"));
        assert_eq!(of(DataSource::Yahoo, "ECOPETROL.CL"), Some("co"));
        assert_eq!(of(DataSource::Yahoo, "DCAM.PA"), Some("fr"));
        assert_eq!(of(DataSource::Yahoo, "8EM.DE"), Some("de"));
        assert_eq!(of(DataSource::Yahoo, "VUSA.AS"), Some("nl"));
        assert_eq!(of(DataSource::Yahoo, "3USL.MI"), Some("it"));
        assert_eq!(of(DataSource::Yahoo, "SPY.MC"), Some("es"));
        assert_eq!(of(DataSource::Yahoo, "SPY.BR"), Some("be"));
        assert_eq!(of(DataSource::Yahoo, "SPY.VI"), Some("at"));
        assert_eq!(of(DataSource::Yahoo, "SPY.SW"), Some("ch"));
        assert_eq!(of(DataSource::Alpaca, "AAPL"), Some("us"));
        assert_eq!(of(DataSource::Ibkr, "AAPL"), Some("us"));
        assert_eq!(of(DataSource::TwelveData, "AAPL"), Some("us"));
        assert_eq!(of(DataSource::DxFeed, "AAPL"), Some("us"));
        assert_eq!(of(DataSource::Vci, "FPT"), Some("vn"));
        assert_eq!(of(DataSource::Moex, "SBER"), Some("ru"));
        assert_eq!(of(DataSource::Binance, "BTCUSDT"), None);
    }

    #[test]
    fn every_egx_listing_is_egyptian_and_the_stock_countries_hold_every_suffix() {
        for equity in &EQUITIES {
            assert_eq!(
                of(DataSource::Yahoo, equity.symbol),
                Some("eg"),
                "{}",
                equity.ticker
            );
        }
        let countries = stock_countries();
        assert!(countries.contains(&"us") && countries.contains(&"eg"));
        for code in yahoo_listing::countries() {
            assert!(countries.contains(&code), "{code}");
        }
    }
}
