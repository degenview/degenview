//! The background fill of the candles kept for good (`degenview_market::ports::archive`): while the
//! app runs and the person has switched it on (Settings ▸ Market Data ▸ Tiingo, off until then), the history of Tiingo's main pairs is downloaded one window at a time
//! (`Tiingo::fill_history`) back to January 2020. The venue keeps the step inside the free plan (it
//! leaves a share of the hour's requests to what a person opens and stops for the month once the
//! month's share of the bytes is spent); this thread only paces the steps, at most one every
//! [`STEP`], and takes none while the switch is off.
//!
//! The thread runs in the app, not in the alert agent, and stops with it.

use crate::service::wiring;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::tiingo::Filled;
use degenview_market_core::DataSource;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The `setting` key that says whether this computer downloads the history in the background.
pub const SETTING_KEY: &str = "tiingo.backgroundFill";

/// What the thread reads: the setting, as the app last read or saved it.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// How often the thread looks whether it is wanted and whether the next step is due.
const TICK: Duration = Duration::from_secs(5);

/// The wait between two windows: at most 40 an hour.
const STEP: Duration = Duration::from_secs(90);
/// How long after launch the fill begins, so it never competes with the first charts.
const START_DELAY: Duration = Duration::from_secs(30);

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3_600);

/// The bytes the history takes on this computer.
pub fn bytes_on_disk() -> u64 {
    wiring::archive::bytes_on_disk()
}

/// How deleting the history fell short, each with the archive's own words.
#[derive(Debug, Eq, PartialEq)]
pub enum DeleteError {
    /// Nothing was deleted.
    Delete(String),
    /// The history is gone, but its file kept its size.
    Compact(String),
}

/// Deletes the history kept on this computer, off the caller's thread: rewriting a large file
/// takes a while. The venue forgets what it knew of it, so the charts that show it download it
/// again.
pub fn delete_history_in_background(done: impl FnOnce(Result<(), DeleteError>) + Send + 'static) {
    std::thread::spawn(move || done(delete_history()));
}

fn delete_history() -> Result<(), DeleteError> {
    let archive = wiring::archive::shared();
    delete_then_compact(
        || {
            archive
                .delete_candles(DataSource::Tiingo)
                .map_err(|error| error.to_string())
        },
        || wiring::venues().tiingo.history_deleted(),
        || archive.compact().map_err(|error| error.to_string()),
    )
}

/// The venue is told as soon as the candles are gone, whether or not the file then shrinks.
fn delete_then_compact(
    delete: impl FnOnce() -> Result<(), String>,
    forget: impl FnOnce(),
    compact: impl FnOnce() -> Result<(), String>,
) -> Result<(), DeleteError> {
    delete().map_err(DeleteError::Delete)?;
    forget();
    compact().map_err(DeleteError::Compact)
}

/// Switches the background download on or off; the thread follows within [`TICK`].
pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

/// Starts the fill's thread, which waits for the switch.
pub fn launch() {
    let _ = std::thread::Builder::new()
        .name("candle-archive-fill".to_owned())
        .spawn(|| {
            std::thread::sleep(START_DELAY);
            let mut wait = Duration::ZERO;
            loop {
                wait = turn(ENABLED.load(Ordering::Relaxed), wait, || {
                    pause_after(&wiring::venues().tiingo.fill_history())
                });
                std::thread::sleep(TICK);
            }
        });
}

/// One look of the thread: takes a step when the fill is on and `wait` is over, and returns how
/// much is left to wait after this [`TICK`]. Switching it on again starts at once.
fn turn(enabled: bool, wait: Duration, step: impl FnOnce() -> Duration) -> Duration {
    if !enabled {
        return Duration::ZERO;
    }
    let wait = if wait.is_zero() { step() } else { wait };
    wait.saturating_sub(TICK)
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
    fn deleted_history_is_forgotten_even_when_the_file_does_not_shrink() {
        let mut forgotten = false;
        let full = || Err("disk full".to_owned());
        let told = delete_then_compact(|| Ok(()), || forgotten = true, full);
        assert_eq!(told, Err(DeleteError::Compact("disk full".to_owned())));
        assert!(forgotten);
        let locked = || Err("locked".to_owned());
        let told = delete_then_compact(locked, || panic!("nothing was deleted"), || Ok(()));
        assert_eq!(told, Err(DeleteError::Delete("locked".to_owned())));
    }

    #[test]
    fn nothing_is_downloaded_while_the_fill_is_off() {
        let off = turn(false, Duration::ZERO, || panic!("no step while off"));
        assert_eq!(off, Duration::ZERO);
        assert_eq!(turn(true, off, || STEP), STEP - TICK);
        let waiting = turn(true, STEP, || panic!("not due yet"));
        assert_eq!(waiting, STEP - TICK);
    }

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
