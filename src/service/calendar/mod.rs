//! The economic calendar's requests; [`degenview_calendar::biquote`] reads the answers. Through
//! `service::net`, so the proxy setting applies.

#[cfg(test)]
mod tests;

use crate::service::net::http::{self, Retry};
use degenview_calendar::{EconomicEvent, Error, biquote};

fn get(url: &str) -> Result<String, Error> {
    http::get_text(url, &[], Retry::Transient).map_err(|error| Error::Fetch(error.to_string()))
}

/// Every important release of the provider's window around `now_ms`, oldest first.
pub fn fetch(now_ms: i64) -> Result<Vec<EconomicEvent>, Error> {
    biquote::fetch(now_ms, &get)
}
