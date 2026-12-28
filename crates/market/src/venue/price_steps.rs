//! The smallest step between two prices of a market, as its venue publishes it.

use crate::error::ProviderError;

pub trait PriceSteps {
    /// The step of the market `symbol` names (the venue's own id), from the venue's list of
    /// markets; `None` for a market the list does not hold. A list that could not be brought up
    /// to date is an error for such a market.
    fn price_step(&self, symbol: &str) -> Result<Option<f64>, ProviderError>;
}
