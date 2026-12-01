use crate::service::net::agent::FollowingAgent;
use degenview_fundamentals::{Request, Response, Transport, TransportError};
use std::sync::LazyLock;
use std::time::Duration;

/// Longer than a quote's: a long history or a company's whole filing facts take a while.
const TIMEOUT: Duration = Duration::from_secs(30);

static AGENT: LazyLock<FollowingAgent> = LazyLock::new(|| {
    FollowingAgent::new(|config| {
        config
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
    })
});

/// One GET through `service::net`: the proxy setting applies, and headers (the user's keys) go to
/// the request's own host only, also across redirects. Pacing and retries are the crate's.
pub(super) struct NetTransport;

impl Transport for NetTransport {
    fn get(&self, request: &Request) -> Result<Response, TransportError> {
        let headers: Vec<(&str, &str)> = request
            .headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let mut response = AGENT
            .get_following(&request.url, &headers)
            .map_err(|error| TransportError::Network(error.to_string()))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response
            .body_mut()
            .with_config()
            .limit(request.max_body_bytes)
            .read_to_vec()
            .map_err(|error| match error {
                ureq::Error::BodyExceedsLimit(limit) => TransportError::BodyTooLarge(limit),
                other => TransportError::Network(other.to_string()),
            })?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}
