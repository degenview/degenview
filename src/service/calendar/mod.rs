//! The economic calendar's requests; [`degenview_calendar::biquote`] reads the answers. Through
//! `service::net`, so the proxy setting applies.

#[cfg(test)]
mod tests;

use crate::service::net::http::{self, Retry};
use degenview_calendar::{Country, EconomicEvent, Error, Importance, biquote};

fn get(url: &str) -> Result<String, Error> {
    http::get_text(url, &[], Retry::Transient).map_err(|error| Error::Fetch(error.to_string()))
}

/// Every release of the provider's window around `now_ms` rated `at_least`, oldest first.
pub fn fetch(now_ms: i64, at_least: Importance) -> Result<Vec<EconomicEvent>, Error> {
    biquote::fetch(now_ms, at_least, &get)
}

/// Every release of the week from `monday` (a day counted from 1970), whatever its rating.
pub fn fetch_week(monday: i64) -> Result<Vec<EconomicEvent>, Error> {
    biquote::fetch_week(monday, &get)
}

/// Every release from day `first` to day `last` (counted from 1970), the important ones only with
/// `high_only`. No further page is asked for once `abandoned` says nobody waits for the answer.
pub fn fetch_range(
    first: i64,
    last: i64,
    high_only: bool,
    abandoned: &dyn Fn() -> bool,
) -> Result<Vec<EconomicEvent>, Error> {
    biquote::fetch_range(first, last, high_only, &|url| {
        if abandoned() {
            return Err(Error::Fetch("the request was given up".to_owned()));
        }
        get(url)
    })
}

/// The economies the calendar carries, by name.
pub fn fetch_countries() -> Result<Vec<Country>, Error> {
    biquote::fetch_countries(&get)
}
