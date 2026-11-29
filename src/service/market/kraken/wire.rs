//! What Kraken answers in, whatever the request: the envelope whose `error` list says whether it
//! worked, and the host's schedule every request keeps. Failures arrive as HTTP 200 with an
//! `error` list.

use super::{Kraken, PACE};
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{Asked, ErrorKind};
use crate::service::market::ports::http::Request;
use serde_json::Value;

impl Kraken {
    /// A request on Kraken's schedule.
    pub(super) fn get(&self, url: &str) -> Result<String, ProviderError> {
        self.http
            .fetch(DataSource::Kraken, &Request::get(url).paced(PACE))
    }
}

/// The `result` of an answer to a request that `asked` about markets or a list, or the provider's
/// refusal.
pub(crate) fn result_of(body: &str, asked: Asked) -> Result<Value, ProviderError> {
    let mut value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Kraken, error))?;
    if let Some(error) = value
        .get("error")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        .and_then(Value::as_str)
    {
        return Err(refusal(error, asked));
    }
    value
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| ProviderError::malformed(DataSource::Kraken, "expected a result"))
}

/// What a Kraken error code (`EAPI:Rate limit exceeded`, `EQuery:Unknown asset pair`) means. The
/// rate limits are `EAPI:Rate limit…`, `EService:Throttled`, `EGeneral:Temporary lockout` and
/// `EGeneral:Too many requests`; an `EQuery` is a refusal of the request's own arguments, which
/// for a request that named pairs is a pair it does not know.
fn refusal(code: &str, asked: Asked) -> ProviderError {
    let kind = if code.starts_with("EAPI:Rate limit")
        || code.starts_with("EService:Throttled")
        || code.starts_with("EGeneral:Temporary lockout")
        || code.starts_with("EGeneral:Too many requests")
    {
        ErrorKind::RateLimited
    } else if code.starts_with("EQuery:") && asked == Asked::Markets {
        ErrorKind::UnknownSymbol
    } else {
        let text = code.split_once(':').map_or(code, |(_, text)| text);
        return ProviderError::refused(DataSource::Kraken, text);
    };
    ProviderError::new(DataSource::Kraken, kind)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::{Asked, ErrorKind};

    #[test]
    fn a_refusal_is_krakens_message_and_a_rate_limit_is_one() {
        let unknown = r#"{"error":["EQuery:Unknown asset pair"]}"#;
        assert_eq!(
            result_of(unknown, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Kraken,
                ErrorKind::UnknownSymbol
            ))
        );
        let refused = r#"{"error":["EService:Unavailable"]}"#;
        assert_eq!(
            result_of(refused, Asked::Markets),
            Err(ProviderError::refused(DataSource::Kraken, "Unavailable"))
        );
        for code in [
            "EAPI:Rate limit exceeded",
            "EGeneral:Too many requests",
            "EService:Throttled: 1700000000",
        ] {
            let limited = format!(r#"{{"error":["{code}"]}}"#);
            let error = result_of(&limited, Asked::Markets).unwrap_err();
            assert!(error.is_rate_limited(), "{code}: {error:?}");
        }
        assert!(result_of("not json", Asked::Markets).is_err());
        assert!(result_of(r#"{"error":[]}"#, Asked::Markets).is_err());
    }

    #[test]
    fn a_query_refusal_is_an_unknown_pair_only_to_a_request_that_named_pairs() {
        let body = r#"{"error":["EQuery:Unknown asset pair"]}"#;
        assert_eq!(
            result_of(body, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Kraken,
                ErrorKind::UnknownSymbol
            ))
        );
        // The pair list names none.
        assert_eq!(
            result_of(body, Asked::List),
            Err(ProviderError::refused(
                DataSource::Kraken,
                "Unknown asset pair"
            ))
        );
    }
}
