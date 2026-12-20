//! One release and how its figures are written.

#[cfg(test)]
mod tests;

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
