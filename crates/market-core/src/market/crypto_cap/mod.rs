//! The crypto market-cap indices TradingView lists under `CRYPTOCAP`: `TOTAL`, `TOTAL2`, `TOTAL3`,
//! `BTC.D`, `ETH.D`, `USDT.D`, `OTHERS` and `OTHERS.D`. A fixed list, so that every answer about one (its name, its unit,
//! whether it is a market at all) comes from the symbol alone, with no request.
//!
//! Each is a figure derived from one reading of the whole crypto market, which the venue
//! (`degenview-market`'s `crypto_cap`) downloads from CoinMarketCap's website data; Tether's
//! dominance also needs Tether's own market cap, which that data has apart ([`CoinCap`]), and
//! `OTHERS` the caps of the biggest coins it leaves out ([`others`]). Market
//! caps are in US dollars as the reading has them, dominances are a percent.

mod history;
mod narrow;
mod others;
mod past;

pub use history::{History, Month, TRADINGVIEW};
pub use narrow::{NARROW, Narrow};
pub use past::{PAST_SHARES, PastShares};

pub use others::{
    Coin, HELD_FOR_MS, STETH_SLOT_FROM_MS, altcoin_shares, excluded_coins, lacks_ether, leaders,
    shares, with_ether, with_others,
};

use super::search_text::{finds_entry, normalize};
use serde::{Deserialize, Serialize};

/// How far apart the finest readings are, in milliseconds: five minutes. A candle is made of
/// them, so a length is served when it is a whole number of them (the coarser spacings the venue
/// asks for divide into it).
pub const FINEST_SPACING_MS: i64 = 300_000;

/// The decimal places a percent is quoted in: TradingView writes `58.49`.
pub const PERCENT_DECIMALS: u8 = 2;

/// 2017-07-01, where TradingView's `ETH.D` begins: what is split by Ether is not charted before.
const DETAILED_SINCE_MS: i64 = 1_498_867_200_000;

/// The least Ether leaves of what is beside Bitcoin, as a part of it.
const ALTS_KEPT: f64 = 0.1;

/// What an index is measured in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unit {
    /// US dollars: a market cap.
    Dollars,
    /// A percent: a share of the whole market.
    Percent,
}

/// The part of the market an icon lights: the same wheel for every index, cut into Bitcoin,
/// Ether, the rest of the ten biggest and all the others.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wheel {
    /// Every slice.
    Total,
    /// All but Bitcoin's.
    Altcoins,
    /// All but Bitcoin's and Ether's.
    OtherAltcoins,
    /// The others' alone.
    Others,
    /// The others' alone, as a share: with a percent sign.
    OthersShare,
}

impl Wheel {
    /// Which of the four slices are lit: Bitcoin, Ether, the rest of the ten, the others.
    pub const fn lit(self) -> [bool; 4] {
        match self {
            Self::Total => [true; 4],
            Self::Altcoins => [false, true, true, true],
            Self::OtherAltcoins => [false, false, true, true],
            Self::Others | Self::OthersShare => [false, false, false, true],
        }
    }
}

/// What stands for an index where a logo goes. No company or coin stands behind a market cap; a
/// dominance is a share of one coin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Art {
    /// The market as a wheel ([`emblem`](super::emblem)).
    Mark(Wheel),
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
    /// Every asset but the biggest ten ([`others`]), in dollars.
    Others,
    /// The same as a share of the whole.
    OthersShare,
}

/// What a reading needs besides the global history before an index can be read out of it. It is
/// all the filling of readings depends on, so two indices that need the same share the readings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Needs {
    /// Ether's share, so the history's hole in it has to be filled ([`with_ether`]).
    pub ether: bool,
    /// Coins whose caps have to be read.
    pub coins: Option<Coins>,
}

/// Coins read besides the global history.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coins {
    /// Tether's own market cap ([`with_tether`]).
    Tether,
    /// The caps of the coins `OTHERS` leaves out ([`with_others`]).
    Leaders,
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
    /// The share of `total_cap`, in percent, of the coins `OTHERS` leaves out besides Bitcoin and
    /// Ether, where it was asked for ([`with_others`]).
    #[serde(default)]
    pub leaders_share: Option<f64>,
}

/// How many coins TradingView's `TOTAL` counts: the top 125 of its Crypto Coins Screener (its
/// support article 43000550480). Wrapped, staked and bridged tokens are not among them, and the
/// whole market is more than they are: CoinMarketCap's own figure is some 1.2 % above.
pub const COUNTED_COINS: usize = 125;

/// How near a mark of the history a snapshot has to be to be measured against it, in
/// milliseconds ([`Composition::pair`]).
pub const PAIR_WITHIN_MS: i64 = 75_000;

/// CoinMarketCap's ids of the coins the indices are made of.
pub const BITCOIN_ID: u64 = 1;
pub const ETHER_ID: u64 = 1027;
pub const TETHER_ID: u64 = 825;

/// What TradingView counts at one instant, read from CoinMarketCap's listing of coins by market
/// cap: the top [`COUNTED_COINS`] and the three coins an index is split by. The history is the
/// whole market's ([`Reading`]); this is the newest figures of the indices as the definition gives
/// them ([`Self::reading`]) and, set against the history at the same instant ([`Self::pair`]),
/// what makes the history TradingView's ([`Reading::counted`]).
///
/// The caps are one snapshot: every coin of the listing carries the same `lastUpdated`, which is
/// [`Self::time_ms`] (the listing is made every two and a half minutes or so), not the time it
/// was asked for.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Composition {
    /// The instant of the snapshot: the listing's own `lastUpdated`.
    pub time_ms: i64,
    /// The market cap of the counted coins together, in dollars.
    pub counted_cap: f64,
    pub bitcoin_cap: f64,
    pub ether_cap: f64,
    /// `None` where the listing has no Tether.
    pub tether_cap: Option<f64>,
    /// The coins `OTHERS` leaves out at this instant ([`excluded_coins`] of the greatest cap), by
    /// id; zero where there are fewer than ten.
    #[serde(default)]
    pub leader_ids: [u64; 10],
    /// Their caps together without Bitcoin's and Ether's. `None` in a composition kept by an
    /// older build.
    #[serde(default)]
    pub leaders_cap: Option<f64>,
}

impl Composition {
    /// The composition of a listing of `(id, market cap)` made at `time_ms`: the [`COUNTED_COINS`]
    /// coins of the greatest cap, whatever order the listing came in and whatever rank it gives
    /// them; a coin with no cap (none, zero, not a number) is not counted. `None` where a figure
    /// it needs is missing: fewer coins with a cap than are counted, or no Bitcoin or no Ether
    /// among them; a sum of fewer coins would silently be another definition.
    pub fn from_listing(time_ms: i64, coins: &[(u64, f64)]) -> Option<Self> {
        let mut capped: Vec<(u64, f64)> = coins
            .iter()
            .copied()
            .filter(|(_, cap)| cap.is_finite() && *cap > 0.0)
            .collect();
        if capped.len() < COUNTED_COINS {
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
        let mut leader_ids = [0; 10];
        let mut leaders_cap = 0.0;
        for (slot, (id, cap)) in leader_ids
            .iter_mut()
            .zip(capped.iter().take(excluded_coins(time_ms)))
        {
            *slot = *id;
            if *id != BITCOIN_ID && *id != ETHER_ID {
                leaders_cap += cap;
            }
        }
        Some(Self {
            time_ms,
            counted_cap: capped[..COUNTED_COINS].iter().map(|(_, cap)| cap).sum(),
            bitcoin_cap,
            ether_cap,
            tether_cap,
            leader_ids,
            leaders_cap: Some(leaders_cap),
        })
    }

    /// The newest reading, as the definition gives it: the counted coins' cap, the dominances as
    /// each coin's share of it.
    pub fn reading(&self) -> Reading {
        Reading {
            time_ms: self.time_ms,
            total_cap: self.counted_cap,
            altcoin_cap: self.counted_cap - self.bitcoin_cap,
            btc_dominance: self.bitcoin_cap / self.counted_cap * 100.0,
            eth_dominance: self.ether_cap / self.counted_cap * 100.0,
            tether_cap: self.tether_cap,
            leaders_share: self.leaders_cap.map(|cap| cap / self.counted_cap * 100.0),
        }
    }

    /// What the history has to be multiplied by to say what this snapshot says, measured at the
    /// snapshot's own instant: the history's whole market and dominances at [`Self::time_ms`],
    /// read along the line between the two readings of `readings` (oldest first, five minutes
    /// apart) on either side of it. Only a snapshot made within [`PAIR_WITHIN_MS`] of one of
    /// those readings is measured: a line between two marks is not where a market that moved
    /// two tenths of a percent in five minutes went: of 18 snapshots in 45 minutes (2026-12-08) the
    /// nine within a minute and a quarter of a mark gave a cap factor within 0.1 % (0.03 % std),
    /// all of them within 0.2 % (0.05 %). `None` for a snapshot farther from a mark, and while the history
    /// has not reached the instant (it is published a few minutes late) or has a gap there.
    ///
    /// One instant, one measurement per factor: the whole market's cap is not the figure the
    /// listing's own `dominance` is made of (that one is a few minutes older than its coins), and
    /// the history's dominances are of another basis than a coin's cap over the counted sum, so
    /// each factor is its own ratio and none is derived from another.
    pub fn pair(&self, readings: &[Reading]) -> Option<Factors> {
        let nearest = readings
            .iter()
            .map(|reading| (reading.time_ms - self.time_ms).abs())
            .min()?;
        if nearest > PAIR_WITHIN_MS {
            return None;
        }
        let at = reading_at(readings, self.time_ms)?;
        Some(self.factors_against(&at, self.time_ms))
    }

    /// An estimate of the same for when there is nothing better, the first snapshot of a profile
    /// that has measured none: along the line between the readings either side of the instant
    /// where the history has them, else against the nearest reading. As far off as the market
    /// moved in between, a few tenths of a percent. `None` for no readings.
    pub fn pair_estimate(&self, readings: &[Reading]) -> Option<Factors> {
        if let Some(at) = reading_at(readings, self.time_ms) {
            return Some(self.factors_against(&at, self.time_ms));
        }
        let nearest = readings
            .iter()
            .min_by_key(|reading| (reading.time_ms - self.time_ms).abs())?;
        Some(self.factors_against(nearest, self.time_ms))
    }

    fn factors_against(&self, history: &Reading, time_ms: i64) -> Factors {
        let share = |cap: f64| cap / self.counted_cap * 100.0;
        let ratio = |ours: f64, theirs: f64| {
            if theirs > 0.0 && ours.is_finite() {
                ours / theirs
            } else {
                1.0
            }
        };
        Factors {
            time_ms,
            total: self.counted_cap / history.total_cap,
            bitcoin: ratio(share(self.bitcoin_cap), history.btc_dominance),
            ether: ratio(share(self.ether_cap), history.eth_dominance),
        }
    }
}

/// The history at `time_ms`, along the line between the two readings on either side of it (a
/// spacing apart, so a gap or a coarser spacing is no reading); a reading at
/// `time_ms` is itself.
fn reading_at(readings: &[Reading], time_ms: i64) -> Option<Reading> {
    let after = readings.partition_point(|reading| reading.time_ms < time_ms);
    let next = readings.get(after)?;
    if next.time_ms == time_ms {
        return Some(*next);
    }
    let previous = readings.get(after.checked_sub(1)?)?;
    if next.time_ms - previous.time_ms > FINEST_SPACING_MS {
        return None;
    }
    let along = (time_ms - previous.time_ms) as f64 / (next.time_ms - previous.time_ms) as f64;
    let blend = |a: f64, b: f64| a + (b - a) * along;
    Some(Reading {
        time_ms,
        total_cap: blend(previous.total_cap, next.total_cap),
        altcoin_cap: blend(previous.altcoin_cap, next.altcoin_cap),
        btc_dominance: blend(previous.btc_dominance, next.btc_dominance),
        eth_dominance: blend(previous.eth_dominance, next.eth_dominance),
        tether_cap: None,
        leaders_share: None,
    })
}

/// What the whole market's history is multiplied by to be TradingView's, as measured at one
/// instant ([`Composition::pair`]): of the cap, and of each dominance.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Factors {
    /// The instant they were measured at: a snapshot's own.
    pub time_ms: i64,
    /// The counted coins' cap over the whole market's: 0.987 on 2026-12-08.
    pub total: f64,
    /// Bitcoin's cap over the counted cap, over the history's Bitcoin dominance: 1.008.
    pub bitcoin: f64,
    /// The same for Ether.
    pub ether: f64,
}

impl Reading {
    /// This reading of the whole market as TradingView counts it: `TOTAL = global × total`, the
    /// dominances × their factors, `TOTAL2 = TOTAL × (1 − BTC.D)` and `TOTAL3 = TOTAL × (1 − BTC.D
    /// − ETH.D)`. The factors are those of its own time: `history`'s for the past ([`Month`]),
    /// `factors` from the instant they were measured on, so that there every index is the
    /// listing's figure. Before TradingView widened its list only the altcoins are scaled
    /// ([`Narrow`]). Tether's cap is its own, so its dominance divides it by the counted total.
    /// The one place the history becomes TradingView's figures.
    pub fn counted(&self, factors: &Factors, history: &History) -> Self {
        if let Some(day) = narrow::narrow_at(history.narrow, self.time_ms) {
            return self.counted_narrowly(day);
        }
        let scale = history::scale_at(history.months, self.time_ms, factors);
        let total_cap = self.total_cap * scale.total;
        let btc_dominance = (self.btc_dominance * scale.bitcoin).min(100.0);
        // Parts of one whole: a factor read between two months may not make them more than it.
        let beside = (100.0 - btc_dominance).max(0.0);
        let eth_dominance = (self.eth_dominance * scale.ether).min(beside * (1.0 - ALTS_KEPT));
        let rest = beside - eth_dominance;
        Self {
            total_cap,
            altcoin_cap: total_cap * (1.0 - btc_dominance / 100.0),
            btc_dominance,
            eth_dominance,
            leaders_share: self
                .leaders_share
                .map(|share| (share * scale.leaders).min(rest)),
            ..*self
        }
    }

    /// Bitcoin's cap as the history has it, and `day`'s part of the altcoins beside it.
    fn counted_narrowly(&self, day: Narrow) -> Self {
        let bitcoin_cap = self.total_cap * self.btc_dominance / 100.0;
        let altcoin_cap = (self.total_cap - bitcoin_cap) * day.alts;
        let total_cap = bitcoin_cap + altcoin_cap;
        let btc_dominance = bitcoin_cap / total_cap * 100.0;
        let beside = 100.0 - btc_dominance;
        Self {
            total_cap,
            altcoin_cap,
            btc_dominance,
            eth_dominance: (self.eth_dominance * day.ether).min(beside * (1.0 - ALTS_KEPT)),
            // `OTHERS` leaves no other coin out here: TradingView's list barely had them.
            leaders_share: self.leaders_share.map(|_| 0.0),
            ..*self
        }
    }
}

/// One coin's market cap at one instant, from the history of the coin itself.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct CoinCap {
    pub time_ms: i64,
    /// In dollars.
    pub market_cap: f64,
}

/// `readings` (oldest first) with the cap of Tether each is made at: the newest hourly point at
/// or before its time where there is one, else the newest daily point (both oldest first), so the
/// finest series that covers a reading says its cap and a reading is paired the same way wherever
/// it is read. Tether's cap moves slowly, so a reading between two points holds the earlier. A
/// reading before the first point of both has none to hold and is left out.
pub fn with_tether(readings: &[Reading], hourly: &[CoinCap], daily: &[CoinCap]) -> Vec<Reading> {
    let held_by = |caps: &[CoinCap]| {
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

pub const CRYPTO_CAPS: [CryptoCap; 8] = [
    cap(
        "TOTAL",
        "Crypto Total Market Cap",
        &["TOTALCAP"],
        Unit::Dollars,
        Art::Mark(Wheel::Total),
        Measure::Total,
    ),
    cap(
        "TOTAL2",
        "Crypto Total Market Cap Excluding BTC",
        &[],
        Unit::Dollars,
        Art::Mark(Wheel::Altcoins),
        Measure::Altcoins,
    ),
    cap(
        "TOTAL3",
        "Crypto Total Market Cap Excluding BTC and ETH",
        &[],
        Unit::Dollars,
        Art::Mark(Wheel::OtherAltcoins),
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
    cap(
        "OTHERS",
        "Crypto Total Market Cap Excluding Top 10",
        &[],
        Unit::Dollars,
        Art::Mark(Wheel::Others),
        Measure::Others,
    ),
    cap(
        "OTHERS.D",
        "Others Dominance",
        &["OTHERSD"],
        Unit::Percent,
        Art::Mark(Wheel::OthersShare),
        Measure::OthersShare,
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

    /// What has to be read besides the global history for this index.
    pub fn needs(&self) -> Needs {
        Needs {
            ether: matches!(
                self.measure,
                Measure::EtherShare
                    | Measure::OtherAltcoins
                    | Measure::Others
                    | Measure::OthersShare
            ),
            coins: match self.measure {
                Measure::TetherShare => Some(Coins::Tether),
                Measure::Others | Measure::OthersShare => Some(Coins::Leaders),
                _ => None,
            },
        }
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
            Measure::Others => reading.total_cap * others_share(reading)? / 100.0,
            Measure::OthersShare => others_share(reading)?,
        })
    }

    /// The readings as the `(time, value)` samples candles are folded from; a reading that has no
    /// value is left out, and so is one before July 2017 of what is split by Ether. `TOTAL3`
    /// begins with TradingView's wider list, as it does there.
    pub fn samples(&self, readings: &[Reading]) -> Vec<(i64, f64)> {
        let since = match self.measure {
            Measure::EtherShare | Measure::Others | Measure::OthersShare => DETAILED_SINCE_MS,
            Measure::OtherAltcoins => narrow::WIDENED_MS + 1,
            _ => i64::MIN,
        };
        readings
            .iter()
            .filter(|reading| reading.time_ms >= since)
            .filter_map(|reading| Some((reading.time_ms, self.value(reading)?)))
            .collect()
    }
}

/// The share of the whole market, in percent, of everything `OTHERS` counts.
fn others_share(reading: &Reading) -> Option<f64> {
    Some(100.0 - reading.btc_dominance - reading.eth_dominance - reading.leaders_share?)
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
        leaders_share: None,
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
        let composition = Composition::from_listing(1_000, &coins).unwrap();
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
        let bigger = Composition::from_listing(1_000, &one_more).unwrap();
        assert!(bigger.counted_cap > composition.counted_cap);
    }

    #[test]
    fn a_listing_that_cannot_make_the_definition_is_no_composition() {
        // Fewer than 125 coins with a cap: a sum of fewer would be another definition.
        assert_eq!(Composition::from_listing(0, &listing(121)), None);
        assert!(Composition::from_listing(0, &listing(122)).is_some());
        let without = |id: u64| {
            listing(200)
                .into_iter()
                .filter(|(coin, _)| *coin != id)
                .collect::<Vec<_>>()
        };
        assert_eq!(Composition::from_listing(0, &without(BITCOIN_ID)), None);
        assert_eq!(Composition::from_listing(0, &without(ETHER_ID)), None);
        // Tether is only the dominance's.
        let no_tether = Composition::from_listing(0, &without(TETHER_ID)).unwrap();
        assert_eq!(no_tether.tether_cap, None);
    }

    /// 2026-12-08 16:25:02 UTC: the listing's snapshot, with the history's own readings around it
    /// (16:25 and 16:30, the whole market's, in the figures the website gives).
    const MOMENT: Composition = Composition {
        time_ms: 302_000,
        counted_cap: 1_680_090_000_000.0,
        bitcoin_cap: 927_300_000_000.0,
        ether_cap: 171_700_000_000.0,
        tether_cap: Some(171_800_000_000.0),
        leader_ids: [1, 1027, 825, 3408, 1839, 52, 5426, 1958, 32196, 0],
        leaders_cap: Some(236_000_000_000.0),
    };

    /// The whole market's history at 16:25 and 16:30 (here 300 s and 600 s), the second a tenth
    /// of a percent lower; its Bitcoin dominance of the feed's own basis, a little under the
    /// listing's cap over the counted sum.
    fn history() -> [Reading; 3] {
        let at = |time_ms: i64, total_cap: f64, btc_dominance: f64, eth_dominance: f64| Reading {
            time_ms,
            total_cap,
            altcoin_cap: total_cap * (1.0 - btc_dominance / 100.0),
            btc_dominance,
            eth_dominance,
            tether_cap: MOMENT.tether_cap,
            leaders_share: Some(MOMENT.leaders_cap.unwrap() / total_cap * 100.0),
        };
        [
            at(0, 1_695_000_000_000.0, 55.07, 10.12),
            at(300_000, 1_694_630_000_000.0, 55.0777, 10.1),
            at(600_000, 1_692_900_000_000.0, 55.09, 10.09),
        ]
    }

    #[test]
    fn what_is_split_by_ether_is_not_charted_before_tradingview_has_it() {
        let reading = |time_ms: i64| Reading {
            time_ms,
            total_cap: 1e11,
            altcoin_cap: 1e10,
            btc_dominance: 90.0,
            eth_dominance: 15.0,
            tether_cap: None,
            leaders_share: Some(5.0),
        };
        let counted = reading(DETAILED_SINCE_MS).counted(
            &Factors {
                time_ms: 0,
                total: 1.0,
                bitcoin: 1.0,
                ether: 1.0,
            },
            &History::default(),
        );
        assert!((counted.eth_dominance - 9.0).abs() < 1e-9);
        assert!((counted.leaders_share.unwrap() - 1.0).abs() < 1e-9);
        let readings = [reading(DETAILED_SINCE_MS - 1), reading(DETAILED_SINCE_MS)];
        let count = |symbol| find(symbol).unwrap().samples(&readings).len();
        for symbol in ["ETH.D", "OTHERS", "OTHERS.D"] {
            assert_eq!(count(symbol), 1, "{symbol}");
        }
        assert_eq!(count("TOTAL2"), 2);
        let readings = [reading(narrow::WIDENED_MS), reading(narrow::WIDENED_MS + 1)];
        let total3 = find("TOTAL3").unwrap().samples(&readings);
        assert_eq!(total3.len(), 1);
    }

    #[test]
    fn before_the_wider_list_only_the_altcoins_are_scaled() {
        let factors = Factors {
            time_ms: 0,
            total: 0.5,
            bitcoin: 1.2,
            ether: 1.0,
        };
        let history = History {
            narrow: &[Narrow {
                day: 100,
                alts: 0.25,
                ether: 0.5,
            }],
            months: &[],
        };
        let reading = Reading {
            time_ms: 0,
            total_cap: 100.0,
            altcoin_cap: 20.0,
            btc_dominance: 80.0,
            eth_dominance: 6.0,
            tether_cap: None,
            leaders_share: Some(5.0),
        };
        let counted = reading.counted(&factors, &history);
        // Bitcoin's 80 as it is, and a quarter of the other 20.
        assert!((counted.total_cap - 85.0).abs() < 1e-9);
        assert!((counted.altcoin_cap - 5.0).abs() < 1e-9);
        assert!((counted.btc_dominance - 80.0 / 85.0 * 100.0).abs() < 1e-9);
        assert!((counted.eth_dominance - 3.0).abs() < 1e-9);
        assert_eq!(counted.leaders_share, Some(0.0));
    }

    #[test]
    fn the_history_meets_the_snapshot_at_its_own_instant_and_every_index_is_the_snapshots() {
        let readings = history();
        let factors = MOMENT
            .pair(&readings)
            .expect("the history has reached the instant");
        assert_eq!(factors.time_ms, 302_000);
        // The whole market is read along the line between the marks either side of 302 s.
        let along = 2.0 / 300.0;
        let total = 1_694_630_000_000.0 + (1_692_900_000_000.0 - 1_694_630_000_000.0) * along;
        let btc = 55.0777 + (55.09 - 55.0777) * along;
        let history_at = Reading {
            time_ms: 302_000,
            total_cap: total,
            altcoin_cap: 0.0,
            btc_dominance: btc,
            eth_dominance: 10.1 + (10.09 - 10.1) * along,
            tether_cap: MOMENT.tether_cap,
            leaders_share: Some(MOMENT.leaders_cap.unwrap() / total * 100.0),
        };
        let counted = history_at.counted(&factors, &History::default());
        let newest = MOMENT.reading();
        for symbol in CRYPTO_CAPS.map(|cap| cap.symbol) {
            let cap = find(symbol).unwrap();
            let (a, b) = (cap.value(&counted).unwrap(), cap.value(&newest).unwrap());
            assert!((a - b).abs() <= 1e-9 * b.abs(), "{symbol}: {a} against {b}");
        }
        assert!((factors.total - 1_680_090.0 / total * 1e6).abs() < 1e-9);
        assert!((factors.bitcoin - 927.3 / 1_680.09 * 100.0 / btc).abs() < 1e-9);
        assert!(
            factors.bitcoin > 1.0,
            "the feed's dominance is the lower basis"
        );
    }

    #[test]
    fn a_mark_is_itself_and_a_gap_or_a_history_that_has_not_arrived_is_no_instant() {
        let readings = history();
        let on_mark = Composition {
            time_ms: 300_000,
            ..MOMENT
        };
        let factors = on_mark.pair(&readings).unwrap();
        assert!((factors.total - MOMENT.counted_cap / 1_694_630_000_000.0).abs() < 1e-12);
        // The history is published a few minutes late: a snapshot newer than its newest reading
        // is waited for, and so is one older than its oldest.
        let newer = Composition {
            time_ms: 601_000,
            ..MOMENT
        };
        assert_eq!(newer.pair(&readings), None);
        let older = Composition {
            time_ms: -1,
            ..MOMENT
        };
        assert_eq!(older.pair(&readings), None);
        // Marks more than a spacing apart are no line to read an instant along.
        let gap = [readings[0], readings[2]];
        let near_a_mark = Composition {
            time_ms: 10_000,
            ..MOMENT
        };
        assert!(near_a_mark.pair(&readings).is_some());
        assert_eq!(near_a_mark.pair(&gap), None);
        assert_eq!(near_a_mark.pair(&[]), None);
        // Until it meets the history the newest reading stands in.
        let nearest = newer.pair_estimate(&readings).unwrap();
        assert!((nearest.total - MOMENT.counted_cap / 1_692_900_000_000.0).abs() < 1e-12);
        assert_eq!(MOMENT.pair_estimate(&[]), None);
    }

    #[test]
    fn only_a_snapshot_near_a_mark_is_measured_and_any_is_estimated() {
        let readings = history();
        let at = |time_ms: i64| Composition { time_ms, ..MOMENT };
        // A minute and a quarter from the mark at 300 s and not a second more.
        assert!(at(300_000 + PAIR_WITHIN_MS).pair(&readings).is_some());
        assert!(at(300_000 - PAIR_WITHIN_MS).pair(&readings).is_some());
        assert_eq!(at(300_000 + PAIR_WITHIN_MS + 1).pair(&readings), None);
        assert_eq!(at(300_000 - PAIR_WITHIN_MS - 1).pair(&readings), None);
        // Half way between two marks it is the line's, which only an estimate may take.
        let middle = at(450_000);
        assert_eq!(middle.pair(&readings), None);
        let estimate = middle.pair_estimate(&readings).unwrap();
        let line = (1_694_630_000_000.0 + 1_692_900_000_000.0) / 2.0;
        assert!((estimate.total - MOMENT.counted_cap / line).abs() < 1e-12);
        // Within the quarter of a minute the line is read, not the mark: a market at 0.1 % a
        // minute is where the line says.
        let near = at(360_000).pair(&readings).unwrap();
        let along = 60.0 / 300.0;
        let expected = 1_694_630_000_000.0 + (1_692_900_000_000.0 - 1_694_630_000_000.0) * along;
        assert!((near.total - MOMENT.counted_cap / expected).abs() < 1e-12);
    }

    #[test]
    fn a_market_that_moves_between_two_instants_does_not_move_the_factors_of_one() {
        // The snapshot says what it says at its instant; the same snapshot against the history
        // five minutes on would be measured against a market that had moved 0.1 %.
        let readings = history();
        let early = MOMENT.pair(&readings).unwrap();
        let late = Composition {
            time_ms: 600_000,
            ..MOMENT
        }
        .pair(&readings)
        .unwrap();
        assert!(((early.total / late.total) - 1.0).abs() > 5e-4);
        let at = |time_ms: i64| {
            Composition {
                time_ms,
                counted_cap: MOMENT.counted_cap,
                ..MOMENT
            }
            .pair(&readings)
            .unwrap()
            .total
        };
        // A snapshot taken when the market was where the history says is the same measurement
        // whichever way it is looked at.
        assert!((at(300_000) - MOMENT.counted_cap / readings[1].total_cap).abs() < 1e-12);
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
        assert_eq!(newest.time_ms, 302_000);
        // Without Tether in the listing, its dominance has no newest figure.
        let none = Composition {
            tether_cap: None,
            ..MOMENT
        };
        assert_eq!(find("USDT.D").unwrap().value(&none.reading()), None);
    }

    fn cap_at(time_ms: i64, market_cap: f64) -> CoinCap {
        CoinCap {
            time_ms,
            market_cap,
        }
    }

    #[test]
    fn tethers_dominance_is_its_cap_over_the_whole_markets() {
        let usdt = find("USDT.D").unwrap();
        assert_eq!(usdt.needs().coins, Some(Coins::Tether));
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
                Art::Mark(wheel) => {
                    // A share has the percent sign, a cap none.
                    assert_eq!(
                        wheel == Wheel::OthersShare,
                        cap.unit == Unit::Percent,
                        "{}",
                        cap.symbol
                    );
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
        assert_eq!(found("total"), ["TOTAL", "TOTAL2", "TOTAL3", "OTHERS"]);
        assert_eq!(found("total2"), ["TOTAL2"]);
        assert_eq!(found("btc.d"), ["BTC.D"]);
        assert_eq!(found("dominance"), ["BTC.D", "ETH.D", "USDT.D", "OTHERS.D"]);
        assert_eq!(found("others"), ["OTHERS", "OTHERS.D"]);
        assert_eq!(found("tether"), ["USDT.D"]);
        assert_eq!(found("excluding btc and eth"), ["TOTAL3"]);
        assert_eq!(found("ethereum dominance"), ["ETH.D"]);
        assert_eq!(found("market cap").len(), 4);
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
        assert_eq!(found("dom"), ["BTC.D", "ETH.D", "USDT.D", "OTHERS.D"]);
        assert!(found("inance").is_empty() && found("tal").is_empty());
        assert!(found("cap").len() == 4 && found("xcl").is_empty());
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
