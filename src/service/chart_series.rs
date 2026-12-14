//! The live, unconstructed candles a chart already keeps current. Consumers share its published
//! snapshot while it is serviced and can take over acquisition when its workspace stops ticking.

use crate::service::LiveCandles;
use crate::service::custom::changes;
use crate::service::live::LiveLink;
use degenview_market::error::ProviderError;
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::lock::lock;
use degenview_market_core::market::history;
use degenview_market_core::{Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

// A chart's workspace requests a frame every 250 ms. A tab that is no longer serviced retains
// its view, but it no longer owns acquisition for alert readers.
const CHART_LEASE: Duration = Duration::from_secs(2);
const SHARED_FETCH: Duration = Duration::from_secs(2);

type Key = (VenueSymbol, Timeframe);
type FetchResult = Result<LiveCandles, ProviderError>;
type Publication = Mutex<Published>;

struct Published {
    at: Instant,
    chart: ChartSnapshot,
    feed: Weak<LiveLink>,
}

pub(crate) const INITIAL_CANDLES: u32 = 500;

#[derive(Clone, Default)]
pub(crate) struct ChartSnapshot {
    pub snapshot: Snapshot,
    pub warmed: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    pub bars: Arc<Vec<Kline>>,
    pub restated: u64,
    pub error: Option<ProviderError>,
    pub freshness: Freshness,
}

/// How far the bars are known to follow the source. An error says an answer failed; this says
/// what the bars held are still worth: up to when they are current, and whether any may be missing.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Freshness {
    /// The wall-clock time (ms) the bars are known to be current as of: when the last answer that
    /// reached them was asked for, or the last live candle arrived. `None`: not known, the clock
    /// is trusted.
    pub as_of_ms: Option<i64>,
    /// A live stream broke since the last full answer: candles may be missing or incomplete until
    /// a fetch repairs them.
    pub gap: bool,
}

struct Fetched {
    limit: u32,
    version: changes::Version,
    at: Instant,
    result: FetchResult,
}

#[derive(Default)]
struct Shared {
    readers: AtomicUsize,
    charts: Mutex<Vec<Weak<Publication>>>,
    // Only the workers use this lock. The network request runs under it to share in-flight work.
    fetch: Mutex<Option<Fetched>>,
    page: Mutex<Option<FetchedPage>>,
}

struct FetchedPage {
    end: i64,
    version: changes::Version,
    at: Instant,
    result: Result<Vec<Kline>, ProviderError>,
}

type Registry = HashMap<Key, Weak<Shared>>;
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

fn find(market: &VenueSymbol, timeframe: Timeframe) -> Arc<Shared> {
    let mut registry = lock(&REGISTRY);
    let key = (market.clone(), timeframe);
    if let Some(shared) = registry.get(&key).and_then(Weak::upgrade) {
        return shared;
    }
    registry.retain(|_, entry| entry.strong_count() > 0);
    let shared = Arc::new(Shared::default());
    registry.insert(key, Arc::downgrade(&shared));
    shared
}

pub(crate) struct ChartPublisher {
    key: Key,
    shared: Arc<Shared>,
    publication: Arc<Publication>,
}

impl ChartPublisher {
    /// A blank publication claims the dataset as soon as the chart schedules its first load.
    pub(crate) fn new(market: VenueSymbol, timeframe: Timeframe, now: Instant) -> Self {
        let shared = find(&market, timeframe);
        let publication = Arc::new(Mutex::new(Published {
            at: now,
            chart: ChartSnapshot::default(),
            feed: Weak::new(),
        }));
        let mut charts = lock(&shared.charts);
        charts.retain(|chart| chart.strong_count() > 0);
        charts.push(Arc::downgrade(&publication));
        drop(charts);
        Self {
            key: (market, timeframe),
            shared,
            publication,
        }
    }

    pub(crate) fn matches(&self, market: &VenueSymbol, timeframe: Timeframe) -> bool {
        self.key.0 == *market && self.key.1 == timeframe
    }

    pub(crate) fn has_readers(&self) -> bool {
        self.shared.readers.load(Ordering::Acquire) > 0
    }

    pub(crate) fn set_feed(&self, feed: Weak<LiveLink>) {
        lock(&self.publication).feed = feed;
    }

    pub(crate) fn publish(
        &self,
        now: Instant,
        bars: &[Kline],
        restated: u64,
        error: Option<&ProviderError>,
        freshness: Freshness,
        warmed: bool,
    ) {
        let mut publication = lock(&self.publication);
        publication.at = now;
        publication.chart.warmed = warmed;
        let snapshot = &mut publication.chart.snapshot;
        if !self.has_readers() {
            snapshot.bars = Arc::default();
        } else if snapshot.bars.as_slice() != bars {
            snapshot.bars = Arc::new(bars.to_vec());
        }
        snapshot.restated = restated;
        snapshot.error = error.cloned();
        snapshot.freshness = freshness;
    }
}

pub(crate) struct Reader {
    shared: Arc<Shared>,
    /// A chart publication can disappear before its pane's old socket workers have stopped.
    feeds: Vec<Weak<LiveLink>>,
}

impl Reader {
    pub(crate) fn new(market: &VenueSymbol, timeframe: Timeframe) -> Self {
        let shared = find(market, timeframe);
        shared.readers.fetch_add(1, Ordering::AcqRel);
        Self {
            shared,
            feeds: Vec::new(),
        }
    }

    /// Among charts of the same dataset, prefer an available answer, then the longest history.
    pub(crate) fn chart(&mut self, now: Instant) -> Option<ChartSnapshot> {
        let mut current_feeds = Vec::new();
        let mut old_feeds = std::mem::take(&mut self.feeds);
        let chart = lock(&self.shared.charts)
            .iter()
            .filter_map(Weak::upgrade)
            .filter_map(|publication| {
                let publication = lock(&publication);
                if now.saturating_duration_since(publication.at) >= CHART_LEASE {
                    if publication.feed.strong_count() > 0
                        && !old_feeds.iter().any(|old| old.ptr_eq(&publication.feed))
                    {
                        old_feeds.push(publication.feed.clone());
                    }
                    return None;
                }
                if publication.feed.strong_count() > 0 {
                    current_feeds.push(publication.feed.clone());
                }
                Some(publication.chart.clone())
            })
            .max_by_key(|chart| {
                let snapshot = &chart.snapshot;
                (
                    !snapshot.bars.is_empty(),
                    snapshot.error.is_none(),
                    snapshot.bars.last().map(|bar| bar.open_time),
                    snapshot.bars.len(),
                )
            });
        if chart.is_some() {
            self.feeds = current_feeds;
        } else {
            // Every owner of these feeds ceased servicing the dataset. Stop their old sockets
            // before the standalone reader opens its replacement.
            old_feeds.retain(|feed| {
                let Some(feed) = feed.upgrade() else {
                    return false;
                };
                feed.stop();
                feed.is_running()
            });
            self.feeds = old_feeds;
        }
        chart
    }

    pub(crate) fn socket_draining(&self) -> bool {
        self.feeds
            .iter()
            .filter_map(Weak::upgrade)
            .any(|feed| feed.is_running())
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.shared.readers.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The latest chart/alert fetch, shared if another worker asked for the same depth and data
/// revision. The short window covers ownership handoff as well as requests dispatched together.
pub(super) fn fetch(
    market: &VenueSymbol,
    timeframe: Timeframe,
    limit: u32,
    make: impl FnOnce() -> FetchResult,
) -> FetchResult {
    let shared = find(market, timeframe);
    let mut fetched = lock(&shared.fetch);
    let version = changes::version_of(market.source(), market.as_str());
    if let Some(answer) = &*fetched
        && answer.limit == limit
        && answer.version == version
        && answer.at.elapsed() < SHARED_FETCH
    {
        return answer.result.clone();
    }
    let result = make();
    *fetched = Some(Fetched {
        limit,
        version,
        at: Instant::now(),
        result: result.clone(),
    });
    result
}

/// A page shared by charts and alerts that already have the same earliest candle.
pub(crate) fn page(
    market: &VenueSymbol,
    timeframe: Timeframe,
    end: i64,
) -> Result<Vec<Kline>, ProviderError> {
    let shared = find(market, timeframe);
    let mut fetched = lock(&shared.page);
    let version = changes::version_of(market.source(), market.as_str());
    if let Some(answer) = &*fetched
        && answer.end == end
        && answer.version == version
        && answer.at.elapsed() < SHARED_FETCH
    {
        return answer.result.clone();
    }
    let result = super::fetch_candles(&CandleRequest::between(
        market,
        timeframe,
        0,
        end,
        history::PAGE,
    ));
    *fetched = Some(FetchedPage {
        end,
        version,
        at: Instant::now(),
        result: result.clone(),
    });
    result
}
