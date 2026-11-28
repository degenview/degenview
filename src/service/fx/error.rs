use super::day::day_key;
use crate::model::portfolio::PortfolioCurrency;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum FxError {
    #[error(
        "Exchange rate from {} to {} is unavailable{}.",
        from.code(),
        to.code(),
        date_ms.map(|ms| format!(" for {}", day_key(ms))).unwrap_or_default()
    )]
    RateUnavailable {
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        date_ms: Option<i64>,
    },
    #[error("The exchange-rate service answered HTTP {0}.")]
    Http(u16),
    #[error("Network error: {0}")]
    Network(String),
    #[error("{0} returned an invalid response.")]
    InvalidResponse(String),
    #[error("Bitstamp returned no BTC/USD history.")]
    EmptyBitcoinHistory,
}
