//! Currency conversion for the portfolio and alerts: fiat rates from Frankfurter (current and
//! historical, cached on disk), BTC/USD from Binance (spot) and Bitstamp (daily closes for
//! history). A port of `FXRateService` + `BitcoinHistoryService`.
//!
//! Not a market venue: it serves the portfolio and the alerts, keeps a transport of its own (raw
//! replies, its own retry schedule) and calls no venue but Binance's, for the bitcoin price.
//!
//! Blocking and thread-safe: one lock serialises every request, as the Swift actor did, and is
//! held across the network calls so two callers never fetch the same range twice. The transport,
//! clock, sleep, BTC spot source and storage directory are all injectable, so the rules (the
//! seven-day lookback, retries, cache lifetimes) are tested without a network.

mod bitcoin;
mod cache;
mod current;
mod day;
mod error;
mod frankfurter;
mod historical;
mod rate;
mod request;
#[cfg(test)]
mod tests;
mod transport;

pub use error::FxError;
pub use rate::Conversion;

use crate::model::portfolio::PortfolioCurrency;
use bitcoin::close_on;
use cache::{
    BITCOIN_FILE, BitcoinCache, CURRENT_FILE, CurrentCache, HISTORICAL_FILE, HistoricalCache, load,
};
use current::binance_btc_spot;
use day::{DAY_MS, start_of_day};
use degenview_market_core::lock::lock;
use frankfurter::QUOTES;
use rate::{cross_rate, is_btc_or_usd};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use transport::{FxTransport, UreqFxTransport};

struct State {
    current: Option<CurrentCache>,
    historical: HistoricalCache,
    /// The ranges of days whose last fetch failed: when, and why.
    failed_ranges: HashMap<(i64, i64), (i64, FxError)>,
    bitcoin: Option<BitcoinCache>,
    spot: Option<(i64, f64)>,
}

pub struct FxRateService {
    transport: Arc<dyn FxTransport>,
    btc_spot: Box<dyn Fn() -> Option<f64> + Send + Sync>,
    clock: Box<dyn Fn() -> i64 + Send + Sync>,
    sleep: Box<dyn Fn(f64) + Send + Sync>,
    directory: Option<PathBuf>,
    state: Mutex<State>,
}

fn system_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

impl FxRateService {
    /// The app's service: real network, real clock, caches in `directory` (None = memory only).
    pub fn live(directory: Option<PathBuf>) -> Self {
        Self::new(
            Arc::new(UreqFxTransport::default()),
            Box::new(binance_btc_spot),
            Box::new(system_now_ms),
            Box::new(|seconds| std::thread::sleep(Duration::from_secs_f64(seconds))),
            directory,
        )
    }

    pub fn new(
        transport: Arc<dyn FxTransport>,
        btc_spot: Box<dyn Fn() -> Option<f64> + Send + Sync>,
        clock: Box<dyn Fn() -> i64 + Send + Sync>,
        sleep: Box<dyn Fn(f64) + Send + Sync>,
        directory: Option<PathBuf>,
    ) -> Self {
        let state = State {
            current: load(&directory, CURRENT_FILE),
            historical: load::<HistoricalCache>(&directory, HISTORICAL_FILE)
                .unwrap_or_default()
                .asking_for(QUOTES),
            failed_ranges: HashMap::new(),
            bitcoin: load(&directory, BITCOIN_FILE),
            spot: None,
        };
        Self {
            transport,
            btc_spot,
            clock,
            sleep,
            directory,
            state: Mutex::new(state),
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Compatibility entry point used by alerts: the current rate, or None.
    pub fn rate(&self, from: PortfolioCurrency, to: PortfolioCurrency) -> Option<f64> {
        self.conversion(from, to, None).ok().map(|c| c.rate)
    }

    /// Units of `to` per unit of `from`, now (`on` = None) or on a UTC day.
    pub fn conversion(
        &self,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        on: Option<i64>,
    ) -> Result<Conversion, FxError> {
        if from == to {
            return Ok(Conversion {
                rate: 1.0,
                observation_ms: on.unwrap_or_else(|| self.now()),
                is_cached: false,
            });
        }
        let mut state = self.lock();
        match on {
            Some(date) => self.historical_conversion(&mut state, from, to, date),
            None => self.current_conversion(&mut state, from, to),
        }
    }

    /// Rates for many dates at once: one history fetch per missing range rather than one per
    /// date. Every input date gets an answer; a failure is per date.
    pub fn conversions(
        &self,
        from: PortfolioCurrency,
        to: PortfolioCurrency,
        dates: &[i64],
    ) -> HashMap<i64, Result<Conversion, FxError>> {
        let mut state = self.lock();
        let mut unique_days: Vec<i64> = dates.iter().map(|d| start_of_day(*d)).collect();
        unique_days.sort_unstable();
        unique_days.dedup();

        let mut bitcoin_by_day: HashMap<i64, f64> = HashMap::new();
        if from == PortfolioCurrency::Btc || to == PortfolioCurrency::Btc {
            match self.refresh_bitcoin(&mut state, false) {
                Ok(history) => {
                    for day in &unique_days {
                        if let Some(close) = close_on(&history, *day) {
                            bitcoin_by_day.insert(*day, close);
                        }
                    }
                }
                Err(error) => {
                    return dates.iter().map(|d| (*d, Err(error.clone()))).collect();
                }
            }
        }

        let needs_fiat = !(is_btc_or_usd(from) && is_btc_or_usd(to));
        let mut fresh: std::collections::HashSet<i64> = std::collections::HashSet::new();
        if needs_fiat {
            let missing: Vec<i64> = unique_days
                .iter()
                .copied()
                .filter(|day| {
                    self.needs_fetch(&state, from, to, *day, bitcoin_by_day.get(day).copied())
                })
                .collect();
            if let (Some(first), Some(last)) = (missing.first(), missing.last()) {
                let mut start = first - 7 * DAY_MS;
                let mut failed = false;
                while start <= *last {
                    let range_end = (start + 364 * DAY_MS).min(*last);
                    if self
                        .fetch_historical_fiat(&mut state, start, range_end)
                        .is_err()
                    {
                        // Cached days may still answer; the rest fail below.
                        failed = true;
                        break;
                    }
                    start = range_end + DAY_MS;
                }
                if !failed {
                    fresh.extend(missing.iter().copied());
                }
            }
        }

        let mut result = HashMap::new();
        for date in dates {
            let day = start_of_day(*date);
            let btc = bitcoin_by_day.get(&day).copied();
            let outcome = if from == to {
                Ok(Conversion {
                    rate: 1.0,
                    observation_ms: day,
                    is_cached: false,
                })
            } else if let Some(rate) = (!needs_fiat)
                .then(|| cross_rate(from, to, &HashMap::new(), btc))
                .flatten()
            {
                Ok(Conversion {
                    rate,
                    observation_ms: day,
                    is_cached: false,
                })
            } else if let Some(found) = self.cached_historical(&state, from, to, day, btc) {
                Ok(Conversion {
                    is_cached: !fresh.contains(&day),
                    ..found
                })
            } else {
                Err(FxError::RateUnavailable {
                    from,
                    to,
                    date_ms: Some(*date),
                })
            };
            result.insert(*date, outcome);
        }
        result
    }
}
