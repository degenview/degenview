//! The units a large count or sum is abbreviated in, by the interface language. English counts in
//! thousands, `K`, `M`, `B`, `T`, as the exchanges and TradingView write them; Chinese counts in
//! myriads, `万`, `亿`, `万亿` (`萬`, `億`, `萬億` in Traditional), as Chinese market apps do.
//! Every abbreviation takes its units from here and keeps its own precision.

use super::active::current;

/// Units in thousands, largest first.
const THOUSANDS: [(f64, &str); 4] = [
    (1_000_000_000_000.0, "T"),
    (1_000_000_000.0, "B"),
    (1_000_000.0, "M"),
    (1_000.0, "K"),
];

/// Units in myriads, largest first.
const MYRIADS: [(f64, &str); 3] = [
    (1_000_000_000_000.0, "万亿"),
    (100_000_000.0, "亿"),
    (10_000.0, "万"),
];

/// The myriads as Traditional Chinese writes them.
const MYRIADS_HANT: [(f64, &str); 3] = [
    (1_000_000_000_000.0, "萬億"),
    (100_000_000.0, "億"),
    (10_000.0, "萬"),
];

/// The units of the interface language, largest first.
pub fn count_units() -> &'static [(f64, &'static str)] {
    match current().tag() {
        "zh" => &MYRIADS,
        "zh-Hant" => &MYRIADS_HANT,
        _ => &THOUSANDS,
    }
}

/// The largest unit `value`'s magnitude reaches, or `None` below the smallest: written whole.
pub fn count_unit(value: f64) -> Option<(f64, &'static str)> {
    count_units()
        .iter()
        .copied()
        .find(|(divisor, _)| value.abs() >= *divisor)
}

/// The divisor of the smallest unit: where abbreviating starts.
pub fn smallest_count_unit() -> f64 {
    count_units()[count_units().len() - 1].0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Locale, with_locale};

    #[test]
    fn english_counts_in_thousands_and_chinese_in_myriads() {
        let en = Locale::from_tag("en").unwrap();
        with_locale(en, || {
            assert_eq!(count_unit(22_680_000.0), Some((1_000_000.0, "M")));
            assert_eq!(count_unit(-1_500.0), Some((1_000.0, "K")));
            assert_eq!(count_unit(999.0), None);
        });
        let zh = Locale::from_tag("zh").unwrap();
        with_locale(zh, || {
            assert_eq!(count_unit(22_680_000.0), Some((10_000.0, "万")));
            assert_eq!(count_unit(350_000_000.0), Some((100_000_000.0, "亿")));
            assert_eq!(count_unit(2e12), Some((1e12, "万亿")));
            assert_eq!(count_unit(9_999.0), None);
            assert_eq!(smallest_count_unit(), 10_000.0);
        });
        let hant = Locale::from_tag("zh-Hant").unwrap();
        with_locale(hant, || {
            assert_eq!(count_unit(-50_000.0), Some((10_000.0, "萬")))
        });
    }
}
