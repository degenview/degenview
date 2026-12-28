//! The live datasets armed Pine alerts read. One entry owns the initial history, polls and
//! forming candle for a canonical market/timeframe/session, whatever the number of readers.

use super::resolve_symbol;
pub(crate) use crate::service::chart_series::Snapshot as MarketSnapshot;
use crate::service::chart_series::{ChartSnapshot, INITIAL_CANDLES, Reader};
use crate::service::custom::changes::{self, Version};
use crate::service::live::LiveFeed;
use crate::service::notify::Notify;
use crate::service::{self, LiveCandles};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market::feed::SETTLED_POLL;
use degenview_market_core::market::history;
use degenview_market_core::market::live::{self, LiveFold, LiveMark};
use degenview_market_core::{Kline, Listing, Timeframe, VenueSymbol};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const MAX_IN_FLIGHT: usize = 4;
const POLL: Duration = Duration::from_secs(5);
const POLL_PER_MARKET: Duration = Duration::from_millis(250);
const PACED_POLL: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(15);
const PACED_RETRY: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) struct MarketKey {
    pub market: VenueSymbol,
    pub timeframe: Timeframe,
}

impl MarketKey {
    pub(crate) fn new(symbol_key: &str, timeframe: Timeframe) -> Option<Self> {
        let market = resolve_symbol(symbol_key)?.for_timeframe(timeframe);
        Some(Self { market, timeframe })
    }

    fn stream(&self) -> Option<(Listing, Timeframe)> {
        let plan = self.market.plan(self.timeframe)?;
        let listing = self.market.listing();
        Some((listing, plan.base()))
    }
}

pub(crate) struct AlertMarket {
    series: HashMap<MarketKey, Series>,
    streams: HashMap<(Listing, Timeframe), Socket>,
    backend: Arc<dyn Backend>,
}

impl Default for AlertMarket {
    fn default() -> Self {
        Self::with_backend(Arc::new(ServiceBackend))
    }
}

impl AlertMarket {
    fn with_backend(backend: Arc<dyn Backend>) -> Self {
        Self {
            series: HashMap::new(),
            streams: HashMap::new(),
            backend,
        }
    }

    /// Keep exactly the requested datasets. A chart that is already following one delivers the
    /// same raw candles here, including corrections and pushes. The last chart snapshot stays
    /// held while its replacement live feed starts; the script need not start a new history.
    pub(crate) fn sync(
        &mut self,
        keys: impl IntoIterator<Item = MarketKey>,
        now: Instant,
        notify: Option<Notify>,
    ) {
        let keys: HashSet<_> = keys.into_iter().collect();
        self.series.retain(|key, _| keys.contains(key));
        for key in keys {
            self.series
                .entry(key.clone())
                .or_insert_with(|| Series::new(&key, self.backend.pages_back(&key)));
        }
        let now_ms = crate::clock::now_ms();
        for (key, series) in &mut self.series {
            if let Some(snapshot) = series.chart.chart(now) {
                series.use_chart(key, snapshot);
            } else {
                series.from_chart = None;
                series.receive(key, now);
            }
        }
        self.sync_streams(now, now_ms, notify.clone());
        self.schedule(now, now_ms, notify);
    }

    /// What the alerts of `key` may read. A history still too short for a script's warm-up is held
    /// back, error or not: scripts would start on fewer bars than they will have.
    pub(crate) fn snapshot(&self, key: &MarketKey) -> Option<MarketSnapshot> {
        self.series.get(key).map(|series| {
            let mut snapshot = series.snapshot.clone();
            if !series.warmed {
                snapshot.bars = Arc::default();
            }
            snapshot
        })
    }

    fn sync_streams(&mut self, now: Instant, now_ms: i64, notify: Option<Notify>) {
        let mut wanted = HashMap::<_, Vec<_>>::new();
        let mut loading = HashSet::new();
        for (key, series) in &self.series {
            if series.from_chart.is_some() {
                continue;
            }
            let Some(stream) = key.stream() else {
                continue;
            };
            if series.snapshot.bars.is_empty() {
                if series.snapshot.error.is_none() {
                    loading.insert(stream);
                }
                continue;
            }
            if !series
                .snapshot
                .error
                .as_ref()
                .is_some_and(ProviderError::is_unknown_symbol)
            {
                wanted.entry(stream).or_default().push(key.market.clone());
            }
        }
        self.streams.retain(|key, _| wanted.contains_key(key));
        for ((listing, base), mut symbols) in wanted {
            symbols.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
            // Several target lengths can use the same venue topic. Hours affect how a candle is
            // folded and fetched via REST, while a candle socket names only its market and base.
            symbols.dedup_by(|a, b| a.as_str() == b.as_str());
            let socket = self.streams.entry((listing, base)).or_default();
            // Open a cohort together once its initial REST requests finish. The venue should not
            // have to reconnect for each batch of markets that receives its first candles.
            if loading.contains(&(listing, base)) {
                symbols.retain(|symbol| {
                    socket
                        .symbols
                        .iter()
                        .any(|old| old.as_str() == symbol.as_str())
                });
            }
            if socket
                .symbols
                .iter()
                .map(VenueSymbol::as_str)
                .ne(symbols.iter().map(VenueSymbol::as_str))
            {
                socket.feed = if symbols.is_empty() {
                    None
                } else {
                    self.backend
                        .connect(listing, base, symbols.clone(), notify.clone())
                };
                socket.symbols = symbols;
            }
            let Some(feed) = &socket.feed else {
                continue;
            };
            let gaps = feed.take_gaps();
            if !gaps.is_empty() {
                for (key, series) in &mut self.series {
                    if series.from_chart.is_none()
                        && key.stream() == Some((listing, base))
                        && gaps.contains(&listing.source.id_key(key.market.as_str()))
                    {
                        series.note_gap(key, now_ms);
                    }
                }
            }
            for (symbol, candle) in feed.inbox.drain() {
                for (key, series) in &mut self.series {
                    if series.from_chart.is_none()
                        && key.stream() == Some((listing, base))
                        && listing.source.same_id(key.market.as_str(), &symbol)
                    {
                        series.apply_live(key, base, &candle, feed.partial, now, now_ms);
                    }
                }
            }
        }
    }

    fn schedule(&mut self, now: Instant, now_ms: i64, notify: Option<Notify>) {
        let active = self
            .series
            .values()
            .filter(|series| series.from_chart.is_none())
            .count();
        let busy = self
            .series
            .values()
            .filter(|series| series.pending.is_some())
            .count();
        let mut due: Vec<_> = self
            .series
            .iter_mut()
            .filter_map(|(key, series)| {
                let version = changes::version_of(key.market.source(), key.market.as_str());
                let request = if series.due(key, version, now, now_ms, active) {
                    Request::Latest
                } else {
                    Request::Before(series.page_due(key, now)?)
                };
                Some((key, series, version, request))
            })
            .collect();
        // First loads take priority over refreshing datasets already held.
        due.sort_by_key(|(_, series, _, _)| series.last_fetch);
        for (key, series, version, request) in
            due.into_iter().take(MAX_IN_FLIGHT.saturating_sub(busy))
        {
            series.start(
                Work {
                    key,
                    version,
                    request,
                    now,
                    now_ms,
                    notify: notify.clone(),
                },
                self.backend.clone(),
            );
        }
    }
}

#[derive(Default)]
struct Socket {
    symbols: Vec<VenueSymbol>,
    feed: Option<LiveFeed>,
}

struct Series {
    chart: Reader,
    from_chart: Option<Arc<Vec<Kline>>>,
    snapshot: MarketSnapshot,
    pending: Option<Pending>,
    last_fetch: Option<Instant>,
    /// Wall-clock time (ms) the latest fetch out was begun: its answer is current as of then.
    fetch_began_ms: i64,
    /// When (ms) the live stream last broke, until an answer asked for after that arrives.
    gap_since_ms: Option<i64>,
    retry_at: Option<Instant>,
    version: Version,
    live: Option<LiveMark>,
    fold: LiveFold,
    older: history::OlderHistory,
    can_page: bool,
    warmed: bool,
}

struct Pending {
    // Dropping the series or switching to a chart invalidates a job that has not started yet.
    _guard: Arc<()>,
    answer: Receiver<Result<LiveCandles, ProviderError>>,
    request: Request,
    /// The feed revision noted when it was asked.
    feed: u64,
}

#[derive(Clone, Copy)]
enum Request {
    Latest,
    Before(i64),
}

struct Work<'a> {
    key: &'a MarketKey,
    version: Version,
    request: Request,
    now: Instant,
    now_ms: i64,
    notify: Option<Notify>,
}

impl Series {
    fn new(key: &MarketKey, can_page: bool) -> Self {
        Self {
            chart: Reader::new(&key.market, key.timeframe),
            from_chart: None,
            snapshot: MarketSnapshot::default(),
            pending: None,
            last_fetch: None,
            fetch_began_ms: 0,
            gap_since_ms: None,
            retry_at: None,
            version: Version::default(),
            live: None,
            fold: LiveFold::default(),
            older: history::OlderHistory::default(),
            can_page,
            warmed: false,
        }
    }

    fn use_chart(&mut self, key: &MarketKey, chart: ChartSnapshot) {
        let snapshot = chart.snapshot;
        if self.from_chart.is_none() {
            self.pending = None;
            self.older.abandoned();
            self.last_fetch = None;
            self.retry_at = None;
            self.live = None;
            self.fold.reset();
        }
        // Bars of another feed are new ones, though they read the same.
        let changed = self.snapshot.feed != snapshot.feed
            || self
                .from_chart
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, &snapshot.bars));
        self.gap_since_ms = None;
        self.from_chart = Some(snapshot.bars.clone());
        if changed && !snapshot.bars.is_empty() {
            let restated =
                self.snapshot.restated != snapshot.restated || self.snapshot.feed != snapshot.feed;
            let start = if restated || !self.warmed || self.snapshot.bars.is_empty() {
                snapshot.bars.len().saturating_sub(history::SCRIPT_DEPTH)
            } else {
                let from = self.snapshot.bars[0].open_time;
                snapshot.bars.partition_point(|bar| bar.open_time < from)
            };
            if start < snapshot.bars.len() {
                self.replace(key, snapshot.bars[start..].to_vec(), restated);
                self.snapshot.restated = snapshot.restated;
                self.snapshot.feed = snapshot.feed;
            }
        } else if key.market.source().restates_history(key.market.as_str())
            && snapshot
                .error
                .as_ref()
                .is_some_and(|error| error.kind == ErrorKind::NoData)
        {
            self.snapshot.bars = Arc::default();
        }
        self.warmed |= chart.warmed && !self.snapshot.bars.is_empty();
        self.snapshot.error = snapshot.error;
        self.snapshot.freshness = snapshot.freshness;
    }

    fn replace(&mut self, key: &MarketKey, candles: Vec<Kline>, restated: bool) {
        let mut refreshed =
            history::refreshed(key.market.source(), &self.snapshot.bars, candles, restated);
        if refreshed.restarted || restated {
            self.older = history::OlderHistory::default();
            self.warmed = false;
        }
        history::bound(&mut refreshed.candles, history::SCRIPT_DEPTH);
        if self.snapshot.bars.as_slice() != refreshed.candles.as_slice() {
            self.snapshot.bars = Arc::new(refreshed.candles);
        }
    }

    fn due(
        &self,
        key: &MarketKey,
        version: Version,
        now: Instant,
        now_ms: i64,
        active: usize,
    ) -> bool {
        if self.from_chart.is_some()
            || self.pending.is_some()
            || self
                .snapshot
                .error
                .as_ref()
                .is_some_and(ProviderError::is_unsupported_interval)
        {
            return false;
        }
        if version != self.version {
            return true;
        }
        if let Some(retry) = self.retry_at {
            return now >= retry;
        }
        let since_push = self.live.as_ref().map(LiveMark::age);
        let source = key.market.source();
        let symbol = key.market.as_str();
        let mut cadence = rationed_poll(key, since_push).unwrap_or(POLL);
        if source.bars_are_settled(symbol, key.market.session(), now_ms) {
            cadence = cadence.max(SETTLED_POLL);
        }
        cadence = cadence.max(POLL_PER_MARKET * (active.min(u32::MAX as usize) as u32));
        self.last_fetch
            .is_none_or(|last| now.saturating_duration_since(last) >= cadence)
    }

    fn page_due(&self, key: &MarketKey, now: Instant) -> Option<i64> {
        if self.from_chart.is_some()
            || self.pending.is_some()
            || self.snapshot.error.is_some()
            // Candles of a feed no longer served wait for the answer that replaces them.
            || self.snapshot.feed != feed_of(key)
            || !self.older.should_request(
                self.can_page,
                history::short_for_scripts(true, self.snapshot.bars.len()),
                self.snapshot.bars.len(),
                now,
            )
        {
            return None;
        }
        history::page_end(&self.snapshot.bars)
    }

    fn start(&mut self, work: Work<'_>, backend: Arc<dyn Backend>) {
        let Work {
            key,
            version,
            request,
            now,
            now_ms,
            notify,
        } = work;
        let count = history::refresh_count(
            key.market.source(),
            key.market.as_str(),
            self.snapshot.bars.len(),
            key.market.source().opening_candles(INITIAL_CANDLES),
        );
        let feed = feed_of(key);
        let (sender, answer) = mpsc::channel();
        let guard = Arc::new(());
        let current = Arc::downgrade(&guard);
        // No more than takes the series to its depth, so a long kept run does not push it past
        // the bound that would cut it into another history.
        let room = history::SCRIPT_DEPTH
            .saturating_sub(self.snapshot.bars.len())
            .max(history::PAGE);
        let fetch_key = key.clone();
        let worker = backend.clone();
        let submit = match request {
            Request::Latest => Backend::submit,
            Request::Before(_) => Backend::submit_older,
        };
        submit(
            &*backend,
            key,
            Box::new(move || {
                if current.strong_count() > 0 {
                    let result = match request {
                        Request::Latest => worker.fetch(&fetch_key, count),
                        Request::Before(end) => {
                            worker.page(&fetch_key, end, room).map(LiveCandles::from)
                        }
                    };
                    let _ = sender.send(result);
                    if let Some(notify) = notify {
                        notify.notify();
                    }
                }
            }),
        );
        match request {
            Request::Latest => {
                self.version = version;
                self.last_fetch = Some(now);
                self.fetch_began_ms = now_ms;
            }
            Request::Before(_) => self.older.started(),
        }
        self.pending = Some(Pending {
            _guard: guard,
            answer,
            request,
            feed,
        });
    }

    fn receive(&mut self, key: &MarketKey, now: Instant) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.answer.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(ProviderError::interrupted(key.market.source())),
        };
        let (request, feed) = (pending.request, pending.feed);
        self.pending = None;
        if matches!(request, Request::Before(_)) {
            // Older candles of another feed than the ones held are no part of them.
            if feed != self.snapshot.feed || feed != feed_of(key) {
                self.older.abandoned();
                return;
            }
            self.receive_page(result, now);
            return;
        }
        match result {
            Ok(fresh) if !fresh.candles.is_empty() => {
                let count = history::refresh_count(
                    key.market.source(),
                    key.market.as_str(),
                    fresh.candles.len(),
                    key.market.source().opening_candles(INITIAL_CANDLES),
                );
                // Candles of another feed, or of a fetch a change of feed overtook, take nothing
                // from what is held, and the history starts over.
                let another_feed = !self.snapshot.bars.is_empty()
                    && (feed != self.snapshot.feed || feed != feed_of(key));
                if another_feed {
                    self.snapshot.bars = Arc::default();
                    self.live = None;
                    self.fold.reset();
                    self.older = history::OlderHistory::default();
                    self.warmed = false;
                }
                self.snapshot.feed = feed;
                let live_open = self
                    .live
                    .zip(self.last_fetch)
                    .and_then(|(mark, begun)| mark.guard_for(begun));
                // A just-closed chart may have received a socket candle that REST has not
                // reached yet. Keep that candle through the first independent refresh.
                let live_open = live_open.or_else(|| {
                    let held = self.snapshot.bars.last()?;
                    let fetched = fresh.candles.last()?;
                    (fetched.open_time < held.open_time).then_some(held.open_time)
                });
                let merged = self.fold.merge_fetched(
                    key.market.grid(),
                    key.timeframe,
                    fresh.candles,
                    fresh.bars,
                    &self.snapshot.bars,
                    live_open,
                    count as usize,
                );
                let restated = self.snapshot.restated != self.version.restated;
                self.replace(key, merged, restated);
                self.snapshot.restated = self.version.restated;
                // The answer accounts for whatever a broken stream missed only if it was asked for
                // after the break; an older request can end short of it, and the gap (and its
                // error) stand until a later one arrives.
                if self
                    .gap_since_ms
                    .is_none_or(|broke| self.fetch_began_ms > broke)
                {
                    self.gap_since_ms = None;
                    self.snapshot.error = None;
                    self.snapshot.freshness.gap = false;
                }
                self.snapshot.freshness.as_of_ms = self
                    .snapshot
                    .freshness
                    .as_of_ms
                    .max(Some(self.fetch_began_ms));
                self.retry_at = None;
                self.update_warmup();
            }
            result => {
                let error = result
                    .err()
                    .unwrap_or_else(|| ProviderError::new(key.market.listing(), ErrorKind::NoData));
                if key.market.source().restates_history(key.market.as_str())
                    && error.kind == ErrorKind::NoData
                {
                    self.snapshot.bars = Arc::default();
                }
                self.snapshot.error = Some(error);
                let retry = if rationed_poll(key, None).is_some() {
                    PACED_RETRY
                } else {
                    RETRY
                };
                self.retry_at = Some(now + retry);
            }
        }
    }

    fn receive_page(&mut self, reply: Result<LiveCandles, ProviderError>, now: Instant) {
        match reply {
            Ok(page) => {
                let bars = Arc::make_mut(&mut self.snapshot.bars);
                let added = history::prepend(bars, page.candles);
                self.older.arrived(added);
            }
            Err(error)
                if matches!(
                    error.kind,
                    ErrorKind::NoData | ErrorKind::NoOlderData | ErrorKind::NoTimeRange
                ) =>
            {
                self.older.arrived(0);
            }
            Err(_) => {
                self.older.failed(now);
                // A failed request for older bars should not stop live data on an otherwise
                // available market. Retry the history page on the shared backoff.
                self.warmed = true;
            }
        }
        self.update_warmup();
    }

    fn update_warmup(&mut self) {
        self.warmed |= !self.can_page
            || self.older.is_exhausted()
            || self.snapshot.bars.len() >= history::SCRIPT_DEPTH;
    }

    fn note_gap(&mut self, key: &MarketKey, now_ms: i64) {
        self.live = None;
        self.gap_since_ms = Some(now_ms);
        self.snapshot.freshness.gap = true;
        if self.snapshot.error.is_none() {
            self.snapshot.error = Some(ProviderError::interrupted(key.market.source()));
        }
    }

    fn apply_live(
        &mut self,
        key: &MarketKey,
        base: Timeframe,
        candle: &Kline,
        partial: bool,
        now: Instant,
        now_ms: i64,
    ) {
        let grid = key.market.grid();
        let bars = Arc::make_mut(&mut self.snapshot.bars);
        let applied = if partial {
            live::extend_live(grid, key.timeframe, bars, candle).is_some()
        } else if let Some(open_time) =
            self.fold
                .apply(grid, key.timeframe, base, bars, candle.clone())
        {
            self.live = Some(LiveMark::new(open_time, now));
            history::bound(bars, history::SCRIPT_DEPTH);
            true
        } else {
            false
        };
        if applied {
            let freshness = &mut self.snapshot.freshness;
            freshness.as_of_ms = freshness.as_of_ms.max(Some(now_ms));
            if !freshness.gap {
                self.snapshot.error = None;
            }
        }
    }
}

fn feed_of(key: &MarketKey) -> u64 {
    key.market.source().feed_revision(key.market.as_str())
}

fn rationed_poll(key: &MarketKey, since_push: Option<Duration>) -> Option<Duration> {
    key.market
        .source()
        .request_sources(key.market.as_str())
        .into_iter()
        .filter_map(|source| {
            source
                .metered_poll(since_push)
                .or_else(|| service::is_paced(source).then_some(PACED_POLL))
        })
        .reduce(|total, next| total + next)
}

trait Backend: Send + Sync + 'static {
    fn submit(&self, key: &MarketKey, job: Box<dyn FnOnce() + Send>);
    /// [`Self::submit`] for the candles before the ones held.
    fn submit_older(&self, key: &MarketKey, job: Box<dyn FnOnce() + Send>) {
        self.submit(key, job);
    }
    fn fetch(&self, key: &MarketKey, count: u32) -> Result<LiveCandles, ProviderError>;
    /// Candles before `end`, at most `room` where the answer comes from memory.
    fn page(&self, key: &MarketKey, end: i64, room: usize) -> Result<Vec<Kline>, ProviderError>;
    fn pages_back(&self, key: &MarketKey) -> bool;
    fn connect(
        &self,
        listing: Listing,
        base: Timeframe,
        symbols: Vec<VenueSymbol>,
        notify: Option<Notify>,
    ) -> Option<LiveFeed>;
}

struct ServiceBackend;

impl Backend for ServiceBackend {
    fn submit(&self, key: &MarketKey, job: Box<dyn FnOnce() + Send>) {
        service::work_queue::submit_for_market(key.market.source(), key.market.as_str(), job);
    }

    fn submit_older(&self, key: &MarketKey, job: Box<dyn FnOnce() + Send>) {
        service::work_queue::submit_for_older(key.market.source(), key.market.as_str(), job);
    }

    fn fetch(&self, key: &MarketKey, count: u32) -> Result<LiveCandles, ProviderError> {
        service::fetch_klines_live(&key.market, key.timeframe, count)
    }

    fn page(&self, key: &MarketKey, end: i64, room: usize) -> Result<Vec<Kline>, ProviderError> {
        service::chart_series::page(&key.market, key.timeframe, end, room)
    }

    fn pages_back(&self, key: &MarketKey) -> bool {
        service::pages_back(key.market.source(), key.timeframe)
    }

    fn connect(
        &self,
        listing: Listing,
        base: Timeframe,
        symbols: Vec<VenueSymbol>,
        notify: Option<Notify>,
    ) -> Option<LiveFeed> {
        let symbols: Vec<VenueSymbol> = symbols
            .into_iter()
            .filter(|symbol| listing.source.streams_symbol(symbol.as_str()))
            .collect();
        if symbols.is_empty() {
            return None;
        }
        let stream = service::for_source(listing.source).candle_stream()?;
        LiveFeed::connect(
            stream,
            listing,
            symbols,
            base,
            notify.unwrap_or_else(|| Notify::new(|| {})),
        )
    }
}

#[cfg(test)]
mod tests;
