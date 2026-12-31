//! What TradingView counts, read from CoinMarketCap's listing of coins by market cap.
//!
//! `TOTAL` is the market cap of the top 125 coins of TradingView's own screener (its support
//! article 43000550480), which is less than the whole market: wrapped, staked and bridged tokens
//! and a few others are not counted. The history this venue reads is the whole market's, so it is
//! made TradingView's by three factors, one for the cap and one for each of Bitcoin's and Ether's
//! dominance ([`Factors`]), and its newest figure is the listing's own. Measured 2026-12-08
//! against TradingView: the listing's top 125 summed to 1.70667T where TradingView had 1.70579T
//! (+0.05 %), Bitcoin's dominance 55.761 against 55.756.
//!
//! **Every factor is measured at one instant, from one figure of each feed.** The listing is a
//! snapshot: every coin carries the same `lastUpdated`, and a new one is made about every two and
//! a half minutes. The history is the whole market's at the marks of five minutes, published a
//! few minutes late. A snapshot is therefore kept (with the instant it was made at, not the time
//! it was asked for) until the history has reached that instant, and then, if it was made within
//! a minute and a quarter of a mark, set against the history read along the line between the marks
//! either side of it ([`Composition::pair`]; about half of them are, one every ten minutes or so).
//! The
//! website's own whole-market figure that goes with a listing (`global-metrics/quotes/latest`,
//! and the `dominance` of each coin) is the last one published, which is minutes older than the
//! caps it divides: a factor made of it absorbs the market's move in between (the share wobbled
//! by ±0.25 % within six minutes, which the share of the top 125 cannot do), and the history's
//! dominances are of another basis than a coin's cap over the counted sum (a fifth of a point
//! on Bitcoin's), so neither is used.
//!
//! The factors are for now. The past is scaled by TradingView's own month ends (`Month`), which
//! run into the factors last measured: its list of counted coins was another then.
//!
//! The listing is some 290 KB, so it is read at most once in five minutes whatever is charted
//! and however many charts and timeframes there are, kept like a window of the history: a
//! request that fails keeps what was read, however old, and with nothing read the chart fails
//! like any other. The factors are never guessed: until a snapshot has been measured (a few
//! minutes to a quarter of an hour after the first launch, and from the next on never) the newest
//! snapshot is estimated against the history ([`Composition::pair_estimate`]), as far off as the
//! market moved in between.

use super::{CryptoCap, Interval, rest, windows};
use crate::error::{ErrorKind, ProviderError};
use degenview_market_core::DataSource;
use degenview_market_core::market::crypto_cap::{Composition, Factors, Reading};
use std::time::Duration;

/// Where the composition is kept, apart from the windows of the history.
pub(super) const NAMESPACE: &str = "crypto_cap_composition";
/// The newest snapshot.
pub(super) const KEY: &str = "latest";
/// The snapshots of the last hours, oldest first, waiting to meet the history.
const RECENT_KEY: &str = "recent";
/// The factors last measured.
pub(super) const FACTORS_KEY: &str = "factors";
/// When the website was last asked, answered or not.
const ATTEMPT_KEY: &str = "attempted";

/// How long a composition stands: as long as a snapshot of the listing and a mark of the history
/// are apart, twice over.
pub(super) const TTL: Duration = Duration::from_secs(300);

/// How many snapshots are kept to meet the history, and for how long: the history is a few
/// minutes late, so the newest few are enough, and what is older than a few hours is no instant
/// worth measuring at.
const RECENT_KEEP: usize = 12;
const RECENT_FOR_MS: i64 = 3 * 3_600_000;

impl CryptoCap {
    /// The composition read in the last five minutes, else a new one. When the website cannot be
    /// asked, or has not answered, the composition last kept stands however old, and is not asked
    /// for again until five minutes after that attempt (a failing listing is not downloaded by
    /// every refresh of every chart). With none ever kept the failure is the request's.
    pub(super) fn composition(&self) -> Result<Composition, ProviderError> {
        let kept = self.cache.get::<Composition>(NAMESPACE, KEY, TTL);
        if self.site.is_closed() {
            // Not an attempt: the next round asks the website.
            return kept
                .map(|hit| hit.value)
                .ok_or_else(|| ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData));
        }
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
                self.keep_recent(composition);
                Ok(composition)
            }
            Err(error) => kept.map(|hit| hit.value).ok_or(error),
        }
    }

    fn read_composition(&self) -> Result<Composition, ProviderError> {
        let listing = rest::fetch_listing(&self.site)?;
        let time_ms = listing.time_ms.unwrap_or_else(|| self.clock.now_ms());
        Composition::from_listing(time_ms, &listing.coins).ok_or_else(|| {
            ProviderError::malformed(
                DataSource::CryptoCap,
                "the listing has not the coins TradingView counts",
            )
        })
    }

    /// Adds a snapshot to those waiting for the history, once (a listing asked for twice in one
    /// snapshot says the same), and lets go of the old.
    fn keep_recent(&self, composition: Composition) {
        let now = self.clock.now_ms();
        let mut recent = self.recent();
        if recent
            .last()
            .is_none_or(|last| last.time_ms < composition.time_ms)
        {
            recent.push(composition);
        }
        recent.retain(|kept| now - kept.time_ms <= RECENT_FOR_MS);
        let from = recent.len().saturating_sub(RECENT_KEEP);
        self.cache
            .put(NAMESPACE, RECENT_KEY, &recent[from..].to_vec());
    }

    fn recent(&self) -> Vec<Composition> {
        self.cache
            .get::<Vec<Composition>>(NAMESPACE, RECENT_KEY, TTL)
            .map(|hit| hit.value)
            .unwrap_or_default()
    }

    /// The five-minute readings of the last hours, newest last: what the snapshots are set
    /// against. They are the window the open candles read anyway, so they cost no request a chart
    /// had not made, except in the minutes a window of a week begins.
    fn fine_readings(&self, now_ms: i64) -> Vec<Reading> {
        windows::readings(
            &*self.cache,
            Interval::Minutes5,
            &Interval::Minutes5.windows(now_ms - RECENT_FOR_MS, now_ms),
            now_ms,
            |interval, window| rest::fetch_window(&self.site, interval, window),
        )
        .unwrap_or_default()
    }

    /// The factors that make the history TradingView's: those last measured at an instant, which
    /// is the newest snapshot the history has reached (kept, so every chart and the next launch
    /// have it). Measured here, when a snapshot newer than those last measured is waiting; with
    /// none ever measured the newest snapshot is estimated against the readings nearest to it,
    /// those of the five-minute window or the ones in hand (`readings`, which are what the open
    /// candle joins), as far off as the market moved in between. With no reading at all there is
    /// no estimate and the request fails: the whole market is never shown as TradingView's.
    pub(super) fn factors(
        &self,
        newest: &Composition,
        readings: &[Reading],
    ) -> Result<Factors, ProviderError> {
        let stored = self
            .cache
            .get::<Factors>(NAMESPACE, FACTORS_KEY, Duration::ZERO)
            .map(|hit| hit.value);
        let waiting: Vec<Composition> = self
            .recent()
            .into_iter()
            .filter(|snapshot| stored.is_none_or(|stored| snapshot.time_ms > stored.time_ms))
            .collect();
        if let (Some(stored), true) = (stored, waiting.is_empty()) {
            return Ok(stored);
        }
        let fine = self.fine_readings(self.clock.now_ms());
        if let Some(measured) = waiting
            .iter()
            .rev()
            .find_map(|snapshot| snapshot.pair(&fine))
        {
            self.cache.put(NAMESPACE, FACTORS_KEY, &measured);
            return Ok(measured);
        }
        if let Some(stored) = stored {
            return Ok(stored);
        }
        let gap = |readings: &[Reading]| {
            readings
                .iter()
                .map(|reading| (reading.time_ms - newest.time_ms).abs())
                .min()
        };
        let nearest = match (gap(&fine), gap(readings)) {
            (Some(fine_gap), Some(gap)) if gap < fine_gap => readings,
            (Some(_), _) => &fine,
            (None, _) => readings,
        };
        newest
            .pair_estimate(nearest)
            .ok_or_else(|| ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData))
    }

    /// `readings`, the whole market's, as TradingView counts it: made TradingView's by the
    /// factors ([`Self::factors`]) and ended with the composition's own newest figures where they
    /// are newer than the history's last reading. The one place the history becomes the indices'
    /// values; nothing else is scaled.
    pub(super) fn counted(
        &self,
        composition: &Composition,
        readings: &[Reading],
    ) -> Result<Vec<Reading>, ProviderError> {
        let factors = self.factors(composition, readings)?;
        if !(factors.total.is_finite() && factors.total > 0.0) {
            return Err(ProviderError::new(DataSource::CryptoCap, ErrorKind::NoData));
        }
        let mut counted: Vec<Reading> = readings
            .iter()
            .map(|reading| reading.counted(&factors, &self.history))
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
