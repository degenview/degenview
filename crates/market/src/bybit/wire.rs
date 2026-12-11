//! What Bybit answers in, whatever the request: its HTTP statuses and the `retCode` envelope.
//! Failures arrive as HTTP 200 with a `retCode` other than 0; some regions are refused with
//! HTTP 403.

use super::Bybit;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::Request;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Listing};
use serde_json::Value;

/// How v5 divides its markets: what a REST request names as `category` and what a public socket has
/// in its path. A perpetual is linear or inverse, each with its own list, tickers and socket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Category {
    Spot,
    /// Margined and counted in the asset: `BTCUSDT`.
    Linear,
    /// Margined in the coin and counted in contracts of one US dollar: `BTCUSD`. Its sizes and
    /// volumes are dollars, and its turnover is the coin.
    Inverse,
}

impl Category {
    /// The category of `pair`, Bybit's name for a market of `market`. An inverse perpetual is the
    /// one quoted in `USD`; linear ones are quoted in USDT or USDC.
    pub fn of(market: Market, pair: &str) -> Self {
        match market {
            Market::Spot => Self::Spot,
            Market::Perpetual if DataSource::Bybit.quote_asset(pair).as_deref() == Some("USD") => {
                Self::Inverse
            }
            Market::Perpetual => Self::Linear,
        }
    }

    /// The categories that make up `market`.
    pub fn all(market: Market) -> &'static [Self] {
        match market {
            Market::Spot => &[Self::Spot],
            Market::Perpetual => &[Self::Linear, Self::Inverse],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Spot => "spot",
            Self::Linear => "linear",
            Self::Inverse => "inverse",
        }
    }
}

/// The listing of one of Bybit's markets: whose failures a request for it reports.
pub(crate) fn listing(market: Market) -> Listing {
    Listing::new(DataSource::Bybit, market)
}

impl Bybit {
    /// A request about `market`, with Bybit's regional refusal told apart from a network failure.
    pub fn get(&self, market: Market, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(listing(market), &Request::get(url).statuses(STATUSES))
    }
}

/// What Bybit's HTTP statuses mean beyond a rate limit, at every endpoint (none of them names a
/// market by status): some regions are refused with a 403, as is a client that asks too often.
pub(crate) const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// Whether a `retCode` says to slow down: 10006 (too many visits) and 10018 (the IP limit).
fn is_rate_limit(code: i64) -> bool {
    matches!(code, 10_006 | 10_018)
}

/// The `result` of an answer, or the provider's refusal. Failures arrive as HTTP 200 with a
/// `retCode` other than 0.
pub(crate) fn result_of(market: Market, body: &str) -> Result<Value, ProviderError> {
    let venue = listing(market);
    let mut value: Value =
        serde_json::from_str(body).map_err(|error| ProviderError::malformed(venue, error))?;
    let code = value
        .get("retCode")
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(venue, "expected a retCode"))?;
    if code != 0 {
        if is_rate_limit(code) {
            return Err(ProviderError::new(venue, ErrorKind::RateLimited));
        }
        return Err(ProviderError::refused_because(
            venue,
            value.get("retMsg").and_then(Value::as_str),
        ));
    }
    value
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| ProviderError::malformed(venue, "expected a result"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::http;

    #[test]
    fn a_perpetual_quoted_in_usd_is_inverse_and_the_same_spot_pair_is_not() {
        let of = |market, pair| Category::of(market, pair);
        for pair in ["BTCUSD", "ETHUSD", "HYPEUSD"] {
            assert_eq!(of(Market::Perpetual, pair), Category::Inverse, "{pair}");
            assert_eq!(of(Market::Spot, pair), Category::Spot, "{pair}");
        }
        for pair in ["BTCUSDT", "BTCUSDC", "BTCBUSD", "BTCTUSD"] {
            assert_eq!(of(Market::Perpetual, pair), Category::Linear, "{pair}");
        }
    }

    #[test]
    fn a_refusal_is_bybits_message_and_the_limits_are_rate_limits() {
        let unknown = r#"{"retCode":10001,"retMsg":"Not supported symbols","result":{}}"#;
        assert_eq!(
            result_of(Market::Spot, unknown),
            Err(ProviderError::refused(
                DataSource::Bybit,
                "Not supported symbols"
            ))
        );
        for code in [10_006, 10_018] {
            let limited =
                format!(r#"{{"retCode":{code},"retMsg":"Too many visits!","result":{{}}}}"#);
            let error = result_of(Market::Spot, &limited).unwrap_err();
            assert_eq!(
                error,
                ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited),
                "{code}"
            );
        }
        let region =
            ProviderError::http_with(DataSource::Bybit, STATUSES, http::Error::Status(403));
        assert_eq!(region.kind, ErrorKind::Blocked);
        assert_eq!(
            result_of(Market::Perpetual, unknown).unwrap_err().venue,
            Listing::BYBIT_PERPETUAL,
            "a failure names the market that was asked"
        );
        assert!(result_of(Market::Spot, "not json").is_err());
        assert!(result_of(Market::Spot, r#"{"retCode":0}"#).is_err());
        assert!(result_of(Market::Spot, r#"{"result":{"list":[]}}"#).is_err());
    }
}
