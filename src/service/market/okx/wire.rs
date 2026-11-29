//! What OKX answers in, whatever the request: the envelope whose `code` says whether it worked.
//! Failures arrive as HTTP 200 with a `code` other than `"0"`.

use super::Okx;
use crate::model::DataSource;
use crate::service::market::error::ProviderError;
use crate::service::market::error::{Asked, ErrorKind};
use crate::service::market::ports::http::Request;
use serde_json::Value;

impl Okx {
    pub(super) fn get(&self, url: &str) -> Result<String, ProviderError> {
        self.http.fetch(DataSource::Okx, &Request::get(url))
    }
}

/// The `data` rows of an answer to a request that `asked` about markets or a list, or what its
/// `code` says when it failed: OKX's `50011` is "too many requests" and `51001` "instrument does not
/// exist", which only a request that named an instrument can mean.
pub(crate) fn data_rows(body: &str, asked: Asked) -> Result<Vec<Value>, ProviderError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| ProviderError::malformed(DataSource::Okx, error))?;
    let code = value.get("code").and_then(Value::as_str);
    if code != Some("0") {
        return Err(match code {
            Some("50011") => ProviderError::new(DataSource::Okx, ErrorKind::RateLimited),
            Some("51001") if asked == Asked::Markets => {
                ProviderError::new(DataSource::Okx, ErrorKind::UnknownSymbol)
            }
            _ => ProviderError::refused_because(
                DataSource::Okx,
                value.get("msg").and_then(Value::as_str),
            ),
        });
    }
    value
        .get("data")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| ProviderError::malformed(DataSource::Okx, "expected a data array"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::error::{Asked, ErrorKind};

    #[test]
    fn an_error_answer_is_a_kind_or_okxs_message() {
        let body = r#"{"code":"51001","msg":"Instrument ID doesn't exist.","data":[]}"#;
        assert_eq!(
            data_rows(body, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Okx,
                ErrorKind::UnknownSymbol
            ))
        );
        let limited = r#"{"code":"50011","msg":"Too many requests","data":[]}"#;
        assert_eq!(
            data_rows(limited, Asked::Markets),
            Err(ProviderError::new(DataSource::Okx, ErrorKind::RateLimited))
        );
        let refused = r#"{"code":"50013","msg":"System is busy","data":[]}"#;
        assert_eq!(
            data_rows(refused, Asked::Markets),
            Err(ProviderError::refused(DataSource::Okx, "System is busy"))
        );
        assert!(data_rows("not json", Asked::Markets).is_err());
        assert!(data_rows(r#"{"code":"0"}"#, Asked::Markets).is_err());
    }

    #[test]
    fn instrument_does_not_exist_is_an_unknown_market_only_to_a_request_that_named_one() {
        let body = r#"{"code":"51001","msg":"Instrument ID doesn't exist.","data":[]}"#;
        assert_eq!(
            data_rows(body, Asked::Markets),
            Err(ProviderError::new(
                DataSource::Okx,
                ErrorKind::UnknownSymbol
            ))
        );
        // The instrument list and the whole ticker name none.
        assert_eq!(
            data_rows(body, Asked::List),
            Err(ProviderError::refused(
                DataSource::Okx,
                "Instrument ID doesn't exist."
            ))
        );
    }
}
