//! What a rate is, and how two currencies are crossed through dollars.

use crate::model::portfolio::PortfolioCurrency;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conversion {
    pub rate: f64,
    /// The day (or fetch time) the rate was observed on; older than asked when the market was closed.
    pub observation_ms: i64,
    pub is_cached: bool,
}

pub(super) fn is_btc_or_usd(currency: PortfolioCurrency) -> bool {
    matches!(currency, PortfolioCurrency::Btc | PortfolioCurrency::Usd)
}

/// Whether `fiat_usd` can place `currency`: the dollar and bitcoin need no fiat rate.
pub(super) fn covers(fiat_usd: &HashMap<String, f64>, currency: PortfolioCurrency) -> bool {
    is_btc_or_usd(currency) || fiat_usd.contains_key(currency.code())
}

/// Units of `to` per unit of `from`, going through dollars. `fiat_usd` holds units per USD for
/// the fiat currencies, `btc_usd` the dollar price of one bitcoin.
pub fn cross_rate(
    from: PortfolioCurrency,
    to: PortfolioCurrency,
    fiat_usd: &HashMap<String, f64>,
    btc_usd: Option<f64>,
) -> Option<f64> {
    // Units of `currency` per dollar; None when unknown or unusable.
    let units_per_usd = |currency: PortfolioCurrency| match currency {
        PortfolioCurrency::Usd => Some(1.0),
        PortfolioCurrency::Btc => btc_usd
            .filter(|price| *price > 0.0)
            .map(|price| 1.0 / price),
        other => fiat_usd.get(other.code()).copied(),
    };
    // Dollars per unit of a currency, avoiding a double inversion where one side is the dollar
    // (so BTC → USD is exactly the quoted price).
    let usd_per_unit = |currency: PortfolioCurrency| match currency {
        PortfolioCurrency::Usd => Some(1.0),
        PortfolioCurrency::Btc => btc_usd.filter(|price| *price > 0.0),
        other => fiat_usd
            .get(other.code())
            .copied()
            .filter(|units| *units != 0.0)
            .map(|units| 1.0 / units),
    };
    if to == PortfolioCurrency::Usd {
        return usd_per_unit(from);
    }
    if from == PortfolioCurrency::Usd {
        return units_per_usd(to);
    }
    if from == PortfolioCurrency::Btc {
        return Some(usd_per_unit(from)? * units_per_usd(to)?);
    }
    let source = units_per_usd(from)?;
    let destination = units_per_usd(to)?;
    (source != 0.0).then(|| destination / source)
}
