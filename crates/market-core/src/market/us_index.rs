//! The US indices a stock source serves candles of, named one by one: neither the publisher nor
//! the currency says a market is American (Yahoo gives `^W2DOW`, the Dow Jones Global ex-U.S.,
//! as a Dow Jones index in dollars), and only a known one has a known close.

/// Indices whose day is final when the stock session ends.
const WITH_STOCKS: [&str; 16] = [
    "^GSPC", "^SPX", "^OEX", "^MID", "^IXIC", "^NDX", "^SOX", "^DJI", "^DJT", "^DJU", "^RUT",
    "^RUI", "^RUA", "^NYA", "^XAX", "^DWCF",
];

/// Cboe's option-based indices, published for a quarter hour after the stock close (`^VIX` to
/// 16:15, 13:15 on a half day). Their daily close is not known at 16:00.
const AFTER_STOCKS: [&str; 10] = [
    "^VIX", "^VIX1D", "^VIX9D", "^VIX3M", "^VIX6M", "^VVIX", "^VXN", "^SKEW", "^GVZ", "^OVX",
];

/// When an index's day is final.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexClose {
    WithStocks,
    AfterStocks,
}

/// The close of `symbol`, as Yahoo writes it; `None` for anything that is no listed US index.
pub fn close_of(symbol: &str) -> Option<IndexClose> {
    let listed = |list: &[&str]| list.iter().any(|name| name.eq_ignore_ascii_case(symbol));
    if listed(&WITH_STOCKS) {
        Some(IndexClose::WithStocks)
    } else if listed(&AFTER_STOCKS) {
        Some(IndexClose::AfterStocks)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_listed_index_has_a_close() {
        assert_eq!(close_of("^gspc"), Some(IndexClose::WithStocks));
        assert_eq!(close_of("^VIX"), Some(IndexClose::AfterStocks));
        // Global ex-U.S., the Treasury yields, the Nikkei and a share.
        for symbol in ["^W2DOW", "^TNX", "^N225", "VIX", "AAPL"] {
            assert_eq!(close_of(symbol), None, "{symbol}");
        }
    }
}
