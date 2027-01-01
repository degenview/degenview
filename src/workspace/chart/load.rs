//! Loading the candles of one market: what is asked of its provider, what came of it, and how an
//! answer joins the candles held. A chart has one [`CandleLoad`], and so has each market compared
//! on one.
//!
//! An answer belongs to the question it was asked with. A newer request, or [`CandleLoad::forget`]
//! when the market, timeframe or session changes, drops the handle of the one before it: a job that
//! has not begun is then skipped, and the answer of one that has reaches nobody. Nobody says so when a
//! provider changes its feed, though, so a page of older candles keeps what it was asked about and is
//! refused when any of that is no longer so. A worker that ended without an answer is an interrupted
//! request.

use crate::service::custom::changes::{self, Version};
use crate::service::notify::Notify;
use crate::service::work_queue::{self, Job, Pending};
use degenview_market::error::ProviderError;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::history::{self, OlderHistory};
use degenview_market_core::market::live::{LiveFold, LiveMark};
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::time::{Duration, Instant};

/// A market by its source and its symbol as the chart or overlay writes it.
type Market<'a> = (DataSource, &'a str);

/// The requests for one market's candles, `A` being what a request for the newest ones brings.
pub(in crate::workspace) struct CandleLoad<A> {
    /// The wait for the first request counts from here.
    made: Instant,
    /// The request for the newest candles, while it is out.
    newest: Option<Pending<Result<A, ProviderError>>>,
    /// What the latest of those requests was asked with, kept after its answer.
    asked: Asked,
    /// Why the last answer brought no candles. It stands while the market is asked again.
    pub(in crate::workspace) error: Option<ProviderError>,
    /// What is known of the history behind the oldest candle held.
    pub(in crate::workspace) older: OlderHistory,
    page: Option<Page>,
    /// The [feed revision](DataSource::feed_revision) of the candles held. Candles of another are
    /// no part of these.
    feed: Option<u64>,
    /// How often the user's series had been rewritten when the candles held were read.
    restated: u64,
    /// The newest bar the live feed delivered: a refresh begun before it keeps it.
    pub(in crate::workspace) live: Option<LiveMark>,
    /// The live klines of the bucket forming, when the timeframe is folded from finer ones.
    pub(in crate::workspace) live_fold: LiveFold,
}

/// Noted before the provider is asked, so that whatever changes meanwhile is seen as a change.
#[derive(Default)]
struct Asked {
    at: Option<Instant>,
    /// The same moment as wall-clock time (epoch ms).
    at_ms: i64,
    feed: u64,
    /// The version of the user's series (`service::custom::changes`).
    version: Version,
}

/// A request for the candles before the oldest one, with what it was asked about.
struct Page {
    answer: Pending<Result<Vec<Kline>, ProviderError>>,
    about: PageOf,
}

#[derive(Eq, PartialEq)]
struct PageOf {
    market: VenueSymbol,
    timeframe: Timeframe,
    feed: u64,
}

impl PageOf {
    fn now(market: VenueSymbol, timeframe: Timeframe) -> Self {
        Self {
            feed: market.source().feed_revision(market.as_str()),
            market,
            timeframe,
        }
    }
}

/// An answer joined to the candles held.
pub(in crate::workspace) struct Joined {
    pub(in crate::workspace) candles: Vec<Kline>,
    /// The user's series had its past rewritten since the candles held before were read.
    pub(in crate::workspace) rewritten: bool,
}

/// What became of the page asked for.
pub(in crate::workspace) enum PageAnswer {
    /// None was asked for, or it is still on its way.
    NotYet,
    /// It was asked about something else than what is shown now, and is dropped.
    Outdated,
    Arrived(Result<Vec<Kline>, ProviderError>),
}

impl<A> Default for CandleLoad<A> {
    fn default() -> Self {
        Self {
            made: Instant::now(),
            newest: None,
            asked: Asked::default(),
            error: None,
            older: OlderHistory::default(),
            page: None,
            feed: None,
            restated: 0,
            live: None,
            live_fold: LiveFold::default(),
        }
    }
}

impl<A: Send + 'static> CandleLoad<A> {
    /// Asks for the newest candles of `market`: `submit` hands the job to the workers that suit
    /// its provider. A request still out is given up for this one.
    pub(in crate::workspace) fn ask(
        &mut self,
        (source, symbol): Market,
        now: Instant,
        notify: Notify,
        submit: impl FnOnce(Job),
        fetch: impl FnOnce() -> Result<A, ProviderError> + Send + 'static,
    ) {
        self.asked = Asked {
            at: Some(now),
            at_ms: crate::clock::now_ms(),
            feed: source.feed_revision(symbol),
            version: changes::version_of(source, symbol),
        };
        let (job, pending) = work_queue::asked_while_wanted(Some(notify), fetch);
        self.newest = Some(pending);
        submit(job);
    }

    /// The answer to the request out, the one time it is there.
    pub(in crate::workspace) fn take(
        &mut self,
        source: DataSource,
    ) -> Option<Result<A, ProviderError>> {
        let pending = self.newest.as_mut()?;
        let answer = pending.poll_or(|| Err(ProviderError::interrupted(source)))?;
        self.newest = None;
        self.error = answer.as_ref().err().cloned();
        Some(answer)
    }

    /// Joins an answer to the candles `held`, and returns what the market's candles are now. They
    /// start again, and what was learnt of the history behind them goes, where the answer does not
    /// continue them or is of another feed. It stands in for all of them where the past was
    /// rewritten, or where the caller `replaces` them in any case.
    pub(in crate::workspace) fn join(
        &mut self,
        (source, symbol): Market,
        grid: Grid,
        timeframe: Timeframe,
        held: &[Kline],
        (candles, bars): (Vec<Kline>, Vec<Kline>),
        replaces: bool,
    ) -> Joined {
        let count = history::refresh_count(
            source,
            symbol,
            candles.len(),
            source.opening_candles(super::CANDLE_LIMIT),
        );
        let feed = self.asked.feed;
        // Candles of another feed, or of a fetch a change of feed overtook, take nothing from what
        // is held.
        let another_feed = self
            .feed
            .replace(feed)
            .is_some_and(|of| of != feed || feed != source.feed_revision(symbol));
        let begun = self.asked.at.unwrap_or(self.made);
        let live_open = self
            .live
            .and_then(|mark| mark.guard_for(begun))
            .filter(|_| !another_feed);
        let fresh = self.live_fold.merge_fetched(
            grid,
            timeframe,
            candles,
            bars,
            if another_feed { &[] } else { held },
            live_open,
            count as usize,
        );
        let restated = self.asked.version.restated;
        let rewritten = std::mem::replace(&mut self.restated, restated) != restated;
        let replaces = replaces || rewritten || another_feed;
        let refreshed = history::refreshed(source, held, fresh, replaces);
        if refreshed.restarted || another_feed {
            self.forget_history();
        }
        Joined {
            candles: refreshed.candles,
            rewritten,
        }
    }

    /// Asks for the candles of `market` before the oldest one held.
    pub(in crate::workspace) fn ask_page(
        &mut self,
        market: VenueSymbol,
        timeframe: Timeframe,
        notify: Notify,
        submit: impl FnOnce(Job),
        fetch: impl FnOnce() -> Result<Vec<Kline>, ProviderError> + Send + 'static,
    ) {
        let (job, answer) = work_queue::asked(Some(notify), fetch);
        self.page = Some(Page {
            answer,
            about: PageOf::now(market, timeframe),
        });
        self.older.started();
        submit(job);
    }

    /// The page asked for, once it is there, if it is still one of what `shown` names: the market
    /// and timeframe now.
    pub(in crate::workspace) fn take_page(
        &mut self,
        shown: impl FnOnce() -> (VenueSymbol, Timeframe),
    ) -> PageAnswer {
        let Some(page) = &mut self.page else {
            return PageAnswer::NotYet;
        };
        let source = page.about.market.source();
        let interrupted = || Err(ProviderError::interrupted(source));
        let Some(answer) = page.answer.poll_or(interrupted) else {
            return PageAnswer::NotYet;
        };
        let (market, timeframe) = shown();
        let outdated = page.about != PageOf::now(market, timeframe);
        self.page = None;
        if outdated {
            self.older.abandoned();
            return PageAnswer::Outdated;
        }
        PageAnswer::Arrived(answer)
    }

    /// Whether the newest candles are asked for and not answered yet.
    pub(in crate::workspace) fn is_loading(&self) -> bool {
        self.newest.is_some()
    }

    /// Whether any request is out.
    pub(in crate::workspace) fn is_busy(&self) -> bool {
        self.newest.is_some() || self.page.is_some()
    }

    /// When the newest candles were last asked for.
    pub(in crate::workspace) fn asked_at(&self) -> Option<Instant> {
        self.asked.at
    }

    /// How long ago that was, or how long there has been nothing asked.
    pub(in crate::workspace) fn since_asked(&self) -> Duration {
        self.asked.at.unwrap_or(self.made).elapsed()
    }

    /// [`Self::asked_at`] as wall-clock time (epoch ms).
    pub(in crate::workspace) fn asked_ms(&self) -> i64 {
        self.asked.at_ms
    }

    /// Whether the user's series changed since they were last asked for.
    pub(in crate::workspace) fn has_news(&self, (source, symbol): Market) -> bool {
        changes::version_of(source, symbol).any != self.asked.version.any
    }

    /// The candles held are of a feed no longer served: only a refresh may touch them.
    pub(in crate::workspace) fn of_another_feed(&self, (source, symbol): Market) -> bool {
        self.feed
            .is_some_and(|held| held != source.feed_revision(symbol))
    }

    /// The feed revision of the candles held.
    pub(in crate::workspace) fn feed(&self) -> Option<u64> {
        self.feed
    }

    /// How often the past had been rewritten in the candles held.
    pub(in crate::workspace) fn restated(&self) -> u64 {
        self.restated
    }

    /// Forgets what was learnt of the history behind the candles, and any page on its way: they
    /// are another history's now.
    pub(in crate::workspace) fn forget_history(&mut self) {
        self.page = None;
        self.older = OlderHistory::default();
    }

    /// Forgets the candles held, the error, what the live feed delivered and every request out:
    /// they were a market's, timeframe's or session's that is no longer shown.
    pub(in crate::workspace) fn forget(&mut self) {
        self.newest = None;
        self.error = None;
        self.feed = None;
        self.live = None;
        self.live_fold.reset();
        self.forget_history();
    }
}

#[cfg(test)]
pub(in crate::workspace) type Answers<T> = std::sync::mpsc::Sender<Result<T, ProviderError>>;

/// What a test says was asked or held, where the app would have been told by a provider.
#[cfg(test)]
impl<A> CandleLoad<A> {
    pub(super) fn put_request_out(&mut self) -> Answers<A> {
        let (sender, pending) = Pending::by_hand();
        self.newest = Some(pending);
        sender
    }

    pub(super) fn drop_request(&mut self) {
        self.newest = None;
    }

    pub(super) fn put_page_out(
        &mut self,
        market: VenueSymbol,
        timeframe: Timeframe,
    ) -> Answers<Vec<Kline>> {
        let (sender, answer) = Pending::by_hand();
        self.older.started();
        self.page = Some(Page {
            answer,
            about: PageOf::now(market, timeframe),
        });
        sender
    }

    pub(super) fn awaits_page(&self) -> bool {
        self.page.is_some()
    }

    pub(in crate::workspace) fn page_is_of_another_feed(&mut self) {
        self.page.as_mut().expect("asked").about.feed = u64::MAX;
    }

    pub(in crate::workspace) fn hold_another_feed(&mut self) {
        self.feed = Some(u64::MAX);
    }

    pub(super) fn set_asked_at(&mut self, at: Instant) {
        self.asked.at = Some(at);
    }

    pub(super) fn set_asked_ms(&mut self, at_ms: i64) {
        self.asked.at_ms = at_ms;
    }

    pub(in crate::workspace) fn set_asked_version(&mut self, version: Version) {
        self.asked.version = version;
    }

    pub(super) fn asked_version(&self) -> Version {
        self.asked.version
    }
}
