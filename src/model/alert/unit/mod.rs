//! What an alert's prices are written in: the market's own quote, or a currency the quote is
//! converted to before it is compared.
//!
//! A market's price is in its quote (`DataSource::price_currency`): euros on `BTC-EUR`, dollars
//! or a dollar coin on `BTCUSDT`. [`PriceUnit::Quote`] is that price as it comes. A conversion is
//! possible where the quote is a dollar or one of the [`AlertCurrency`]s, the currencies there are
//! rates for; a market priced in anything else (bitcoin, lira) is only watched in its own quote.

use crate::format::{group_thousands, in_currency};
use crate::i18n::tr;
use crate::model::PriceFormat;
use crate::model::alert::{AlertAsset, AlertCurrency};
use degenview_market_core::market::currency::is_dollar_quote;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What one US dollar buys of each currency but the dollar.
pub type FxRates = HashMap<AlertCurrency, f64>;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum PriceUnit {
    /// The market's price as its quote states it.
    #[default]
    Quote,
    /// The quote converted to this currency, which is not the one the market is priced in.
    Converted(AlertCurrency),
}

/// The market's quote: `EUR`, `USDT`, `BTC`.
fn quote_of(asset: &AlertAsset) -> String {
    asset.source().price_currency(&asset.instrument.symbol)
}

/// The currency a price on the market is written with: none for an index, whose level is points.
fn written_of(asset: &AlertAsset) -> Option<String> {
    asset.source().written_currency(&asset.instrument.symbol)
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

/// The digits of a price in the market's own quote: at the places the market is quoted in, where
/// known (a currency pair's five), else by its size under the dollar's rules, so a quoted price
/// keeps its fraction, in yen too.
fn quoted_digits(asset: &AlertAsset, value: f64) -> String {
    asset
        .source()
        .quoted_decimals(&asset.instrument.symbol)
        .map_or_else(
            || AlertCurrency::Usd.plain_price_text(value),
            |places| format!("{value:.*}", usize::from(places)),
        )
}

impl PriceUnit {
    /// `currency` on `asset`'s market: its own quote where that is the currency, else a
    /// conversion. `None` where the quote cannot be converted.
    ///
    /// An index takes no currency at all: its level is points.
    pub fn of(currency: AlertCurrency, asset: &AlertAsset) -> Option<Self> {
        let own = currency_of(&written_of(asset)?)?;
        Some(if own == currency {
            Self::Quote
        } else {
            Self::Converted(currency)
        })
    }

    /// What an alert on `asset`'s market can be checked in, its own quote first.
    pub fn choices(asset: &AlertAsset) -> Vec<Self> {
        let conversions = written_of(asset)
            .and_then(|quote| currency_of(&quote))
            .into_iter()
            .flat_map(|own| {
                AlertCurrency::ALL
                    .into_iter()
                    .filter(move |currency| *currency != own)
            })
            .map(Self::Converted);
        std::iter::once(Self::Quote).chain(conversions).collect()
    }

    /// The currency code: `USD` for dollars and dollar coins alike, and `points` for an index.
    /// As MCP states it; a screen shows [`Self::short_label`].
    pub fn code(self, asset: &AlertAsset) -> String {
        match self {
            Self::Quote if written_of(asset).is_none() => "points".to_owned(),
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

    /// [`Self::code`] as a screen writes it.
    pub fn short_label(self, asset: &AlertAsset) -> String {
        if self == Self::Quote && written_of(asset).is_none() {
            tr!("Points").to_owned()
        } else {
            self.code(asset)
        }
    }

    /// The code and, for a currency the app has a name for, the name: `EUR — Euro`.
    pub fn menu_label(self, asset: &AlertAsset) -> String {
        let code = self.short_label(asset);
        match currency_of(&code) {
            Some(currency) => format!("{code} \u{2014} {}", currency.display_name()),
            None => code,
        }
    }

    /// The sign written before a typed price: `$`, `€`, `BTC`, and none for an index.
    pub fn glyph(self, asset: &AlertAsset) -> String {
        match self {
            Self::Quote if written_of(asset).is_none() => String::new(),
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

    /// A price as an alert states it: `$67,432.19`, `€55,994.00`, `152.345 JPY`, `$1.08132`, and a
    /// market cap in units, `$1.737T`.
    pub fn format_price(self, asset: &AlertAsset, value: f64) -> String {
        match self {
            Self::Quote => {
                let amount = if asset.source().quoted_in_units(&asset.instrument.symbol) {
                    // A market cap is written as the chart writes it: `1.737T`.
                    PriceFormat::quoted(asset.source(), &asset.instrument.symbol)
                        .format(value.abs())
                } else {
                    group_thousands(&quoted_digits(asset, value.abs()))
                };
                let sign = if value < 0.0 { "-" } else { "" };
                format!(
                    "{sign}{}",
                    in_currency(&amount, written_of(asset).as_deref())
                )
            }
            Self::Converted(currency) => currency.format_price(value),
        }
    }

    /// The same digits with no sign of currency and no grouping, for a text field.
    pub fn plain_price_text(self, asset: &AlertAsset, value: f64) -> String {
        match self {
            Self::Quote => quoted_digits(asset, value),
            Self::Converted(currency) => currency.plain_price_text(value),
        }
    }

    /// Whether comparing in this unit takes an exchange rate.
    pub fn needs_rates(self) -> bool {
        matches!(self, Self::Converted(_))
    }

    /// How much of this unit one unit of the market's quote is. `None` while a rate is unknown,
    /// and where the quote cannot be converted: never a guess.
    pub fn rate(self, asset: &AlertAsset, rates: &FxRates) -> Option<f64> {
        let Self::Converted(currency) = self else {
            return Some(1.0);
        };
        let own = currency_of(&quote_of(asset))?;
        let per_dollar = |currency: AlertCurrency| match currency {
            AlertCurrency::Usd => Some(1.0),
            other => rates
                .get(&other)
                .copied()
                .filter(|rate| rate.is_finite() && *rate > 0.0),
        };
        Some(per_dollar(currency)? / per_dollar(own)?)
    }
}

#[cfg(test)]
mod tests;
