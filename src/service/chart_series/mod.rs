//! The live, unconstructed candles a chart already keeps current. Consumers share its published
//! snapshot while it is serviced and can take over acquisition when its workspace stops ticking.

use crate::service::LiveCandles;
use crate::service::custom::changes;
use degenview_market::error::ProviderError;
use degenview_market::venue::candles::CandleRequest;
use degenview_market::venue::info::OlderPages;
use degenview_market_core::lock::lock;
use degenview_market_core::market::history;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};
use store::{Key, STORE, Served};

mod store;

// A chart's workspace requests a frame every 250 ms. A tab that is no longer serviced retains
// its view, but it no longer owns acquisition for alert readers.
const CHART_LEASE: Duration = Duration::from_secs(2);
const SHARED_FETCH: Duration = Duration::from_secs(2);

type FetchResult = Result<LiveCandles, ProviderError>;
type Publication = Mutex<Published>;

struct Published {
    at: Instant,
    chart: ChartSnapshot,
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
    /// The [`feed revision`](degenview_market_core::DataSource::feed_revision) of `bars`.
    pub feed: u64,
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn publish(
        &self,
        now: Instant,
        bars: &[Kline],
        restated: u64,
        feed: u64,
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
        snapshot.feed = feed;
        snapshot.error = error.cloned();
        snapshot.freshness = freshness;
    }
}

pub(crate) struct Reader {
    shared: Arc<Shared>,
}

impl Reader {
    pub(crate) fn new(market: &VenueSymbol, timeframe: Timeframe) -> Self {
        let shared = find(market, timeframe);
        shared.readers.fetch_add(1, Ordering::AcqRel);
        Self { shared }
    }

    /// Among charts of the same dataset, prefer an available answer, the newest feed, then the
    /// longest history.
    pub(crate) fn chart(&mut self, now: Instant) -> Option<ChartSnapshot> {
        lock(&self.shared.charts)
            .iter()
            .filter_map(Weak::upgrade)
            .filter_map(|publication| {
                let publication = lock(&publication);
                (now.saturating_duration_since(publication.at) < CHART_LEASE)
                    .then(|| publication.chart.clone())
            })
            .max_by_key(|chart| {
                let snapshot = &chart.snapshot;
                (
                    !snapshot.bars.is_empty(),
                    snapshot.feed,
                    snapshot.error.is_none(),
                    snapshot.bars.last().map(|bar| bar.open_time),
                    snapshot.bars.len(),
                )
            })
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
    let version = data_version(market);
    if let Some(answer) = &*fetched
        && answer.limit == limit
        && answer.version == version
        && answer.at.elapsed() < SHARED_FETCH
    {
        return answer.result.clone();
    }
    let current = || data_version(market);
    let result = store::fetch_and_keep(
        &STORE,
        store_key(market, timeframe).as_ref(),
        current,
        make,
        |store, key, version, answer| {
            let known = known_as_of_ms(market, answer.age, crate::clock::now_ms());
            store.record_newest(key, version, answer.candles.clone(), known);
        },
    );
    *fetched = Some(Fetched {
        limit,
        version,
        at: Instant::now(),
        result: result.clone(),
    });
    result
}

/// The version of `market`'s data: it moves when what had been read of it no longer belongs to
/// the series a new answer would, because the data changed or another feed serves it.
fn data_version(market: &VenueSymbol) -> changes::Version {
    let (source, symbol) = (market.source(), market.as_str());
    on_feed(
        changes::version_of(source, symbol),
        source.feed_revision(symbol),
    )
}

fn on_feed(data: changes::Version, feed: u64) -> changes::Version {
    changes::Version {
        any: data.any.wrapping_add(feed),
        restated: data.restated.wrapping_add(feed),
    }
}

/// The time an answer `age` old vouches for: a held or late answer says nothing of what has
/// closed since the provider gave it, so a candle that was still forming then must not be kept as
/// closed now.
fn known_as_of_ms(market: &VenueSymbol, age: Duration, now_ms: i64) -> i64 {
    let given = now_ms - i64::try_from(age.as_millis()).unwrap_or(i64::MAX);
    market
        .source()
        .market_time_ms(market.as_str(), market.session(), given)
}

/// Where what a venue answers for `market` is kept, `None` when it is not to be served again.
/// Only what can be paged back is worth keeping (a line chart's points move with each request),
/// and every series a formula is made of has to allow it.
fn store_key(market: &VenueSymbol, timeframe: Timeframe) -> Option<Key> {
    let (source, symbol) = (market.source(), market.as_str());
    let reusable =
        |source: DataSource| super::for_source(source).info().older_pages == OlderPages::Reuse;
    let keep = super::pages_back(source, timeframe)
        && reusable(source)
        && source.legs(symbol).iter().all(|leg| reusable(leg.source));
    keep.then(|| (market.clone(), timeframe))
}

/// Forgets every kept page (the user cleared the cache).
pub(crate) fn clear_stored() {
    store::clear();
}

/// A page shared by charts and alerts that already have the same earliest candle. The candles of
/// earlier answers are served while they are known to be complete: the newest at most `cap`
/// opening before `end`, which is more than a page when more are kept. The caller keeps within
/// what it holds.
pub(crate) fn page(
    market: &VenueSymbol,
    timeframe: Timeframe,
    end: i64,
    cap: usize,
) -> Result<Vec<Kline>, ProviderError> {
    let shared = find(market, timeframe);
    let version = data_version(market);
    let key = store_key(market, timeframe);
    let mut fetched = lock(&shared.page);
    if let Some(answer) = &*fetched
        && answer.end == end
        && answer.version == version
        && answer.at.elapsed() < SHARED_FETCH
    {
        return answer.result.clone();
    }
    let current = || data_version(market);
    let now_ms = known_as_of_ms(market, Duration::ZERO, crate::clock::now_ms());
    let served = store::serve(&STORE, key.as_ref(), current, end, cap, now_ms, || {
        super::fetch_candles(&CandleRequest::between(
            market,
            timeframe,
            0,
            end,
            history::page(market.source()),
        ))
    });
    match served {
        // What the store held is cut to this caller's size, so it is not shared.
        Served::Held(candles) => Ok(candles),
        Served::Asked(result) => {
            *fetched = Some(FetchedPage {
                end,
                version,
                at: Instant::now(),
                result: result.clone(),
            });
            result
        }
    }
}

#[cfg(test)]
mod tests;
