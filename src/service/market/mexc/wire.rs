//! What MEXC answers in, whatever the request: what its HTTP statuses mean for a request that
//! names a market and for one that names none, and the envelope an error comes in. Failures are
//! HTTP 400 with a JSON code, and some regions get 403.

use super::Mexc;
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{Asked, ErrorKind, Statuses};
use crate::service::market::ports::http::Request;
use serde_json::Value;

impl Mexc {
    /// A request, with MEXC's refusals told apart from a network failure: its statuses mean what
    /// `statuses` says.
    pub(super) fn get(&self, url: &str, statuses: Statuses) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Mexc, &Request::get(url).statuses(statuses))
    }
}

/// What the statuses of a request that names a market mean at MEXC (klines): a 400 names a market
/// it does not list, a 403 refuses a country it does not serve.
pub(in crate::service::market) const MARKET_STATUSES: Statuses =
    &[(400, ErrorKind::UnknownSymbol), (403, ErrorKind::Blocked)];

/// The same for a request that names none (the market list, every ticker): a 400 there says
/// nothing about any market.
pub(in crate::service::market) const LIST_STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// The rows of an answer that is a list (klines, tickers) to a request that `asked` about markets
/// or a list, or what MEXC's envelope says when it is not: `{"code": -1121, "msg": "Invalid
/// symbol."}`, which only a request that named a symbol can mean. `-1003` is "too many requests",
/// the code of Binance's API that MEXC's v3 shares; no other rate-limit code is documented.
pub(crate) fn rows_of(body: &str, asked: Asked) -> Result<Vec<Value>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Mexc, error))?;
    let Value::Array(rows) = value else {
        return Err(match value.get("code").and_then(Value::as_i64) {
            Some(-1121) if asked == Asked::Markets => {
                ProviderError::new(DataSource::Mexc, ErrorKind::UnknownSymbol)
            }
            Some(-1003) => ProviderError::new(DataSource::Mexc, ErrorKind::RateLimited),
            _ => match value.get("msg").and_then(Value::as_str) {
                Some(message) => ProviderError::refused(DataSource::Mexc, message),
                None => ProviderError::malformed(DataSource::Mexc, "expected a list"),
            },
        });
    };
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::ErrorKind;

    #[test]
    fn an_error_answer_is_a_kind_or_mexcs_message() {
        assert!(rows_of("not json", Asked::Markets).is_err());
        assert_eq!(
            rows_of(r#"{"code":-1121,"msg":"Invalid symbol."}"#, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Mexc,
                ErrorKind::UnknownSymbol
            ))
        );
        assert_eq!(
            rows_of(
                r#"{"code":-1003,"msg":"Too many requests"}"#,
                Asked::Markets
            ),
            Err(ProviderError::new(DataSource::Mexc, ErrorKind::RateLimited))
        );
        assert_eq!(
            rows_of(
                r#"{"code":-1100,"msg":"Illegal characters found in parameter."}"#,
                Asked::Markets
            ),
            Err(ProviderError::refused(
                DataSource::Mexc,
                "Illegal characters found in parameter."
            ))
        );
        assert!(rows_of(r#"{"x":1}"#, Asked::Markets).is_err());
    }

    #[test]
    fn a_400_names_an_unknown_market_only_where_one_was_asked_for() {
        use crate::service::market::ports::http::Error;
        let kind = |statuses, code| {
            ProviderError::http_with(DataSource::Mexc, statuses, Error::Status(code)).kind
        };
        assert_eq!(kind(MARKET_STATUSES, 400), ErrorKind::UnknownSymbol);
        // The market list and the whole ticker name none.
        assert_eq!(
            kind(LIST_STATUSES, 400),
            ErrorKind::Transport(Error::Status(400))
        );
        for statuses in [MARKET_STATUSES, LIST_STATUSES] {
            assert_eq!(kind(statuses, 403), ErrorKind::Blocked);
        }
    }

    #[test]
    fn an_invalid_symbol_is_an_unknown_market_only_to_a_request_that_named_one() {
        let body = r#"{"code":-1121,"msg":"Invalid symbol."}"#;
        assert_eq!(
            rows_of(body, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Mexc,
                ErrorKind::UnknownSymbol
            ))
        );
        assert_eq!(
            rows_of(body, Asked::List),
            Err(ProviderError::refused(DataSource::Mexc, "Invalid symbol."))
        );
        // A rate limit is one whatever was asked.
        let limited = r#"{"code":-1003,"msg":"Too many requests"}"#;
        for asked in [Asked::Markets, Asked::List] {
            assert!(rows_of(limited, asked).unwrap_err().is_rate_limited());
        }
    }
}
