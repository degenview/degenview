//! How Kalshi writes what it answers.

use serde_json::Value;

/// Kalshi prices are fixed-point strings ("0.5600") in 0…1.
pub(super) fn probability(raw: &Value) -> Option<f64> {
    raw.as_str()
        .and_then(|text| text.parse::<f64>().ok())
        .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
}
