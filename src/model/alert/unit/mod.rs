//! What an alert's prices are written in: the market's own quote, or a currency the quote is
//! converted to before it is compared.
//!
//! A market's price is in its quote (`DataSource::price_currency`): euros on `BTC-EUR`, dollars
//! or a dollar coin on `BTCUSDT`. [`PriceUnit::Quote`] is that price as it comes. A conversion is
//! possible where the quote is a dollar or one of the [`AlertCurrency`]s, the currencies there are
//! rates for; a market priced in anything else (bitcoin, lira) is only watched in its own quote.

use crate::format::{group_thousands, in_currency};
use crate::model::alert::{AlertAsset, AlertCurrency};
use degenview_market_core::market::currency::is_dollar_quote;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What one US dollar buys of each currency but the dollar.
pub type FxRates = HashMap<AlertCurrency, f64>;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(from = "Stored", into = "Stored")]
pub enum PriceUnit {
    /// The market's price as its quote states it.
    #[default]
    Quote,
    /// The quote converted to this currency, which is not the one the market is priced in.
    Converted(AlertCurrency),
}

/// The stored fields, inside the alert's own object. `currency: "Usd"` alone has always been the
/// market's unconverted price, whatever its quote, and stays so; so older builds read every unit
/// but converted dollars as they wrote it.
#[derive(Deserialize, Serialize)]
struct Stored {
    #[serde(default)]
    currency: AlertCurrency,
    /// `currency: "Usd"` means dollars, converted from a quote that is not a dollar.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    converted_dollars: bool,
}

impl From<Stored> for PriceUnit {
    fn from(stored: Stored) -> Self {
        match stored.currency {
            AlertCurrency::Usd if !stored.converted_dollars => Self::Quote,
            currency => Self::Converted(currency),
        }
    }
}

impl From<PriceUnit> for Stored {
    fn from(unit: PriceUnit) -> Self {
        let (currency, converted_dollars) = match unit {
            PriceUnit::Quote => (AlertCurrency::Usd, false),
            PriceUnit::Converted(currency) => (currency, currency == AlertCurrency::Usd),
        };
        Self {
            currency,
            converted_dollars,
        }
    }
}

/// The market's quote: `EUR`, `USDT`, `BTC`.
fn quote_of(asset: &AlertAsset) -> String {
    asset.source().price_currency(&asset.instrument.symbol)
}

/// The alert currency a quote is, when it is one: a dollar coin counts as dollars.
fn currency_of(quote: &str) -> Option<AlertCurrency> {
    if is_dollar_quote(quote) {
        return Some(AlertCurrency::Usd);
    }
    AlertCurrency::ALL
        .into_iter()
        .find(|currency| currency.code().eq_ignore_ascii_case(quote))
}

impl PriceUnit {
    /// `currency` on `asset`'s market: its own quote where that is the currency, else a
    /// conversion. `None` where the quote cannot be converted.
    pub fn of(currency: AlertCurrency, asset: &AlertAsset) -> Option<Self> {
        let own = currency_of(&quote_of(asset))?;
        Some(if own == currency {
            Self::Quote
        } else {
            Self::Converted(currency)
        })
    }

    /// This unit as `asset`'s market has it. Earlier builds stored a currency even where it is the
    /// market's own (`Eur` on `BTC-EUR`): that is the quote, not a conversion.
    pub fn on(self, asset: &AlertAsset) -> Self {
        match self {
            Self::Converted(currency) => Self::of(currency, asset).unwrap_or(self),
            Self::Quote => self,
        }
    }

    /// What an alert on `asset`'s market can be checked in, its own quote first.
    pub fn choices(asset: &AlertAsset) -> Vec<Self> {
        let conversions = currency_of(&quote_of(asset))
            .into_iter()
            .flat_map(|own| {
                AlertCurrency::ALL
                    .into_iter()
                    .filter(move |currency| *currency != own)
            })
            .map(Self::Converted);
        std::iter::once(Self::Quote).chain(conversions).collect()
    }

    /// The currency code: `USD` for dollars and dollar coins alike.
    pub fn code(self, asset: &AlertAsset) -> String {
        match self {
            Self::Quote => {
                let quote = quote_of(asset);
                if is_dollar_quote(&quote) {
                    AlertCurrency::Usd.code().to_owned()
                } else {
                    quote
                }
            }
            Self::Converted(currency) => currency.code().to_owned(),
        }
    }

    /// The code and, for a currency the app has a name for, the name: `EUR — Euro`.
    pub fn menu_label(self, asset: &AlertAsset) -> String {
        let code = self.code(asset);
        match currency_of(&code) {
            Some(currency) => format!("{code} \u{2014} {}", currency.display_name()),
            None => code,
        }
    }

    /// The sign written before a typed price: `$`, `€`, `BTC`.
    pub fn glyph(self, asset: &AlertAsset) -> String {
        match self {
            Self::Quote => {
                let code = self.code(asset);
                match code.as_str() {
                    "USD" | "EUR" | "GBP" => in_currency("", Some(&code)),
                    _ => code,
                }
            }
            Self::Converted(currency) => currency.glyph().to_owned(),
        }
    }

    /// A price as an alert states it: `$67,432.19`, `€55,994.00`, `152.345 JPY`.
    pub fn format_price(self, asset: &AlertAsset, value: f64) -> String {
        match self {
            Self::Quote => {
                // The dollar's precision rules: a quoted price keeps its fraction, in yen too.
                let digits = AlertCurrency::Usd.plain_price_text(value.abs());
                let amount = group_thousands(&digits);
                let sign = if value < 0.0 { "-" } else { "" };
                format!("{sign}{}", in_currency(&amount, Some(&quote_of(asset))))
            }
            Self::Converted(currency) => currency.format_price(value),
        }
    }

    /// The same digits with no sign of currency and no grouping, for a text field.
    pub fn plain_price_text(self, value: f64) -> String {
        match self {
            Self::Quote => AlertCurrency::Usd.plain_price_text(value),
            Self::Converted(currency) => currency.plain_price_text(value),
        }
    }

    /// Whether comparing in this unit takes an exchange rate.
    pub fn needs_rates(self, asset: &AlertAsset) -> bool {
        match self {
            Self::Quote => false,
            Self::Converted(currency) => currency_of(&quote_of(asset)) != Some(currency),
        }
    }

    /// How much of this unit one unit of the market's quote is. `None` while a rate is unknown,
    /// and where the quote cannot be converted: never a guess.
    pub fn rate(self, asset: &AlertAsset, rates: &FxRates) -> Option<f64> {
        let Self::Converted(currency) = self else {
            return Some(1.0);
        };
        let own = currency_of(&quote_of(asset))?;
        if own == currency {
            return Some(1.0);
        }
        let per_dollar = |currency: AlertCurrency| match currency {
            AlertCurrency::Usd => Some(1.0),
            other => rates
                .get(&other)
                .copied()
                .filter(|rate| rate.is_finite() && *rate > 0.0),
        };
        Some(per_dollar(currency)? / per_dollar(own)?)
    }

    /// Names the unit in a quote's fingerprint, so a price judged in another unit is not compared
    /// with one judged in this. The unconverted price and conversions from dollars keep the tags
    /// earlier builds wrote; a conversion from another quote names that quote.
    pub fn fingerprint_tag(self, asset: &AlertAsset) -> String {
        match self {
            Self::Quote => AlertCurrency::Usd.code().to_owned(),
            Self::Converted(currency) => {
                let quote = quote_of(asset);
                if is_dollar_quote(&quote) {
                    currency.code().to_owned()
                } else {
                    format!("{}/{quote}", currency.code())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
