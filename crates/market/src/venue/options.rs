//! The option contracts on a market, as a venue lists them: one expiry date at a time, beside the
//! dates there are.

use crate::error::ProviderError;

/// One contract of a chain, with what the venue says about it. A figure it leaves out is `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionQuote {
    /// The contract's own symbol: `AAPL261218C00200000`.
    pub symbol: String,
    pub strike: f64,
    /// The premium of the last trade.
    pub last: Option<f64>,
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    /// Contracts traded in the day.
    pub volume: Option<u64>,
    pub open_interest: Option<u64>,
    /// As a fraction: `0.25` is 25%.
    pub implied_volatility: Option<f64>,
    pub in_the_money: bool,
}

/// The calls and puts of one expiry date.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OptionChain {
    /// What the contracts are on, as the venue writes it.
    pub underlying: String,
    /// Its price, when the venue says.
    pub underlying_price: Option<f64>,
    /// Every date a contract expires on, soonest first, as days since 1970-01-01. Empty when the
    /// market has no options.
    pub expiries: Vec<i64>,
    /// The date `calls` and `puts` expire on; `None` with no options.
    pub expiry: Option<i64>,
    /// Lowest strike first.
    pub calls: Vec<OptionQuote>,
    /// Lowest strike first.
    pub puts: Vec<OptionQuote>,
}

pub trait OptionChains: Send + Sync {
    /// The contracts on `underlying` that expire on `expiry` (days since 1970-01-01), or on the
    /// soonest date when `None`.
    fn fetch_option_chain(
        &self,
        underlying: &str,
        expiry: Option<i64>,
    ) -> Result<OptionChain, ProviderError>;
}
