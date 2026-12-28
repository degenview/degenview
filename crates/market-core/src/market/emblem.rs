//! What stands for a market no company or coin stands behind: a currency pair, a metal, an oil or
//! gas market, a stock index. No provider has a logo for one, so it is put together from marks:
//! the flags of a pair's two currencies, a metal's symbol, an index's number beside its country.

use super::cme;
use super::crypto_cap::{Art, Wheel};
use super::grammar::biquote::{self, CURRENCIES};
use crate::DataSource;
use crate::market::metatrader::Kind;

/// One disc of an [`Emblem`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    /// A currency by its code, drawn as the flag of who issues it.
    Currency(&'static str),
    /// A country (or the union) by its two-letter code, drawn as its flag.
    Country(&'static str),
    /// A metal by its chemical symbol.
    Metal(&'static str),
    /// Oil or gas.
    Energy,
    /// A stock index by the short text it goes by.
    Index(&'static str),
    /// A crypto market cap: the market as a wheel, with what it counts lit.
    Market(Wheel),
}

impl Mark {
    /// The name of the flag to draw in the circle-flags set, where the mark has one. A currency's
    /// code begins with its country's.
    pub fn flag(self) -> Option<String> {
        let country = match self {
            // The CFA franc belongs to eight countries and has no flag.
            Self::Currency("XOF") => return None,
            Self::Currency(code) => code.get(..2)?.to_ascii_lowercase(),
            Self::Country(code) => code.to_owned(),
            Self::Metal(_) | Self::Energy | Self::Index(_) | Self::Market(_) => return None,
        };
        Some(country_flag(&country))
    }
}

/// The name of a country's flag in the circle-flags set, by its two-letter code in lower case.
pub fn country_flag(code: &str) -> String {
    // The set files a union's flag under its name; its `eu` and `un` are only links to that,
    // which the server hands out as text.
    match code {
        "eu" => "european_union".to_owned(),
        // The calendar's "World" (the IEA's releases, say).
        "ww" => "other/united_nations".to_owned(),
        _ => code.to_owned(),
    }
}

/// The marks of one market: what it is, and what it is priced in or where it is from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Emblem {
    pub front: Mark,
    pub back: Option<Mark>,
}

/// Chemical symbols of the metals, by the code they are quoted under.
const METALS: [(&str, &str); 9] = [
    ("XAG", "Ag"),
    ("XAL", "Al"),
    ("XAU", "Au"),
    ("XCU", "Cu"),
    ("XNI", "Ni"),
    ("XPB", "Pb"),
    ("XPD", "Pd"),
    ("XPT", "Pt"),
    ("XZN", "Zn"),
];

/// Oil and gas, by the names biquote (`USOIL`, `XNG`), Oanda (`WTICO`) and Twelve Data (`WTI`,
/// `XBR`) give them.
const ENERGIES: [&str; 8] = [
    "BCO", "NATGAS", "UKOIL", "USOIL", "WTI", "WTICO", "XBR", "XNG",
];

/// The indices the sources quote: the name each gives it, its short text and its country.
const INDICES: [(&str, &str, &str); 54] = [
    // biquote, and the index CFDs of Oanda and Tiingo.
    ("AU200", "200", "au"),
    ("AUS200", "200", "au"),
    ("CH20", "20", "ch"),
    ("CHINAH", "H", "cn"),
    ("CN50", "50", "cn"),
    ("DE30", "30", "de"),
    ("DXY", "DX", "us"),
    ("ESPIX", "35", "es"),
    ("EU50", "50", "eu"),
    ("FR40", "40", "fr"),
    ("HK33", "33", "hk"),
    ("HK50", "50", "hk"),
    ("JP225", "225", "jp"),
    ("JPN225", "225", "jp"),
    ("NAS100", "100", "us"),
    ("NL25", "25", "nl"),
    ("SG30", "30", "sg"),
    ("SPX500", "500", "us"),
    ("STOXX50", "50", "eu"),
    ("UK100", "100", "gb"),
    ("US2000", "2000", "us"),
    ("US30", "30", "us"),
    ("US30_X10", "30", "us"),
    ("US500", "500", "us"),
    ("US500_X100", "500", "us"),
    ("USTEC", "100", "us"),
    ("USTEC_X10", "100", "us"),
    ("USTEC_X100", "100", "us"),
    // dxFeed's, by its ids without the venue.
    ("DJX", "30", "us"),
    ("GDAXI", "DAX", "de"),
    ("HSI", "HSI", "hk"),
    ("N100", "100", "eu"),
    ("N225", "225", "jp"),
    ("OEX", "OEX", "us"),
    ("PX1", "40", "fr"),
    ("RUI", "1000", "us"),
    ("RUT", "2000", "us"),
    ("SPX", "500", "us"),
    ("STI", "STI", "sg"),
    ("UKX", "100", "gb"),
    ("VIX", "VIX", "us"),
    // Yahoo's.
    ("^DJI", "30", "us"),
    ("^GSPC", "500", "us"),
    ("^IXIC", "COMP", "us"),
    ("^MID", "400", "us"),
    ("^NSEBANK", "BANK", "in"),
    ("^NSEI", "50", "in"),
    ("^NDX", "100", "us"),
    ("^NYA", "NYA", "us"),
    ("^OEX", "OEX", "us"),
    ("^RUT", "2000", "us"),
    ("^SOX", "SOX", "us"),
    ("^SP600", "600", "us"),
    ("^VIX", "VIX", "us"),
];

/// The emblem of the market `symbol` names on `source`; `None` for a market that has artwork of
/// its own (a coin, a share) or none that can be put together (a grain, a bond).
pub fn of(source: DataSource, symbol: &str) -> Option<Emblem> {
    if source == DataSource::Ibkr
        && let Some((product, _)) = cme::parse(symbol)
    {
        let front = product.mark?;
        let back = match front {
            Mark::Index(_) => Mark::Country("us"),
            _ => Mark::Currency("USD"),
        };
        return Some(Emblem {
            front,
            back: Some(back),
        });
    }
    // A market cap is a mark; a dominance wears its coin's artwork, which is not put together.
    if let Some(cap) = source.crypto_cap(symbol) {
        return match cap.art {
            Art::Mark(wheel) => Some(Emblem {
                front: Mark::Market(wheel),
                back: None,
            }),
            Art::Coin(_) => None,
        };
    }
    if let Some(market) = source.synthetic(symbol) {
        return Some(Emblem {
            front: market.mark,
            back: None,
        });
    }
    if source.is_index(symbol) {
        return index(&match source {
            DataSource::Yahoo => symbol.trim().to_ascii_uppercase(),
            _ => source.base_asset(symbol).to_ascii_uppercase(),
        });
    }
    let pair = source.is_forex()
        || source.market_class(symbol) == Some(biquote::Class::Forex)
        || source.is_shutting_twelvedata_market(symbol)
        || matches!(
            source.terminal_kind(symbol),
            Some(Kind::Forex | Kind::Commodity)
        );
    if !pair {
        return None;
    }
    let front = side(&source.base_asset(symbol))?;
    let back = source.quote_asset(symbol).and_then(|quote| side(&quote));
    Some(Emblem { front, back })
}

fn index(name: &str) -> Option<Emblem> {
    let (_, text, country) = INDICES.iter().find(|(known, ..)| *known == name)?;
    Some(Emblem {
        front: Mark::Index(text),
        back: Some(Mark::Country(country)),
    })
}

/// The mark of one side of a pair.
fn side(code: &str) -> Option<Mark> {
    let code = code.to_ascii_uppercase();
    if let Some(currency) = CURRENCIES.iter().find(|known| **known == code) {
        return Some(Mark::Currency(currency));
    }
    if let Some((_, symbol)) = METALS.iter().find(|(known, _)| *known == code) {
        return Some(Mark::Metal(symbol));
    }
    ENERGIES.contains(&code.as_str()).then_some(Mark::Energy)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The set has `eu.svg` and `un.svg` as links, served as the text of a path.
    #[test]
    fn a_union_takes_the_flag_the_set_files_under_its_name() {
        assert_eq!(country_flag("eu"), "european_union");
        assert_eq!(country_flag("ww"), "other/united_nations");
        assert_eq!(country_flag("ch"), "ch");
    }
    use crate::market::index::STOCK_INDICES;
    use DataSource::{Alpaca, Binance, Biquote, Oanda, Tiingo, Yahoo};
    use Mark::{Country, Currency, Energy, Index, Metal};

    fn emblem(front: Mark, back: Option<Mark>) -> Option<Emblem> {
        Some(Emblem { front, back })
    }

    #[test]
    fn a_pair_is_its_two_currencies() {
        let eurusd = emblem(Currency("EUR"), Some(Currency("USD")));
        assert_eq!(of(Biquote, "EURUSD"), eurusd);
        assert_eq!(of(Oanda, "EUR_USD"), eurusd);
        assert_eq!(of(Tiingo, "eurusd"), eurusd);
        assert_eq!(
            of(Biquote, "USDTRY_HKN"),
            emblem(Currency("USD"), Some(Currency("TRY")))
        );
    }

    #[test]
    fn a_market_written_for_people_has_the_same_emblem() {
        for (source, symbol) in [
            (Oanda, "EUR_USD"),
            (Oanda, "SPX500_USD"),
            (Tiingo, "xauusd"),
            (Biquote, "EURUSD"),
            (Yahoo, "^GSPC"),
        ] {
            let written = source.display_symbol(symbol);
            assert_eq!(of(source, &written), of(source, symbol), "{written}");
        }
    }

    #[test]
    fn metals_and_energies_have_marks_of_their_own() {
        let gold = emblem(Metal("Au"), Some(Currency("USD")));
        assert_eq!(of(Biquote, "XAUUSD"), gold);
        assert_eq!(of(Oanda, "XAU_USD"), gold);
        assert_eq!(of(Tiingo, "xauusd"), gold);
        assert_eq!(of(Biquote, "USOIL"), emblem(Energy, None));
        assert_eq!(of(Biquote, "XNGUSD"), emblem(Energy, Some(Currency("USD"))));
        assert_eq!(
            of(Oanda, "WTICO_USD"),
            emblem(Energy, Some(Currency("USD")))
        );
    }

    #[test]
    fn an_index_is_its_number_and_its_country() {
        let sp = emblem(Index("500"), Some(Country("us")));
        assert_eq!(of(Biquote, "US500"), sp);
        assert_eq!(of(Oanda, "SPX500_USD"), sp);
        assert_eq!(of(Yahoo, "^gspc"), sp);
        assert_eq!(of(crate::DataSource::DxFeed, "SPX"), sp);
        assert_eq!(
            of(crate::DataSource::DxFeed, "N225:JP"),
            emblem(Index("225"), Some(Country("jp")))
        );
        assert_eq!(
            of(Tiingo, "jpn225jpy"),
            emblem(Index("225"), Some(Country("jp")))
        );
    }

    #[test]
    fn the_market_caps_are_marks_and_the_dominances_wear_their_coins() {
        use crate::DataSource::CryptoCap;
        assert_eq!(
            of(CryptoCap, "TOTAL3"),
            emblem(Mark::Market(Wheel::OtherAltcoins), None)
        );
        assert_eq!(
            of(CryptoCap, "total"),
            emblem(Mark::Market(Wheel::Total), None)
        );
        assert_eq!(of(CryptoCap, "BTC.D"), None);
        assert_eq!(of(CryptoCap, "ETH.D"), None);
    }

    #[test]
    fn every_listed_index_has_an_emblem() {
        for index in &STOCK_INDICES {
            assert!(of(Yahoo, index.symbol).is_some(), "{}", index.symbol);
        }
        for symbol in [
            "AUS200",
            "DE30",
            "DXY",
            "FR40",
            "HK50",
            "JP225",
            "STOXX50",
            "UK100",
            "US30",
            "US30_X10",
            "US500",
            "US500_X100",
            "USTEC",
            "USTEC_X100",
            "USTEC_X10",
        ] {
            assert!(of(Biquote, symbol).is_some(), "{symbol}");
        }
        for market in crate::market::oanda::QUOTED_MARKETS {
            // Its coins keep their coin logos.
            let coin = ["BTC_USD", "ETH_USD", "LTC_USD", "BCH_USD"].contains(&market.name);
            assert_eq!(of(Oanda, market.name).is_none(), coin, "{}", market.name);
        }
    }

    #[test]
    fn markets_with_logos_of_their_own_have_none() {
        for (source, symbol) in [
            (Binance, "BTCUSDT"),
            (Binance, "EURUSDT"),
            (Biquote, "BTCUSD"),
            (Biquote, "AAPL"),
            (Biquote, "ATAESKI_HRM"),
            (Alpaca, "AAPL"),
            (Yahoo, "AAPL"),
            (Oanda, "CORN_USD"),
            (Oanda, "USB10Y_USD"),
        ] {
            assert_eq!(of(source, symbol), None, "{source:?} {symbol}");
        }
    }

    #[test]
    fn a_currency_flies_its_countrys_flag() {
        for (mark, flag) in [
            (Currency("USD"), Some("us")),
            (Currency("EUR"), Some("european_union")),
            (Currency("GBP"), Some("gb")),
            (Currency("CNH"), Some("cn")),
            (Currency("RUR"), Some("ru")),
            (Currency("XOF"), None),
            (Country("eu"), Some("european_union")),
            (Metal("Au"), None),
        ] {
            assert_eq!(mark.flag().as_deref(), flag, "{mark:?}");
        }
    }
}
