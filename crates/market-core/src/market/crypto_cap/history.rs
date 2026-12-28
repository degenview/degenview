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
//! over CoinMarketCap's daily readings at the same midnight, and every daily close of July 2017, on
//! the 14th of which TradingView widened its list at once (measured 2026-12-28: the line between
//! two weekly closes put `OTHERS.D` at a third of its figure on the 12th). Against its weekly closes, which the
//! table is not made of, `OTHERS.D` is off by 0.5 points on average in 2021 and 0.15 to 0.4 since
//! (4.2 and 0.3 to 3.9 without), `BTC.D` by 0.03 to 0.16. The table is not extended by itself:
//! months after its last are the line to today's factors.
//!
//! Before July 2017 TradingView has no `ETH.D` and its `TOTAL` barely counts Ether: there Ether's
//! factor only leaves room for what its `BTC.D` and `OTHERS.D` take, and `ETH.D`, `OTHERS` and
//! `OTHERS.D` are not charted ([`super::CryptoCap::value`]).

use super::Factors;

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

/// TradingView's month ends, oldest first.
#[rustfmt::skip]
pub const TRADINGVIEW: &[Month] = &[
    month(16191, 0.9122, 1.0976, 1.0962, 0.0000), // 2014-05
    month(16222, 0.9350, 1.0747, 1.0695, 0.0000), // 2014-06
    month(16252, 0.9337, 1.0638, 1.0710, 0.0000), // 2014-07
    month(16283, 0.9315, 1.0645, 1.0736, 0.0051), // 2014-08
    month(16314, 0.9383, 1.0683, 1.0657, 0.0124), // 2014-09
    month(16344, 0.9300, 1.0847, 1.0752, 0.0065), // 2014-10
    month(16375, 0.9157, 1.0882, 1.0920, 0.0039), // 2014-11
    month(16405, 0.8886, 1.1214, 1.1254, 0.0029), // 2014-12
    month(16436, 0.7952, 1.2583, 1.2576, 0.0017), // 2015-01
    month(16467, 0.8217, 1.2149, 1.2170, 0.0022), // 2015-02
    month(16495, 0.8479, 1.1735, 1.1794, 0.0042), // 2015-03
    month(16526, 0.8891, 1.1239, 1.1247, 0.0165), // 2015-04
    month(16556, 0.8878, 1.1264, 1.1264, 0.0095), // 2015-05
    month(16587, 0.8721, 1.1397, 1.1466, 0.0088), // 2015-06
    month(16617, 0.8422, 1.1827, 1.1874, 0.0065), // 2015-07
    month(16648, 0.8669, 1.1503, 1.1535, 0.0090), // 2015-08
    month(16679, 0.8473, 1.1776, 0.0466, 0.0000), // 2015-09
    month(16709, 0.8768, 1.1403, 0.0809, 0.0000), // 2015-10
    month(16740, 0.8842, 1.1117, 0.0518, 0.0000), // 2015-11
    month(16770, 0.9195, 1.0851, 0.2039, 0.0000), // 2015-12
    month(16801, 0.9209, 1.0849, 0.1915, 0.0000), // 2016-01
    month(16832, 0.8887, 1.1222, 0.0774, 0.0000), // 2016-02
    month(16861, 0.8505, 1.1682, 0.0449, 0.0000), // 2016-03
    month(16892, 0.8001, 1.2422, 0.0345, 0.0000), // 2016-04
    month(16922, 0.8369, 1.1927, 0.0390, 0.0000), // 2016-05
    month(16953, 0.8115, 1.2333, 0.0191, 0.0000), // 2016-06
    month(16983, 0.8451, 1.1857, 0.0343, 0.0000), // 2016-07
    month(17014, 0.8385, 1.1905, 0.0403, 0.0000), // 2016-08
    month(17045, 0.8334, 1.2031, 0.1462, 0.0000), // 2016-09
    month(17075, 0.8208, 1.2157, 0.1417, 0.0000), // 2016-10
    month(17106, 0.8521, 1.1676, 0.1017, 0.0000), // 2016-11
    month(17136, 0.8768, 1.1341, 0.2080, 0.0000), // 2016-12
    month(17167, 0.9220, 1.0960, 0.6405, 0.0000), // 2017-01
    month(17198, 0.8957, 1.1165, 0.4882, 0.0000), // 2017-02
    month(17226, 0.9042, 1.1198, 0.3156, 0.0000), // 2017-03
    month(17257, 0.7618, 1.3271, 0.3133, 0.0000), // 2017-04
    month(17287, 0.7116, 1.4201, 0.4608, 0.0000), // 2017-05
    month(17318, 0.6376, 1.5781, 0.7313, 0.0000), // 2017-06
    month(17348, 0.5661, 1.7395, 0.6706, 0.0000), // 2017-07
    month(17349, 0.5759, 1.7206, 0.6825, 0.0000), // 2017-07-01
    month(17350, 0.5796, 1.7316, 0.6909, 0.0000), // 2017-07-02
    month(17351, 0.5759, 1.7225, 0.6975, 0.0000), // 2017-07-03
    month(17352, 0.5825, 1.7185, 0.6753, 0.0000), // 2017-07-04
    month(17353, 0.5906, 1.7035, 0.7119, 0.0000), // 2017-07-05
    month(17354, 0.5884, 1.6966, 0.7212, 0.0000), // 2017-07-06
    month(17355, 0.5941, 1.6644, 0.7109, 0.0000), // 2017-07-07
    month(17356, 0.5911, 1.6740, 0.6990, 0.0000), // 2017-07-08
    month(17357, 0.5960, 1.6661, 0.7094, 0.0000), // 2017-07-09
    month(17358, 0.5993, 1.6288, 0.6538, 0.0000), // 2017-07-10
    month(17359, 0.6144, 1.6077, 0.6376, 0.0000), // 2017-07-11
    month(17360, 0.5889, 1.6840, 0.6561, 0.0000), // 2017-07-12
    month(17361, 0.6034, 1.6444, 0.6584, 0.0000), // 2017-07-13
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
    month(17379, 0.8792, 1.1372, 1.1544, 0.7152), // 2017-08
    month(17410, 0.8815, 1.1422, 1.1481, 0.8507), // 2017-09
    month(17440, 0.8977, 1.1097, 1.1139, 0.8730), // 2017-10
    month(17471, 0.9209, 1.0868, 1.0730, 0.8723), // 2017-11
    month(17501, 0.9063, 1.0741, 1.0824, 0.9324), // 2017-12
    month(17532, 0.8738, 1.1206, 1.0839, 1.0769), // 2018-01
    month(17563, 0.8744, 1.1293, 1.1351, 1.1182), // 2018-02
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
        assert!(TRADINGVIEW.windows(2).all(|pair| pair[0].day < pair[1].day));
        for m in TRADINGVIEW {
            assert!((0.3..=1.1).contains(&m.total), "{m:?}");
            assert!((0.9..=2.0).contains(&m.bitcoin), "{m:?}");
            assert!(m.ether > 0.0 && m.leaders >= 0.0, "{m:?}");
        }
    }
}
