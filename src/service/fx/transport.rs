//! The HTTP the rates are fetched with: one GET that says whether to try again.

use crate::service::net::agent::FollowingAgent;
use std::time::Duration;

pub struct HttpReply {
    pub status: u16,
    pub body: String,
    /// `Retry-After` seconds, when the server sent a number.
    pub retry_after: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TransportError {
    /// Worth another try: timeouts, connection resets, DNS.
    Retryable(String),
    Fatal(String),
}

pub trait FxTransport: Send + Sync {
    fn get(&self, url: &str) -> Result<HttpReply, TransportError>;
}

pub struct UreqFxTransport {
    agent: FollowingAgent,
}

impl Default for UreqFxTransport {
    fn default() -> Self {
        Self {
            agent: FollowingAgent::new(|config| {
                config
                    .timeout_global(Some(Duration::from_secs(20)))
                    .http_status_as_error(false)
            }),
        }
    }
}

impl FxTransport for UreqFxTransport {
    fn get(&self, url: &str) -> Result<HttpReply, TransportError> {
        let mut response = self
            .agent
            .get_following(url, &[])
            .map_err(|error| match error {
                ureq::Error::Timeout(_)
                | ureq::Error::Io(_)
                | ureq::Error::HostNotFound
                | ureq::Error::ConnectionFailed => TransportError::Retryable(error.to_string()),
                other => TransportError::Fatal(other.to_string()),
            })?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<f64>().ok());
        let body = response
            .body_mut()
            .read_to_string()
            .map_err(|error| TransportError::Retryable(error.to_string()))?;
        Ok(HttpReply {
            status,
            body,
            retry_after,
        })
    }
}
