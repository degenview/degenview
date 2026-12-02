//! How Tiingo's history comes to be on this computer, and stays there. Every pair's half hours
//! are downloaded once and kept in the archive (`ports::archive`); charts, quotes and the socket
//! read and extend that copy. What is downloaded is decided here, within the free plan:
//!
//! - **A pair's first look** downloads its newest window ([`WINDOW_DAYS`], one request).
//! - **Catching up** (the app was closed, or the socket missed a stretch): what is kept of a pair is
//!   known up to the end of its download, or further where the socket's quotes have continued it
//!   without a break (`ticks`). When the market has traded for a while since, the days since the
//!   download are asked for again, whole: a chart tolerates [`CHART_GAP`], a watchlist round,
//!   which only needs prices, [`QUOTE_GAP`].
//! - **Every attempt is remembered** with how it ended: a pair is not asked again within
//!   [`FIRST_LOOK_RETRY`] of a first look or [`CATCH_UP_RETRY`] of a catch-up, and whoever asks
//!   meanwhile is told why the last attempt failed. A failure that is Tiingo's as a whole (the key,
//!   the network, the budget) is not the pair's: it pauses every download for [`SOURCE_RETRY`],
//!   once, so a wrong key or a dead network costs one request, not one per pair or per refresh. A
//!   connection test that succeeds ends the pause. One download of a pair runs at a time, and
//!   whoever else wants that pair waits for it.
//! - **Older history**, one window a request, back to [`HISTORY_START_MS`] (Tiingo's intraday
//!   history begins in January 2020): for a chart that scrolls past what is kept, as many windows
//!   as it takes to show it something older (a request that names its start gets them back to
//!   there); for the [`CORE_PAIRS`], in the background ([`History::fill`]), while a share of the hour's requests is
//!   left and the month's downloads stay under [`MONTHLY_CANDLES`].
//!
//! **The plan's budget** (50 requests an hour, 1,000 a day) belongs to the account, not to a
//! process: the app and its alert agent both download, and a relaunch must not start a fresh hour.
//! So every request is recorded in the archive, which both share and which outlives a launch, and
//! a request the budget has no room for is refused at once ([`ErrorKind::RateLimited`]) rather than
//! waited for: nothing that asks Tiingo ever sleeps longer than its pace's gap.
//!
//! A request of half-hour bars answers at most 10,000 half hours from its start date (208 days,
//! weekends included; measured 2026-11-30), so a window of 200 days always comes whole. Tiingo also
//! quotes while the market is closed (all of Sunday UTC and the hours after Friday's close, from
//! 2026 on): those half hours are no candles of a currency pair and are not kept.

use super::ticks::Ticks;
use super::wire::Api;
use crate::error::{ErrorKind, ProviderError};
use crate::ports::archive::{CandleArchive, Coverage, Series};
use crate::ports::clock::Clock;
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use degenview_market_core::lock::lock;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;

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

/// The requests made in any hour and any day, a margin under the free plan's 50 and 1,000.
pub(super) const HOURLY_REQUESTS: u64 = 45;
pub(super) const DAILY_REQUESTS: u64 = 950;

/// The hour's requests the background fill leaves to the charts and quotes a person opens.
pub(super) const FILL_RESERVE: u64 = 15;

/// The half hours the background fill may download in one calendar month: about 800 MB of
/// Tiingo's answers (a row is about 115 bytes) of the free plan's 1 GB, leaving the rest for
/// catching up and first looks.
pub(super) const MONTHLY_CANDLES: u64 = 7_000_000;

/// How long after a pair's first look failed it may be tried again.
pub(super) const FIRST_LOOK_RETRY: Duration = Duration::from_secs(5 * 60);

/// How long a failure that is Tiingo's as a whole pauses every download.
pub(super) const SOURCE_RETRY: Duration = Duration::from_secs(5 * 60);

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
    /// The last download attempt of each pair, so a pair is asked again only after a while.
    attempts: Mutex<HashMap<String, Attempt>>,
    /// The pairs a download handed back by a quote round is bringing up to date.
    pending: Mutex<HashSet<String>>,
    /// The last failure that was Tiingo's as a whole, and when: every download waits it out.
    paused: Mutex<Option<Attempt>>,
    /// The pairs whose older history failed to download for a reason of their own: when, and how.
    skipped: Mutex<HashMap<String, Attempt>>,
    /// One lock a pair, held while it is downloaded.
    turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The socket's quotes, which keep a pair current between downloads.
    ticks: Arc<Ticks>,
}

/// A download attempt of a pair: when, and the failure it ended in, if it did.
#[derive(Clone)]
struct Attempt {
    at_ms: i64,
    failure: Option<ProviderError>,
}

/// The pairs a handed-back download claimed; dropping it, run or not, lets a round claim them
/// again.
pub(super) struct Claim {
    history: Arc<History>,
    pub(super) symbols: Vec<String>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut pending = lock(&self.history.pending);
        for symbol in &self.symbols {
            pending.remove(symbol);
        }
    }
}

impl History {
    pub(super) fn new(
        api: Api,
        clock: Arc<dyn Clock>,
        archive: Arc<dyn CandleArchive>,
        ticks: Arc<Ticks>,
    ) -> Self {
        Self {
            api,
            clock,
            archive,
            attempts: Mutex::default(),
            pending: Mutex::default(),
            paused: Mutex::default(),
            skipped: Mutex::default(),
            turns: Mutex::default(),
            ticks,
        }
    }

    fn archived<T>(
        &self,
        result: Result<T, crate::ports::archive::Error>,
    ) -> Result<T, ProviderError> {
        result.map_err(|error| ProviderError::archive(DataSource::Tiingo, error))
    }

    pub(super) fn now_ms(&self) -> i64 {
        self.clock.now_ms()
    }

    pub(super) fn coverage(&self, series: &Series) -> Result<Option<Coverage>, ProviderError> {
        self.archived(self.archive.coverage(series))
    }

    pub(super) fn stored(
        &self,
        series: &Series,
        start_ms: i64,
        end_ms: i64,
        max: usize,
    ) -> Result<Vec<Kline>, ProviderError> {
        self.archived(self.archive.candles(series, start_ms, end_ms, max))
    }

    /// The requests made since `since_ms`, by this process or another.
    fn requests_since(&self, since_ms: i64) -> Result<u64, ProviderError> {
        self.archived(self.archive.requests_since(DataSource::Tiingo, since_ms))
    }

    /// Records a request about to be made at `now_ms`, or refuses it when the hour or the day has
    /// no room left.
    fn spend_request(&self, now_ms: i64) -> Result<(), ProviderError> {
        if self.requests_since(now_ms - HOUR_MS)? >= HOURLY_REQUESTS
            || self.requests_since(now_ms - DAY_MS)? >= DAILY_REQUESTS
        {
            return Err(ProviderError::new(
                DataSource::Tiingo,
                ErrorKind::RateLimited,
            ));
        }
        self.archived(self.archive.record_request(DataSource::Tiingo, now_ms))
    }

    /// Asks Tiingo for the top of the book of EUR/USD with `token`, within the budget.
    /// A test that succeeds ends a pause a failure of Tiingo's set: the key may just have been
    /// put right.
    pub(super) fn test_connection(&self, token: &str) -> Result<(), ProviderError> {
        self.spend_request(self.clock.now_ms())?;
        self.api.top(token, "eurusd")?;
        *lock(&self.paused) = None;
        Ok(())
    }

    /// Why every download waits at `now_ms`, if it does: a failure that was Tiingo's as a whole,
    /// within [`SOURCE_RETRY`].
    fn pause(&self, now_ms: i64) -> Option<ProviderError> {
        lock(&self.paused)
            .as_ref()
            .filter(|paused| now_ms - paused.at_ms < SOURCE_RETRY.as_millis() as i64)
            .and_then(|paused| paused.failure.clone())
    }

    /// Downloads the half hours of `series` on the UTC days `first_day` to `last_day`, as of
    /// `now_ms`, and stores them with the span they cover. Every download goes through here, so
    /// none is made while Tiingo is paused, and one that fails for Tiingo's sake pauses it.
    fn download(
        &self,
        token: &str,
        series: &Series,
        first_day: i64,
        last_day: i64,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        if let Some(paused) = self.pause(now_ms) {
            return Err(paused);
        }
        let result = self.request(token, series, first_day, last_day, now_ms);
        if let Err(failure) = &result
            && !is_the_pairs_own(failure)
        {
            self.pause_for(failure, now_ms);
        }
        result
    }

    fn request(
        &self,
        token: &str,
        series: &Series,
        first_day: i64,
        last_day: i64,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        self.spend_request(now_ms)?;
        let mut candles = self
            .api
            .half_hours(token, &series.symbol, first_day, last_day)?;
        // The plan counts every row that was sent, the ones not kept included.
        let rows = candles.len();
        candles.retain(|candle| forex::is_open(candle.open_time));
        let covered = Coverage {
            start_ms: first_day * DAY_MS,
            end_ms: ((last_day + 1) * DAY_MS).min(now_ms),
        };
        self.archived(self.archive.store(series, &candles, Some(covered)))?;
        self.archived(
            self.archive
                .record_download(DataSource::Tiingo, now_ms, rows),
        )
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
        Ok((missing >= tolerated.as_millis() as i64).then_some(CATCH_UP_RETRY))
    }

    /// The lock held while `symbol` is downloaded.
    fn turn(&self, symbol: &str) -> Arc<Mutex<()>> {
        lock(&self.turns)
            .entry(symbol.to_owned())
            .or_default()
            .clone()
    }

    /// The attempt of `symbol` made within `retry` of `now_ms`, if any.
    fn recent_attempt(&self, symbol: &str, now_ms: i64, retry: Duration) -> Option<Attempt> {
        lock(&self.attempts)
            .get(symbol)
            .filter(|attempt| now_ms - attempt.at_ms < retry.as_millis() as i64)
            .cloned()
    }

    /// Whether a watchlist round should have `series` brought up to date now: it is not current
    /// and no attempt was made within the wait. Claims nothing.
    pub(super) fn is_due(&self, series: &Series) -> Result<bool, ProviderError> {
        let now = self.clock.now_ms();
        Ok(self.pause(now).is_none()
            && self
                .due(series, now, QUOTE_GAP)?
                .is_some_and(|retry| self.recent_attempt(&series.symbol, now, retry).is_none()))
    }

    /// Why the last attempt to download `symbol` failed, while it is not to be tried again.
    pub(super) fn failure(&self, series: &Series) -> Result<Option<ProviderError>, ProviderError> {
        let now = self.clock.now_ms();
        let Some(retry) = self.due(series, now, QUOTE_GAP)? else {
            return Ok(None);
        };
        Ok(self
            .pause(now)
            .or_else(|| self.recent_attempt(&series.symbol, now, retry)?.failure))
    }

    /// Claims those of `symbols` no handed-back download is already bringing up to date.
    pub(super) fn claim(self: &Arc<Self>, symbols: Vec<String>) -> Option<Claim> {
        let mut pending = lock(&self.pending);
        let symbols: Vec<String> = symbols
            .into_iter()
            .filter(|symbol| pending.insert(symbol.clone()))
            .collect();
        (!symbols.is_empty()).then(|| Claim {
            history: Arc::clone(self),
            symbols,
        })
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
        let turn = self.turn(&series.symbol);
        let _turn = lock(&turn);
        // Whoever held the turn may have done it.
        let now = self.clock.now_ms();
        let Some(retry) = self.due(series, now, tolerated)? else {
            return Ok(());
        };
        if let Some(paused) = self.pause(now) {
            return Err(paused);
        }
        if let Some(attempt) = self.recent_attempt(&series.symbol, now, retry) {
            return attempt.failure.map_or(Ok(()), Err);
        }
        lock(&self.attempts).insert(
            series.symbol.clone(),
            Attempt {
                at_ms: now,
                failure: None,
            },
        );
        let result = self.download_since(token, series, now);
        if let Err(failure) = &result {
            let mut attempts = lock(&self.attempts);
            if is_the_pairs_own(failure) {
                if let Some(attempt) = attempts.get_mut(&series.symbol) {
                    attempt.failure = Some(failure.clone());
                }
            } else {
                // Not the pair's doing: it is asked again as soon as Tiingo may be.
                attempts.remove(&series.symbol);
            }
        }
        result
    }

    /// Pauses every download for [`SOURCE_RETRY`] after `failure`, which is Tiingo's as a whole.
    fn pause_for(&self, failure: &ProviderError, now_ms: i64) {
        *lock(&self.paused) = Some(Attempt {
            at_ms: now_ms,
            failure: Some(failure.clone()),
        });
    }

    /// Downloads `series` from where its download ended (its newest window when nothing is kept)
    /// up to today.
    fn download_since(
        &self,
        token: &str,
        series: &Series,
        now_ms: i64,
    ) -> Result<(), ProviderError> {
        let today = now_ms.div_euclid(DAY_MS);
        let Some(coverage) = self.coverage(series)? else {
            return self.download(token, series, today - WINDOW_DAYS + 1, today, now_ms);
        };
        let mut first = coverage.end_ms.div_euclid(DAY_MS);
        while first <= today {
            let last = (first + WINDOW_DAYS - 1).min(today);
            self.download(token, series, first, last, now_ms)?;
            first = last + 1;
        }
        Ok(())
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
        let turn = self.turn(&series.symbol);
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
            if let Some(failure) = self.set_aside(&series.symbol, now, FIRST_LOOK_RETRY) {
                return Err(failure);
            }
            if let Err(failure) = self.download_older(token, series, coverage) {
                if is_the_pairs_own(&failure) {
                    self.set_older_aside(&series.symbol, now, &failure);
                }
                return Err(failure);
            }
        }
    }

    /// The failure of its own that `symbol`'s older history ended in within `wait` of `now_ms`.
    fn set_aside(&self, symbol: &str, now_ms: i64, wait: Duration) -> Option<ProviderError> {
        lock(&self.skipped)
            .get(symbol)
            .filter(|attempt| now_ms - attempt.at_ms < wait.as_millis() as i64)
            .and_then(|attempt| attempt.failure.clone())
    }

    fn set_older_aside(&self, symbol: &str, now_ms: i64, failure: &ProviderError) {
        lock(&self.skipped).insert(
            symbol.to_owned(),
            Attempt {
                at_ms: now_ms,
                failure: Some(failure.clone()),
            },
        );
    }

    /// The window of `series` just before what `coverage` holds, back to the start of history.
    fn download_older(
        &self,
        token: &str,
        series: &Series,
        coverage: Coverage,
    ) -> Result<(), ProviderError> {
        let last = coverage.start_ms.div_euclid(DAY_MS) - 1;
        let first = (last - WINDOW_DAYS + 1).max(HISTORY_START_MS.div_euclid(DAY_MS));
        self.download(token, series, first, last, self.clock.now_ms())
    }

    /// One step of the background fill: the next window of the first of the [`CORE_PAIRS`] whose
    /// history does not yet reach back to its beginning (a pair never looked at starts with its
    /// newest window), while the hour leaves [`FILL_RESERVE`] requests to what a person opens.
    /// Makes at most one request. A failure of the pair's own sets it aside for a while; one of the
    /// source (the key, the network, the budget) is returned.
    pub(super) fn fill(&self, token: &str) -> Result<Filled, ProviderError> {
        let now = self.clock.now_ms();
        let month = self.archived(
            self.archive
                .downloaded_since(DataSource::Tiingo, month_start_ms(now)),
        )?;
        if month >= MONTHLY_CANDLES {
            return Ok(Filled::MonthSpent);
        }
        if self.requests_since(now - HOUR_MS)? + FILL_RESERVE >= HOURLY_REQUESTS {
            return Ok(Filled::HourSpent);
        }
        for symbol in CORE_PAIRS {
            if self.set_aside(symbol, now, SKIP_AFTER_FAILURE).is_some() {
                continue;
            }
            let series = series(symbol);
            let turn = self.turn(symbol);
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
                    self.set_older_aside(symbol, now, &error);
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

/// Whether a failed download says something about the pair alone (an answer that could not be
/// read), not about Tiingo, the key, the network, the budget or the archive.
fn is_the_pairs_own(error: &ProviderError) -> bool {
    !error.is_rate_limited()
        && !error.is_transient()
        && !matches!(
            error.kind,
            ErrorKind::Unauthorized
                | ErrorKind::MissingKey
                | ErrorKind::Blocked
                | ErrorKind::Archive(_)
                | ErrorKind::Transport(_)
        )
}

/// Midnight UTC on the first of the month that holds `t_ms`.
fn month_start_ms(t_ms: i64) -> i64 {
    let (year, month, _) = civil_from_days(t_ms.div_euclid(DAY_MS));
    days_from_civil(year, month, 1) * DAY_MS
}
