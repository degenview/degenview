//! The background fill of the candles kept for good (`degenview_market::ports::archive`): while the
//! app runs, the history of Tiingo's main pairs is downloaded one window at a time
//! (`Tiingo::fill_history`) back to January 2020. The venue keeps the step inside the free plan (it
//! leaves a share of the hour's requests to what a person opens and stops for the month once the
//! month's share of the bytes is spent); this thread only paces the steps, at most one every
//! [`STEP`].
//!
//! The thread runs in the app, not in the alert agent, and stops with it.

use crate::service::wiring;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::tiingo::Filled;
use std::time::Duration;

/// The wait between two windows: at most 40 an hour.
const STEP: Duration = Duration::from_secs(90);
/// How long after launch the fill begins, so it never competes with the first charts.
const START_DELAY: Duration = Duration::from_secs(30);

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3_600);

/// Starts the fill on a thread of its own.
pub fn launch() {
    let _ = std::thread::Builder::new()
        .name("candle-archive-fill".to_owned())
        .spawn(|| {
            std::thread::sleep(START_DELAY);
            loop {
                std::thread::sleep(pause_after(&wiring::venues().tiingo.fill_history()));
            }
        });
}

/// How long to wait after a step that ended in `outcome`.
fn pause_after(outcome: &Result<Filled, ProviderError>) -> Duration {
    match outcome {
        Ok(Filled::Window { .. } | Filled::Skipped { .. }) => STEP,
        Ok(Filled::HourSpent) => 10 * MINUTE,
        // A new month brings a new budget; a completed fill looks again for the new day's gap.
        Ok(Filled::MonthSpent | Filled::Complete) => 6 * HOUR,
        // No token yet: it may be saved any moment.
        Err(error) if error.kind == ErrorKind::MissingKey => 2 * MINUTE,
        Err(error) if error.is_rate_limited() => 15 * MINUTE,
        Err(_) => 10 * MINUTE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    #[test]
    fn the_fill_paces_itself_by_what_the_last_step_said() {
        let failed = |kind| Err(ProviderError::new(DataSource::Tiingo, kind));
        let window = Ok(Filled::Window {
            symbol: "eurusd".into(),
        });
        assert_eq!(pause_after(&window), STEP);
        assert!(STEP * 40 <= HOUR, "no more than 40 windows an hour");
        assert_eq!(pause_after(&Ok(Filled::HourSpent)), 10 * MINUTE);
        assert_eq!(pause_after(&Ok(Filled::Complete)), 6 * HOUR);
        assert_eq!(pause_after(&Ok(Filled::MonthSpent)), 6 * HOUR);
        assert_eq!(pause_after(&failed(ErrorKind::MissingKey)), 2 * MINUTE);
        assert_eq!(pause_after(&failed(ErrorKind::RateLimited)), 15 * MINUTE);
        assert_eq!(pause_after(&failed(ErrorKind::Unauthorized)), 10 * MINUTE);
    }
}
