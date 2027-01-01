//! What Tonghuashun answers to and in, whatever the request: the key, the host, the budget of
//! requests the key's plan allows and what the HTTP statuses and business codes mean.
//!
//! Success needs both an HTTP 200 and a body whose `code` is `0`. A `null` field means
//! undisclosed or missing, never zero.

use super::Tonghuashun;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Http, Pace, Request, Retry};
use crate::venue::ticker::json;
use degenview_market_core::DataSource;
use std::sync::Arc;

const BASE_URL: &str = "https://fuyao.aicubes.cn";

/// A request that names a market (candles, prices): 400 is a symbol it does not know, 401 a key
/// it does not accept, 403 a market the key's plan does not include.
pub(super) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (404, ErrorKind::UnknownSymbol),
];

/// Candles older than an `end_date`: here a 404 is "Data not found", nothing that old, which is
/// how Tonghuashun says a market's history has ended.
pub(super) const DATED_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (404, ErrorKind::NoData),
];

/// A request that names none (the lists).
pub(super) const LIST_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// Tonghuashun's API over the venue's `Http`.
#[derive(Clone)]
pub(super) struct Api {
    http: Arc<dyn Http>,
}

impl Api {
    pub fn new(http: Arc<dyn Http>) -> Self {
        Self { http }
    }

    /// The schedule requests keep to.
    pub fn pace(&self) -> Pace {
        Pace::Tonghuashun { per_minute: 300 }
    }

    /// The answer to `path` (with its query), signed with `key` in the `X-api-key` header, so it
    /// is in no address a log or a cache could keep.
    pub fn get(
        &self,
        key: &str,
        path: &str,
        statuses: Statuses,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        let url = format!("{BASE_URL}{path}");
        let headers = [("X-api-key", key)];
        let request = Request::get(&url)
            .headers(&headers)
            .statuses(statuses)
            .retry(retry)
            .paced(self.pace());
        let body = self.http.fetch(DataSource::Tonghuashun, &request)?;
        refusal(&body)?;
        Ok(body)
    }
}

/// An answer that is an error under a good status: Tonghuashun tells refusals in the body
/// (`{"code":4001,"message":"…","data":null}`), HTTP 200 but `code != 0`.
pub(super) fn refusal(body: &str) -> Result<(), ProviderError> {
    // Most answers are long and good: only a body that is one short object is looked into.
    if !body.trim_start().starts_with('{') {
        return Ok(());
    }
    let value = json(DataSource::Tonghuashun, body)?;
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    if code == 0 {
        return Ok(());
    }
    Err(error_of(&value))
}

/// The failure an error object tells of: by its code where that says what is wrong, else in the
/// words Tonghuashun gave.
pub(super) fn error_of(value: &serde_json::Value) -> ProviderError {
    let kind = match value.get("code").and_then(serde_json::Value::as_i64) {
        Some(1001) => ErrorKind::Refused(Some("tonghuashun:missing_required_parameter".to_owned())),
        Some(1002) => ErrorKind::Refused(Some("tonghuashun:invalid_parameter_format".to_owned())),
        Some(1003) => ErrorKind::Refused(Some("tonghuashun:parameter_out_of_range".to_owned())),
        Some(1004) => ErrorKind::Refused(Some("tonghuashun:parameter_conflict".to_owned())),
        Some(2001) => ErrorKind::Unauthorized,
        Some(3001) => ErrorKind::UnknownSymbol,
        Some(4001) => ErrorKind::RateLimited,
        Some(429) => ErrorKind::RateLimited,
        _ => {
            let message = value.get("message").and_then(serde_json::Value::as_str);
            return ProviderError::refused_because(DataSource::Tonghuashun, message);
        }
    };
    ProviderError::new(DataSource::Tonghuashun, kind)
}

impl Tonghuashun {
    /// The saved key, looked up once per answer: what is fetched next is fetched with it.
    pub(super) fn key(&self) -> Result<String, ProviderError> {
        self.credentials.tonghuashun().ok_or(ProviderError::new(
            DataSource::Tonghuashun,
            ErrorKind::MissingKey,
        ))
    }
}

/// `thscode` (`600519.SH`, `000001.SZ`) as it may go into an address: the full code with its
/// exchange suffix, as the search endpoint gives it. Anything else is no market.
pub(super) fn symbol(id: &str) -> Result<String, ProviderError> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::new(
            DataSource::Tonghuashun,
            ErrorKind::UnknownSymbol,
        ));
    }
    Ok(trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_in_a_good_answer_is_read_by_its_code() {
        let body = r#"{"code":4001,"message":"daily limit reached","data":null}"#;
        assert_eq!(refusal(body).unwrap_err().kind, ErrorKind::RateLimited);
        let body = r#"{"code":3001,"message":"symbol not found","data":null}"#;
        assert_eq!(refusal(body).unwrap_err().kind, ErrorKind::UnknownSymbol);
        let body = r#"{"code":2001,"message":"unauthorized","data":null}"#;
        assert_eq!(refusal(body).unwrap_err().kind, ErrorKind::Unauthorized);
        let body = r#"{"code":1001,"message":"missing param","data":null}"#;
        assert!(matches!(
            refusal(body).unwrap_err().kind,
            ErrorKind::Refused(Some(refusal)) if refusal == "tonghuashun:missing_required_parameter"
        ));
        let body = r#"{"code":1002,"message":"bad param","data":null}"#;
        assert!(matches!(
            refusal(body).unwrap_err().kind,
            ErrorKind::Refused(Some(refusal)) if refusal == "tonghuashun:invalid_parameter_format"
        ));
        let body = r#"{"code":1003,"message":"out of range","data":null}"#;
        assert!(matches!(
            refusal(body).unwrap_err().kind,
            ErrorKind::Refused(Some(refusal)) if refusal == "tonghuashun:parameter_out_of_range"
        ));
        let body = r#"{"code":1004,"message":"conflict","data":null}"#;
        assert!(matches!(
            refusal(body).unwrap_err().kind,
            ErrorKind::Refused(Some(refusal)) if refusal == "tonghuashun:parameter_conflict"
        ));
        assert!(refusal(r#"{"code":0,"message":"success","data":{}}"#).is_ok());
    }

    #[test]
    fn a_market_goes_into_an_address_or_is_none() {
        assert_eq!(symbol("600519.SH").unwrap(), "600519.SH");
        assert_eq!(symbol("000001.SZ").unwrap(), "000001.SZ");
        assert!(symbol("").is_err());
    }
}
