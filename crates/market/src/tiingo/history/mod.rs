//! How Tiingo's history comes to be on this computer, and stays there. Every pair's half hours
//! are downloaded once and kept in the archive (`ports::archive`); charts, quotes and the socket
//! read and extend that copy. What is downloaded is decided here, within the free plan:
//!
//! - **A pair's first look** downloads its newest window ([`WINDOW_DAYS`], one request).
//! - **Catching up** (the app was closed, or the socket missed a stretch): what is kept of a pair is
//!   known up to the end of its download, or further where the socket's quotes have continued it
//!   without a break (`ticks`). When the market has traded for a while since, the days since the
//!   download are asked for again, whole: a chart tolerates [`CHART_GAP`], a watchlist round,
//!   which only needs prices, [`QUOTE_GAP`]. While the market is shut both ask for what a chart
//!   would, so the price that stands over a weekend is the close.
//! - **Every attempt is remembered** with how it ended: a pair is not asked again within
//!   [`FIRST_LOOK_RETRY`] of a first look or [`CATCH_UP_RETRY`] of a catch-up, and whoever asks
//!   meanwhile is told why the last attempt failed. A failure that is Tiingo's as a whole (the key,
//!   the network, the budget) is not the pair's: it pauses every download for [`retries::SOURCE_RETRY`],
//!   once, so a wrong key or a dead network costs one request, not one per pair or per refresh. A
//!   connection test that succeeds ends the pause. One download of a pair runs at a time, and
//!   whoever else wants that pair waits for it.
//! - **Older history**, one window a request, back to [`HISTORY_START_MS`] (Tiingo's intraday
//!   history begins in January 2020): for a chart that scrolls past what is kept, as many windows
//!   as it takes to show it something older (a request that names its start gets them back to
//!   there); for the [`CORE_PAIRS`], in the background ([`History::fill`]), while a share of the hour's requests is
//!   left and the month's downloads stay under [`budget::MONTHLY_CANDLES`].
//!
//! The plan's budget is `budget`'s, what was tried and when it may be tried again `retries`', how a
//! window is asked for `download`'s and the background fill `fill`'s.

mod budget;
mod download;
mod fill;
mod retries;

pub use fill::{CORE_PAIRS, Filled};
pub(super) use retries::Claim;

use self::budget::Budget;
use self::retries::{Retries, is_the_pairs_own};
use super::ticks::Ticks;
use super::wire::Api;
use crate::error::ProviderError;
use crate::ports::archive::{CandleArchive, Coverage, Series};
use crate::ports::clock::Clock;
use crate::ports::diagnostics::Diagnostics;
use crate::ports::ledger::RequestLedger;
use degenview_market_core::lock::lock;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::sync::Arc;
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;

/// The days one request downloads.
pub(super) const WINDOW_DAYS: i64 = 200;

/// 2020-01-01, where Tiingo's intraday forex history begins.
pub(super) const HISTORY_START_MS: i64 = 1_577_836_800_000;

/// How much trading a chart may lack of a pair before the days since its download are asked for.
pub(super) const CHART_GAP: Duration = Duration::from_secs(5 * 60);

/// The same for a watchlist round, which needs a price, not every half hour.
pub(super) const QUOTE_GAP: Duration = Duration::from_secs(2 * 3_600);

/// How long after a catch-up the next may be made.
pub(super) const CATCH_UP_RETRY: Duration = Duration::from_secs(30 * 60);

/// How long after a pair's first look failed it may be tried again.
pub(super) const FIRST_LOOK_RETRY: Duration = Duration::from_secs(5 * 60);

/// The archived half hours of `symbol`.
pub(super) fn series(symbol: &str) -> Series {
    Series {
        source: DataSource::Tiingo,
        symbol: symbol.to_owned(),
        length: Timeframe::MINUTE_30,
    }
}

/// What downloads and keeps Tiingo's history. Shared (`Arc`), so a download a quote round hands
/// back to run after it (`Fetched::background`) holds its own.
pub(super) struct History {
    api: Api,
    clock: Arc<dyn Clock>,
    pub(super) archive: Arc<dyn CandleArchive>,
    budget: Budget,
    retries: Arc<Retries>,
    diagnostics: Arc<dyn Diagnostics>,
    /// The socket's quotes, which keep a pair current between downloads.
    ticks: Arc<Ticks>,
}

impl History {
    pub(super) fn new(
        api: Api,
        clock: Arc<dyn Clock>,
        archive: Arc<dyn CandleArchive>,
        ledger: Arc<dyn RequestLedger>,
        diagnostics: Arc<dyn Diagnostics>,
        ticks: Arc<Ticks>,
    ) -> Self {
        Self {
            api,
            clock,
            budget: Budget::new(ledger),
            archive,
            retries: Arc::default(),
            diagnostics,
            ticks,
        }
    }

    fn archived<T>(
        &self,
        result: Result<T, crate::ports::archive::Error>,
    ) -> Result<T, ProviderError> {
        result.map_err(|error| ProviderError::archive(DataSource::Tiingo, error))
    }

    fn note(&self, line: &str) {
        self.diagnostics.note(DataSource::Tiingo, line);
    }

    pub(super) fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    pub(super) fn coverage(&self, series: &Series) -> Result<Option<Coverage>, ProviderError> {
        self.archived(self.archive.coverage(series))
    }

    /// The kept half hours, the quotes taken so far among them.
    pub(super) fn stored(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.ticks.flush(&series.symbol);
        self.archived(self.archive.candles(series, start_ms, end_ms, max))
    }

    /// Asks Tiingo for the top of the book of EUR/USD with `token`, within the budget.
    /// A test that succeeds ends a pause a failure of Tiingo's set: the key may just have been
    /// put right.
    pub(super) fn test_connection(&self, token: &str) -> Result<(), ProviderError> {
        self.budget.spend_request(self.clock.now_ms())?;
        if let Err(failure) = self.api.top(token, "eurusd") {
            self.note(&format!("connection test failed: {failure:?}"));
            return Err(failure);
        }
        self.retries.resume();
        Ok(())
    }

    /// What bringing `series` up to date asks for at `now_ms`, for a caller that tolerates
    /// `tolerated` of trading missing: `None` when nothing (it is current), else how long after an
    /// attempt the next may be made (a first look's or a catch-up's wait).
    fn due(
        &self,
        series: &Series,
        now_ms: i64,
        tolerated: Duration,
    ) -> Result<Option<Duration>, ProviderError> {
        let Some(coverage) = self.coverage(series)? else {
            return Ok(Some(FIRST_LOOK_RETRY));
        };
        let followed = self.ticks.followed_to(&series.symbol);
        let known_to = coverage.end_ms.max(followed.unwrap_or(coverage.end_ms));
        let missing = forex::open_between(known_to, now_ms);
        // Once the market is shut nothing more will come, and what is kept stands as the close
        // until it opens: it is asked for to the same measure as a chart's.
        let tolerated = if forex::is_open(now_ms) {
            tolerated
        } else {
            tolerated.min(CHART_GAP)
        };
        Ok((missing >= tolerated.as_millis() as i64).then_some(CATCH_UP_RETRY))
    }

    /// Whether a watchlist round should have `series` brought up to date now: it is not current
    /// and no attempt was made within the wait. Claims nothing.
    pub(super) fn is_due(&self, series: &Series) -> Result<bool, ProviderError> {
        let now = self.clock.now_ms();
        Ok(self.retries.pause(now).is_none()
            && self
                .due(series, now, QUOTE_GAP)?
                .is_some_and(|retry| self.retries.recent(&series.symbol, now, retry).is_none()))
    }

    /// Why the last attempt to download `symbol` failed, while it is not to be tried again.
    pub(super) fn failure(&self, series: &Series) -> Result<Option<ProviderError>, ProviderError> {
        let now = self.clock.now_ms();
        let Some(retry) = self.due(series, now, QUOTE_GAP)? else {
            return Ok(None);
        };
        Ok(self
            .retries
            .pause(now)
            .or_else(|| self.retries.recent(&series.symbol, now, retry)?.failure))
    }

    /// Forgets every pair's attempts, so each is looked at afresh. A pause of Tiingo's stays.
    pub(super) fn forget(&self) {
        self.retries.forget_attempts();
    }

    /// Claims those of `symbols` no handed-back download is already bringing up to date.
    pub(super) fn claim(&self, symbols: Vec<String>) -> Option<Claim> {
        self.retries.claim(symbols)
    }

    /// Brings `series` up to now: its newest window when nothing of it is kept, the days since
    /// its download ended when the market has traded for `tolerated` since what is kept of it
    /// ([`CHART_GAP`], [`QUOTE_GAP`]). Nothing to do costs no request, and neither does asking
    /// again within the wait after an attempt: that answers what the attempt ended in.
    pub(super) fn bring_up_to_date(
        &self,
        token: &str,
        series: &Series,
        tolerated: Duration,
    ) -> Result<(), ProviderError> {
        if self.due(series, self.clock.now_ms(), tolerated)?.is_none() {
            return Ok(());
        }
        let turn = self.retries.turn(&series.symbol);
        let _turn = lock(&turn);
        // Whoever held the turn may have done it.
        let now = self.clock.now_ms();
        let Some(retry) = self.due(series, now, tolerated)? else {
            return Ok(());
        };
        if let Some(paused) = self.retries.pause(now) {
            return Err(paused);
        }
        if let Some(attempt) = self.retries.recent(&series.symbol, now, retry) {
            return attempt.failure.map_or(Ok(()), Err);
        }
        self.retries.began(&series.symbol, now);
        let result = self.download_since(token, series, now);
        if let Err(failure) = &result {
            self.retries.failed(&series.symbol, failure);
        }
        result
    }

    /// Downloads older windows of `series` until `enough` says the half hours kept before
    /// `end_ms` (the newest `wanted`, and where the download begins) will do, `wanted` of them are
    /// kept, or the history is all kept.
    pub(super) fn reach_back(
        &self,
        token: &str,
        series: &Series,
        end_ms: i64,
        wanted: usize,
        enough: impl Fn(Vec<Kline>, i64) -> bool,
    ) -> Result<(), ProviderError> {
        let turn = self.retries.turn(&series.symbol);
        let _turn = lock(&turn);
        loop {
            let Some(coverage) = self.coverage(series)? else {
                return Ok(());
            };
            if coverage.start_ms <= HISTORY_START_MS {
                return Ok(());
            }
            let held = self.stored(series, HISTORY_START_MS, end_ms, wanted)?;
            if held.len() >= wanted || enough(held, coverage.start_ms) {
                return Ok(());
            }
            let now = self.clock.now_ms();
            if let Some(failure) = self
                .retries
                .older_failure(&series.symbol, now, FIRST_LOOK_RETRY)
            {
                return Err(failure);
            }
            if let Err(failure) = self.download_older(token, series, coverage) {
                if is_the_pairs_own(&failure) {
                    self.retries.older_failed(&series.symbol, now, &failure);
                }
                return Err(failure);
            }
        }
    }
}
