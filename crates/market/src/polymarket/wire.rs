//! How Polymarket writes what it answers.

use serde_json::Value;

/// Gamma serializes `outcomes`/`outcomePrices`/`clobTokenIds` as JSON strings that
/// themselves contain arrays; they need a second decode pass.
pub(super) fn decode_string_array(raw: &Value) -> Vec<String> {
    let text = raw.as_str().unwrap_or("");
    serde_json::from_str::<Vec<String>>(text).unwrap_or_default()
}

/// A price in 0…1, either as a number or a string.
pub(super) fn probability(raw: &Value) -> Option<f64> {
    raw.as_f64()
        .or_else(|| raw.as_str().and_then(|text| text.parse().ok()))
        .filter(|value| (0.0..=1.0).contains(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_string_arrays() {
        let value: Value = serde_json::from_str(r#""[\"Yes\",\"No\"]""#).expect("string");
        assert_eq!(decode_string_array(&value), vec!["Yes", "No"]);
    }
}
