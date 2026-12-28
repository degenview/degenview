//! What `OTHERS` leaves out: the biggest coins of each instant.
//!
//! TradingView's `OTHERS` is its `TOTAL` without the ten biggest cryptocurrencies, and its history
//! follows who the ten were on each day, not today's names: held against its monthly closes
//! (2026-12-25), a fixed list of today's coins is 3 points high in November 2024 where the ten of
//! the day fit. Since May 2026 one of the ten is Lido Staked ETH, which `TOTAL` does not count, so
//! nine counted coins are left out from then on ([`STETH_SLOT_FROM_MS`]): 8.93 % that day against
//! 8.85 % computed, where ten counted coins (Zcash the tenth) give 8.09 %.
//!
//! The global history has a figure for Bitcoin and Ether only, so every other coin that was ever
//! among the ten has its own cap history read and held ([`with_others`]).

use super::{BITCOIN_ID, CoinCap, ETHER_ID, Reading};

/// From this instant (2026-05-18 00:00 UTC, when Hyperliquid passed Dogecoin and TradingView's
/// close stopped matching ten counted coins) Lido Staked ETH takes one of the ten places.
pub const STETH_SLOT_FROM_MS: i64 = 1_779_062_400_000;

const DAY_MS: i64 = 86_400_000;

/// How far from a reading a cap's own point may be and still be set against it.
const POINT_REACH_MS: i64 = 3 * DAY_MS;

/// How long a coin's share is held after its last point: its history has a point every two days at
/// the coarsest, so a longer silence is a coin that stopped being listed.
pub const HELD_FOR_MS: i64 = 10 * DAY_MS;

/// When Ether began to trade (2015-08-07). The global history states no dominance of it, only a
/// zero, before about November 2020.
const ETHER_SINCE_MS: i64 = 1_438_905_600_000;

/// Whether the history should have Ether's share of `reading` and has none ([`with_ether`]).
pub fn lacks_ether(reading: &Reading) -> bool {
    reading.eth_dominance <= 0.0 && reading.time_ms >= ETHER_SINCE_MS
}

/// `readings` (oldest first) with Ether's share where the global history has none
/// ([`lacks_ether`]), from the cap history of Ether itself (`caps`, oldest first), taken and held
/// as a coin's is in [`with_others`]. A reading no point reaches is left as it was.
pub fn with_ether(readings: &[Reading], caps: &[CoinCap]) -> Vec<Reading> {
    let points = shares(readings, caps);
    readings
        .iter()
        .map(|reading| {
            let held = points.partition_point(|point| point.0 <= reading.time_ms);
            match points[..held].last() {
                Some(&(time_ms, share))
                    if lacks_ether(reading) && reading.time_ms - time_ms <= HELD_FOR_MS =>
                {
                    Reading {
                        eth_dominance: share,
                        ..*reading
                    }
                }
                _ => *reading,
            }
        })
        .collect()
}

/// How many counted coins `OTHERS` leaves out at `time_ms`.
pub const fn excluded_coins(time_ms: i64) -> usize {
    if time_ms >= STETH_SLOT_FROM_MS { 9 } else { 10 }
}

/// The share, in percent of the whole market, of everything but Bitcoin and Ether.
pub(super) fn altcoins(reading: &Reading) -> f64 {
    100.0 - reading.btc_dominance - reading.eth_dominance
}

/// One coin's share of the altcoins ([`altcoin_shares`]), oldest first.
pub struct Coin {
    pub id: u64,
    pub shares: Vec<(i64, f64)>,
}

/// The coins other than Bitcoin and Ether that were among the ten at `time_ms` as far as the
/// month ends tell: at the one before it and the one after it.
fn members(time_ms: i64) -> impl Iterator<Item = u64> {
    LEADERS
        .iter()
        .filter(move |(id, first, last)| {
            *id != BITCOIN_ID && *id != ETHER_ID && *first <= time_ms && time_ms <= *last
        })
        .map(|(id, ..)| *id)
}

/// `readings` (oldest first) with the share the biggest coins other than Bitcoin and Ether hold of
/// each, from the share history of every candidate (`coins`).
///
/// A coin's share of the altcoins is taken at its own points ([`altcoin_shares`]) and then held:
/// a cap held instead would leave every move of the market between two points to `OTHERS`, and its
/// share of the whole market every move of Bitcoin against the rest, a tenth of the size of what
/// either would be taken from. A reading
/// is left out when a coin known to be among the ten then ([`members`]) has no share, or fewer
/// coins have one than are left out: what is missing would otherwise count as `OTHERS`.
pub fn with_others(readings: &[Reading], coins: &[Coin]) -> Vec<Reading> {
    let mut next = vec![0; coins.len()];
    let mut held = Vec::with_capacity(coins.len());
    readings
        .iter()
        .filter_map(|reading| {
            held.clear();
            for (coin, next) in coins.iter().zip(&mut next) {
                let points = &coin.shares;
                while points.get(*next).is_some_and(|p| p.0 <= reading.time_ms) {
                    *next += 1;
                }
                if let Some(&(time_ms, share)) = points.get(next.wrapping_sub(1))
                    && reading.time_ms - time_ms <= HELD_FOR_MS
                {
                    held.push((coin.id, share));
                }
            }
            // Bitcoin is one of them, and Ether once it exists.
            let named = 1 + usize::from(reading.eth_dominance > 0.0);
            let rest = excluded_coins(reading.time_ms) - named;
            let covered = held.len() >= rest
                && members(reading.time_ms).all(|id| held.iter().any(|(had, _)| *had == id));
            held.sort_by(|a, b| b.1.total_cmp(&a.1));
            covered.then(|| Reading {
                leaders_share: Some(
                    held.iter().take(rest).map(|(_, share)| share).sum::<f64>() * altcoins(reading)
                        / 100.0,
                ),
                ..*reading
            })
        })
        .collect()
}

/// Each point of `caps` as `(time, percent of the altcoins)`, set against `readings` as
/// [`shares`] sets them.
pub fn altcoin_shares(readings: &[Reading], caps: &[CoinCap]) -> Vec<(i64, f64)> {
    against(readings, caps, |reading| {
        reading.total_cap * altcoins(reading) / 100.0
    })
}

/// Each point of `caps` as `(time, percent of the whole market)`, of the reading of `readings`
/// nearest to it: a day's point is stamped at the day's last millisecond, so the reading before it
/// is a day old. `readings` are to be at the spacing of the points, whatever is charted, so that a
/// share is the same on every timeframe.
pub fn shares(readings: &[Reading], caps: &[CoinCap]) -> Vec<(i64, f64)> {
    against(readings, caps, |reading| reading.total_cap)
}

/// Each point of `caps` as `(time, percent of what `of` makes of the reading nearest to it)`.
fn against(
    readings: &[Reading],
    caps: &[CoinCap],
    of: impl Fn(&Reading) -> f64,
) -> Vec<(i64, f64)> {
    caps.iter()
        .filter_map(|cap| {
            let after = readings.partition_point(|r| r.time_ms <= cap.time_ms);
            let reading = readings[after.saturating_sub(1)..]
                .iter()
                .take(2)
                .min_by_key(|reading| (reading.time_ms - cap.time_ms).abs())?;
            ((reading.time_ms - cap.time_ms).abs() <= POINT_REACH_MS && of(reading) > 0.0)
                .then(|| (cap.time_ms, cap.market_cap / of(reading) * 100.0))
        })
        .collect()
}

/// The coins other than Bitcoin and Ether that may have been among the ten between `from_ms` and
/// `to_ms`, by CoinMarketCap's id, each with the part of that span it may have been in: those ever
/// among them at a month's end, over the months they were and one either side. A coin's history is
/// asked for over its part only. A coin may be listed more than once.
pub fn leaders(from_ms: i64, to_ms: i64) -> impl Iterator<Item = (u64, i64, i64)> {
    LEADERS
        .iter()
        .filter(|(id, ..)| *id != BITCOIN_ID && *id != ETHER_ID)
        .filter_map(move |&(id, first, last)| {
            let from = (first - 31 * DAY_MS).max(from_ms);
            let to = last.saturating_add(31 * DAY_MS).min(to_ms);
            (from <= to).then_some((id, from, to))
        })
}

/// `(id, first month's end, last month's end)` in Unix milliseconds; `i64::MAX` for one still
/// among them.
const LEADERS: &[(u64, i64, i64)] = &[
    (2, 1_367_280_000_000, 1_740_700_800_000), // LTC 2013-04 to 2025-02
    (3, 1_367_280_000_000, 1_448_841_600_000), // NMC 2013-04 to 2015-11
    (5, 1_367_280_000_000, 1_456_704_000_000), // PPC 2013-04 to 2016-02
    (4, 1_367_280_000_000, 1_383_177_600_000), // TRC 2013-04 to 2013-10
    (7, 1_367_280_000_000, 1_380_499_200_000), // DVC 2013-04 to 2013-09
    (6, 1_367_280_000_000, 1_383_177_600_000), // NVC 2013-04 to 2013-10
    (8, 1_369_958_400_000, 1_385_769_600_000), // FTC 2013-05 to 2013-11
    (10, 1_369_958_400_000, 1_385_769_600_000), // FRC 2013-05 to 2013-11
    (11, 1_369_958_400_000, 1_369_958_400_000), // CNC 2013-05 to 2013-05
    (9, 1_369_958_400_000, 1_383_177_600_000), // MNC 2013-05 to 2013-10
    (18, 1_372_550_400_000, 1_375_228_800_000), // DGC 2013-06 to 2013-07
    (17, 1_372_550_400_000, 1_372_550_400_000), // YAC 2013-06 to 2013-06
    (42, 1_375_228_800_000, 1_385_769_600_000), // XPM 2013-07 to 2013-11
    (52, 1_377_907_200_000, i64::MAX),         // XRP 2013-08 to now
    (41, 1_377_907_200_000, 1_377_907_200_000), // IFC 2013-08 to 2013-08
    (49, 1_380_499_200_000, 1_380_499_200_000), // CBX 2013-09 to 2013-09
    (16, 1_383_177_600_000, 1_388_448_000_000), // WDC 2013-10 to 2013-12
    (37, 1_385_769_600_000, 1_391_126_400_000), // MEC 2013-11 to 2014-01
    (62, 1_385_769_600_000, 1_412_035_200_000), // PTS 2013-11 to 2014-09
    (83, 1_388_448_000_000, 1_404_086_400_000), // OMNI 2013-12 to 2014-06
    (66, 1_388_448_000_000, 1_469_923_200_000), // NXT 2013-12 to 2016-07
    (53, 1_388_448_000_000, 1_391_126_400_000), // QRK 2013-12 to 2014-01
    (74, 1_391_126_400_000, i64::MAX),         // DOGE 2014-01 to now
    (148, 1_393_545_600_000, 1_396_224_000_000), // AUR 2014-02 to 2014-03
    (132, 1_393_545_600_000, 1_419_984_000_000), // XCP 2014-02 to 2014-12
    (170, 1_398_816_000_000, 1_406_764_800_000), // BLK 2014-04 to 2014-07
    (291, 1_398_816_000_000, 1_493_510_400_000), // MAID 2014-04 to 2017-04
    (131, 1_398_816_000_000, 1_519_776_000_000), // DASH 2014-04 to 2018-02
    (323, 1_404_086_400_000, 1_404_086_400_000), // VRC 2014-06 to 2014-06
    (463, 1_406_764_800_000, 1_498_780_800_000), // BTS 2014-07 to 2017-06
    (328, 1_409_443_200_000, 1_543_536_000_000), // XMR 2014-08 to 2018-11
    (764, 1_419_984_000_000, 1_427_760_000_000), // XPY 2014-12 to 2015-03
    (512, 1_419_984_000_000, 1_614_470_400_000), // XLM 2014-12 to 2021-02
    (642, 1_430_352_000_000, 1_443_571_200_000), // BANX 2015-04 to 2015-09
    (372, 1_438_300_800_000, 1_496_188_800_000), // BCN 2015-07 to 2017-05
    (558, 1_454_198_400_000, 1_454_198_400_000), // EMC 2016-01 to 2016-01
    (1087, 1_459_382_400_000, 1_472_601_600_000), // FCT 2016-03 to 2016-08
    (873, 1_459_382_400_000, 1_517_356_800_000), // XEM 2016-03 to 2018-01
    (1253, 1_464_652_800_000, 1_467_244_800_000), // DAO 2016-05 to 2016-06
    (1214, 1_464_652_800_000, 1_469_923_200_000), // LSK 2016-05 to 2016-07
    (1230, 1_464_652_800_000, 1_485_820_800_000), // STEEM 2016-05 to 2017-01
    (1321, 1_469_923_200_000, 1_580_428_800_000), // ETC 2016-07 to 2020-01
    (1229, 1_475_193_600_000, 1_475_193_600_000), // DGD 2016-09 to 2016-09
    (1104, 1_477_872_000_000, 1_493_510_400_000), // REP 2016-10 to 2017-04
    (1274, 1_477_872_000_000, 1_477_872_000_000), // WAVES 2016-10 to 2016-10
    (1408, 1_488_240_000_000, 1_488_240_000_000), // ICN 2017-02 to 2017-02
    (1455, 1_490_918_400_000, 1_496_188_800_000), // GNT 2017-03 to 2017-05
    (1343, 1_496_188_800_000, 1_501_459_200_000), // STRAT 2017-05 to 2017-07
    (1720, 1_498_780_800_000, 1_538_265_600_000), // MIOTA 2017-06 to 2018-09
    (1765, 1_501_459_200_000, 1_606_694_400_000), // EOS 2017-07 to 2020-11
    (1831, 1_504_137_600_000, 1_774_915_200_000), // BCH 2017-08 to 2026-03
    (1376, 1_504_137_600_000, 1_527_724_800_000), // NEO 2017-08 to 2018-05
    (1513, 1_509_408_000_000, 1_509_408_000_000), // BCC 2017-10 to 2017-10
    (2083, 1_512_000_000_000, 1_512_000_000_000), // BTG 2017-11 to 2017-11
    (2010, 1_512_000_000_000, 1_772_236_800_000), // ADA 2017-11 to 2026-02
    (1958, 1_525_046_400_000, i64::MAX),       // TRX 2018-04 to now
    (825, 1_530_316_800_000, i64::MAX),        // USDT 2018-06 to now
    (3602, 1_543_536_000_000, 1_604_102_400_000), // BSV 2018-11 to 2020-10
    (1839, 1_551_312_000_000, i64::MAX),       // BNB 2019-02 to now
    (3957, 1_569_801_600_000, 1_785_456_000_000), // LEO 2019-09 to 2026-07
    (2011, 1_577_750_400_000, 1_590_883_200_000), // XTZ 2019-12 to 2020-05
    (1975, 1_582_934_400_000, 1_756_598_400_000), // LINK 2020-02 to 2025-08
    (3635, 1_593_475_200_000, 1_601_424_000_000), // CRO 2020-06 to 2020-09
    (6636, 1_601_424_000_000, 1_703_980_800_000), // DOT 2020-09 to 2023-12
    (3408, 1_604_102_400_000, i64::MAX),       // USDC 2020-10 to now
    (7083, 1_617_148_800_000, 1_630_368_000_000), // UNI 2021-03 to 2021-08
    (2416, 1_617_148_800_000, 1_617_148_800_000), // THETA 2021-03 to 2021-03
    (8916, 1_622_419_200_000, 1_622_419_200_000), // ICP 2021-05 to 2021-05
    (4687, 1_625_011_200_000, 1_677_542_400_000), // BUSD 2021-06 to 2023-02
    (5426, 1_630_368_000_000, i64::MAX),       // SOL 2021-08 to now
    (4172, 1_632_960_000_000, 1_651_276_800_000), // LUNA 2021-09 to 2022-04
    (5994, 1_635_638_400_000, 1_717_113_600_000), // SHIB 2021-10 to 2024-05
    (5805, 1_638_230_400_000, 1_735_603_200_000), // AVAX 2021-11 to 2024-12
    (7129, 1_651_276_800_000, 1_651_276_800_000), // UST 2022-04 to 2022-04
    (3890, 1_667_174_400_000, 1_685_491_200_000), // MATIC 2022-10 to 2023-05
    (4943, 1_672_444_800_000, 1_672_444_800_000), // DAI 2022-12 to 2022-12
    (11419, 1_693_440_000_000, 1_743_379_200_000), // TON 2023-08 to 2025-03
    (20947, 1_745_971_200_000, 1_745_971_200_000), // SUI 2025-04 to 2025-04
    (32196, 1_748_649_600_000, i64::MAX),      // HYPE 2025-05 to now
    (1437, 1_780_185_600_000, i64::MAX),       // ZEC 2026-05 to now
];

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(time_ms: i64, total_cap: f64) -> Reading {
        Reading {
            time_ms,
            total_cap,
            altcoin_cap: total_cap / 2.0,
            btc_dominance: 50.0,
            eth_dominance: 10.0,
            tether_cap: None,
            leaders_share: None,
        }
    }

    fn cap(time_ms: i64, market_cap: f64) -> CoinCap {
        CoinCap {
            time_ms,
            market_cap,
        }
    }

    /// Coins holding `values` percent, each from one point at `time_ms`: the first are those among
    /// the ten then, the rest made up.
    fn coins(time_ms: i64, values: impl IntoIterator<Item = u32>) -> Vec<Coin> {
        let mut ids: Vec<u64> = members(time_ms).collect();
        ids.dedup();
        ids.extend(100_000..100_064);
        values
            .into_iter()
            .zip(ids)
            .map(|(value, id)| Coin {
                id,
                shares: vec![(time_ms, f64::from(value))],
            })
            .collect()
    }

    #[test]
    fn the_biggest_of_the_day_are_left_out_and_their_share_is_held_as_the_market_moves() {
        // Twelve coins of 1 to 12 % of the market: the eight biggest besides Bitcoin and Ether.
        let held = with_others(
            &[reading(0, 100.0), reading(300_000, 200.0)],
            &coins(0, 1..=12),
        );
        // Of the altcoins, which are 40 % of this market.
        let expected = (5..=12).map(f64::from).sum::<f64>() * 40.0 / 100.0;
        assert_eq!(held[0].leaders_share, Some(expected));
        assert_eq!(held[1].leaders_share, Some(expected));
    }

    #[test]
    fn bitcoin_moving_against_the_rest_leaves_others_its_part_of_the_altcoins() {
        let jumped = Reading {
            btc_dominance: 70.0,
            ..reading(300_000, 100.0)
        };
        let held = with_others(&[reading(0, 100.0), jumped], &coins(0, 1..=12));
        let others = |r: &Reading| altcoins(r) - r.leaders_share.unwrap();
        assert!((others(&held[0]) / 40.0 - others(&held[1]) / 20.0).abs() < 1e-12);
    }

    #[test]
    fn staked_ether_takes_a_place_from_may_2026() {
        let before = STETH_SLOT_FROM_MS - 1;
        let held = with_others(
            &[reading(before, 100.0), reading(STETH_SLOT_FROM_MS, 100.0)],
            &coins(before, (1..=12).rev()),
        );
        let of_the_market = |from: u32| (from..=12).map(f64::from).sum::<f64>() * 40.0 / 100.0;
        assert_eq!(held[0].leaders_share, Some(of_the_market(5)));
        assert_eq!(held[1].leaders_share, Some(of_the_market(6)));
    }

    #[test]
    fn a_reading_short_of_the_coins_of_the_day_is_left_out() {
        let at = STETH_SLOT_FROM_MS;
        let readings = [reading(at, 100.0)];
        // Too few histories to make up the number.
        assert!(with_others(&readings, &coins(at, 1..=3)).is_empty());
        // Enough of them, but not one that is known to have been among the ten.
        let mut all = coins(at, (1..=20).rev());
        assert_eq!(with_others(&readings, &all).len(), 1);
        all.remove(0);
        assert!(with_others(&readings, &all).is_empty());
    }

    #[test]
    fn a_days_last_millisecond_is_set_against_the_midnight_after_it() {
        let readings = [reading(0, 100.0), reading(DAY_MS, 200.0)];
        assert_eq!(
            shares(&readings, &[cap(DAY_MS - 1, 10.0)]),
            [(DAY_MS - 1, 5.0)]
        );
    }

    #[test]
    fn a_coin_no_longer_listed_is_not_held_and_a_reading_short_of_coins_is_left_out() {
        let readings = [reading(0, 100.0), reading(HELD_FOR_MS + 1, 100.0)];
        let held = with_others(&readings, &coins(0, [5; 9]));
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].time_ms, 0);
    }
}
