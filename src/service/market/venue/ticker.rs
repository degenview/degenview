//! What the ticker answers of the venues have in common: reading a number a venue writes as a
//! text or as a number, the quote currencies whose volume is a dollar figure, a 24h change given as
//! a percent, and how a round of quote requests gives up on a venue that keeps failing.

use crate::model::Listing;
use crate::model::market::quote::SourceQuote;
use crate::service::market::error::ProviderError;
use crate::service::market::venue::quotes::QuoteRequest;
use serde_json::Value;

/// How many answers in a row may fail before a venue stops asking: the endpoint is down, and the
/// rest of the batch would only add requests.
pub(in crate::service::market) const CONSECUTIVE_FAILURES: usize = 3;

pub(in crate::service::market) const DOLLAR_QUOTES: [&str; 8] = [
    "USDT", "USDC", "BUSD", "FDUSD", "TUSD", "USDP", "DAI", "USD",
];

pub(in crate::service::market) fn json(
    venue: impl Into<Listing>,
    body: &str,
) -> Result<Value, ProviderError> {
    serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))
}

pub(in crate::service::market) fn number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

pub(in crate::service::market) fn symbols_of(requests: &[QuoteRequest]) -> Vec<String> {
    requests
        .iter()
        .map(|request| request.symbol.as_str().to_owned())
        .collect()
}

/// Sources that report a 24h percent change rather than a price:
/// `previous = price / (1 + pct / 100)`.
pub(in crate::service::market) fn from_change_percent(
    price: f64,
    change_percent_24h: Option<f64>,
) -> SourceQuote {
    SourceQuote {
        price,
        previous_day_price: change_percent_24h
            .filter(|percent| *percent > -100.0)
            .map(|percent| price / (1.0 + percent / 100.0)),
        ..SourceQuote::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_change_of_minus_100_or_worse_has_no_reference() {
        assert_eq!(
            from_change_percent(5.0, Some(-100.0)).previous_day_price,
            None
        );
        assert_eq!(
            from_change_percent(5.0, Some(-150.0)).previous_day_price,
            None
        );
        assert_eq!(from_change_percent(5.0, None).previous_day_price, None);
        assert_eq!(
            from_change_percent(50.0, Some(-50.0)).previous_day_price,
            Some(100.0)
        );
    }
}
