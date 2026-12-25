//! What Twelve Data answers to and in, whatever the request: the key, the host, the budget of
//! credits the key's plan allows and what the HTTP statuses mean.

use super::TwelveData;
use crate::error::{ErrorKind, ProviderError, Statuses};
use crate::ports::http::{Http, Pace, Request, Retry};
use crate::venue::ticker::{json, number};
use degenview_market_core::DataSource;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

const BASE_URL: &str = "https://api.twelvedata.com";

/// What the free plan allows a minute, until the plan says otherwise.
pub(super) const FREE_PER_MINUTE: u16 = 8;

/// A request that names a market (candles, prices): 400 is a symbol it does not know, 401 a key
/// it does not accept, 403 a market the key's plan does not include.
pub(super) const MARKET_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (404, ErrorKind::UnknownSymbol),
];

/// Candles older than an `end_date`: here a 404 is "Data not found", nothing that old, which is
/// how Twelve Data says a market's history has ended.
pub(super) const DATED_STATUSES: Statuses = &[
    (400, ErrorKind::UnknownSymbol),
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
    (404, ErrorKind::NoData),
];

/// A request that names none (the lists, the plan).
pub(super) const LIST_STATUSES: Statuses = &[
    (401, ErrorKind::Unauthorized),
    (403, ErrorKind::Unauthorized),
];

/// Twelve Data's API over the venue's `Http`.
#[derive(Clone)]
pub(super) struct Api {
    http: Arc<dyn Http>,
    /// What the key's plan lets this app spend of its credits a minute (three quarters of it, the
    /// rest being left to what else the key does), read once a key is first used.
    per_minute: Arc<AtomicU16>,
}

impl Api {
    pub fn new(http: Arc<dyn Http>) -> Self {
        Self {
            http,
            per_minute: Arc::new(AtomicU16::new(budget_of(FREE_PER_MINUTE))),
        }
    }

    /// The schedule requests keep to.
    pub fn pace(&self) -> Pace {
        Pace::TwelveData {
            per_minute: self.per_minute.load(Ordering::Relaxed),
        }
    }

    /// The answer to `path` (with its query), signed with `key` in the header, so it is in no
    /// address a log or a cache could keep.
    pub fn get(
        &self,
        key: &str,
        path: &str,
        statuses: Statuses,
        retry: Retry,
    ) -> Result<String, ProviderError> {
        let url = format!("{BASE_URL}{path}");
        let authorization = format!("apikey {key}");
        let headers = [("Authorization", authorization.as_str())];
        let request = Request::get(&url)
            .headers(&headers)
            .statuses(statuses)
            .retry(retry)
            .paced(self.pace());
        let body = self.http.fetch(DataSource::TwelveData, &request)?;
        refusal(&body)?;
        Ok(body)
    }

    /// The plan the key is on: what it allows a minute, read from `/api_usage`.
    pub fn read_plan(&self, key: &str) -> Result<(), ProviderError> {
        let body = self.get(key, "/api_usage", LIST_STATUSES, Retry::Never)?;
        let value = json(DataSource::TwelveData, &body)?;
        if let Some(limit) = number(value.get("plan_limit")).filter(|limit| *limit >= 1.0) {
            let limit = limit.min(f64::from(u16::MAX)) as u16;
            self.per_minute.store(budget_of(limit), Ordering::Relaxed);
        }
        Ok(())
    }
}

/// What this app spends of a minute's `limit`: three quarters, and at least one.
fn budget_of(limit: u16) -> u16 {
    (limit / 4 * 3).max(limit.min(3)).max(1)
}

/// An answer that is an error under a good status: Twelve Data tells some refusals in the body
/// (`{"code":400,"message":"…","status":"error"}`), a batch's among its markets.
pub(super) fn refusal(body: &str) -> Result<(), ProviderError> {
    // Most answers are long and good: only a body that is one short object is looked into.
    if !body.trim_start().starts_with('{') || !body.contains("\"status\":\"error\"") {
        return Ok(());
    }
    let value = json(DataSource::TwelveData, body)?;
    if value.get("status").and_then(|status| status.as_str()) != Some("error") {
        return Ok(());
    }
    Err(error_of(&value))
}

/// The failure an error object tells of: by its code where that says what is wrong, else in the
/// words Twelve Data gave.
pub(super) fn error_of(value: &serde_json::Value) -> ProviderError {
    let kind = match value.get("code").and_then(serde_json::Value::as_u64) {
        Some(400 | 404) => ErrorKind::UnknownSymbol,
        Some(401 | 403) => ErrorKind::Unauthorized,
        Some(429) => ErrorKind::RateLimited,
        _ => {
            let message = value.get("message").and_then(serde_json::Value::as_str);
            return ProviderError::refused_because(DataSource::TwelveData, message);
        }
    };
    ProviderError::new(DataSource::TwelveData, kind)
}

impl TwelveData {
    /// The saved key, looked up once per answer: what is fetched next is fetched with it. The
    /// plan is read with the first use of a key, so that the budget is the plan's.
    pub(super) fn key(&self) -> Result<String, ProviderError> {
        let key = self.credentials.twelvedata().ok_or(ProviderError::new(
            DataSource::TwelveData,
            ErrorKind::MissingKey,
        ))?;
        self.plan_read.call_once(|| {
            let _ = self.api.read_plan(&key);
        });
        Ok(key)
    }
}

/// `id` (`EUR/USD`, `BRK.B`) as it may go into an address: letters, digits, the slash, the dot
/// and the dash are all a market's id has. Anything else is no market.
pub(super) fn symbol(id: &str) -> Result<String, ProviderError> {
    let plain = id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-'));
    if !plain || id.is_empty() {
        return Err(ProviderError::new(
            DataSource::TwelveData,
            ErrorKind::UnknownSymbol,
        ));
    }
    Ok(id.replace('/', "%2F"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_quarters_of_a_plans_minute_is_spent() {
        assert_eq!(budget_of(8), 6);
        assert_eq!(budget_of(55), 39);
        assert_eq!(budget_of(1), 1);
        assert_eq!(budget_of(2), 2);
    }

    #[test]
    fn a_refusal_in_a_good_answer_is_read_by_its_code() {
        let body = r#"{"code":429,"message":"You have run out of API credits","status":"error"}"#;
        assert_eq!(refusal(body).unwrap_err().kind, ErrorKind::RateLimited);
        assert!(refusal(r#"{"values":[],"status":"ok"}"#).is_ok());
        assert!(refusal("[]").is_ok());
    }

    #[test]
    fn a_market_goes_into_an_address_or_is_none() {
        assert_eq!(symbol("EUR/USD").unwrap(), "EUR%2FUSD");
        assert_eq!(symbol("BRK.B").unwrap(), "BRK.B");
        assert!(symbol("A&B").is_err());
        assert!(symbol("").is_err());
    }
}
