//! What TradingView counts, read from CoinMarketCap's listing of coins by market cap.
//!
//! `TOTAL` is the market cap of the top 125 coins of TradingView's own screener (its support
//! article 43000550480), which is less than the whole market: wrapped, staked and bridged tokens
//! and a few others are not counted. The history this venue reads is the whole market's, so it is
//! made TradingView's by one number, the share the 125 coins are of the whole
//! ([`Composition::scale`]), and its newest figure is the listing's own. Measured 2026-12-08
//! against TradingView: the listing's top 125 summed to 1.70667T where TradingView had 1.70579T
//! (+0.05 %), Bitcoin's dominance 55.761 against 55.756.
//!
//! The history is scaled by today's share, so before about 2025 it can differ from TradingView
//! (which recalculates its past when its list changes) by 1 to 3 %.
//!
//! The listing is some 290 KB, so it is read at most once in five minutes whatever is charted
//! and however many charts and timeframes there are, kept like a window of the history: a
//! request that fails keeps what was read, however old, and with nothing read the chart fails
//! like any other. The share is never guessed.

use super::{CryptoCap, rest};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{Composition, Reading};
use std::time::Duration;

/// Where the composition is kept, apart from the windows of the history.
pub(super) const NAMESPACE: &str = "crypto_cap_composition";
const KEY: &str = "latest";
/// When the website was last asked, answered or not.
const ATTEMPT_KEY: &str = "attempted";

/// How long a composition stands: as long as the global history takes to move by a reading.
pub(super) const TTL: Duration = Duration::from_secs(300);

impl CryptoCap {
    /// The composition read in the last five minutes, else a new one. When the website cannot be
    /// asked, or has not answered, the composition last kept stands however old, and is not asked
    /// for again until five minutes after that attempt (a failing listing is not downloaded by
    /// every refresh of every chart). With none ever kept the failure is the request's.
    pub(super) fn composition(&self) -> Result<Composition, ProviderError> {
        let kept = self.cache.get::<Composition>(NAMESPACE, KEY, TTL);
        if let Some(hit) = &kept {
            let tried_lately = self.cache.get::<i64>(NAMESPACE, ATTEMPT_KEY, TTL);
            if hit.fresh || tried_lately.is_some_and(|attempt| attempt.fresh) {
                return Ok(hit.value);
            }
        }
        let read = self.read_composition();
        self.cache.put(NAMESPACE, ATTEMPT_KEY, &self.clock.now_ms());
        match read {
            Ok(composition) => {
                self.cache.put(NAMESPACE, KEY, &composition);
                Ok(composition)
            }
            Err(error) => kept.map(|hit| hit.value).ok_or(error),
        }
    }

    fn read_composition(&self) -> Result<Composition, ProviderError> {
        let now = self.clock.now_ms();
        let coins = rest::fetch_listing(&*self.http)?;
        let global = rest::fetch_global_cap(&*self.http)?;
        Composition::from_listing(now, global, &coins).ok_or_else(|| {
            ProviderError::malformed(
                DataSource::CryptoCap,
                "the listing has not the coins TradingView counts",
            )
        })
    }

    /// `readings`, the whole market's, as TradingView counts it: scaled by the share
    /// `composition` says, and ended with the composition's own newest figures where they are
    /// newer than the history's last reading. The one place the history becomes the indices'
    /// values; nothing else is scaled.
    pub(super) fn counted(
        &self,
        composition: &Composition,
        readings: &[Reading],
    ) -> Result<Vec<Reading>, ProviderError> {
        let scale = composition
            .scale()
            .ok_or_else(|| ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData))?;
        let mut counted: Vec<Reading> = readings
            .iter()
            .map(|reading| reading.counted(scale))
            .collect();
        // No history is no chart, whatever the listing says.
        if let Some(last) = counted.last()
            && composition.time_ms > last.time_ms
        {
            counted.push(composition.reading());
        }
        Ok(counted)
    }
}
