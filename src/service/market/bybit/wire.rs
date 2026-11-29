//! What Bybit answers in, whatever the request: its HTTP statuses and the `retCode` envelope.
//! Failures arrive as HTTP 200 with a `retCode` other than 0; some regions are refused with
//! HTTP 403.

use super::Bybit;
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{ErrorKind, Statuses};
use crate::service::market::ports::http::Request;
use serde_json::Value;

impl Bybit {
    /// A request, with Bybit's regional refusal told apart from a network failure.
    pub fn get(&self, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Bybit, &Request::get(url).statuses(STATUSES))
    }
}

/// What Bybit's HTTP statuses mean beyond a rate limit, at every endpoint (none of them names a
/// market by status): some regions are refused with a 403, as is a client that asks too often.
pub(in crate::service::market) const STATUSES: Statuses = &[(403, ErrorKind::Blocked)];

/// Whether a `retCode` says to slow down: 10006 (too many visits) and 10018 (the IP limit).
fn is_rate_limit(code: i64) -> bool {
    matches!(code, 10_006 | 10_018)
}

/// The `result` of an answer, or the provider's refusal. Failures arrive as HTTP 200 with a
/// `retCode` other than 0.
pub(crate) fn result_of(body: &str) -> Result<Value, ProviderError> {
    let mut value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Bybit, error))?;
    let code = value
        .get("retCode")
        .and_then(Value::as_i64)
        .ok_or_else(|| ProviderError::malformed(DataSource::Bybit, "expected a retCode"))?;
    if code != 0 {
        if is_rate_limit(code) {
            return Err(ProviderError::new(
                DataSource::Bybit,
                ErrorKind::RateLimited,
            ));
        }
        return Err(ProviderError::refused_because(
            DataSource::Bybit,
            value.get("retMsg").and_then(Value::as_str),
        ));
    }
    value
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| ProviderError::malformed(DataSource::Bybit, "expected a result"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::http;

    #[test]
    fn a_refusal_is_bybits_message_and_the_limits_are_rate_limits() {
        let unknown = r#"{"retCode":10001,"retMsg":"Not supported symbols","result":{}}"#;
        assert_eq!(
            result_of(unknown),
            Err(ProviderError::refused(
                DataSource::Bybit,
                "Not supported symbols"
            ))
        );
        for code in [10_006, 10_018] {
            let limited =
                format!(r#"{{"retCode":{code},"retMsg":"Too many visits!","result":{{}}}}"#);
            let error = result_of(&limited).unwrap_err();
            assert_eq!(
                error,
                ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited),
                "{code}"
            );
        }
        let region =
            ProviderError::http_with(DataSource::Bybit, STATUSES, http::Error::Status(403));
        assert_eq!(region.kind, ErrorKind::Blocked);
        assert!(result_of("not json").is_err());
        assert!(result_of(r#"{"retCode":0}"#).is_err());
        assert!(result_of(r#"{"result":{"list":[]}}"#).is_err());
    }
}
