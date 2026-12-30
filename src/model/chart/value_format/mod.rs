//! How an indicator writes its numbers: `format` and `precision` of its `indicator()` call. The
//! legend's values and the pane's price scale both read it.

#[cfg(test)]
mod tests;

use crate::model::PriceFormat;
use crate::model::watchlist::quote::{compact_number, compact_tick};

/// What a value reads where the indicator has none on the bar.
pub const NO_VALUE: &str = "∅";

/// How an indicator's values are written: its `format` and `precision`, else as what it sits on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueFormat {
    Price(PriceFormat),
    Fixed(u8),
    Volume,
    Percent(u8),
}

impl ValueFormat {
    /// `format` and `precision` are the script's declaration's; `inherited` is what the pane or
    /// the price chart writes numbers with.
    pub fn declared(format: Option<&str>, precision: Option<i64>, inherited: PriceFormat) -> Self {
        let places = precision.map(|places| places.clamp(0, 16) as u8);
        match format {
            // A compiled declaration holds the constant's value, not its name.
            Some("volume") => Self::Volume,
            Some("percent") => Self::Percent(places.unwrap_or(2)),
            _ => places.map_or(Self::Price(inherited), Self::Fixed),
        }
    }

    pub fn text(self, value: Option<f64>) -> String {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            return NO_VALUE.to_owned();
        };
        match self {
            Self::Price(format) => format.format(value),
            Self::Fixed(places) => format!("{value:.*}", usize::from(places)),
            Self::Volume => compact_number(value),
            Self::Percent(places) => format!("{value:.*}%", usize::from(places)),
        }
    }

    /// A scale's label at `value`, with `step` from one label to the next. A price and a volume
    /// take their places from the step; another declared format writes a label as it writes a
    /// value.
    pub fn tick(self, value: f64, step: f64) -> String {
        match self {
            Self::Price(format) => format.format_tick(value, step),
            Self::Volume if value.is_finite() => compact_tick(value, step),
            _ => self.text(Some(value)),
        }
    }
}
