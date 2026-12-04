//! A GET with the retry schedule: up to four attempts, backing off on what is worth another try.

use super::FxRateService;
use super::error::FxError;
use super::transport::TransportError;

const MAXIMUM_ATTEMPTS: usize = 4;

pub(super) fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 429) || (500..600).contains(&status)
}

/// Seconds to wait before attempt `attempt + 1`: the server's `Retry-After` (0…10), else
/// 0.5·2ⁿ capped at 4.
pub(super) fn retry_delay(attempt: usize, retry_after: Option<f64>) -> f64 {
    match retry_after {
        Some(seconds) => seconds.clamp(0.0, 10.0),
        None => (0.5 * 2_f64.powi(attempt as i32)).min(4.0),
    }
}

impl FxRateService {
    /// GET with up to four attempts: retryable statuses and network errors back off, others fail.
    pub(super) fn request(&self, url: &str) -> Result<String, FxError> {
        let mut attempt = 0;
        loop {
            let last = attempt + 1 >= MAXIMUM_ATTEMPTS;
            match self.transport.get(url) {
                Ok(reply) if (200..300).contains(&reply.status) => return Ok(reply.body),
                Ok(reply) => {
                    if last || !is_retryable_status(reply.status) {
                        return Err(FxError::Http(reply.status));
                    }
                    (self.sleep)(retry_delay(attempt, reply.retry_after));
                }
                Err(TransportError::Retryable(message)) => {
                    if last {
                        return Err(FxError::Network(message));
                    }
                    (self.sleep)(retry_delay(attempt, None));
                }
                Err(TransportError::Fatal(message)) => return Err(FxError::Network(message)),
            }
            attempt += 1;
        }
    }
}
