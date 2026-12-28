//! Frankfurter, where the fiat rates come from: its address and how it answers.

use super::error::FxError;
use serde::Deserialize;

pub(super) const RATES: &str = "https://api.frankfurter.dev/v2/rates";
/// The currencies asked for, besides the dollar every rate is quoted against.
pub(super) const QUOTES: &str = "EUR,GBP,JPY,CHF,CAD,VND,EGP";

pub(super) fn parse_frankfurter(body: &str) -> Result<Vec<(Option<String>, String, f64)>, FxError> {
    #[derive(Deserialize)]
    struct Item {
        date: Option<String>,
        quote: String,
        rate: f64,
    }
    let items: Vec<Item> = serde_json::from_str(body)
        .map_err(|_| FxError::InvalidResponse("Frankfurter".to_owned()))?;
    Ok(items
        .into_iter()
        .map(|item| (item.date, item.quote, item.rate))
        .collect())
}
