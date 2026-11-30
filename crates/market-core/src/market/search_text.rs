//! How a search query and the names it is matched against are made comparable.

/// Letters and digits only, upper-cased: `btc/usd`, `BTC-USD` and `BTC USD` are all `BTCUSD`.
pub fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn every_spelling_of_a_market_is_one() {
        for spelling in ["btc/usd", "BTC-USD", "BTC USD", " btc_usd "] {
            assert_eq!(normalize(spelling), "BTCUSD", "{spelling}");
        }
        assert_eq!(normalize("-/ "), "");
    }
}
