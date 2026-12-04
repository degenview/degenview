//! The background fill: the whole history of the main pairs, one window a step, within the share
//! of the plan left to it.

use super::retries::is_the_pairs_own;
use super::{DAY_MS, HISTORY_START_MS, History, WINDOW_DAYS, series};
use crate::error::ProviderError;
use degenview_market_core::lock::lock;
use std::time::Duration;

/// How long the fill leaves a pair whose download failed on its own before trying it again.
const SKIP_AFTER_FAILURE: Duration = Duration::from_secs(6 * 3_600);

/// The pairs whose whole history is downloaded in the background: the seven majors, the 21
/// crosses between them, gold and silver. Any other pair reaches back as its chart is scrolled.
pub const CORE_PAIRS: [&str; 30] = [
    "eurusd", "gbpusd", "usdjpy", "usdchf", "audusd", "usdcad", "nzdusd", "eurgbp", "eurjpy",
    "eurchf", "euraud", "eurcad", "eurnzd", "gbpjpy", "gbpchf", "gbpaud", "gbpcad", "gbpnzd",
    "audjpy", "audchf", "audcad", "audnzd", "cadjpy", "cadchf", "chfjpy", "nzdjpy", "nzdchf",
    "nzdcad", "xauusd", "xagusd",
];

/// What one step of the background fill did.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Filled {
    /// Downloaded a window of `symbol`'s history.
    Window { symbol: String },
    /// `symbol`'s window could not be had (its answer was unreadable); the fill goes on with the
    /// next pair and comes back to it later.
    Skipped { symbol: String },
    /// The hour's share of requests left to the fill is spent.
    HourSpent,
    /// The month's share of the plan is spent; the fill goes on next month.
    MonthSpent,
    /// Every core pair's history reaches back to its beginning.
    Complete,
}

impl History {
    /// One step of the background fill: the next window of the first of the [`CORE_PAIRS`] whose
    /// history does not yet reach back to its beginning (a pair never looked at starts with its
    /// newest window), while the hour leaves [`FILL_RESERVE`] requests to what a person opens.
    /// Makes at most one request. A failure of the pair's own sets it aside for a while; one of the
    /// source (the key, the network, the budget) is returned.
    pub(in crate::tiingo) fn fill(&self, token: &str) -> Result<Filled, ProviderError> {
        let now = self.clock.now_ms();
        if self.budget.month_spent(now)? {
            return Ok(Filled::MonthSpent);
        }
        if self.budget.hour_spent_for_fill(now)? {
            return Ok(Filled::HourSpent);
        }
        for symbol in CORE_PAIRS {
            if self
                .retries
                .older_failure(symbol, now, SKIP_AFTER_FAILURE)
                .is_some()
            {
                continue;
            }
            let series = series(symbol);
            let turn = self.retries.turn(symbol);
            let _turn = lock(&turn);
            let step = match self.coverage(&series)? {
                None => {
                    let today = now.div_euclid(DAY_MS);
                    self.download(token, &series, today - WINDOW_DAYS + 1, today, now)
                }
                Some(coverage) if coverage.start_ms > HISTORY_START_MS => {
                    self.download_older(token, &series, coverage)
                }
                Some(_) => continue,
            };
            return match step {
                Ok(()) => Ok(Filled::Window {
                    symbol: symbol.to_owned(),
                }),
                Err(error) if is_the_pairs_own(&error) => {
                    self.retries.older_failed(symbol, now, &error);
                    Ok(Filled::Skipped {
                        symbol: symbol.to_owned(),
                    })
                }
                Err(error) => Err(error),
            };
        }
        Ok(Filled::Complete)
    }
}
