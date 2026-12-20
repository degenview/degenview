//! One release, what the provider says about it and how its figures are written.

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

/// One release or event of an economy.
#[derive(Clone, Debug, PartialEq)]
pub struct EconomicEvent {
    /// When it is published, or the day it falls on where [`Self::exact_time`] is off.
    pub at_ms: i64,
    /// The economy's two-letter code in lower case: `us`, `eu`.
    pub country: String,
    /// As the provider names it; data, not translated.
    pub name: String,
    pub actual: Option<f64>,
    pub forecast: Option<f64>,
    /// The figure before this one, as last revised.
    pub prior: Option<f64>,
    pub unit: Unit,
    /// Decimals the figures are published with.
    pub digits: u8,
    /// Whether the time of day is known, not only the date.
    pub exact_time: bool,
    /// How much the provider rates it. Charts mark only [`Importance::High`].
    pub importance: Importance,
    /// The provider's category; none for one it names no category of, or one not known here.
    pub sector: Option<Sector>,
}

/// How much a release matters, as the provider rates it.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub enum Importance {
    /// A holiday.
    #[default]
    None,
    Low,
    Medium,
    High,
}

/// What a release is about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sector {
    Gdp,
    Jobs,
    Prices,
    Money,
    Trade,
    Government,
    Business,
    Consumer,
    Housing,
    Market,
    Holidays,
}

impl Sector {
    pub const ALL: [Self; 11] = [
        Self::Gdp,
        Self::Jobs,
        Self::Prices,
        Self::Money,
        Self::Trade,
        Self::Government,
        Self::Business,
        Self::Consumer,
        Self::Housing,
        Self::Market,
        Self::Holidays,
    ];
}

/// An economy the calendar carries, named as the provider names it; data, not translated.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Country {
    /// The two-letter code, in lower case once read.
    pub code: String,
    pub name: String,
}

/// How a release's figures are written.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Unit {
    pub percent: bool,
    /// The letter of the figures' magnitude: `K`, `M`, `B`, `T`.
    pub scale: Option<char>,
}

impl EconomicEvent {
    /// A figure as TradingView writes it: `2.9%`, `181K`, `1.191M`; a dash for none.
    pub fn figure(&self, value: Option<f64>) -> String {
        let Some(value) = value else {
            return "—".to_owned();
        };
        let mut text = format!("{value:.*}", usize::from(self.digits.min(6)));
        if text.contains('.') {
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if text == "-0" {
            text.remove(0);
        }
        if let Some(scale) = self.unit.scale {
            text.push(scale);
        }
        if self.unit.percent {
            text.push('%');
        }
        text
    }
}
