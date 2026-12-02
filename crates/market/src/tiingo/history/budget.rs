//! The free plan's budget (50 requests an hour, 1,000 a day, 1 GB a month). It belongs to the
//! account, not to a process: the app and its alert agent both download, and a relaunch must not
//! start a fresh hour. So every request is recorded where both read it and where it outlives a
//! launch, and a request the budget has no room for is refused at once
//! ([`ErrorKind::RateLimited`]) rather than waited for: nothing that asks Tiingo ever sleeps longer
//! than its pace's gap.

use crate::error::{ErrorKind, ProviderError};
use crate::ports::archive::CandleArchive;
use degenview_market_core::DataSource;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use std::sync::Arc;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

/// The requests made in any hour and any day, a margin under the free plan's 50 and 1,000.
pub(in crate::tiingo) const HOURLY_REQUESTS: u64 = 45;
pub(in crate::tiingo) const DAILY_REQUESTS: u64 = 950;

/// The hour's requests the background fill leaves to the charts and quotes a person opens.
pub(in crate::tiingo) const FILL_RESERVE: u64 = 15;

/// The half hours the background fill may download in one calendar month: about 800 MB of
/// Tiingo's answers (a row is about 115 bytes) of the free plan's 1 GB, leaving the rest for
/// catching up and first looks.
pub(in crate::tiingo) const MONTHLY_CANDLES: u64 = 7_000_000;

/// What has been spent of the plan, and what is left.
pub(super) struct Budget {
    records: Arc<dyn CandleArchive>,
}

impl Budget {
    pub(super) fn new(records: Arc<dyn CandleArchive>) -> Self {
        Self { records }
    }

    fn recorded<T>(result: Result<T, crate::ports::archive::Error>) -> Result<T, ProviderError> {
        result.map_err(|error| ProviderError::archive(DataSource::Tiingo, error))
    }

    /// The requests made since `since_ms`, by this process or another.
    fn requests_since(&self, since_ms: i64) -> Result<u64, ProviderError> {
        Self::recorded(self.records.requests_since(DataSource::Tiingo, since_ms))
    }

    /// Records a request about to be made at `now_ms`, or refuses it when the hour or the day has
    /// no room left.
    pub(super) fn spend_request(&self, now_ms: i64) -> Result<(), ProviderError> {
        if self.requests_since(now_ms - HOUR_MS)? >= HOURLY_REQUESTS
            || self.requests_since(now_ms - DAY_MS)? >= DAILY_REQUESTS
        {
            return Err(ProviderError::new(
                DataSource::Tiingo,
                ErrorKind::RateLimited,
            ));
        }
        Self::recorded(self.records.record_request(DataSource::Tiingo, now_ms))
    }

    /// Counts `rows` rows Tiingo sent at `now_ms`.
    pub(super) fn record_download(&self, now_ms: i64, rows: usize) -> Result<(), ProviderError> {
        Self::recorded(
            self.records
                .record_download(DataSource::Tiingo, now_ms, rows),
        )
    }

    /// Whether the month of `now_ms` has no bytes left for the background fill.
    pub(super) fn month_spent(&self, now_ms: i64) -> Result<bool, ProviderError> {
        let month = Self::recorded(
            self.records
                .downloaded_since(DataSource::Tiingo, month_start_ms(now_ms)),
        )?;
        Ok(month >= MONTHLY_CANDLES)
    }

    /// Whether the hour of `now_ms` has only the requests the fill leaves to a person.
    pub(super) fn hour_spent_for_fill(&self, now_ms: i64) -> Result<bool, ProviderError> {
        Ok(self.requests_since(now_ms - HOUR_MS)? + FILL_RESERVE >= HOURLY_REQUESTS)
    }
}

/// Midnight UTC on the first of the month that holds `t_ms`.
fn month_start_ms(t_ms: i64) -> i64 {
    let (year, month, _) = civil_from_days(t_ms.div_euclid(DAY_MS));
    days_from_civil(year, month, 1) * DAY_MS
}
