//! The units a large count or sum is abbreviated in, by the interface language. English counts in
//! thousands, `K`, `M`, `B`, `T`, as the exchanges and TradingView write them; Chinese counts in
//! myriads, `万`, `亿`, `万亿` (`萬`, `億`, `萬億` in Traditional), as Chinese market apps do.
//! Every abbreviation is written by [`abbreviate`] and keeps its own precision.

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

/// How a language abbreviates large numbers. Every row of the language table names one, so a new
/// language has to choose.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Counting {
    Thousands,
    Myriads,
    MyriadsTraditional,
}

/// The units of the interface language, largest first.
pub fn count_units() -> &'static [(f64, &'static str)] {
    match current().counting() {
        Counting::Thousands => &THOUSANDS,
        Counting::Myriads => &MYRIADS,
        Counting::MyriadsTraditional => &MYRIADS_HANT,
    }
}

/// The largest unit `value`'s magnitude reaches, or `None` below the smallest: written whole.
pub fn count_unit(value: f64) -> Option<(f64, &'static str)> {
    count_units()
        .iter()
        .copied()
        .find(|(divisor, _)| value.abs() >= *divisor)
}

/// `value` in the largest unit it reaches once written: the figure, with `places(divisor, scaled)`
/// decimals, and the unit, `""` where it stays whole (a divisor of 1). A figure that rounds up to
/// the next unit moves to it: 999,999 is `1` `M`, never `1000` `K`.
pub fn abbreviate(mut value: f64, places: impl Fn(f64, f64) -> usize) -> (String, &'static str) {
    let units = count_units();
    // The unit in use; the end of the table stands for a whole figure.
    let mut index = units
        .iter()
        .position(|(divisor, _)| value.abs() >= *divisor)
        .unwrap_or(units.len());
    loop {
        let (divisor, suffix) = units.get(index).copied().unwrap_or((1.0, ""));
        let scaled = value / divisor;
        let figure = format!("{scaled:.*}", places(divisor, scaled.abs()));
        let written = figure.parse::<f64>().unwrap_or(scaled).abs() * divisor;
        match index.checked_sub(1) {
            Some(above) if written >= units[above].0 => {
                value = written.copysign(value);
                index = above;
            }
            _ => return (figure, suffix),
        }
    }
}

/// `figure` without the trailing zeros of its decimals: `2.50` is `2.5`, `100` stays `100`.
pub fn trimmed(figure: &str) -> &str {
    if figure.contains('.') {
        figure.trim_end_matches('0').trim_end_matches('.')
    } else {
        figure
    }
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
    fn a_figure_that_rounds_up_to_the_next_unit_moves_to_it() {
        let written = |value| {
            let (figure, unit) = abbreviate(value, |_, _| 2);
            format!("{figure}{unit}")
        };
        with_locale(Locale::from_tag("en").unwrap(), || {
            assert_eq!(written(999.999), "1.00K");
            assert_eq!(written(-999_999.0), "-1.00M");
            assert_eq!(written(999_999_999_999.0), "1.00T");
            assert_eq!(written(999.0), "999.00");
        });
        with_locale(Locale::from_tag("zh").unwrap(), || {
            assert_eq!(written(9_999.999), "1.00万");
            assert_eq!(written(99_999_999.0), "1.00亿");
            assert_eq!(written(999_999_999_999.0), "1.00万亿");
        });
    }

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
