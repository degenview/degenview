//! The candles of every comparison market on the workspace's charts, fetched once per market.
//!
//! A chart owns its overlays' *configuration* (`Chart::overlays`); this hub owns their *data*.
//! One entry exists per market and timeframe (`InstrumentId::key()`; charts of a tab may be on
//! different timeframes), however many overlays on however many charts name it, and it lives only while some overlay holds it: removing the last holder drops
//! the entry and its requests with it, and an answer still on its way reaches nobody.
//!
//! There is no limit on how many markets are held. What is limited is how many requests run at
//! once (`MAX_IN_FLIGHT`) and how often each refreshes (it slows as more are active), so a chart
//! with a hundred overlays loads them in turn instead of starting a hundred requests together, and
//! a Binance chart with many overlays does not spend its rate limit on refreshes. Hidden overlays
//! are not fetched. Nothing here blocks: every request runs on the shared work queue and its answer
//! is polled once per frame.
//!
//! The pieces are the chart's own: [`CandleLoad`] asks, pages back and joins what arrives, over
//! `service::fetch_klines_live` and `service::fetch_candles`. Which market is asked when, and what
//! an overlay says of a failure, is decided here.

pub(in crate::workspace) mod actions;

use super::chart::load::{CandleLoad, PageAnswer};
use super::chart::{CANDLE_LIMIT, is_rationed, rationed_poll};
use crate::i18n::tr;
use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
use crate::model::overlay::{OverlayId, OverlayList};
use crate::service::notify::Notify;
use crate::service::provider_message;
use crate::service::work_queue::Job;
use crate::service::{self, LiveCandles};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market_core::market;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::feed::SETTLED_POLL;
use degenview_market_core::market::live::LiveMark;
use degenview_market_core::market::session::SessionMode;
use degenview_market_core::{DataSource, InstrumentId, Kline, Listing, Timeframe, VenueSymbol};
use eframe::egui;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Requests (first loads, refreshes and older pages together) that may run at once.
pub(super) const MAX_IN_FLIGHT: usize = 4;
/// The quickest a market refreshes, and the share of a second each active market adds to it:
/// with 100 active markets each one refreshes every 25 s, so the request rate stays near four a
/// second whatever the count.
const MIN_REFRESH: Duration = Duration::from_secs(5);
const REFRESH_PER_MARKET: Duration = Duration::from_millis(250);
/// Rate-limited providers (one request every few seconds) are asked less often still.
const SLOW_MIN_REFRESH: Duration = Duration::from_secs(15);
const RETRY_AFTER: Duration = Duration::from_secs(15);
const SLOW_RETRY_AFTER: Duration = Duration::from_secs(45);

/// How requests reach the providers. The workspace uses the real services; tests replace it.
pub(super) trait OverlayBackend: Send + Sync + 'static {
    /// Runs `job` off the UI thread, on `source`'s lane of the work queue.
    fn submit(&self, source: DataSource, symbol: &str, job: Job);

    /// [`Self::submit`] for the candles before the ones held.
    fn submit_older(&self, source: DataSource, symbol: &str, job: Job) {
        self.submit(source, symbol, job);
    }
    /// The newest candles, with the base candles of the newest one's bucket when a live feed
    /// folds them.
    fn klines(
        &self,
        market: &VenueSymbol,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<LiveCandles, ProviderError>;
    /// A page of candles ending before `end_ms`.
    fn page(
        &self,
        market: &VenueSymbol,
        timeframe: Timeframe,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError>;
}

struct ServiceBackend;

impl OverlayBackend for ServiceBackend {
    fn submit(&self, source: DataSource, symbol: &str, job: Job) {
        service::work_queue::submit_for_market(source, symbol, job);
    }

    fn submit_older(&self, source: DataSource, symbol: &str, job: Job) {
        service::work_queue::submit_for_older(source, symbol, job);
    }

    fn klines(
        &self,
        market: &VenueSymbol,
        timeframe: Timeframe,
        limit: u32,
    ) -> Result<LiveCandles, ProviderError> {
        service::fetch_klines_live(market, timeframe, limit)
    }

    fn page(
        &self,
        market: &VenueSymbol,
        timeframe: Timeframe,
        end_ms: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        service::fetch_candles(&degenview_market::venue::candles::CandleRequest::between(
            market,
            timeframe,
            0,
            end_ms,
            market::history::page(market.source()),
        ))
    }
}

/// The bars a chart's compared markets are fetched as: its timeframe and the hours it shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Cut {
    pub timeframe: Timeframe,
    pub session: SessionMode,
}

impl From<Timeframe> for Cut {
    fn from(timeframe: Timeframe) -> Self {
        Self {
            timeframe,
            session: SessionMode::Regular,
        }
    }
}

impl Cut {
    /// What `instrument`'s series is filed under: the chart's hours, or the most of them it has.
    fn key(self, instrument: &InstrumentId) -> SeriesKey {
        let session =
            instrument
                .source
                .session_shown(&instrument.symbol, self.timeframe, self.session);
        (instrument.key(), self.timeframe, session)
    }
}

/// What one chart holds of the hub, kept to tell whether it changed without allocating.
#[derive(Default)]
struct Holding {
    /// The chart's bars, which its compared markets are fetched for.
    cut: Option<Cut>,
    entries: Vec<(OverlayId, InstrumentId, bool)>,
    /// The oldest candle the chart itself holds: overlays page back toward it, no further.
    main_first_ms: Option<i64>,
}

impl Holding {
    fn keys(&self) -> impl Iterator<Item = SeriesKey> + '_ {
        self.cut.into_iter().flat_map(|cut| {
            self.entries
                .iter()
                .map(move |(_, instrument, _)| cut.key(instrument))
        })
    }
}

#[derive(Clone, Copy)]
struct Holder {
    /// Overlays of this chart on this market that are shown.
    visible: usize,
    main_first_ms: Option<i64>,
}

/// A market on a timeframe, over the hours its candles cover.
type SeriesKey = (String, Timeframe, SessionMode);

struct Series {
    instrument: InstrumentId,
    timeframe: Timeframe,
    session: SessionMode,
    holders: HashMap<u64, Holder>,
    candles: Arc<Vec<Kline>>,
    revision: u64,
    status: OverlayStatus,
    load: CandleLoad<LiveCandles>,
    retry_at: Option<Instant>,
}

impl Series {
    /// Whether its candles can be asked for at the slow pace of a shut market. A failed request
    /// is not: it is retried as soon as one of an open market.
    fn settled(&self, now_ms: i64) -> bool {
        self.retry_at.is_none()
            && self.instrument.source.bars_are_settled(
                &self.instrument.symbol,
                self.session,
                now_ms,
            )
    }

    fn new(instrument: InstrumentId, timeframe: Timeframe, session: SessionMode) -> Self {
        Self {
            instrument,
            timeframe,
            session,
            holders: HashMap::new(),
            candles: Arc::new(Vec::new()),
            revision: 0,
            status: OverlayStatus::Queued,
            load: CandleLoad::default(),
            retry_at: None,
        }
    }

    /// Whether the user's series changed since it was last asked for.
    fn has_news(&self) -> bool {
        let InstrumentId { source, symbol } = &self.instrument;
        source.restates_history(symbol) && self.load.has_news((*source, symbol))
    }

    /// The candles held are of a feed no longer served: only a refresh may touch them.
    fn of_another_feed(&self) -> bool {
        self.load
            .of_another_feed((self.instrument.source, &self.instrument.symbol))
    }

    /// The last answer was that the source lists no such market: it is not streamed.
    fn is_unlisted(&self) -> bool {
        self.load
            .error
            .as_ref()
            .is_some_and(ProviderError::is_unknown_symbol)
    }

    fn shown(&self) -> bool {
        self.holders.values().any(|holder| holder.visible > 0)
    }

    /// The source cannot chart the timeframe: nothing is requested for it.
    fn blocked(&self) -> bool {
        matches!(self.status, OverlayStatus::Blocked(_))
    }

    /// The oldest candle any holding chart holds: the history this market should reach back to.
    fn wanted_from(&self) -> Option<i64> {
        self.holders
            .values()
            .filter(|holder| holder.visible > 0)
            .filter_map(|holder| holder.main_first_ms)
            .min()
    }

    fn feed(&self) -> OverlayFeed {
        OverlayFeed {
            candles: self.candles.clone(),
            revision: self.revision,
            status: self.status.clone(),
        }
    }

    fn venue_symbol(&self) -> VenueSymbol {
        self.instrument.venue_symbol().in_session(self.session)
    }

    fn grid(&self) -> Grid {
        self.instrument
            .source
            .session_grid(&self.instrument.symbol, self.session)
    }

    /// Takes `new` as the candles; `false` (and no revision) when they are what is held.
    fn set_candles(&mut self, new: Vec<Kline>) -> bool {
        if *self.candles == new {
            return false;
        }
        self.candles = Arc::new(new);
        self.revision += 1;
        true
    }
}

/// How long after a request a market is asked again, with `active` markets being refreshed.
pub(super) fn refresh_after(
    source: DataSource,
    symbol: &str,
    active: usize,
    settled: bool,
    since_push: Option<Duration>,
) -> Duration {
    let floor = if let Some(poll) = rationed_poll(source, symbol, since_push, SLOW_MIN_REFRESH) {
        poll
    } else if settled {
        SETTLED_POLL
    } else {
        MIN_REFRESH
    };
    floor.max(REFRESH_PER_MARKET * active as u32)
}

fn retry_after(source: DataSource, symbol: &str) -> Duration {
    if is_rationed(source, symbol) {
        SLOW_RETRY_AFTER
    } else {
        RETRY_AFTER
    }
}

pub(super) struct OverlayHub {
    backend: Arc<dyn OverlayBackend>,
    series: HashMap<SeriesKey, Series>,
    held: HashMap<u64, Holding>,
    /// Bumps whenever anything a card shows changed: candles, state, or which markets are held.
    version: u64,
}

impl OverlayHub {
    pub(super) fn new() -> Self {
        Self::with_backend(Arc::new(ServiceBackend))
    }

    pub(super) fn with_backend(backend: Arc<dyn OverlayBackend>) -> Self {
        Self {
            backend,
            series: HashMap::new(),
            held: HashMap::new(),
            version: 0,
        }
    }

    /// Changes whenever a card's view of the hub may differ from the last frame's.
    pub(super) fn version(&self) -> u64 {
        self.version
    }

    #[cfg(test)]
    pub(super) fn series_count(&self) -> usize {
        self.series.len()
    }

    pub(super) fn in_flight(&self) -> usize {
        self.series
            .values()
            .filter(|series| series.load.is_busy())
            .count()
    }

    /// The data of `instrument` in the bars of `cut`, if any overlay holds it.
    pub(super) fn feed(
        &self,
        instrument: &InstrumentId,
        cut: impl Into<Cut>,
    ) -> Option<OverlayFeed> {
        self.series
            .get(&cut.into().key(instrument))
            .map(Series::feed)
    }

    /// Makes the hub hold exactly the markets `overlays` names for `chart_id`, in the chart's
    /// bars. Cheap when nothing changed: a comparison, no allocation.
    pub(super) fn sync_chart(
        &mut self,
        chart_id: u64,
        overlays: &OverlayList,
        cut: impl Into<Cut>,
        main_first_ms: Option<i64>,
    ) {
        let cut = cut.into();
        if let Some(held) = self.held.get(&chart_id)
            && held.cut == Some(cut)
            && held.main_first_ms == main_first_ms
            && held.entries.len() == overlays.len()
            && held.entries.iter().zip(overlays).all(|(held, now)| {
                held.0 == now.id && held.1 == now.instrument && held.2 == now.visible
            })
        {
            return;
        }
        // Take the old holdings off first, add the new, and only then drop what nothing holds, so a
        // market that stays keeps the candles it already has.
        let old = self.held.remove(&chart_id);
        self.let_go(chart_id, old.as_ref());
        let mut entries = Vec::with_capacity(overlays.len());
        for overlay in overlays {
            entries.push((overlay.id, overlay.instrument.clone(), overlay.visible));
            let key = cut.key(&overlay.instrument);
            let session = key.2;
            let series = self
                .series
                .entry(key)
                .or_insert_with(|| Series::new(overlay.instrument.clone(), cut.timeframe, session));
            let holder = series.holders.entry(chart_id).or_insert(Holder {
                visible: 0,
                main_first_ms,
            });
            holder.visible += usize::from(overlay.visible);
        }
        self.held.insert(
            chart_id,
            Holding {
                cut: Some(cut),
                entries,
                main_first_ms,
            },
        );
        self.prune(old);
        self.version += 1;
    }

    /// A chart went away (or has no overlays): drops every market only it held.
    pub(super) fn forget_chart(&mut self, chart_id: u64) {
        if self.release(chart_id) {
            self.version += 1;
        }
    }

    fn release(&mut self, chart_id: u64) -> bool {
        let Some(old) = self.held.remove(&chart_id) else {
            return false;
        };
        self.let_go(chart_id, Some(&old));
        self.prune(Some(old));
        true
    }

    /// Takes `chart_id` off the markets it held.
    fn let_go(&mut self, chart_id: u64, old: Option<&Holding>) {
        for key in old.into_iter().flat_map(Holding::keys) {
            if let Some(series) = self.series.get_mut(&key) {
                series.holders.remove(&chart_id);
            }
        }
    }

    /// Drops the markets among `old` that no overlay holds any more, and their requests with them.
    fn prune(&mut self, old: Option<Holding>) {
        for key in old.iter().flat_map(Holding::keys) {
            if self
                .series
                .get(&key)
                .is_some_and(|series| series.holders.is_empty())
            {
                self.series.remove(&key);
            }
        }
    }

    /// Drains answers, then starts what is due within the in-flight budget.
    pub(super) fn poll(&mut self, ctx: &egui::Context, now: Instant) {
        let mut changed = false;
        for series in self.series.values_mut() {
            changed |= receive_fetch(series, series.timeframe, now);
            changed |= receive_older(series, now);
        }
        if changed {
            self.version += 1;
        }
        self.schedule(ctx, now);
    }

    fn schedule(&mut self, ctx: &egui::Context, now: Instant) {
        let mut free = MAX_IN_FLIGHT.saturating_sub(self.in_flight());
        if free == 0 {
            return;
        }
        let active = self.series.values().filter(|series| series.shown()).count();
        // First loads, then older pages, then refreshes; within each, the longest waiting first.
        let mut due: Vec<(u8, Option<Instant>, SeriesKey)> = Vec::new();
        for (key, series) in &self.series {
            if !series.shown() || series.load.is_busy() || series.blocked() {
                continue;
            }
            let news = series.has_news();
            if series.retry_at.is_some_and(|at| now < at) && !news {
                continue;
            }
            let class = match series.load.asked_at() {
                None => 0,
                Some(_) if news => 2,
                Some(_) if wants_older(series, series.timeframe, now) => 1,
                Some(at)
                    if now.duration_since(at)
                        >= refresh_after(
                            series.instrument.source,
                            &series.instrument.symbol,
                            active,
                            series.settled(crate::clock::now_ms()),
                            series.load.live.map(|mark| mark.age()),
                        ) =>
                {
                    2
                }
                Some(_) => continue,
            };
            due.push((class, series.load.asked_at(), key.clone()));
        }
        due.sort();
        let backend = self.backend.clone();
        for (class, _, key) in due {
            if free == 0 {
                break;
            }
            let Some(series) = self.series.get_mut(&key) else {
                continue;
            };
            let timeframe = series.timeframe;
            match class {
                2 | 0 => request_newest(series, &backend, timeframe, ctx, now),
                _ => request_older(series, &backend, timeframe, ctx),
            }
            if class == 0 {
                series.status = OverlayStatus::Loading;
            }
            free -= 1;
            self.version += 1;
        }
    }

    /// A live kline of `base` candles for `symbol` on `listing`: every overlay market on that
    /// symbol whose timeframe is served from those folds it in.
    pub(super) fn apply_live(
        &mut self,
        listing: Listing,
        base: Timeframe,
        symbol: &str,
        kline: &Kline,
        now: Instant,
    ) {
        let source = listing.source;
        for series in self.series.values_mut() {
            if series.instrument.source != source
                || listing
                    .plan(series.timeframe)
                    .is_none_or(|plan| plan.base() != base)
                || !source.same_id(&series.instrument.canonical_symbol(), symbol)
            {
                continue;
            }
            let mut candles = (*series.candles).clone();
            let grid = series.grid();
            let Some(open_time) = series.load.live_fold.apply(
                grid,
                series.timeframe,
                base,
                &mut candles,
                kline.clone(),
            ) else {
                continue;
            };
            series.load.live = Some(LiveMark::new(open_time, now));
            if series.set_candles(candles) {
                self.version += 1;
            }
        }
    }

    /// Like [`Self::apply_live`], for what a price socket saw of a bar
    /// (`market::live::extend_live`).
    pub(super) fn extend_live(
        &mut self,
        listing: Listing,
        base: Timeframe,
        symbol: &str,
        seen: &Kline,
    ) {
        let source = listing.source;
        for series in self.series.values_mut() {
            if series.instrument.source != source
                || listing
                    .plan(series.timeframe)
                    .is_none_or(|plan| plan.base() != base)
                || !source.same_id(&series.instrument.canonical_symbol(), symbol)
            {
                continue;
            }
            let mut candles = (*series.candles).clone();
            let grid = series.grid();
            if market::live::extend_live(grid, series.timeframe, &mut candles, seen).is_some()
                && series.set_candles(candles)
            {
                self.version += 1;
            }
        }
    }

    /// What the live feeds of `listing` should also stream: shown overlay markets, each with the
    /// timeframe it is shown on.
    pub(super) fn streamed(
        &self,
        listing: Listing,
    ) -> impl Iterator<Item = (Timeframe, VenueSymbol)> + '_ {
        let mut streamed: Vec<(Timeframe, VenueSymbol)> = self
            .series
            .values()
            .filter(|series| {
                series.instrument.listing() == listing && series.shown() && !series.is_unlisted()
            })
            .map(|series| (series.timeframe, series.instrument.venue_symbol()))
            .collect();
        // A stable order, so that a feed is not reconnected for the map's.
        streamed.sort_by(|a, b| {
            (a.1.as_str(), a.0.nominal_ms()).cmp(&(b.1.as_str(), b.0.nominal_ms()))
        });
        streamed.into_iter()
    }
}

impl super::ChartWorkspace {
    /// Once a frame: tells the hub which markets the charts' overlays name, takes in what has
    /// arrived and starts what is due.
    pub(super) fn tick_overlays(&mut self, ctx: &egui::Context) {
        let shared = self.shared_timeframe;
        for chart in &self.charts {
            if chart.is_market() {
                let first = chart.candles.first().map(|candle| candle.open_time);
                let cut = Cut {
                    timeframe: chart.timeframe_in(shared),
                    session: chart.shown_session,
                };
                self.overlay_hub
                    .sync_chart(chart.id, &chart.overlays, cut, first);
            }
        }
        self.overlay_hub.poll(ctx, Instant::now());
        // Hand each card what changed. Charts without overlays are skipped, and a chart whose
        // overlays and hub entries are as the card last saw them costs a comparison.
        let version = self.overlay_hub.version();
        for chart in &mut self.charts {
            if !chart.is_market()
                || (chart.overlays.is_empty() && chart.chart.overlay_list().is_empty())
            {
                continue;
            }
            if !chart
                .chart
                .overlays_stale(version, chart.source, &chart.symbol, &chart.overlays)
            {
                continue;
            }
            let main = InstrumentId::new(chart.source, chart.symbol.clone()).key();
            let feeds = chart
                .overlays
                .iter()
                .map(|overlay| {
                    let mut feed = self
                        .overlay_hub
                        .feed(
                            &overlay.instrument,
                            Cut {
                                timeframe: chart.timeframe_in(shared),
                                session: chart.shown_session,
                            },
                        )
                        .unwrap_or_else(|| OverlayFeed::empty(OverlayStatus::Queued));
                    if overlay.instrument.key() == main {
                        feed.status =
                            OverlayStatus::Blocked(tr!("Same market as the chart").into());
                    }
                    feed
                })
                .collect();
            chart.chart.set_overlays(
                chart.overlays.clone(),
                feeds,
                version,
                chart.source,
                &chart.symbol,
            );
        }
    }
}

fn wants_older(series: &Series, timeframe: Timeframe, now: Instant) -> bool {
    let (Some(first), Some(wanted)) = (series.candles.first(), series.wanted_from()) else {
        return false;
    };
    !series.of_another_feed()
        && first.open_time > wanted.saturating_add(timeframe.nominal_ms())
        && series.load.older.should_request(
            crate::service::pages_back(series.instrument.source, timeframe),
            true,
            series.candles.len(),
            now,
        )
}

fn request_newest(
    series: &mut Series,
    backend: &Arc<dyn OverlayBackend>,
    timeframe: Timeframe,
    ctx: &egui::Context,
    now: Instant,
) {
    let InstrumentId { source, symbol } = &series.instrument;
    let market = series.venue_symbol();
    let count = market::history::refresh_count(
        *source,
        symbol,
        series.candles.len(),
        source.opening_candles(CANDLE_LIMIT),
    );
    let worker = backend.clone();
    series.load.ask(
        (*source, symbol),
        now,
        Notify::from(ctx),
        |job| backend.submit(*source, symbol, job),
        move || worker.klines(&market, timeframe, count),
    );
}

fn request_older(
    series: &mut Series,
    backend: &Arc<dyn OverlayBackend>,
    timeframe: Timeframe,
    ctx: &egui::Context,
) {
    let Some(end) = market::history::page_end(&series.candles) else {
        return;
    };
    let InstrumentId { source, symbol } = &series.instrument;
    let market = series.venue_symbol();
    let (worker, asked) = (backend.clone(), market.clone());
    series.load.ask_page(
        market,
        timeframe,
        Notify::from(ctx),
        |job| backend.submit_older(*source, symbol, job),
        move || worker.page(&asked, timeframe, end),
    );
}

fn receive_fetch(series: &mut Series, timeframe: Timeframe, now: Instant) -> bool {
    let source = series.instrument.source;
    let Some(answer) = series.load.take(source) else {
        return false;
    };
    let restates = source.restates_history(&series.instrument.symbol);
    match answer {
        Ok(fresh) => {
            let rewritten = series.load.is_rewritten();
            let grid = series.grid();
            // An overlay feeds no script, so a source that may rewrite replaces what is held.
            let candles = series.load.join(
                (source, &series.instrument.symbol),
                grid,
                timeframe,
                &series.candles,
                (fresh.candles, fresh.bars),
                restates,
            );
            if rewritten {
                series.load.older.rewritten();
            }
            series.set_candles(candles);
            series.status = OverlayStatus::Ready;
            series.retry_at = None;
        }
        // No candle of the source reaches this timeframe: asking again would change nothing, so
        // the overlay waits for another timeframe instead of being retried.
        Err(error) if error.is_unsupported_interval() => {
            series.status = OverlayStatus::Blocked(provider_message::message(&error).into());
            series.retry_at = None;
        }
        Err(error) => {
            // The user's data was cleared or replaced by nothing: what was drawn is gone.
            if restates && error.kind == ErrorKind::NoData {
                series.set_candles(Vec::new());
                series.load.forget_history();
            }
            series.status = OverlayStatus::Error(provider_message::message(&error).into());
            series.retry_at = Some(now + retry_after(source, &series.instrument.symbol));
        }
    }
    true
}

fn receive_older(series: &mut Series, now: Instant) -> bool {
    let (instrument, session, timeframe) = (&series.instrument, series.session, series.timeframe);
    let shown = || (instrument.venue_symbol().in_session(session), timeframe);
    match series.load.take_page(shown) {
        PageAnswer::NotYet => return false,
        PageAnswer::Outdated => {}
        PageAnswer::Arrived(Ok(page)) => {
            let mut candles = (*series.candles).clone();
            let added = market::history::prepend(&mut candles, page);
            series.load.older.arrived(added);
            if added > 0 {
                series.candles = Arc::new(candles);
                series.revision += 1;
            }
        }
        PageAnswer::Arrived(Err(_)) => series.load.older.failed(now),
    }
    true
}

#[cfg(test)]
mod tests;
