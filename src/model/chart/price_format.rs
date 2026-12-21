//! How a chart prints a price: adaptive precision, with a choice of how the very small ones read.
//!
//! * Automatic precision: no decimals from 1,000, two from 1, then four significant digits below
//!   1 (`67,432`, `3,456`, `12.34`, `0.5864`, `0.05864`, `0.003142`). A price tag, the crosshair
//!   and the SELL / BUY pills show the digits a market's price moves in; the exchange's own tick
//!   size is not known, so a price that needs more is pinned in the chart's settings. An axis
//!   label takes the places its tick spacing needs, see [`PriceFormat::format_tick`].
//! * Under 0.001 the zeros are counted, CoinMarketCap style: `0.00000278` reads `0.0₅278`.
//! * A fixed number of decimal places replaces the automatic precision. The Swift app still
//!   counts the zeros of a tiny price then; [`SmallPrices::Decimals`] spells it out instead.
//! * A market that is a sum of trillions ([`PriceFormat::in_units`], from
//!   `DataSource::quoted_in_units`) writes it from the smallest unit up in the interface
//!   language's units (`i18n::number`), four significant digits: `1.737T`, `773.0B`, in Chinese
//!   `1.737万亿`, `7,730亿`. An axis takes the places its tick spacing needs there too (`1.75T`,
//!   `1.80T`). Pinned places write the whole number.
//!
//! Pure: no egui. Only the units follow the language; thousands are grouped with commas and the
//! point is a point.

use crate::format::group_thousands;
use crate::i18n::number::{count_unit, count_units, smallest_count_unit};
use crate::i18n::tr;
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};

/// How a price under [`SMALL_BELOW`] is written.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SmallPrices {
    /// `0.0₅278`: the subscript counts the zeros after the point, three digits follow.
    #[default]
    ZeroCount,
    /// `0.00000278`: every zero written out, to the fixed places or (automatic) three digits
    /// past the zeros.
    Decimals,
}

impl SmallPrices {
    pub const ALL: [Self; 2] = [Self::ZeroCount, Self::Decimals];

    pub fn label(self) -> &'static str {
        match self {
            Self::ZeroCount => tr!("Count the zeros"),
            Self::Decimals => tr!("Write out the zeros"),
        }
    }

    /// A tiny price as this style writes it, for the settings preview.
    pub const fn example(self) -> &'static str {
        match self {
            Self::ZeroCount => "0.0₅278",
            Self::Decimals => "0.00000278",
        }
    }
}

/// A price below this counts its zeros (when it is allowed to).
pub const SMALL_BELOW: f64 = 0.001;
/// The most decimal places a chart can be pinned to.
pub const MAX_DECIMALS: u8 = 12;
/// Written out in full, a price never runs past this many decimals; beyond it the zeros are
/// counted whatever the style says (`0.000000000000000012` is unreadable).
const MAX_WRITTEN_DECIMALS: usize = 16;
/// Digits shown after the zeros of a small price.
const SMALL_DIGITS: usize = 3;
/// From this decade up (the thousands) a price has no decimals: they are noise.
const GROUPED_FROM_DECADE: i32 = 3;

/// A chart's price display: pinned decimal places or automatic, and how a tiny price reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PriceFormat {
    /// `None` chooses the places from the magnitude; `Some(n)` fixes them (at most
    /// [`MAX_DECIMALS`]).
    pub decimals: Option<u8>,
    pub small: SmallPrices,
    /// The market is a sum so large it is written in units from 1,000 up (`1.74T`): a property of
    /// the market, `DataSource::quoted_in_units`, not of the size of a number. Only automatic
    /// precision takes it; pinned places write the whole number. [`plain`](Self::plain) never does.
    pub in_units: bool,
}

impl PriceFormat {
    pub const AUTO: Self = Self {
        decimals: None,
        small: SmallPrices::ZeroCount,
        in_units: false,
    };

    /// How the market `symbol` of `source` writes its prices where it has a way of its own: the
    /// places it is quoted in (`DataSource::quoted_decimals`), or units
    /// (`DataSource::quoted_in_units`); otherwise by their size. A tiny move of a market quoted in
    /// known places is written at those places, not with its zeros counted.
    pub fn quoted(source: DataSource, symbol: &str) -> Self {
        let decimals = source.quoted_decimals(symbol);
        Self {
            decimals,
            small: if decimals.is_some() {
                SmallPrices::Decimals
            } else {
                SmallPrices::ZeroCount
            },
            in_units: source.quoted_in_units(symbol),
        }
    }

    /// `value` as this chart prints it. Not finite reads `—`; zero reads `0` (`0.00` once the
    /// places are fixed); a negative keeps its sign unless it rounds to nothing.
    pub fn format(self, value: f64) -> String {
        self.format_at(value, None)
    }

    /// An axis tick: like [`format`](Self::format), but automatic precision never shows fewer
    /// places than `step` (the distance to the next tick) needs, so neighbouring labels differ.
    pub fn format_tick(self, value: f64, step: f64) -> String {
        self.format_at(value, Some(step))
    }

    /// `value` as a bare number for the clipboard or an editor field: no thousands commas and no
    /// subscript, so it parses back. Pinned places are kept; otherwise it carries the chart's
    /// automatic places but never fewer than two from 1 up (a 118,151 label still copies its
    /// cents) and written-out zeros below 0.001. Not finite is empty.
    pub fn plain(self, value: f64) -> String {
        if !value.is_finite() {
            return String::new();
        }
        let magnitude = value.abs();
        let places = match self.decimals {
            Some(places) => usize::from(places.min(MAX_DECIMALS)),
            None if magnitude == 0.0 => 0,
            None if magnitude < SMALL_BELOW => {
                let (_, exponent) = scientific(magnitude);
                ((-exponent) as usize - 1 + SMALL_DIGITS).min(MAX_WRITTEN_DECIMALS)
            }
            None => auto_places(magnitude).max(if magnitude >= 1.0 { 2 } else { 0 }),
        };
        let text = format!("{magnitude:.places$}");
        if value < 0.0 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
            format!("-{text}")
        } else {
            text
        }
    }

    /// `amount`, the difference of two prices near `price`, to the places `price` is told apart
    /// by (never fewer than two from 1 up), so a small move is not printed finer than the market
    /// or counted in zeros. Beside a price small enough for the zero rules, the amount is written
    /// as a price of its own size, pinned places or not, as the axis writes it.
    pub fn difference(self, amount: f64, price: f64) -> String {
        let magnitude = price.abs();
        if magnitude < SMALL_BELOW {
            return self.format(amount.abs());
        }
        // A move of a sum in units is written in its own unit (`23.04B` on `1.737T`).
        if self.units_apply(magnitude) {
            return if self.units_apply(amount.abs()) {
                units_text(amount.abs(), None)
            } else {
                group_thousands(&format!("{:.0}", amount.abs()))
            };
        }
        let places = match self.decimals {
            Some(places) => usize::from(places.min(MAX_DECIMALS)),
            None => auto_places(magnitude).max(if magnitude >= 1.0 { 2 } else { 0 }),
        };
        group_thousands(&format!("{:.places$}", amount.abs()))
    }

    /// One step of the last place this chart prints `price` to: `1` for 67,432, `0.01` for 12.34,
    /// `0.00001` for 0.056. It is not an exchange's tick (this build knows no market's real tick
    /// size); measurements that count ticks count these, and say so.
    pub fn tick_size(self, price: f64) -> f64 {
        let magnitude = price.abs();
        if self.units_apply(magnitude) {
            let (divisor, _) = unit_of(magnitude);
            return divisor / 10f64.powi(unit_places(magnitude / divisor) as i32);
        }
        let places = match self.decimals {
            Some(places) => usize::from(places.min(MAX_DECIMALS)),
            None if !magnitude.is_finite() || magnitude == 0.0 => 2,
            None if magnitude < SMALL_BELOW => {
                let (_, exponent) = scientific(magnitude);
                ((-exponent) as usize - 1 + SMALL_DIGITS).min(MAX_WRITTEN_DECIMALS)
            }
            None => auto_places(magnitude),
        };
        10f64.powi(-(places as i32))
    }

    /// A price read off the chart by a click: kept to two places past the ones this chart prints
    /// it with, so it holds what was clicked without the digits no click can mean. A small price
    /// keeps at least the digits that tell it apart, however many zeros stand before them: it is
    /// never rounded away to nothing.
    pub fn picked(self, price: f64) -> f64 {
        if !price.is_finite() || price == 0.0 {
            return price;
        }
        if self.units_apply(price.abs()) {
            let grain = self.tick_size(price) / 100.0;
            return (price / grain).round() * grain;
        }
        let printed = (-self.tick_size(price).log10()).round().max(0.0) as usize;
        let zeros = (-decade(price.abs()) - 1).max(0) as usize;
        let telling = if price.abs() < 1.0 {
            zeros + SMALL_DIGITS
        } else {
            0
        };
        let places = (printed + 2).max(telling);
        format!("{price:.places$}").parse().unwrap_or(price)
    }

    fn format_at(self, value: f64, step: Option<f64>) -> String {
        if !value.is_finite() {
            return "—".to_owned();
        }
        let magnitude = value.abs();
        let text = self.magnitude_text(magnitude, step);
        if value < 0.0 && text.chars().any(|c| c.is_ascii_digit() && c != '0') {
            format!("-{text}")
        } else {
            text
        }
    }

    fn magnitude_text(self, magnitude: f64, step: Option<f64>) -> String {
        let fixed = self
            .decimals
            .map(|places| usize::from(places.min(MAX_DECIMALS)));
        if magnitude == 0.0 {
            return fixed.map_or_else(|| "0".to_owned(), |places| format!("{:.places$}", 0.0));
        }
        if magnitude < SMALL_BELOW {
            return self.small_text(magnitude, fixed);
        }
        if self.units_apply(magnitude) {
            return units_text(magnitude, step);
        }
        let places = fixed.unwrap_or_else(|| match step {
            None => auto_places(magnitude),
            Some(step) => places_for_step(step).max(tick_places(magnitude, step)),
        });
        group_thousands(&format!("{magnitude:.places$}"))
    }

    /// Whether `magnitude` is written in units: the market asks for it, the places are automatic
    /// and it is at least the first unit.
    fn units_apply(self, magnitude: f64) -> bool {
        self.in_units
            && self.decimals.is_none()
            && magnitude.is_finite()
            && magnitude >= smallest_count_unit()
    }

    fn small_text(self, magnitude: f64, fixed: Option<usize>) -> String {
        match (self.small, fixed) {
            (SmallPrices::Decimals, Some(places)) => format!("{magnitude:.places$}"),
            (SmallPrices::Decimals, None) => {
                let (_, exponent) = scientific(magnitude);
                // 2.78e-6 has five zeros; three digits after them.
                let places = (-exponent) as usize - 1 + SMALL_DIGITS;
                if places <= MAX_WRITTEN_DECIMALS {
                    format!("{magnitude:.places$}")
                } else {
                    counted_zeros(magnitude)
                }
            }
            (SmallPrices::ZeroCount, _) => counted_zeros(magnitude),
        }
    }
}

/// Significant digits automatic precision keeps below 1, and a figure in units keeps in all.
const SMALL_SIGNIFICANT: usize = 4;

/// The unit a figure of `magnitude` (at least the first unit) starts in, the largest it reaches.
fn unit_of(magnitude: f64) -> (f64, &'static str) {
    count_unit(magnitude).unwrap_or(count_units()[count_units().len() - 1])
}

/// The places that keep four significant digits of a figure `scaled` into its unit: `1.737`,
/// `59.54`, `773.0`.
fn unit_places(scaled: f64) -> usize {
    (SMALL_SIGNIFICANT as i32 - 1 - decade(scaled)).max(0) as usize
}

/// `magnitude` in the unit it reaches, with four significant digits, or to the places the tick
/// `step` needs in that unit. A figure that rounds up to the next unit moves to it (`999.96B` is
/// `1.000T`, never `1000B`).
fn units_text(mut magnitude: f64, step: Option<f64>) -> String {
    let units = count_units();
    let mut index = units
        .iter()
        .position(|(divisor, _)| magnitude >= *divisor)
        .unwrap_or(units.len() - 1);
    loop {
        let (divisor, suffix) = units[index];
        let scaled = magnitude / divisor;
        let places = step.map_or_else(
            || unit_places(scaled),
            |step| places_for_step(step / divisor),
        );
        let text = format!("{scaled:.places$}");
        let rounded = text.parse::<f64>().unwrap_or(scaled);
        if index > 0 && rounded * divisor >= units[index - 1].0 {
            // Written as the figure it rounds to: one of the next unit, not 0.99996 of it.
            magnitude = rounded * divisor;
            index -= 1;
            continue;
        }
        return format!("{}{suffix}", group_thousands(&text));
    }
}

/// The places automatic precision gives `magnitude`: none from 1,000, two from 1, then enough to
/// keep four significant digits. The formatter counts zeros itself for prices under 0.001, but
/// tick spacing can still ask for the precision of a size that small.
fn auto_places(magnitude: f64) -> usize {
    places_at_decade(decade(magnitude))
}

/// The places of every price whose first digit sits in `decade` (`3` is the thousands, `-1` the
/// tenths): a decade is a property of the price as it is, not of the label it rounds to.
fn places_at_decade(decade: i32) -> usize {
    match decade {
        GROUPED_FROM_DECADE.. => 0,
        0..=2 => 2,
        // 0.5 has no zeros after the point, 0.05 has one: the digits start that much later.
        _ => SMALL_SIGNIFICANT + (-decade - 1) as usize,
    }
}

/// The power of ten `magnitude` starts at: `3` for 3,456, `-1` for 0.9999. Read from the number's
/// own digits, so it does not move when a label rounds up to the next decade. Zero and what is
/// not finite have none and read `0`.
fn decade(magnitude: f64) -> i32 {
    let text = format!("{magnitude:e}");
    text.split_once('e')
        .and_then(|(_, exponent)| exponent.parse().ok())
        .unwrap_or_default()
}

/// The least places an axis label has: what a price of this size is printed with, but for a price
/// under 1 taken from the tick spacing, not the label's own size. The labels of one axis cross
/// 0.1 or 0.01 and would otherwise change places in the middle of the column (`0.11`, `0.10`,
/// `0.090`). A step of 0.1 takes the places of the ones (`0.80`, `0.90`, `1.00`).
fn tick_places(value: f64, step: f64) -> usize {
    let magnitude = value.abs();
    if magnitude >= 1.0 || !step.is_finite() || step <= 0.0 {
        return auto_places(magnitude);
    }
    auto_places(magnitude).min(places_at_decade(decade(step) + 1))
}

/// Decimal places that tell apart two ticks `step` apart: `0.5` needs one, `0.25` two, `5` none.
pub(super) fn places_for_step(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 {
        return 0;
    }
    let mut places = (-step.log10()).ceil().max(0.0) as usize;
    while places < usize::from(MAX_DECIMALS) {
        let scaled = step * 10f64.powi(places as i32);
        if (scaled - scaled.round()).abs() < 1e-6 * scaled.max(1.0) {
            break;
        }
        places += 1;
    }
    places.min(usize::from(MAX_DECIMALS))
}

/// `mantissa digits` (`"278"`) and the decimal exponent (`-6`) of `magnitude` rounded to three
/// significant digits. Rounding in the formatter, not a float loop, so `0.00099999` is `100`/`-3`
/// and never `1000`.
fn scientific(magnitude: f64) -> (String, i32) {
    let text = format!("{magnitude:.2e}");
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    (
        mantissa.replace('.', ""),
        exponent.parse().unwrap_or_default(),
    )
}

/// `0.0₅278`: the Swift app's `0.0` + zero count + three digits, for a magnitude under 0.001.
fn counted_zeros(magnitude: f64) -> String {
    let (digits, exponent) = scientific(magnitude);
    let zeros = (-exponent - 1).max(0) as u32;
    format!("0.0{}{digits}", subscript(zeros))
}

fn subscript(number: u32) -> String {
    number
        .to_string()
        .chars()
        .filter_map(|digit| digit.to_digit(10))
        .filter_map(|digit| char::from_u32(0x2080 + digit))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO: PriceFormat = PriceFormat::AUTO;

    fn fixed(places: u8) -> PriceFormat {
        PriceFormat {
            decimals: Some(places),
            small: SmallPrices::ZeroCount,
            in_units: false,
        }
    }

    fn written(decimals: Option<u8>) -> PriceFormat {
        PriceFormat {
            decimals,
            small: SmallPrices::Decimals,
            in_units: false,
        }
    }

    #[test]
    fn automatic_precision_keeps_four_significant_digits_under_one() {
        assert_eq!(AUTO.format(67_432.19), "67,432");
        assert_eq!(AUTO.format(1_000.0), "1,000");
        assert_eq!(AUTO.format(999.994), "999.99");
        assert_eq!(AUTO.format(45.231), "45.23");
        assert_eq!(AUTO.format(1.0), "1.00");
        assert_eq!(AUTO.format(0.999), "0.9990");
        assert_eq!(AUTO.format(0.5), "0.5000");
        assert_eq!(AUTO.format(0.123_456), "0.1235");
        assert_eq!(AUTO.format(0.1), "0.1000");
        assert_eq!(AUTO.format(0.056_78), "0.05678");
        assert_eq!(AUTO.format(0.058_641), "0.05864");
        assert_eq!(AUTO.format(0.01), "0.01000");
        assert_eq!(AUTO.format(0.009_1), "0.009100");
        assert_eq!(AUTO.format(0.003_14), "0.003140");
        assert_eq!(AUTO.format(0.001_234_6), "0.001235");
        assert_eq!(AUTO.format(1_234_567.8), "1,234,568");
    }

    fn units() -> PriceFormat {
        PriceFormat {
            in_units: true,
            ..AUTO
        }
    }

    #[test]
    fn a_market_in_units_writes_four_significant_digits() {
        let total = units();
        assert_eq!(total.format(1_736_116_730_239.0), "1.736T");
        assert_eq!(total.format(773_040_000_000.0), "773.0B");
        assert_eq!(total.format(59_540_000_000.0), "59.54B");
        assert_eq!(total.format(4_321_000_000.0), "4.321B");
        assert_eq!(total.format(2_500_000.0), "2.500M");
        assert_eq!(total.format(-23_040_000_000.0), "-23.04B");
        assert_eq!(total.format(0.0), "0");
        assert_eq!(total.format(f64::NAN), "—");
        // Under the first unit it is a price like any other.
        assert_eq!(total.format(999.994), "999.99");
        assert_eq!(total.format(12.5), "12.50");
        assert_eq!(total.format(1_000.0), "1.000K");
    }

    #[test]
    fn a_figure_that_rounds_up_to_the_next_unit_is_written_in_it() {
        let total = units();
        assert_eq!(total.format(999_960_000_000.0), "1.000T");
        assert_eq!(total.format(999_940_000_000.0), "999.9B");
        assert_eq!(total.format_tick(999_960_000_000.0, 5e10), "1.00T");
        assert_eq!(total.format(1_234_000_000_000_000.0), "1,234T");
        let zh = crate::i18n::Locale::from_tag("zh").unwrap();
        crate::i18n::with_locale(zh, || {
            assert_eq!(total.format(1_736_116_730_239.0), "1.736万亿");
            assert_eq!(total.format(773_040_000_000.0), "7,730亿");
            assert_eq!(total.format(99_996_000.0), "1.000亿");
            assert_eq!(total.format(9_999.0), "9,999");
            assert_eq!(total.format_tick(9.5e11, 5e10), "9,500亿");
        });
    }

    #[test]
    fn an_axis_in_units_takes_the_places_its_spacing_needs() {
        let total = units();
        // Steps of 50B: 1.75T and 1.80T differ, and the unit changes where the figure does.
        assert_eq!(total.format_tick(1.75e12, 5e10), "1.75T");
        assert_eq!(total.format_tick(1.80e12, 5e10), "1.80T");
        assert_eq!(total.format_tick(9.5e11, 5e10), "950B");
        assert_eq!(total.format_tick(1.0e12, 5e10), "1.00T");
        assert_eq!(total.format_tick(3.1e12, 1e11), "3.1T");
        assert_eq!(total.format_tick(3.0e12, 1e12), "3T");
        assert_eq!(total.format_tick(-2.5e11, 5e10), "-250B");
        assert_eq!(total.format_tick(0.0, 5e10), "0");
        // Every label of an axis from 0.85T to 1.25T tells its neighbour apart.
        let labels: Vec<String> = (0..9)
            .map(|index| total.format_tick(8.5e11 + f64::from(index) * 5e10, 5e10))
            .collect();
        assert_eq!(
            labels,
            [
                "850B", "900B", "950B", "1.00T", "1.05T", "1.10T", "1.15T", "1.20T", "1.25T"
            ]
        );
        // A market that is not in units keeps every digit.
        assert_eq!(AUTO.format_tick(1.75e12, 5e10), "1,750,000,000,000");
    }

    #[test]
    fn a_difference_in_units_is_written_in_its_own() {
        let total = units();
        assert_eq!(total.difference(-23_040_000_000.0, 1.736e12), "23.04B");
        assert_eq!(total.difference(1.2e12, 1.736e12), "1.200T");
        assert_eq!(total.difference(500.0, 1.736e12), "500");
        assert_eq!(
            AUTO.difference(23_040_000_000.0, 1.736e12),
            "23,040,000,000.00"
        );
    }

    #[test]
    fn the_clipboard_and_the_editor_still_get_the_whole_number() {
        let total = units();
        assert_eq!(total.plain(1_736_116_730_239.4), "1736116730239.40");
        assert_eq!(total.plain(773_040_000_000.0), "773040000000.00");
        assert_eq!(total.plain(-2.5e12), "-2500000000000.00");
    }

    #[test]
    fn pinned_places_write_a_market_in_units_in_full() {
        let pinned = PriceFormat {
            decimals: Some(0),
            in_units: true,
            ..AUTO
        };
        assert_eq!(pinned.format(1_736_116_730_239.0), "1,736,116,730,239");
        assert_eq!(pinned.format_tick(1.75e12, 5e10), "1,750,000,000,000");
        assert_eq!(pinned.tick_size(1.736e12), 1.0);
    }

    #[test]
    fn the_tick_and_a_picked_price_are_those_of_the_units_printed() {
        let total = units();
        // 1.736T is printed to a thousandth of a trillion; a click keeps two places more.
        assert_eq!(total.tick_size(1_736_116_730_239.0), 1e9);
        assert_eq!(total.tick_size(773_040_000_000.0), 1e8);
        assert_eq!(total.picked(1_736_116_730_239.0), 1_736_120_000_000.0);
        assert_eq!(total.picked(-1_736_116_730_239.0), -1_736_120_000_000.0);
        // Below the first unit nothing changes.
        assert_eq!(total.tick_size(12.5), AUTO.tick_size(12.5));
        assert_eq!(total.picked(12.3456), AUTO.picked(12.3456));
    }

    #[test]
    fn a_market_says_for_itself_how_it_writes_its_prices() {
        use degenview_market_core::DataSource::{Binance, CryptoCap, Oanda, Yahoo};
        let total = PriceFormat::quoted(CryptoCap, "TOTAL");
        assert!(total.in_units && total.decimals.is_none());
        assert_eq!(total.format(1_736_116_730_239.0), "1.736T");
        // A dominance is a percent to two places.
        let dominance = PriceFormat::quoted(CryptoCap, "BTC.D");
        assert!(!dominance.in_units);
        assert_eq!(dominance.format(55.4812), "55.48");
        assert_eq!(
            PriceFormat::quoted(Yahoo, "^GSPC").format(5_321.456),
            "5,321.46"
        );
        assert_eq!(
            PriceFormat::quoted(Oanda, "EUR_USD").format(1.08295),
            "1.08295"
        );
        assert_eq!(PriceFormat::quoted(Binance, "BTCUSDT"), AUTO);
        // Not the size of a number: a coin worth trillions is still written in full.
        assert_eq!(
            PriceFormat::quoted(Binance, "BTCUSDT").format(2.5e12),
            "2,500,000,000,000"
        );
    }

    #[test]
    fn automatic_precision_uses_the_price_before_rounding_to_a_new_decade() {
        assert_eq!(AUTO.format(0.9999), "0.9999");
        // Four significant digits, not the three of a label that rounds to 0.100.
        assert_eq!(AUTO.format(0.09999), "0.09999");
        assert_eq!(AUTO.format(0.0995), "0.09950");
    }

    #[test]
    fn a_decade_is_read_from_the_number_not_from_a_rounded_label() {
        assert_eq!(decade(3_456.0), 3);
        assert_eq!(decade(1_000.0), 3);
        assert_eq!(decade(999.999), 2);
        assert_eq!(decade(1.0), 0);
        assert_eq!(decade(0.999_999_999_999_999_9), -1);
        assert_eq!(decade(0.1), -1);
        assert_eq!(decade(0.000_5), -4);
        assert_eq!(decade(0.0), 0);
        assert_eq!(decade(f64::NAN), 0);
    }

    #[test]
    fn automatic_places_never_fail_around_a_power_of_ten() {
        for exponent in -30..=4 {
            let power = 10f64.powi(exponent);
            let below = f64::from_bits(power.to_bits() - 1);
            let above = f64::from_bits(power.to_bits() + 1);
            for price in [below, power, above] {
                let _ = AUTO.format(price);
                let _ = AUTO.plain(price);
                let _ = AUTO.tick_size(price);
                let _ = AUTO.format_tick(price, price / 10.0);
            }
        }
    }

    #[test]
    fn every_automatic_label_below_a_thousand_has_the_places_of_its_size() {
        // The places only ever grow as the price shrinks, so a fall never loses a digit.
        let mut last = 0;
        for exponent in (-30..=3).rev() {
            let places = auto_places(10f64.powf(f64::from(exponent) / 10.0));
            assert!(places >= last, "{exponent}: {places} < {last}");
            last = places;
        }
    }

    #[test]
    fn a_tiny_price_counts_its_zeros() {
        assert_eq!(AUTO.format(0.000_002_78), "0.0₅278");
        assert_eq!(AUTO.format(0.000_9), "0.0₃900");
        assert_eq!(AUTO.format(0.000_012_34), "0.0₄123");
        assert_eq!(AUTO.format(0.000_000_000_5), "0.0₉500");
        assert_eq!(AUTO.format(1.5e-120), "0.0₁₁₉150");
    }

    #[test]
    fn counted_zeros_roll_over_instead_of_printing_a_fourth_digit() {
        // 0.00099999 rounds to 0.00100: two zeros and 100, as the Swift loop's overflow branch.
        assert_eq!(AUTO.format(0.000_999_99), "0.0₂100");
        assert_eq!(AUTO.format(0.000_099_999), "0.0₃100");
        assert_eq!(AUTO.format(0.000_1), "0.0₃100");
    }

    #[test]
    fn pinned_places_replace_the_automatic_precision() {
        assert_eq!(fixed(0).format(67_432.19), "67,432");
        assert_eq!(fixed(3).format(67_432.19), "67,432.190");
        assert_eq!(fixed(2).format(1_234_567.891), "1,234,567.89");
        assert_eq!(fixed(6).format(0.5), "0.500000");
        assert_eq!(fixed(2).format(0.0), "0.00");
        assert_eq!(fixed(40).format(1.5), "1.500000000000");
    }

    #[test]
    fn a_pinned_chart_still_counts_the_zeros_of_a_tiny_price_as_swift_does() {
        assert_eq!(fixed(2).format(0.000_002_78), "0.0₅278");
        assert_eq!(fixed(8).format(0.000_002_78), "0.0₅278");
    }

    #[test]
    fn writing_the_zeros_out_follows_the_places_or_the_magnitude() {
        assert_eq!(written(Some(8)).format(0.000_002_78), "0.00000278");
        assert_eq!(written(Some(4)).format(0.000_002_78), "0.0000");
        assert_eq!(written(None).format(0.000_002_78), "0.00000278");
        assert_eq!(written(None).format(0.000_000_012_345), "0.0000000123");
        // A price that would need more than sixteen decimals counts instead.
        assert_eq!(written(None).format(1.2e-20), "0.0₁₉120");
        // The prices above 0.001 are not small.
        assert_eq!(written(None).format(0.5), AUTO.format(0.5));
        assert_eq!(written(None).format(67_432.19), "67,432");
    }

    #[test]
    fn zero_negative_and_not_a_number() {
        assert_eq!(AUTO.format(0.0), "0");
        assert_eq!(AUTO.format(-0.0), "0");
        assert_eq!(AUTO.format(-12.3456), "-12.35");
        assert_eq!(AUTO.format(-0.000_002_78), "-0.0₅278");
        assert_eq!(fixed(2).format(-0.001), "0.00", "no minus on a zero");
        assert_eq!(
            written(Some(2)).format(-0.000_000_1),
            "0.00",
            "no minus on a zero"
        );
        assert_eq!(AUTO.format(f64::NAN), "—");
        assert_eq!(AUTO.format(f64::INFINITY), "—");
    }

    #[test]
    fn ticks_show_the_places_their_step_needs() {
        assert_eq!(AUTO.format_tick(67_432.5, 0.5), "67,432.5");
        assert_eq!(AUTO.format_tick(67_433.0, 0.5), "67,433.0");
        assert_eq!(AUTO.format_tick(67_432.25, 0.25), "67,432.25");
        assert_eq!(AUTO.format_tick(67_430.0, 10.0), "67,430");
        assert_eq!(AUTO.format_tick(12.34, 0.01), "12.34");
        // Never fewer places than the price's own precision, and never more than pinned.
        assert_eq!(AUTO.format_tick(1.5, 0.5), "1.50");
        assert_eq!(fixed(1).format_tick(67_432.26, 0.25), "67,432.3");
        // A tiny price does not take decimals from its step.
        assert_eq!(AUTO.format_tick(0.000_002_78, 0.000_000_1), "0.0₅278");
    }

    #[test]
    fn an_axis_below_one_keeps_its_places_across_a_decade() {
        // 0.11 and 0.09 sit on one axis: the column must not go from two places to three.
        let labels: Vec<_> = [0.11, 0.10, 0.09, 0.08]
            .into_iter()
            .map(|value| AUTO.format_tick(value, 0.01))
            .collect();
        assert_eq!(labels, ["0.1100", "0.1000", "0.0900", "0.0800"]);
        // A finer step is not cut to the coarser column.
        assert_eq!(AUTO.format_tick(0.058_5, 0.000_5), "0.05850");
        assert_eq!(AUTO.format_tick(0.058_55, 0.000_05), "0.05855");
    }

    #[test]
    fn a_step_of_a_tenth_takes_the_places_of_the_ones() {
        // 0.8, 0.9, 1.0 and 1.1 are one column: the labels under 1 do not write more places.
        let labels: Vec<_> = [0.8, 0.9, 1.0, 1.1]
            .into_iter()
            .map(|value| AUTO.format_tick(value, 0.1))
            .collect();
        assert_eq!(labels, ["0.80", "0.90", "1.00", "1.10"]);
        // Just below a tenth is a finer step, not the same one with noise.
        assert_eq!(AUTO.format_tick(0.8, 0.099), "0.8000");
    }

    #[test]
    fn the_step_places() {
        assert_eq!(places_for_step(5.0), 0);
        assert_eq!(places_for_step(0.5), 1);
        assert_eq!(places_for_step(0.25), 2);
        assert_eq!(places_for_step(0.02), 2);
        assert_eq!(places_for_step(2.5), 1);
        assert_eq!(places_for_step(0.0), 0);
        assert_eq!(places_for_step(f64::NAN), 0);
    }

    #[test]
    fn the_settings_examples_are_what_the_formatter_writes() {
        for style in SmallPrices::ALL {
            let format = PriceFormat {
                decimals: None,
                small: style,
                in_units: false,
            };
            assert_eq!(format.format(0.000_002_78), style.example());
        }
    }

    #[test]
    fn the_style_reads_as_snake_case_and_defaults_to_counting() {
        assert_eq!(
            serde_json::to_string(&SmallPrices::Decimals).unwrap(),
            "\"decimals\""
        );
        assert_eq!(SmallPrices::default(), SmallPrices::ZeroCount);
    }

    #[test]
    fn plain_is_a_parseable_number_with_the_charts_places() {
        assert_eq!(AUTO.plain(118_150.99), "118150.99");
        assert_eq!(AUTO.plain(45.231), "45.23");
        assert_eq!(AUTO.plain(0.123_456), "0.1235");
        assert_eq!(AUTO.plain(0.003_14), "0.003140");
        assert_eq!(AUTO.plain(0.000_002_78), "0.00000278");
        assert_eq!(AUTO.plain(0.0), "0");
        assert_eq!(AUTO.plain(-12.345), "-12.35");
        assert_eq!(AUTO.plain(f64::NAN), "");
        assert_eq!(fixed(3).plain(67_432.19), "67432.190");
        assert_eq!(written(Some(8)).plain(0.000_002_78), "0.00000278");
        for value in [118_150.99, 0.0031, 0.000_002_78, 7.5] {
            let text = AUTO.plain(value);
            let parsed: f64 = text.parse().expect("plain text parses");
            assert!((parsed - value).abs() <= value * 0.01, "{text}");
        }
    }

    #[test]
    fn a_tick_is_one_step_of_the_last_place_the_chart_prints() {
        let auto = PriceFormat::AUTO;
        assert_eq!(auto.tick_size(67_432.0), 1.0);
        assert_eq!(auto.tick_size(1_000.0), 1.0);
        assert_eq!(auto.tick_size(12.34), 0.01);
        assert_eq!(auto.tick_size(0.5), 0.0001);
        assert_eq!(auto.tick_size(0.056), 0.00001);
        assert_eq!(auto.tick_size(0.0031), 0.000001);
        // Under 0.001 it is the place of the third digit after the zeros: 0.0000278 -> 7 places.
        assert_eq!(auto.tick_size(0.0000278), 1e-7);
        // A sign changes nothing; nothing to go on is a cent.
        assert_eq!(auto.tick_size(-12.34), 0.01);
        assert_eq!(auto.tick_size(0.0), 0.01);
        assert_eq!(auto.tick_size(f64::NAN), 0.01);
        // Pinned places are the places.
        let pinned = PriceFormat {
            decimals: Some(3),
            small: SmallPrices::ZeroCount,
            in_units: false,
        };
        assert_eq!(pinned.tick_size(67_432.0), 0.001);
        assert_eq!(pinned.tick_size(0.0000278), 0.001);
        let none = PriceFormat {
            decimals: Some(0),
            small: SmallPrices::ZeroCount,
            in_units: false,
        };
        assert_eq!(none.tick_size(12.34), 1.0);
    }

    #[test]
    fn a_picked_price_keeps_two_places_past_the_printed_ones() {
        assert_eq!(PriceFormat::AUTO.picked(327.110_234_5), 327.1102);
        assert_eq!(PriceFormat::AUTO.picked(77_058.041_234), 77_058.04);
        assert_eq!(PriceFormat::AUTO.picked(0.003_142_789_123), 0.003_142_79);
    }

    #[test]
    fn a_picked_price_is_never_rounded_away_to_nothing() {
        // Printed with counted zeros, past the 16 decimals a price is written out to.
        assert_eq!(PriceFormat::AUTO.picked(2.78e-19), 2.78e-19);
        assert_eq!(PriceFormat::AUTO.picked(-2.78e-19), -2.78e-19);
        // A chart pinned to fewer places than the price needs.
        let pinned = PriceFormat {
            decimals: Some(2),
            ..PriceFormat::AUTO
        };
        assert_eq!(pinned.picked(0.002), 0.002);
        assert_eq!(pinned.picked(0.0), 0.0);
    }

    #[test]
    fn a_tiny_move_keeps_its_digits_under_pinned_places_as_the_axis_does() {
        assert_eq!(fixed(2).difference(0.000_001, 0.000_003), "0.0₅100");
        assert_eq!(fixed(2).format(0.000_003), "0.0₅300");
        assert_eq!(
            written(Some(8)).difference(0.000_001, 0.000_003),
            "0.00000100"
        );
        assert_eq!(AUTO.difference(0.000_001, 0.000_003), "0.0₅100");
        // A price of ordinary size keeps its pinned places, however small the move.
        assert_eq!(fixed(2).difference(0.000_02, 1.001_12), "0.00");
    }
}
