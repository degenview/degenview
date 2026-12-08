//! The crypto market-cap indices TradingView lists under `CRYPTOCAP`: `TOTAL`, `TOTAL2`, `TOTAL3`,
//! `BTC.D`, `ETH.D` and `USDT.D`. A fixed list, so that every answer about one (its name, its unit,
//! whether it is a market at all) comes from the symbol alone, with no request.
//!
//! Each is a figure derived from one reading of the whole crypto market, which the venue
//! (`degenview-market`'s `crypto_cap`) downloads from CoinMarketCap's website data; Tether's
//! dominance also needs Tether's own market cap, which that data has apart ([`TetherCap`]). Market
//! caps are in US dollars as the reading has them, dominances are a percent.

use super::search_text::{finds_entry, normalize};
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
    /// Tether's cap as a share of the whole: the global reading has no figure of it.
    TetherShare,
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
    /// Tether's market cap in dollars when this reading was made, where it was asked for
    /// ([`with_tether`]); the global history does not say.
    #[serde(default)]
    pub tether_cap: Option<f64>,
}

/// How many coins TradingView's `TOTAL` counts: the top 125 of its Crypto Coins Screener (its
/// support article 43000550480). Wrapped, staked and bridged tokens are not among them, and the
/// whole market is more than they are: CoinMarketCap's own figure is some 1.2 % above.
pub const COUNTED_COINS: usize = 125;

/// CoinMarketCap's ids of the coins the indices are made of.
pub const BITCOIN_ID: u64 = 1;
pub const ETHER_ID: u64 = 1027;
pub const TETHER_ID: u64 = 825;

/// What TradingView counts at one moment, read from CoinMarketCap's listing of coins by market
/// cap: the top [`COUNTED_COINS`] and the three coins an index is split by. The history is the
/// whole market's ([`Reading`]); this is how much of it TradingView counts ([`Self::scale`]), and
/// the newest figures of the indices as the definition gives them ([`Self::reading`]).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Composition {
    /// When the listing was read.
    pub time_ms: i64,
    /// The market cap of the counted coins together, in dollars.
    pub counted_cap: f64,
    pub bitcoin_cap: f64,
    pub ether_cap: f64,
    /// `None` where the listing has no Tether.
    pub tether_cap: Option<f64>,
    /// The whole market's cap asked for at the same moment, in dollars.
    pub global_cap: f64,
}

impl Composition {
    /// The composition of a listing of `(id, market cap)` read at `time_ms`, with the whole
    /// market's cap `global_cap` at the same moment: the [`COUNTED_COINS`] coins of the greatest
    /// cap, whatever order the listing came in and whatever rank it gives them; a coin with no
    /// cap (none, zero, not a number) is not counted. `None` where a figure it needs is missing:
    /// fewer coins with a cap than are counted, no Bitcoin or no Ether among them, or a whole
    /// market of nothing; a sum of fewer coins would silently be another definition.
    pub fn from_listing(time_ms: i64, global_cap: f64, coins: &[(u64, f64)]) -> Option<Self> {
        let mut capped: Vec<(u64, f64)> = coins
            .iter()
            .copied()
            .filter(|(_, cap)| cap.is_finite() && *cap > 0.0)
            .collect();
        if capped.len() < COUNTED_COINS || !(global_cap.is_finite() && global_cap > 0.0) {
            return None;
        }
        let cap_of = |id: u64| {
            capped
                .iter()
                .find(|(coin, _)| *coin == id)
                .map(|(_, cap)| *cap)
        };
        let (bitcoin_cap, ether_cap, tether_cap) =
            (cap_of(BITCOIN_ID)?, cap_of(ETHER_ID)?, cap_of(TETHER_ID));
        capped.sort_by(|a, b| b.1.total_cmp(&a.1));
        Some(Self {
            time_ms,
            counted_cap: capped[..COUNTED_COINS].iter().map(|(_, cap)| cap).sum(),
            bitcoin_cap,
            ether_cap,
            tether_cap,
            global_cap,
        })
    }

    /// The part of the whole market's history TradingView counts: the counted coins' cap over
    /// the whole market's at the same moment (0.9876 on 2026-12-08). `None` where it is not a
    /// share.
    pub fn scale(&self) -> Option<f64> {
        let scale = self.counted_cap / self.global_cap;
        (scale.is_finite() && scale > 0.0).then_some(scale)
    }

    /// The newest reading, as the definition gives it: the counted coins' cap, the dominances as
    /// each coin's share of it. It is in the units [`Reading::counted`] makes of the history, so
    /// the two join without a step.
    pub fn reading(&self) -> Reading {
        Reading {
            time_ms: self.time_ms,
            total_cap: self.counted_cap,
            altcoin_cap: self.counted_cap - self.bitcoin_cap,
            btc_dominance: self.bitcoin_cap / self.counted_cap * 100.0,
            eth_dominance: self.ether_cap / self.counted_cap * 100.0,
            tether_cap: self.tether_cap,
        }
    }
}

impl Reading {
    /// This reading of the whole market as TradingView counts it, `scale` ([`Composition::scale`])
    /// of it: `TOTAL = global × scale`, `TOTAL2 = global × (scale − BTC.D)` and `TOTAL3 = global ×
    /// (scale − BTC.D − ETH.D)` with the dominances as the whole market had them, and each
    /// dominance over the counted cap, so it is the share divided by `scale`. Tether's cap is its
    /// own, so its dominance divides it by the scaled total. The one place the history becomes
    /// TradingView's figures.
    pub fn counted(&self, scale: f64) -> Self {
        let total_cap = self.total_cap * scale;
        Self {
            total_cap,
            altcoin_cap: self.total_cap * (scale - self.btc_dominance / 100.0),
            btc_dominance: self.btc_dominance / scale,
            eth_dominance: self.eth_dominance / scale,
            ..*self
        }
    }
}

/// Tether's market cap at one instant, from the history of the coin itself.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct TetherCap {
    pub time_ms: i64,
    /// In dollars.
    pub market_cap: f64,
}

/// `readings` (oldest first) with the cap of Tether each is made at: the newest hourly point at
/// or before its time where there is one, else the newest daily point (both oldest first), so the
/// finest series that covers a reading says its cap and a reading is paired the same way wherever
/// it is read. Tether's cap moves slowly, so a reading between two points holds the earlier. A
/// reading before the first point of both has none to hold and is left out.
pub fn with_tether(
    readings: &[Reading],
    hourly: &[TetherCap],
    daily: &[TetherCap],
) -> Vec<Reading> {
    let held_by = |caps: &[TetherCap]| {
        let mut held = None;
        let mut next = caps.iter().peekable();
        // The cap at or before each reading, in the readings' own order.
        readings
            .iter()
            .map(|reading| {
                while let Some(cap) = next.next_if(|cap| cap.time_ms <= reading.time_ms) {
                    held = Some(cap.market_cap);
                }
                held
            })
            .collect::<Vec<_>>()
    };
    let (hourly, daily) = (held_by(hourly), held_by(daily));
    readings
        .iter()
        .zip(hourly.into_iter().zip(daily))
        .filter_map(|(reading, (hourly, daily))| {
            hourly.or(daily).map(|market_cap| Reading {
                tether_cap: Some(market_cap),
                ..*reading
            })
        })
        .collect()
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

pub const CRYPTO_CAPS: [CryptoCap; 6] = [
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
    cap(
        "USDT.D",
        "Tether Dominance",
        &["USDTD"],
        Unit::Percent,
        Art::Coin("USDT"),
        Measure::TetherShare,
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
    /// one of its tickers or of its name, or, from three characters, the start of a later word of
    /// its name (and the words after it, so `market cap` finds the caps): never the middle of one,
    /// so `eth` is Ether's and not Tether's.
    pub fn is_found_by(&self, needle: &str) -> bool {
        finds_entry(
            std::iter::once(self.symbol).chain(self.aliases.iter().copied()),
            self.name,
            needle,
        )
    }

    /// Whether the readings need Tether's own market cap ([`with_tether`]) before this index can
    /// be read out of them.
    pub fn needs_tether(&self) -> bool {
        self.measure == Measure::TetherShare
    }

    /// The index at `reading`: dollars, or a percent for a dominance. `None` where the reading
    /// lacks what it is made of (Tether's cap, or a whole market of nothing).
    pub fn value(&self, reading: &Reading) -> Option<f64> {
        Some(match self.measure {
            Measure::Total => reading.total_cap,
            Measure::Altcoins => reading.altcoin_cap,
            Measure::OtherAltcoins => {
                reading.total_cap * (1.0 - (reading.btc_dominance + reading.eth_dominance) / 100.0)
            }
            Measure::BitcoinShare => reading.btc_dominance,
            Measure::EtherShare => reading.eth_dominance,
            Measure::TetherShare => {
                let tether = reading.tether_cap?;
                (reading.total_cap > 0.0).then_some(tether / reading.total_cap * 100.0)?
            }
        })
    }

    /// The readings as the `(time, value)` samples candles are folded from; a reading that has no
    /// value is left out.
    pub fn samples(&self, readings: &[Reading]) -> Vec<(i64, f64)> {
        readings
            .iter()
            .filter_map(|reading| Some((reading.time_ms, self.value(reading)?)))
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
        tether_cap: None,
    };

    fn value(symbol: &str, reading: &Reading) -> f64 {
        find(symbol).unwrap().value(reading).unwrap()
    }

    fn found(query: &str) -> Vec<&'static str> {
        matching(query).map(|cap| cap.symbol).collect()
    }

    #[test]
    fn the_indices_are_derived_from_one_reading() {
        assert!((value("TOTAL", &READING) - 2_002_891_524_988.97).abs() < 1e-3);
        assert!((value("TOTAL2", &READING) - 831_413_723_206.62).abs() < 1e-3);
        assert!((value("BTC.D", &READING) - 58.4893).abs() < 1e-12);
        assert!((value("ETH.D", &READING) - 9.9848).abs() < 1e-12);
        // 2,002.89 bn without Bitcoin's 58.4893 % and Ether's 9.9848 %.
        assert!((value("TOTAL3", &READING) / 1e9 - 631.43).abs() < 0.01);
    }

    /// A listing of `count` coins: Bitcoin, Ether, Tether, and others each a dollar less than the
    /// one before, from a billion.
    fn listing(count: u64) -> Vec<(u64, f64)> {
        let mut coins = vec![(BITCOIN_ID, 950e9), (ETHER_ID, 170e9), (TETHER_ID, 160e9)];
        coins.extend((0..count).map(|index| (10_000 + index, 1e9 - index as f64)));
        coins
    }

    #[test]
    fn the_composition_counts_the_125_coins_of_the_greatest_cap_in_any_order() {
        let mut coins = listing(200);
        // The listing's own rank is no matter, nor its order, nor a coin with no cap.
        coins.reverse();
        coins.push((77, 0.0));
        coins.push((78, f64::NAN));
        let composition = Composition::from_listing(1_000, 1.75e12, &coins).unwrap();
        // 122 coins of a billion less their index, with the three big ones.
        let others: f64 = (0..122).map(|index| 1e9 - f64::from(index)).sum();
        assert!((composition.counted_cap - (950e9 + 170e9 + 160e9 + others)).abs() < 1.0);
        assert_eq!(composition.bitcoin_cap, 950e9);
        assert_eq!(composition.ether_cap, 170e9);
        assert_eq!(composition.tether_cap, Some(160e9));
        assert_eq!(composition.time_ms, 1_000);
        // The 126th coin is not counted.
        let mut one_more = listing(200);
        one_more.push((5, 5e9));
        let bigger = Composition::from_listing(1_000, 1.75e12, &one_more).unwrap();
        assert!(bigger.counted_cap > composition.counted_cap);
    }

    #[test]
    fn a_listing_that_cannot_make_the_definition_is_no_composition() {
        // Fewer than 125 coins with a cap: a sum of fewer would be another definition.
        assert_eq!(Composition::from_listing(0, 1e12, &listing(121)), None);
        assert!(Composition::from_listing(0, 1e12, &listing(122)).is_some());
        let without = |id: u64| {
            listing(200)
                .into_iter()
                .filter(|(coin, _)| *coin != id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            Composition::from_listing(0, 1e12, &without(BITCOIN_ID)),
            None
        );
        assert_eq!(Composition::from_listing(0, 1e12, &without(ETHER_ID)), None);
        // Tether is only the dominance's.
        let no_tether = Composition::from_listing(0, 1e12, &without(TETHER_ID)).unwrap();
        assert_eq!(no_tether.tether_cap, None);
        for global in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Composition::from_listing(0, global, &listing(200)), None);
        }
    }

    /// 2026-12-08: the top 125 summed to 1.702379T, the whole market to 1.723819T.
    const MOMENT: Composition = Composition {
        time_ms: 1_000,
        counted_cap: 1_702_378_845_374.0,
        bitcoin_cap: 948_522_028_026.55,
        ether_cap: 175_700_000_000.0,
        tether_cap: Some(171_800_000_000.0),
        global_cap: 1_723_818_635_912.42,
    };

    #[test]
    fn the_history_is_scaled_to_the_coins_counted_and_joins_the_newest_without_a_step() {
        let scale = MOMENT.scale().unwrap();
        assert!((scale - 0.987_56).abs() < 1e-4);
        // The history's reading at that moment, as the whole market had it.
        let whole = Reading {
            time_ms: 900,
            total_cap: MOMENT.global_cap,
            altcoin_cap: MOMENT.global_cap * (1.0 - 0.553_134_47),
            btc_dominance: 55.313_447,
            eth_dominance: 10.253_71,
            tether_cap: MOMENT.tether_cap,
        };
        let counted = whole.counted(scale);
        let newest = MOMENT.reading();
        let near = |symbol: &str, tolerance: f64| {
            let cap = find(symbol).unwrap();
            let (a, b) = (cap.value(&counted).unwrap(), cap.value(&newest).unwrap());
            // The dominances of the history and of the listing are of different moments, so a
            // tolerance; the totals are the same by construction.
            assert!(
                (a - b).abs() <= tolerance * b.abs(),
                "{symbol}: {a} against {b}"
            );
        };
        near("TOTAL", 1e-12);
        near("TOTAL2", 0.01);
        near("TOTAL3", 0.02);
        near("BTC.D", 0.01);
        near("ETH.D", 0.01);
        near("USDT.D", 0.01);
        // The definition, exactly: global × scale, × (scale − BTC.D), × (scale − BTC.D − ETH.D).
        let value = |symbol| find(symbol).unwrap().value(&counted).unwrap();
        let global = MOMENT.global_cap;
        assert!((value("TOTAL") - global * scale).abs() < 1e-3);
        assert!((value("TOTAL2") - global * (scale - 0.553_134_47)).abs() < 1.0);
        assert!((value("TOTAL3") - global * (scale - 0.553_134_47 - 0.102_537_1)).abs() < 1.0);
        assert!((value("BTC.D") - 55.313_447 / scale).abs() < 1e-9);
        assert!((value("ETH.D") - 10.253_71 / scale).abs() < 1e-9);
        assert!((value("USDT.D") - 171.8e9 / (global * scale) * 100.0).abs() < 1e-9);
    }

    #[test]
    fn the_newest_reading_is_the_listings_sum_less_the_coins_the_index_leaves_out() {
        let newest = MOMENT.reading();
        let value = |symbol| find(symbol).unwrap().value(&newest).unwrap();
        assert_eq!(value("TOTAL"), MOMENT.counted_cap);
        assert!((value("TOTAL2") - (MOMENT.counted_cap - MOMENT.bitcoin_cap)).abs() < 1e-3);
        assert!(
            (value("TOTAL3") - (MOMENT.counted_cap - MOMENT.bitcoin_cap - MOMENT.ether_cap)).abs()
                < 1e-3
        );
        assert!((value("BTC.D") - MOMENT.bitcoin_cap / MOMENT.counted_cap * 100.0).abs() < 1e-9);
        assert!((value("ETH.D") - MOMENT.ether_cap / MOMENT.counted_cap * 100.0).abs() < 1e-9);
        assert!((value("USDT.D") - 171.8e9 / MOMENT.counted_cap * 100.0).abs() < 1e-9);
        assert_eq!(newest.time_ms, 1_000);
        // Without Tether in the listing, its dominance has no newest figure.
        let none = Composition {
            tether_cap: None,
            ..MOMENT
        };
        assert_eq!(find("USDT.D").unwrap().value(&none.reading()), None);
    }

    fn cap_at(time_ms: i64, market_cap: f64) -> TetherCap {
        TetherCap {
            time_ms,
            market_cap,
        }
    }

    #[test]
    fn tethers_dominance_is_its_cap_over_the_whole_markets() {
        let usdt = find("USDT.D").unwrap();
        assert!(usdt.needs_tether());
        assert!(CRYPTO_CAPS.iter().filter(|cap| cap.needs_tether()).count() == 1);
        // A reading with no cap of Tether's has no dominance of it.
        assert_eq!(usdt.value(&READING), None);
        let held = Reading {
            tether_cap: Some(160e9),
            ..READING
        };
        assert!((usdt.value(&held).unwrap() - 160e9 / 2_002_891_524_988.97 * 100.0).abs() < 1e-9);
        let empty = Reading {
            total_cap: 0.0,
            ..held
        };
        assert_eq!(usdt.value(&empty), None);
        assert_eq!(usdt.samples(&[READING, held]).len(), 1);
    }

    #[test]
    fn a_reading_holds_the_newest_cap_of_tether_at_or_before_it() {
        let at = |time_ms| Reading { time_ms, ..READING };
        let readings = [
            at(900),
            at(1_000),
            at(1_500),
            at(2_000),
            at(2_999),
            at(3_000),
        ];
        let caps = [
            cap_at(1_000, 10.0),
            cap_at(2_000, 20.0),
            cap_at(3_000, 30.0),
        ];
        let held: Vec<(i64, Option<f64>)> = with_tether(&readings, &caps, &[])
            .iter()
            .map(|reading| (reading.time_ms, reading.tether_cap))
            .collect();
        assert_eq!(
            held,
            [
                // 900 is before the first cap: nothing to hold, so it is left out.
                (1_000, Some(10.0)),
                (1_500, Some(10.0)),
                (2_000, Some(20.0)),
                (2_999, Some(20.0)),
                (3_000, Some(30.0)),
            ]
        );
    }

    #[test]
    fn the_hourly_cap_is_held_where_there_is_one_and_the_daily_before_it() {
        let at = |time_ms| Reading { time_ms, ..READING };
        let readings = [at(500), at(1_500), at(2_500), at(3_500)];
        let hourly = [cap_at(2_000, 20.0), cap_at(3_000, 30.0)];
        let daily = [cap_at(0, 1.0), cap_at(1_000, 2.0)];
        let held: Vec<Option<f64>> = with_tether(&readings, &hourly, &daily)
            .iter()
            .map(|reading| reading.tether_cap)
            .collect();
        // Before the first hourly point the daily one is held, after it the hourly one is, though
        // a daily point is newer than the hourly one it could be (1,000 against none).
        assert_eq!(held, [Some(1.0), Some(2.0), Some(20.0), Some(30.0)]);
    }

    #[test]
    fn with_no_caps_there_is_no_reading_and_the_rest_of_a_reading_is_kept() {
        assert!(with_tether(&[READING], &[], &[]).is_empty());
        assert!(with_tether(&[], &[cap_at(0, 1.0)], &[cap_at(0, 1.0)]).is_empty());
        let held = with_tether(&[READING], &[cap_at(READING.time_ms - 1, 5.0)], &[]);
        assert_eq!(
            held,
            [Reading {
                tether_cap: Some(5.0),
                ..READING
            }]
        );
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
        assert_eq!(found("dominance"), ["BTC.D", "ETH.D", "USDT.D"]);
        assert_eq!(found("tether"), ["USDT.D"]);
        assert_eq!(found("excluding btc and eth"), ["TOTAL3"]);
        assert_eq!(found("ethereum dominance"), ["ETH.D"]);
        assert_eq!(found("market cap").len(), 3);
        assert!(found("").is_empty());
        assert!(found("AAPL").is_empty());
    }

    #[test]
    fn a_name_is_searched_by_the_start_of_its_words_and_never_the_inside_of_one() {
        // `eth` begins Ether's name and a word of Total3's, and is in the middle of Tether's.
        assert_eq!(found("eth"), ["TOTAL3", "ETH.D"]);
        assert_eq!(found("ethereum"), ["ETH.D"]);
        assert_eq!(found("teth"), ["USDT.D"]);
        assert!(!found("ether").contains(&"USDT.D"));
        // A word of the name, from three letters; the middle of a word is no word.
        assert_eq!(found("dom"), ["BTC.D", "ETH.D", "USDT.D"]);
        assert!(found("inance").is_empty() && found("tal").is_empty());
        assert!(found("cap").len() == 3 && found("xcl").is_empty());
        // Two letters begin a name or a ticker only.
        assert_eq!(found("to"), ["TOTAL", "TOTAL2", "TOTAL3"]);
        assert!(found("mi").is_empty());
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
