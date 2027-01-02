//! The history as TradingView's `CRYPTOCAP` charts have it.
//!
//! The global history times today's factors is not TradingView's past: its `TOTAL` counts the top
//! 125 coins of each day, which was 11 % under the whole market in 2016 and 1 % under it now, so
//! the factors of today put `OTHERS.D` some 4 points high in 2022. [`TRADINGVIEW`] holds what the
//! history had to be multiplied by at each month's end; between two it is the line between them,
//! and after the last it runs into the factors measured live ([`Factors`]), so the newest figures
//! stay the listing's.
//!
//! Measured 2026-12-26: TradingView's monthly closes of `TOTAL`, `BTC.D`, `ETH.D` and `OTHERS.D`
//! over CoinMarketCap's daily readings at the same midnight, and every daily close of July 2017 from
//! the 14th, on which TradingView widened its list at once (measured 2026-12-28: the line between
//! two weekly closes put `OTHERS.D` at a third of its figure on the 12th).
//! From August 2017 to February 2018, when the market moved too fast for month ends (Bitcoin Cash,
//! which TradingView counted days after CoinMarketCap; `TOTAL2` 23 % out), there are also the days
//! it takes to stay within 3 % of TradingView's daily `TOTAL` and `TOTAL2` (measured 2026-12-31;
//! their Ether and leaders' factors are read along the months). Against its weekly closes, which the
//! table is not made of, `OTHERS.D` is off by 0.5 points on average in 2021 and 0.15 to 0.4 since
//! (4.2 and 0.3 to 3.9 without), `BTC.D` by 0.03 to 0.16. The table is not extended by itself:
//! months after its last are the line to today's factors.
//!
//! Up to 2017-07-13 TradingView counted a much narrower list, and no factor on the dominances
//! says what it had: see [`super::Narrow`].

use super::{Factors, Narrow};

const DAY_MS: i64 = 86_400_000;

/// The factors at one month's end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Month {
    /// The midnight (UTC) that ends the month, in days since 1970.
    pub day: i64,
    /// Of the whole market's cap.
    pub total: f64,
    /// Of Bitcoin's and of Ether's dominance.
    pub bitcoin: f64,
    pub ether: f64,
    /// Of the share of the coins `OTHERS` leaves out besides those two.
    pub leaders: f64,
}

/// What TradingView's past is, as far as it was measured. The default has none: every reading is
/// scaled by the live factors.
#[derive(Clone, Copy, Debug, Default)]
pub struct History<'a> {
    /// Up to the day TradingView widened its list, oldest first.
    pub narrow: &'a [Narrow],
    /// Since then, oldest first.
    pub months: &'a [Month],
}

/// What one reading of the history is multiplied by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scale {
    pub total: f64,
    pub bitcoin: f64,
    pub ether: f64,
    pub leaders: f64,
}

/// The factors for `time_ms`: those of `history` (oldest first) for the past, running into
/// `live`, which holds from its own instant on. An empty history is `live` throughout. `live`
/// measured before the history's last month end says less than that month does: the month's
/// factors hold from it on until a newer measurement.
pub(super) fn scale_at(history: &[Month], time_ms: i64, live: &Factors) -> Scale {
    // The coins' own caps are a share of the whole that is counted, and no more.
    let now = Scale {
        total: live.total,
        bitcoin: live.bitcoin,
        ether: live.ether,
        leaders: 1.0 / live.total,
    };
    let of = |month: &Month| Scale {
        total: month.total,
        bitcoin: month.bitcoin,
        ether: month.ether,
        leaders: month.leaders,
    };
    let newer = history
        .last()
        .is_none_or(|month| live.time_ms > month.day * DAY_MS);
    if newer && time_ms >= live.time_ms {
        return now;
    }
    let after = history.partition_point(|month| month.day * DAY_MS <= time_ms);
    let Some(before) = after.checked_sub(1).map(|at| &history[at]) else {
        return history.first().map_or(now, of);
    };
    let (next_ms, next) = match history.get(after) {
        Some(month) => (month.day * DAY_MS, of(month)),
        None if newer => (live.time_ms, now),
        None => return of(before),
    };
    let start_ms = before.day * DAY_MS;
    let along = (time_ms - start_ms) as f64 / (next_ms - start_ms) as f64;
    let blend = |a: f64, b: f64| a + (b - a) * along;
    let before = of(before);
    Scale {
        total: blend(before.total, next.total),
        bitcoin: blend(before.bitcoin, next.bitcoin),
        ether: blend(before.ether, next.ether),
        leaders: blend(before.leaders, next.leaders),
    }
}

const fn month(day: i64, total: f64, bitcoin: f64, ether: f64, leaders: f64) -> Month {
    Month {
        day,
        total,
        bitcoin,
        ether,
        leaders,
    }
}

/// TradingView's past.
pub const TRADINGVIEW: History<'static> = History {
    narrow: super::NARROW,
    months: MONTHS,
};

/// TradingView's month ends since it widened its list, and the days between them that are needed,
/// oldest first.
#[rustfmt::skip]
const MONTHS: &[Month] = &[
    month(17362, 0.8702, 1.1395, 1.1574, 0.7713), // 2017-07-14
    month(17363, 0.8745, 1.1285, 1.1207, 0.8001), // 2017-07-15
    month(17364, 0.8620, 1.1428, 1.1624, 0.7652), // 2017-07-16
    month(17365, 0.8658, 1.1525, 1.2112, 0.7358), // 2017-07-17
    month(17366, 0.8786, 1.1287, 1.2044, 0.7412), // 2017-07-18
    month(17367, 0.8567, 1.1638, 1.0460, 0.7490), // 2017-07-19
    month(17368, 0.8929, 1.1396, 1.1392, 0.7054), // 2017-07-20
    month(17369, 0.8719, 1.1433, 1.1427, 0.7515), // 2017-07-21
    month(17370, 0.8786, 1.1494, 1.1427, 0.7418), // 2017-07-22
    month(17371, 0.8789, 1.1497, 1.1562, 0.7534), // 2017-07-23
    month(17372, 0.8721, 1.1468, 1.1584, 0.7496), // 2017-07-24
    month(17373, 0.8634, 1.1491, 1.1439, 0.7530), // 2017-07-25
    month(17374, 0.8615, 1.1538, 1.1424, 0.7463), // 2017-07-26
    month(17375, 0.8679, 1.1443, 1.1631, 0.7228), // 2017-07-27
    month(17376, 0.8655, 1.1453, 1.0796, 0.6887), // 2017-07-28
    month(17377, 0.8633, 1.1496, 1.1412, 0.7315), // 2017-07-29
    month(17378, 0.8672, 1.1475, 1.0920, 0.7191), // 2017-07-30
    month(17379, 0.8789, 1.1373, 1.1544, 0.7152), // 2017-08-01
    month(17380, 0.8192, 1.2221, 1.1542, 0.7196), // 2017-08-02
    month(17381, 0.7962, 1.2541, 1.1540, 0.7239), // 2017-08-03
    month(17382, 0.8281, 1.1977, 1.1538, 0.7283), // 2017-08-04
    month(17386, 0.8853, 1.1359, 1.1530, 0.7458), // 2017-08-08
    month(17388, 0.8654, 1.1590, 1.1526, 0.7545), // 2017-08-10
    month(17393, 0.8777, 1.1374, 1.1516, 0.7764), // 2017-08-15
    month(17396, 0.8617, 1.1491, 1.1509, 0.7895), // 2017-08-18
    month(17397, 0.8828, 1.1223, 1.1507, 0.7939), // 2017-08-19
    month(17398, 0.8611, 1.1480, 1.1505, 0.7982), // 2017-08-20
    month(17401, 0.8838, 1.1322, 1.1499, 0.8114), // 2017-08-23
    month(17417, 0.8830, 1.1367, 1.1401, 0.8559), // 2017-09-08
    month(17424, 0.9178, 1.1155, 1.1321, 0.8611), // 2017-09-15
    month(17444, 0.8916, 1.1163, 1.1086, 0.8729), // 2017-10-05
    month(17455, 0.9218, 1.0853, 1.0941, 0.8727), // 2017-10-16
    month(17470, 0.9171, 1.0890, 1.0743, 0.8723), // 2017-10-31
    month(17476, 0.9382, 1.0644, 1.0746, 0.8823), // 2017-11-06
    month(17480, 0.9251, 1.0763, 1.0758, 0.8903), // 2017-11-10
    month(17483, 0.9343, 1.0538, 1.0768, 0.8963), // 2017-11-13
    month(17495, 0.9332, 1.0666, 1.0805, 0.9204), // 2017-11-25
    month(17496, 0.9118, 1.0953, 1.0808, 0.9224), // 2017-11-26
    month(17499, 0.9008, 1.0945, 1.0818, 0.9284), // 2017-11-29
    month(17502, 0.9214, 1.0783, 1.0824, 0.9371), // 2017-12-02
    month(17512, 0.9255, 1.0727, 1.0829, 0.9837), // 2017-12-12
    month(17525, 0.9188, 1.0963, 1.0836, 1.0443), // 2017-12-25
    month(17526, 0.8876, 1.1224, 1.0836, 1.0489), // 2017-12-26
    month(17534, 0.8721, 1.1279, 1.0872, 1.0796), // 2018-01-03
    month(17539, 0.8354, 1.1731, 1.0955, 1.0862), // 2018-01-08
    month(17540, 0.8770, 1.1289, 1.0971, 1.0876), // 2018-01-09
    month(17548, 0.8897, 1.1203, 1.1103, 1.0982), // 2018-01-17
    month(17561, 0.8689, 1.1331, 1.1318, 1.1155), // 2018-01-30
    month(17566, 0.9020, 1.1132, 1.1331, 1.1143), // 2018-02-04
    month(17574, 0.8799, 1.1269, 1.1277, 1.1041), // 2018-02-12
    month(17591, 0.9031, 1.0974, 1.1162, 1.0822), // 2018-03
    month(17622, 0.8946, 1.1039, 1.1042, 1.1747), // 2018-04
    month(17652, 0.8993, 1.1109, 1.1221, 1.1541), // 2018-05
    month(17683, 0.9174, 1.0877, 1.1018, 1.1850), // 2018-06
    month(17713, 0.9282, 1.0735, 1.0739, 1.1974), // 2018-07
    month(17744, 0.9320, 1.0669, 1.0674, 1.1868), // 2018-08
    month(17775, 0.9443, 1.0549, 1.0382, 1.1610), // 2018-09
    month(17805, 0.9299, 1.0463, 1.0720, 1.1717), // 2018-10
    month(17836, 0.9426, 1.0588, 1.0565, 1.1851), // 2018-11
    month(17866, 0.9195, 1.0729, 1.0746, 1.1482), // 2018-12
    month(17897, 0.9321, 1.0573, 1.0558, 1.2094), // 2019-01
    month(17928, 0.9356, 1.0539, 1.0548, 1.1941), // 2019-02
    month(17956, 0.9343, 1.0530, 1.0530, 1.2113), // 2019-03
    month(17987, 0.9398, 1.0620, 1.0558, 1.2380), // 2019-04
    month(18017, 0.9368, 1.0507, 1.0550, 1.2051), // 2019-05
    month(18048, 0.9547, 1.0409, 1.0543, 1.2273), // 2019-06
    month(18078, 0.9576, 1.0387, 1.0393, 1.1997), // 2019-07
    month(18109, 0.9679, 1.0328, 1.0179, 1.1687), // 2019-08
    month(18140, 0.9704, 1.0282, 1.0256, 1.1700), // 2019-09
    month(18170, 0.9744, 1.0271, 1.0330, 1.1709), // 2019-10
    month(18201, 0.9700, 1.0268, 1.0205, 1.1570), // 2019-11
    month(18231, 0.9695, 1.0293, 1.0313, 1.1932), // 2019-12
    month(18262, 0.9715, 1.0253, 1.0138, 1.1834), // 2020-01
    month(18293, 0.9781, 1.0201, 1.0186, 1.1676), // 2020-02
    month(18322, 0.9699, 1.0219, 1.0128, 1.2099), // 2020-03
    month(18353, 0.9802, 1.0195, 1.0152, 1.1850), // 2020-04
    month(18383, 0.9811, 1.0137, 1.0121, 1.1692), // 2020-05
    month(18414, 0.9842, 1.0148, 0.9983, 1.1927), // 2020-06
    month(18444, 1.0057, 0.9916, 0.9905, 1.3741), // 2020-07
    month(18475, 1.0062, 0.9942, 1.0081, 1.3794), // 2020-08
    month(18506, 0.9781, 1.0201, 1.0198, 1.3487), // 2020-09
    month(18536, 0.9793, 1.0194, 1.0209, 1.3318), // 2020-10
    month(18567, 0.9981, 1.0045, 1.0034, 1.2329), // 2020-11
    month(18597, 0.9894, 1.0132, 1.0136, 1.2175), // 2020-12
    month(18628, 0.9920, 1.0075, 1.0081, 1.2526), // 2021-01
    month(18659, 0.9875, 1.0129, 1.0118, 1.3367), // 2021-02
    month(18687, 0.9896, 1.0135, 1.0159, 1.1586), // 2021-03
    month(18718, 0.9699, 1.0285, 1.0321, 1.2763), // 2021-04
    month(18748, 0.9777, 1.0234, 1.0243, 1.1997), // 2021-05
    month(18779, 0.9837, 1.0163, 1.0165, 1.2521), // 2021-06
    month(18809, 0.9939, 1.0063, 1.0072, 1.2152), // 2021-07
    month(18840, 0.9912, 1.0090, 1.0075, 1.2706), // 2021-08
    month(18871, 1.0046, 0.9964, 0.9985, 1.2646), // 2021-09
    month(18901, 1.0178, 0.9826, 0.9823, 1.3078), // 2021-10
    month(18932, 1.0001, 1.0010, 1.0006, 1.2303), // 2021-11
    month(18962, 0.9910, 1.0139, 1.0143, 1.2030), // 2021-12
    month(18993, 0.9982, 0.9987, 0.9985, 1.2387), // 2022-01
    month(19024, 0.9891, 1.0131, 1.0131, 1.2145), // 2022-02
    month(19052, 0.9840, 1.0162, 1.0178, 1.1978), // 2022-03
    month(19083, 0.9835, 1.0159, 1.0161, 1.2144), // 2022-04
    month(19113, 0.9879, 1.0091, 1.0082, 1.2120), // 2022-05
    month(19144, 0.9879, 1.0110, 1.0098, 1.1163), // 2022-06
    month(19174, 0.9794, 1.0283, 1.0235, 1.1130), // 2022-07
    month(19205, 0.9792, 1.0198, 1.0193, 1.1189), // 2022-08
    month(19236, 0.9760, 1.0233, 1.0221, 1.0875), // 2022-09
    month(19266, 0.9618, 1.0394, 1.0402, 1.0967), // 2022-10
    month(19297, 0.9565, 1.0455, 1.0457, 1.1281), // 2022-11
    month(19327, 0.9486, 1.0541, 1.0535, 1.0638), // 2022-12
    month(19358, 0.9505, 1.0508, 1.0502, 1.0912), // 2023-01
    month(19389, 0.9546, 1.0473, 1.0470, 1.1572), // 2023-02
    month(19417, 0.9611, 1.0398, 1.0396, 1.2019), // 2023-03
    month(19448, 0.9717, 1.0292, 1.0293, 1.1978), // 2023-04
    month(19478, 0.9681, 1.0326, 1.0311, 1.1699), // 2023-05
    month(19509, 0.9655, 1.0358, 1.0358, 1.1460), // 2023-06
    month(19539, 0.9682, 1.0329, 1.0332, 1.1314), // 2023-07
    month(19570, 0.9705, 1.0307, 1.0381, 1.0884), // 2023-08
    month(19601, 0.9815, 1.0189, 1.0189, 1.0425), // 2023-09
    month(19631, 0.9802, 1.0202, 1.0201, 1.0440), // 2023-10
    month(19662, 0.9808, 1.0195, 1.0193, 1.0413), // 2023-11
    month(19692, 0.9777, 1.0230, 1.0228, 1.0443), // 2023-12
    month(19723, 0.9740, 1.0269, 1.0269, 1.0254), // 2024-01
    month(19754, 0.9726, 1.0284, 1.0285, 1.0363), // 2024-02
    month(19783, 0.9723, 1.0291, 1.0292, 1.0462), // 2024-03
    month(19814, 0.9685, 1.0325, 1.0324, 1.0164), // 2024-04
    month(19844, 0.9742, 1.0272, 1.0272, 1.0443), // 2024-05
    month(19875, 0.9736, 1.0277, 1.0276, 1.0293), // 2024-06
    month(19905, 0.9773, 1.0231, 1.0230, 1.0191), // 2024-07
    month(19936, 0.9795, 1.0207, 1.0209, 1.0287), // 2024-08
    month(19967, 0.9795, 1.0208, 1.0207, 1.0366), // 2024-09
    month(19997, 0.9782, 1.0224, 1.0222, 1.0395), // 2024-10
    month(20028, 0.9811, 1.0202, 1.0201, 1.0331), // 2024-11
    month(20058, 0.9776, 1.0228, 1.0226, 1.0343), // 2024-12
    month(20089, 0.9773, 1.0232, 1.0231, 1.0308), // 2025-01
    month(20120, 0.9817, 1.0189, 1.0192, 1.0340), // 2025-02
    month(20148, 0.9819, 1.0175, 1.0176, 1.0345), // 2025-03
    month(20179, 0.9856, 1.0146, 1.0141, 1.0218), // 2025-04
    month(20209, 0.9847, 1.0154, 1.0155, 1.0227), // 2025-05
    month(20240, 0.9860, 1.0142, 1.0142, 1.0183), // 2025-06
    month(20270, 0.9875, 1.0128, 1.0124, 1.0327), // 2025-07
    month(20301, 0.9872, 1.0131, 1.0133, 1.0240), // 2025-08
    month(20332, 0.9872, 1.0132, 1.0137, 1.0232), // 2025-09
    month(20362, 0.9877, 1.0131, 1.0129, 1.0208), // 2025-10
    month(20393, 0.9897, 1.0108, 1.0106, 1.0201), // 2025-11
    month(20423, 0.9886, 1.0117, 1.0117, 1.0196), // 2025-12
    month(20454, 0.9905, 1.0101, 1.0101, 1.0194), // 2026-01
    month(20485, 0.9900, 1.0098, 1.0105, 1.0177), // 2026-02
    month(20513, 0.9899, 1.0100, 1.0100, 1.0103), // 2026-03
    month(20544, 0.9907, 1.0094, 1.0090, 0.9917), // 2026-04
    month(20574, 0.9911, 1.0091, 1.0091, 1.0180), // 2026-05
    month(20605, 0.9909, 1.0093, 1.0093, 1.0325), // 2026-06
    month(20635, 0.9898, 1.0100, 1.0102, 1.0194), // 2026-07
    month(20666, 0.9917, 1.0086, 1.0086, 1.0399), // 2026-08
    month(20697, 0.9926, 1.0078, 1.0077, 1.0044), // 2026-09
    month(20727, 0.9913, 1.0091, 1.0091, 1.0153), // 2026-10
    month(20758, 0.9922, 1.0082, 1.0079, 1.0127), // 2026-11
    month(20788, 0.9919, 1.0083, 1.0086, 1.0153), // 2026-12
];

#[cfg(test)]
mod tests {
    use super::*;

    const LIVE: Factors = Factors {
        time_ms: 130 * DAY_MS,
        total: 0.99,
        bitcoin: 1.01,
        ether: 1.02,
    };

    #[test]
    fn the_past_is_the_tables_and_runs_into_the_live_factors() {
        let history = [
            month(100, 0.5, 2.0, 2.0, 3.0),
            month(110, 0.7, 1.4, 1.4, 2.0),
        ];
        let total = |day: i64| scale_at(&history, day * DAY_MS, &LIVE).total;
        // Before the first month its factors hold; between two, the line between them.
        assert_eq!(total(90), 0.5);
        assert!((total(105) - 0.6).abs() < 1e-12);
        // After the last, the line to the live factors, which hold from their instant on.
        assert!((total(120) - 0.845).abs() < 1e-12);
        assert_eq!(total(130), 0.99);
        assert_eq!(total(500), 0.99);
        assert_eq!(scale_at(&history, 500 * DAY_MS, &LIVE).leaders, 1.0 / 0.99);
        assert_eq!(scale_at(&[], 0, &LIVE).bitcoin, 1.01);
    }

    #[test]
    fn factors_measured_before_the_last_month_do_not_override_it() {
        let history = [
            month(100, 0.5, 2.0, 2.0, 3.0),
            month(140, 0.7, 1.4, 1.4, 2.0),
        ];
        let total = |day: i64| scale_at(&history, day * DAY_MS, &LIVE).total;
        // No step at the live factors' instant: the months hold.
        assert!((total(130) - 0.65).abs() < 1e-12);
        assert_eq!(total(150), 0.7);
    }

    #[test]
    fn the_months_are_in_order_and_hold_factors() {
        assert!(MONTHS.windows(2).all(|pair| pair[0].day < pair[1].day));
        for m in MONTHS {
            assert!((0.3..=1.1).contains(&m.total), "{m:?}");
            assert!((0.9..=2.0).contains(&m.bitcoin), "{m:?}");
            assert!(m.ether > 0.0 && m.leaders >= 0.0, "{m:?}");
        }
    }
}
