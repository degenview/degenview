//! The crypto market-cap indices TradingView lists under `CRYPTOCAP`: `TOTAL`, `TOTAL2`, `TOTAL3`,
//! `BTC.D` and `ETH.D`. A fixed list, so that every answer about one (its name, its unit, whether
//! it is a market at all) comes from the symbol alone, with no request.
//!
//! Each is a figure derived from one reading of the whole crypto market, which the venue
//! (`degenview-market`'s `crypto_cap`) downloads from CoinMarketCap's website data. Market caps are
//! in US dollars as the reading has them, dominances are a percent.

use super::search_text::normalize;
use serde::{Deserialize, Serialize};

/// How far apart the finest readings are, in milliseconds: five minutes. A candle is made of
/// them, so a length is served when it is a whole number of them (the coarser spacings the venue
/// asks for divide into it).
pub const FINEST_SPACING_MS: i64 = 300_000;

/// The decimal places a percent is quoted in: TradingView writes `58.49`.
pub const PERCENT_DECIMALS: u8 = 2;

/// What an index is measured in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unit {
    /// US dollars: a market cap.
    Dollars,
    /// A percent: a share of the whole market.
    Percent,
}

/// What stands for an index where a logo goes. No company or coin stands behind a market cap; a
/// dominance is a share of one coin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Art {
    /// A few letters on a disc ([`emblem`](super::emblem)).
    Mark(&'static str),
    /// The artwork of this coin, by its ticker.
    Coin(&'static str),
}

/// How an index is read out of a [`Reading`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Measure {
    /// The whole market.
    Total,
    /// Every asset but Bitcoin.
    Altcoins,
    /// Every asset but Bitcoin and Ether.
    OtherAltcoins,
    BitcoinShare,
    EtherShare,
}

/// One reading of the whole crypto market.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Reading {
    pub time_ms: i64,
    /// The market cap of every crypto asset, in dollars.
    pub total_cap: f64,
    /// The market cap of every asset but Bitcoin, in dollars.
    pub altcoin_cap: f64,
    /// Bitcoin's share of `total_cap`, in percent.
    pub btc_dominance: f64,
    /// Ether's share of `total_cap`, in percent; zero before Ether existed.
    pub eth_dominance: f64,
}

/// One index, as TradingView names it.
#[derive(Debug, Eq, PartialEq)]
pub struct CryptoCap {
    /// TradingView's ticker: `TOTAL2`. What the venue is asked for and a market is filed under.
    pub symbol: &'static str,
    pub name: &'static str,
    /// Other tickers people type for it.
    pub aliases: &'static [&'static str],
    pub unit: Unit,
    pub art: Art,
    measure: Measure,
}

const fn cap(
    symbol: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    unit: Unit,
    art: Art,
    measure: Measure,
) -> CryptoCap {
    CryptoCap {
        symbol,
        name,
        aliases,
        unit,
        art,
        measure,
    }
}

pub const CRYPTO_CAPS: [CryptoCap; 5] = [
    cap(
        "TOTAL",
        "Crypto Total Market Cap",
        &["TOTALCAP"],
        Unit::Dollars,
        Art::Mark("T"),
        Measure::Total,
    ),
    cap(
        "TOTAL2",
        "Crypto Total Market Cap Excluding BTC",
        &[],
        Unit::Dollars,
        Art::Mark("T2"),
        Measure::Altcoins,
    ),
    cap(
        "TOTAL3",
        "Crypto Total Market Cap Excluding BTC and ETH",
        &[],
        Unit::Dollars,
        Art::Mark("T3"),
        Measure::OtherAltcoins,
    ),
    cap(
        "BTC.D",
        "Bitcoin Dominance",
        &["BTCD"],
        Unit::Percent,
        Art::Coin("BTC"),
        Measure::BitcoinShare,
    ),
    cap(
        "ETH.D",
        "Ethereum Dominance",
        &["ETHD"],
        Unit::Percent,
        Art::Coin("ETH"),
        Measure::EtherShare,
    ),
];

/// The index `text` names by its ticker or one of its other tickers, in any case.
pub fn find(text: &str) -> Option<&'static CryptoCap> {
    let text = text.trim();
    CRYPTO_CAPS.iter().find(|cap| {
        cap.symbol.eq_ignore_ascii_case(text)
            || cap
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(text))
    })
}

impl CryptoCap {
    /// Whether `needle` (as [`normalize`] writes text) is a ticker of this index.
    pub fn is_ticker(&self, needle: &str) -> bool {
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker) == needle)
    }

    /// Whether a search for `needle` (as [`normalize`] writes text) finds this index: the start of
    /// one of its tickers or of its name, or, from three characters, any part of its name.
    fn is_found_by(&self, needle: &str) -> bool {
        let name = normalize(self.name);
        std::iter::once(self.symbol)
            .chain(self.aliases.iter().copied())
            .any(|ticker| normalize(ticker).starts_with(needle))
            || name.starts_with(needle)
            || (needle.len() >= 3 && name.contains(needle))
    }

    /// The index at `reading`: dollars, or a percent for a dominance.
    pub fn value(&self, reading: &Reading) -> f64 {
        match self.measure {
            Measure::Total => reading.total_cap,
            Measure::Altcoins => reading.altcoin_cap,
            Measure::OtherAltcoins => {
                reading.total_cap * (1.0 - (reading.btc_dominance + reading.eth_dominance) / 100.0)
            }
            Measure::BitcoinShare => reading.btc_dominance,
            Measure::EtherShare => reading.eth_dominance,
        }
    }

    /// The readings as the `(time, value)` samples candles are folded from.
    pub fn samples(&self, readings: &[Reading]) -> Vec<(i64, f64)> {
        readings
            .iter()
            .map(|reading| (reading.time_ms, self.value(reading)))
            .collect()
    }
}

/// The indices a search for `query` finds, in the list's order.
pub fn matching(query: &str) -> impl Iterator<Item = &'static CryptoCap> {
    let needle = normalize(query);
    CRYPTO_CAPS
        .iter()
        .filter(move |cap| !needle.is_empty() && cap.is_found_by(&needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reading from CoinMarketCap on 2026-11-21 07:10 UTC.
    const READING: Reading = Reading {
        time_ms: 1_795_245_000_000,
        total_cap: 2_002_891_524_988.97,
        altcoin_cap: 831_413_723_206.62,
        btc_dominance: 58.4893,
        eth_dominance: 9.9848,
    };

    fn value(symbol: &str, reading: &Reading) -> f64 {
        find(symbol).unwrap().value(reading)
    }

    fn found(query: &str) -> Vec<&'static str> {
        matching(query).map(|cap| cap.symbol).collect()
    }

    #[test]
    fn the_five_indices_are_derived_from_one_reading() {
        assert!((value("TOTAL", &READING) - 2_002_891_524_988.97).abs() < 1e-3);
        assert!((value("TOTAL2", &READING) - 831_413_723_206.62).abs() < 1e-3);
        assert!((value("BTC.D", &READING) - 58.4893).abs() < 1e-12);
        assert!((value("ETH.D", &READING) - 9.9848).abs() < 1e-12);
        // 2,002.89 bn without Bitcoin's 58.4893 % and Ether's 9.9848 %.
        assert!((value("TOTAL3", &READING) / 1e9 - 631.43).abs() < 0.01);
    }

    #[test]
    fn the_altcoin_cap_is_the_total_without_bitcoins_share() {
        let without_bitcoin = READING.total_cap * (1.0 - READING.btc_dominance / 100.0);
        assert!((without_bitcoin / READING.altcoin_cap - 1.0).abs() < 1e-5);
    }

    #[test]
    fn each_cap_is_larger_than_the_next() {
        let [total, total2, total3] = ["TOTAL", "TOTAL2", "TOTAL3"].map(|s| value(s, &READING));
        assert!(total > total2 && total2 > total3 && total3 > 0.0);
    }

    #[test]
    fn before_ether_existed_the_third_index_is_the_second() {
        let early = Reading {
            eth_dominance: 0.0,
            ..READING
        };
        let gap = value("TOTAL3", &early) / value("TOTAL2", &early) - 1.0;
        assert!(gap.abs() < 1e-5);
    }

    #[test]
    fn a_dominance_wears_its_coin_and_a_cap_a_mark_of_its_own() {
        for cap in &CRYPTO_CAPS {
            match cap.art {
                Art::Coin(coin) => {
                    assert_eq!(cap.unit, Unit::Percent, "{}", cap.symbol);
                    assert_eq!(cap.symbol, format!("{coin}.D"));
                }
                Art::Mark(text) => {
                    assert_eq!(cap.unit, Unit::Dollars, "{}", cap.symbol);
                    assert!(text.chars().count() <= 2, "{text}");
                }
            }
        }
    }

    #[test]
    fn caps_are_dollars_and_dominances_a_percent() {
        for cap in &CRYPTO_CAPS {
            let percent = cap.symbol.ends_with(".D");
            assert_eq!(cap.unit == Unit::Percent, percent, "{}", cap.symbol);
        }
    }

    #[test]
    fn a_ticker_or_an_alias_names_its_index_in_any_case() {
        for cap in &CRYPTO_CAPS {
            assert_eq!(find(cap.symbol), Some(cap));
            assert_eq!(find(&cap.symbol.to_lowercase()), Some(cap));
        }
        assert_eq!(find(" btc.d ").map(|cap| cap.symbol), Some("BTC.D"));
        assert_eq!(find("btcd").map(|cap| cap.symbol), Some("BTC.D"));
        assert_eq!(find("TOTAL4"), None);
        assert_eq!(find("BTC"), None);
        assert_eq!(find("cmc.fear_and_greed_latest"), None);
    }

    #[test]
    fn an_index_is_found_by_its_ticker_and_by_its_name() {
        assert_eq!(found("total"), ["TOTAL", "TOTAL2", "TOTAL3"]);
        assert_eq!(found("total2"), ["TOTAL2"]);
        assert_eq!(found("btc.d"), ["BTC.D"]);
        assert_eq!(found("dominance"), ["BTC.D", "ETH.D"]);
        assert_eq!(found("ethereum dominance"), ["ETH.D"]);
        assert_eq!(found("market cap").len(), 3);
        assert!(found("").is_empty());
        assert!(found("AAPL").is_empty());
    }

    #[test]
    fn a_ticker_is_told_from_a_name() {
        let total = find("TOTAL").unwrap();
        assert!(total.is_ticker("TOTAL") && total.is_ticker("TOTALCAP"));
        assert!(!total.is_ticker("TOTA") && !total.is_ticker("TOTAL2"));
        assert!(find("BTC.D").unwrap().is_ticker("BTCD"));
    }

    #[test]
    fn samples_keep_the_reading_times() {
        let later = Reading {
            time_ms: READING.time_ms + 300_000,
            ..READING
        };
        let samples = find("BTC.D").unwrap().samples(&[READING, later]);
        assert_eq!(
            samples,
            vec![(READING.time_ms, 58.4893), (later.time_ms, 58.4893)]
        );
    }
}
