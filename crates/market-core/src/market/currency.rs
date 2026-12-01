//! What a market's prices are written in.

/// Quotes that read as US dollars, in the order they sort.
pub const DOLLAR_QUOTES: [&str; 14] = [
    "USD", "USDT", "USDC", "USDS", "FDUSD", "BUSD", "TUSD", "USDP", "DAI", "USD1", "USDE", "USDF",
    "PYUSD", "RLUSD",
];

/// Where `quote` stands among [`DOLLAR_QUOTES`]; `None` when it is not a dollar.
pub fn dollar_rank(quote: &str) -> Option<usize> {
    DOLLAR_QUOTES
        .iter()
        .position(|dollar| dollar.eq_ignore_ascii_case(quote))
}

/// Whether `quote` is a dollar or a dollar-pegged coin.
pub fn is_dollar_quote(quote: &str) -> bool {
    dollar_rank(quote).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dollar_coins_are_dollars_and_other_money_is_not() {
        for quote in ["USD", "usdt", "USDC", "FDUSD", "USD1", "PYUSD"] {
            assert!(is_dollar_quote(quote), "{quote}");
        }
        for quote in ["EUR", "JPY", "EURI", "BTC", ""] {
            assert!(!is_dollar_quote(quote), "{quote}");
        }
    }
}
