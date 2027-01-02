//! Minimal Pine runtime host: compiles a script and runs it over a series of bars, returning the
//! chart `VisualOutput` the renderer consumes. Input resolution and library imports are wired
//! incrementally; the session itself owns the per-bar state machine. `chart` keeps the scripts on a
//! chart running in the background, `batch` runs a list of scripts once each, and `subscription`
//! runs the alert subscriptions.

pub(crate) mod alert_market;
pub mod batch;
pub mod chart;
#[cfg(test)]
mod custom_tests;
pub mod declaration;
mod security_cache;
pub mod subscription;

use crate::clock::now_ms;
use crate::model::chart::session_choice;
use crate::model::chart::synthetic::ticker;
use crate::service::keychain::api_keys;
use crate::store::scripts::registry::LibraryRegistry;
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::retry::while_transient;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::{FoldPlan, Grid};
use degenview_market_core::market::venue;
use degenview_market_core::{Kline, Timeframe, VenueSymbol};
use degenview_pine::compiler;
use degenview_pine::compiler::program::{InputValue, SymbolInfo, VisualOutput};
use degenview_pine::runtime::session::{RunError, Session};
use degenview_pine::runtime::support::{
    ChartSpan, MAX_SERIES_CANDLES, SecurityDataProvider, SecurityKey, SeriesDepth,
};
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity, Limits};
use degenview_pine::time::bucket::timeframe_of;
pub use security_cache::SeriesHold;
use security_cache::{Reach, SeriesCache, is_finer};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

/// Fetches `request.security` series through the REST kline service, so a script can read a symbol
/// the chart does not carry. `candles` is blocking: it asks the source synchronously for what
/// [`SeriesCache`] does not hold, and the session keeps the answer. The series it reads stay in
/// the cache as long as its [`SeriesHold`] lives.
#[derive(Default)]
pub struct KlineSecurityDataProvider {
    hold: SeriesHold,
    backs_off: bool,
    /// The series whose last ask got nothing because their provider refused for asking too often,
    /// each with the refusal.
    unserved: Mutex<HashMap<SecurityKey, ProviderError>>,
}

thread_local! {
    /// The refusal for asking too often that left the series being served on this thread without
    /// candles.
    static REFUSED: RefCell<Option<ProviderError>> = const { RefCell::new(None) };
}

/// `answer`, a refusal for asking too often in it kept for the script's error.
fn noting_refusal(answer: Result<Vec<Kline>, ProviderError>) -> Result<Vec<Kline>, ProviderError> {
    if let Err(error) = &answer
        && error.is_rate_limited()
    {
        REFUSED.set(Some(error.clone()));
    }
    answer
}

/// A request of a series' candles, asked again after a failure that may pass.
fn asking(
    operation: impl FnMut() -> Result<Vec<Kline>, ProviderError>,
) -> Result<Vec<Kline>, ProviderError> {
    noting_refusal(while_transient(&INTRABAR_RETRY_DELAYS, operation))
}

/// How long an intrabar fetch waits before asking again after a failure that may pass (a busy
/// provider, a dropped connection); the script waits for it, so the wait is short.
const INTRABAR_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(500), Duration::from_millis(1_500)];
static SECURITY_CACHE: LazyLock<SeriesCache> = LazyLock::new(SeriesCache::default);

impl KlineSecurityDataProvider {
    pub fn holding(hold: SeriesHold) -> Self {
        Self {
            hold,
            ..Self::default()
        }
    }

    pub(super) fn for_alert(hold: SeriesHold) -> Self {
        Self {
            hold,
            backs_off: true,
            ..Self::default()
        }
    }

    /// [`Self::fetched`], noting why `key` got nothing when its provider refused for asking too
    /// often.
    fn serve(&self, key: &SecurityKey, chart: Option<ChartSpan>) -> Option<Vec<Kline>> {
        REFUSED.set(None);
        let served = self.fetched(key, chart);
        // Another row that asked for the same series at once may have met the refusal: the host
        // is still paused.
        let refused = REFUSED
            .take()
            .or_else(|| served.is_none().then(|| refusal_now(key)).flatten());
        self.note_unserved(key, refused.filter(|_| served.is_none()));
        served
    }

    /// Keeps why `key`'s last ask got nothing. `None`, it was served or failed for another reason,
    /// forgets what an earlier ask met.
    fn note_unserved(&self, key: &SecurityKey, refused: Option<ProviderError>) {
        let mut unserved = lock(&self.unserved);
        match refused {
            Some(refusal) => unserved.insert(key.clone(), refusal),
            None => unserved.remove(key),
        };
    }

    /// The series `key` asks for, as far as the chart reaches: held from the last ask and extended,
    /// or fetched. A ticker construction is applied to the whole of it.
    fn fetched(&self, key: &SecurityKey, chart: Option<ChartSpan>) -> Option<Vec<Kline>> {
        let (plain, _) = ticker::split(&key.symbol);
        let timeframe = timeframe_of(key.interval)?;
        let market = resolve_symbol(plain)?.for_timeframe(timeframe);
        if market.source().reads_own_data(market.as_str()) {
            self.hold.note_own_data();
        }
        let chart = chart.map(|span| stamped_span(&market, timeframe, span));
        // Ticker modifiers transform the answer after retrieval. Alternate spellings and
        // constructions should share the venue candles they start with.
        let raw = raw_security_key(key, &market);
        let settle_ms = settle_ms_of(&raw.symbol);
        let reach = |held: &[Kline]| Self::reach(&raw, chart, held, fetch_older);
        let candles = SECURITY_CACHE
            .held_by(&self.hold)
            .backing_off(self.backs_off)
            .reaching(&reach)
            .folded(folds(&raw))
            .candles(
                &raw,
                chart,
                settle_ms,
                now_ms(),
                || Self::fetch(&raw, chart, None),
                |from| Self::fetch(&raw, chart, Some(from)),
            )?;
        Some(construct(&key.symbol, candles, now_ms()))
    }

    /// The source's candles for `key`: the whole series, or those from the one opening at `since`.
    fn fetch(
        key: &SecurityKey,
        chart: Option<ChartSpan>,
        since: Option<i64>,
    ) -> Option<Vec<Kline>> {
        match chart {
            Some(span) if is_finer(key, span.spacing_ms) => {
                intrabars_or_series(Self::intrabars(key, span, since), || {
                    Self::series(key, chart, since)
                })
            }
            _ => Self::series(key, chart, since),
        }
    }

    /// The series of finer bars over the chart's whole span or its newest `calc_bars_count` candles,
    /// or from the bucket opening at `since`.
    /// `Ok(None)` when there is nothing to build them from (the source has no candles that fold to
    /// the length, or none in the span); an error when the source has them and did not answer.
    fn intrabars(
        key: &SecurityKey,
        chart: ChartSpan,
        since: Option<i64>,
    ) -> Result<Option<Vec<Kline>>, ProviderError> {
        let Some(target) = timeframe_of(key.interval) else {
            return Ok(None);
        };
        let (plain, _) = ticker::split(&key.symbol);
        let Some(venue_symbol) = resolve_symbol(plain).map(|named| named.for_timeframe(target))
        else {
            return Ok(None);
        };
        // The candles the source itself has that `target` folds from, so a length it serves only
        // by folding (30 s on Gate.io, from its 10 s) is asked for in a length it can answer.
        let Some(plan) = venue_symbol.plan(target) else {
            return Ok(None);
        };
        let base_ms = plan.base().nominal_ms();
        let (start, max) = match (since, key.depth) {
            (Some(since), _) => {
                let start = intrabar_start(plan.grid(), target, since);
                let count = (chart.end_ms - start).max(0) / plan.base().shortest_ms().max(1) + 2;
                let max = usize::try_from(count).unwrap_or(MAX_SERIES_CANDLES);
                (start, max.min(MAX_SERIES_CANDLES))
            }
            (None, SeriesDepth::Chart) => (
                chart_intrabar_start(&plan, target, chart),
                MAX_SERIES_CANDLES,
            ),
            // The newest `count`, by count: one more bucket, whose fragment the fold drops.
            (None, SeriesDepth::Newest(count)) => {
                let per_target = usize::try_from(target.nominal_ms() / base_ms.max(1))
                    .unwrap_or(1)
                    .max(1);
                let max = count.saturating_add(1).saturating_mul(per_target);
                (0, max.min(MAX_SERIES_CANDLES))
            }
        };
        let candles = asking(|| {
            crate::service::fetch_candles(
                &degenview_market::venue::candles::CandleRequest::between(
                    &venue_symbol,
                    plan.base(),
                    start,
                    chart.end_ms,
                    max,
                ),
            )
        })?;
        if candles.is_empty() {
            return Ok(None);
        }
        Ok(Some(fold_intrabars(plan, candles)))
    }

    /// `held`, candles of `key`'s series as it was read for a chart that starts elsewhere, made into
    /// what this one reads: cut where it begins, or with the older candles, which `older` fetches,
    /// put before them. Only what a fetch of the whole series would give: never more than one
    /// request of the venue reaches, and not intrabars by count.
    fn reach(
        key: &SecurityKey,
        chart: Option<ChartSpan>,
        held: &[Kline],
        older: impl FnOnce(&Older) -> Result<Vec<Kline>, ProviderError>,
    ) -> Reach {
        let (Some(chart), Some(first)) = (chart, held.first()) else {
            return Reach::Whole;
        };
        let before_end =
            |candles: &[Kline]| candles.partition_point(|candle| candle.open_time < chart.end_ms);
        let count = before_end(held);
        let (plain, _) = ticker::split(&key.symbol);
        let (Some(named), Some(timeframe)) = (resolve_symbol(plain), timeframe_of(key.interval))
        else {
            return Reach::Whole;
        };
        let venue_symbol = named.for_timeframe(timeframe);
        if count == 0 {
            return Reach::Whole;
        }
        let fold = venue_symbol.plan(timeframe);
        let per_candle = fold.as_ref().map_or(1, |plan| plan.per_target());
        let limit = crate::service::request_reach(venue_symbol.source());
        // Whether one request reaches `candles` of the series, and the one a fold may drop.
        let fits = |candles: usize| {
            limit.is_none_or(|limit| candles.saturating_add(1).saturating_mul(per_candle) <= limit)
        };
        // Nothing held may be left: a chart with no finer candles in its span was given the
        // market's own newest ones (`intrabars_or_series`), which can all be older than where this
        // one begins. A fetch for it falls back the same way, so only a fetch answers it.
        let cut = |from: usize| {
            if from < count && fits(count - from) {
                Reach::Series(held[from..].to_vec())
            } else {
                Reach::Whole
            }
        };
        let intrabars = fold.filter(|_| is_finer(key, chart.spacing_ms));
        // The first candle held was the first of its answer, which where the request began can
        // shape (Yahoo gives that one less than its volume): the older request reaches over it,
        // and its copy is the one kept. Not one the chart ends inside of: the older request would
        // bring it whole, with what came after that end.
        let reread = first.close_time < chart.end_ms;
        let overlap = if reread {
            first.close_time + 1
        } else {
            first.open_time
        };
        // `expected`: how many candles the series would have with the older ones.
        let (wanted, plan, expected) = match intrabars {
            // Intrabars of the chart's whole span go by time.
            Some(plan) if key.depth == SeriesDepth::Chart => {
                let start = chart_intrabar_start(&plan, timeframe, chart);
                if first.open_time <= start {
                    return cut(held.partition_point(|candle| candle.open_time < start));
                }
                let missing = (first.open_time - start) / timeframe.shortest_ms().max(1);
                let expected = count.saturating_add(usize::try_from(missing).unwrap_or(usize::MAX));
                let wanted = Older {
                    symbol: venue_symbol,
                    timeframe: plan.base(),
                    span: start..overlap,
                    count: MAX_SERIES_CANDLES,
                };
                (wanted, Some(plan), expected)
            }
            // Intrabars by count are what the fold of so many base candles leaves, and a ticker
            // construction is seeded by the first: only the same fetch gives them.
            Some(_) => return Reach::Whole,
            // The series' own length: the newest so many.
            None => {
                let asked = series_count(key.depth, timeframe, Some(chart));
                if count >= asked {
                    return cut(count - asked);
                }
                let wanted = Older {
                    symbol: venue_symbol,
                    timeframe,
                    span: 0..overlap,
                    count: asked - count + usize::from(reread),
                };
                (wanted, None, asked)
            }
        };
        // Where one request ends is not known, or short of what the two would make: a fetch of the
        // whole series stops there by itself.
        if limit.is_none() || !fits(expected) {
            return Reach::Whole;
        }
        let mut candles = match older(&wanted) {
            Ok(candles) => match plan {
                Some(plan) => fold_intrabars(plan, candles),
                None => candles,
            },
            // The market's history, or what the source keeps of it, starts where the held one does.
            Err(error) if matches!(error.kind, ErrorKind::NoData | ErrorKind::NoOlderData) => {
                Vec::new()
            }
            Err(error) if error.is_transient() => return Reach::Failed,
            // The source does not serve older candles by themselves.
            Err(_) => return Reach::Whole,
        };
        candles.retain(|candle| candle.open_time < overlap);
        let read = candles.last().map(|candle| candle.open_time);
        let rest = held
            .iter()
            .filter(|candle| read.is_none_or(|read| candle.open_time > read));
        candles.extend(rest.cloned());
        if !fits(before_end(&candles)) {
            return Reach::Whole;
        }
        Reach::Series(candles)
    }

    /// The candles of the series' own length: by count, or from the one opening at `since`.
    fn series(
        key: &SecurityKey,
        chart: Option<ChartSpan>,
        since: Option<i64>,
    ) -> Option<Vec<Kline>> {
        // A `ticker.renko()` and its kin carry the construction with the symbol: the real candles
        // are fetched and the chart's own builders make the bars.
        let (plain, _) = ticker::split(&key.symbol);
        let timeframe = timeframe_of(key.interval)?;
        let venue_symbol = resolve_symbol(plain)?.for_timeframe(timeframe);
        let end_ms = chart.map_or_else(
            || venue_symbol.stamps_end_ms(timeframe, now_ms() + 1),
            |chart| chart.end_ms,
        );
        let (start_ms, count) = match since {
            Some(since) => (since, candles_between(timeframe, since, end_ms)),
            None => (0, series_count(key.depth, timeframe, chart)),
        };
        newest_before(&venue_symbol, timeframe, start_ms..end_ms, count)
    }
}

/// `chart` as far as it reaches into the stamps of `market`'s `timeframe` candles, which a request
/// and the cache both cut by: an intraday chart keeps the day that opened in the evening though it
/// is stamped after the chart's end, and not one that has not opened. A chart of days or longer
/// ends with a date, and the evening that opens the next one is not its to read.
fn stamped_span(market: &VenueSymbol, timeframe: Timeframe, chart: ChartSpan) -> ChartSpan {
    if chart.spacing_ms >= Timeframe::DAY_1.nominal_ms() {
        return chart;
    }
    ChartSpan {
        end_ms: market.stamps_end_ms(timeframe, chart.end_ms),
        ..chart
    }
}

fn raw_security_key(key: &SecurityKey, market: &VenueSymbol) -> SecurityKey {
    let symbol = format!("{}:{}", market.source().watchlist_slug(), market.as_str());
    SecurityKey {
        symbol: session_choice::encode(&symbol, market.session()),
        interval: key.interval,
        depth: key.depth,
    }
}

/// An upper bound on the candles of `timeframe` from the one opening at `start_ms` to `end_ms`.
fn candles_between(timeframe: Timeframe, start_ms: i64, end_ms: i64) -> usize {
    let count = (end_ms - start_ms).max(0) / timeframe.shortest_ms().max(1) + 2;
    usize::try_from(count)
        .unwrap_or(MAX_SERIES_CANDLES)
        .min(MAX_SERIES_CANDLES)
}

/// How many candles before the chart's first bar a series is asked for, so an expression has
/// history to warm up on.
const WARM_UP_CANDLES: usize = 300;
/// The fewest candles a series is asked for, however short the chart, so that a long average of a
/// higher timeframe has its history.
const DEFAULT_SERIES_CANDLES: usize = 500;

/// How many of the newest candles of `timeframe` to ask for: the `calc_bars_count` the script gave,
/// or enough to reach back past the chart's first bar. Counted on the shortest candle the timeframe
/// has, so a month, a weekend or a holiday never leaves the chart's older bars short.
fn series_count(depth: SeriesDepth, timeframe: Timeframe, chart: Option<ChartSpan>) -> usize {
    let count = match (depth, chart) {
        (SeriesDepth::Newest(count), _) => count,
        (SeriesDepth::Chart, Some(chart)) => {
            let span = (chart.end_ms - chart.start_ms).max(0);
            usize::try_from(span / timeframe.shortest_ms().max(1) + 1)
                .unwrap_or(usize::MAX)
                .saturating_add(WARM_UP_CANDLES)
                .max(DEFAULT_SERIES_CANDLES)
        }
        (SeriesDepth::Chart, None) => DEFAULT_SERIES_CANDLES,
    };
    count.clamp(1, MAX_SERIES_CANDLES)
}

/// The newest `count` candles of `timeframe` that open in `span`: by count through the
/// source's time range where it has one, else its newest candles. Fewer than `count` is the start
/// of the market's history or a cap of the source, not a failure.
fn newest_before(
    venue_symbol: &VenueSymbol,
    timeframe: Timeframe,
    span: std::ops::Range<i64>,
    count: usize,
) -> Option<Vec<Kline>> {
    ranged_or_newest(
        || {
            asking(|| {
                crate::service::fetch_candles(
                    &degenview_market::venue::candles::CandleRequest::between(
                        venue_symbol,
                        timeframe,
                        span.start,
                        span.end,
                        count,
                    ),
                )
            })
        },
        || {
            noting_refusal(crate::service::fetch_candles(
                &degenview_market::venue::candles::CandleRequest::latest(
                    venue_symbol,
                    timeframe,
                    count,
                ),
            ))
        },
    )
}

/// The candles `ranged` gives, or what `newest` does for a source that has no time range or holds
/// nothing in this one. A range that failed is not answered with the newest candles: they would
/// leave the chart's older bars without a value and no word of why.
fn ranged_or_newest(
    ranged: impl FnOnce() -> Result<Vec<Kline>, ProviderError>,
    newest: impl FnOnce() -> Result<Vec<Kline>, ProviderError>,
) -> Option<Vec<Kline>> {
    match ranged() {
        Ok(candles) if !candles.is_empty() => Some(candles),
        Ok(_) => newest().ok(),
        Err(error)
            if matches!(
                error.kind,
                ErrorKind::NoTimeRange | ErrorKind::NoData | ErrorKind::NoOlderData
            ) =>
        {
            newest().ok()
        }
        Err(_) => None,
    }
}

impl SecurityDataProvider for KlineSecurityDataProvider {
    fn grid(&self, symbol: &str) -> Grid {
        let (plain, _) = ticker::split(symbol);
        resolve_symbol(plain).map_or(Grid::Utc, |venue_symbol| venue_symbol.grid())
    }

    fn point_in_time(&self, symbol: &str) -> bool {
        let (plain, _) = ticker::split(symbol);
        resolve_symbol(plain)
            .is_some_and(|market| market.source().is_point_in_time(market.as_str()))
    }

    fn data_delay_ms(&self, symbol: &str) -> i64 {
        let (plain, _) = ticker::split(symbol);
        resolve_symbol(plain)
            .and_then(|market| {
                market
                    .source()
                    .bars_delay(market.as_str(), market.session())
            })
            .map_or(0, |delay| delay.as_millis() as i64)
    }

    fn candles(&self, key: &SecurityKey) -> Option<Vec<Kline>> {
        self.serve(key, None)
    }

    fn replay_started(&self) {
        self.hold.retire();
    }

    fn replay_finished(&self) {
        self.hold.settle();
    }

    fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
        self.serve(key, Some(chart))
    }

    fn unserved_reason(&self, key: &SecurityKey) -> Option<String> {
        // Worded when it is told: how long is left to wait is of that moment.
        lock(&self.unserved)
            .get(key)
            .map(crate::service::provider_message::message)
    }
}

/// The refusal for asking too often that the host of `key`'s market is pausing this address for.
fn refusal_now(key: &SecurityKey) -> Option<ProviderError> {
    let (plain, _) = ticker::split(&key.symbol);
    let listing = resolve_symbol(plain)?.listing();
    crate::service::rate_wait::pause_left(listing)?;
    Some(ProviderError::new(listing, ErrorKind::RateLimited))
}

/// Whether `key`'s candles are folded from finer ones of its venue.
fn folds(key: &SecurityKey) -> bool {
    let (plain, _) = ticker::split(&key.symbol);
    let (Some(named), Some(timeframe)) = (resolve_symbol(plain), timeframe_of(key.interval)) else {
        return false;
    };
    named
        .for_timeframe(timeframe)
        .plan(timeframe)
        .is_some_and(|plan| !plan.is_native())
}

/// Candles to be put before those held: the newest `count` that open in `span`.
#[derive(Debug, PartialEq)]
struct Older {
    symbol: VenueSymbol,
    timeframe: Timeframe,
    span: std::ops::Range<i64>,
    count: usize,
}

fn fetch_older(older: &Older) -> Result<Vec<Kline>, ProviderError> {
    asking(|| {
        crate::service::fetch_candles(&degenview_market::venue::candles::CandleRequest::between(
            &older.symbol,
            older.timeframe,
            older.span.start,
            older.span.end,
            older.count,
        ))
    })
}

/// Where the intrabars of `target` for the whole of `chart` start: its first bar, or as far back as
/// [`MAX_SERIES_CANDLES`] of the base candle reach.
fn chart_intrabar_start(plan: &FoldPlan, target: Timeframe, chart: ChartSpan) -> i64 {
    let base_ms = plan.base().nominal_ms();
    let start = chart
        .start_ms
        .max(chart.end_ms - base_ms * MAX_SERIES_CANDLES as i64);
    intrabar_start(plan.grid(), target, start)
}

/// Where the fetch of `target`'s intrabars starts: the opening of the bucket that holds `start_ms`.
/// The chart's first bar and the window `MAX_SERIES_CANDLES` allows do not sit on the target's
/// grid (a `59s` bucket opens 2 s before 02:00:00), so asking from them would make the first bucket
/// a fragment whenever the history reaches further back.
fn intrabar_start(grid: Grid, target: Timeframe, start_ms: i64) -> i64 {
    grid.bucket_start_ms(target, start_ms)
}

/// The target candles of `plan` from `candles`, base candles that start where the request did and
/// not necessarily where the market did (a history cap, the window). A first bucket the series
/// starts inside of is a fragment with its first seconds missing and stamped as a whole candle:
/// it is dropped. A native plan has nothing to fold.
fn fold_intrabars(plan: FoldPlan, candles: Vec<Kline>) -> Vec<Kline> {
    plan.fold(candles, true)
}

/// The intrabars when there are some. Nothing to build them from (`Ok(None)`): the source's own
/// series of that length, which is the best there is. The source has them and did not answer, even
/// asked again: nothing. Its newest candles of that length would leave every older bar without
/// intrabars and no word of why, and with no answer the run reports it and the next run asks again.
fn intrabars_or_series(
    intrabars: Result<Option<Vec<Kline>>, ProviderError>,
    series: impl FnOnce() -> Option<Vec<Kline>>,
) -> Option<Vec<Kline>> {
    match intrabars {
        Ok(Some(intrabars)) => Some(intrabars),
        Ok(None) => series(),
        Err(_) => None,
    }
}

/// How long after a candle of `symbol` closes by the clock it may still change: what its source
/// takes to be done with a candle, on top of what a late market's data is behind by.
fn settle_ms_of(symbol: &str) -> Option<i64> {
    let (plain, _) = ticker::split(symbol);
    let market = resolve_symbol(plain)?;
    let late = market
        .source()
        .bars_delay(market.as_str(), market.session())
        .map_or(0, |delay| delay.as_millis() as i64);
    Some(market.source().settle_delay_ms()? + late)
}

/// The bars the construction `symbol` carries builds from the real `candles`, or the candles
/// themselves for a plain ticker. The last candle is forming until its own market's data is past
/// it, which for a late market is after the clock is.
fn construct(symbol: &str, candles: Vec<Kline>, now_ms: i64) -> Vec<Kline> {
    let (plain, modifier) = ticker::split(symbol);
    let Some(modifier) = modifier else {
        return candles;
    };
    let market_ms = resolve_symbol(plain).map_or(now_ms, |market| {
        market
            .source()
            .market_time_ms(market.as_str(), market.session(), now_ms)
    });
    ticker::apply(&modifier, &candles, market_ms)
}

/// The market a symbol of a script names: `SOURCE:SYMBOL` is that source's (every provider's
/// prefix and the US exchanges', as the watchlists and the symbol picker read them: Alpaca's with
/// keys saved, else Yahoo Finance's), and a bare symbol is read by `market::venue::bare` (a
/// crypto market cap, a well-known US share, else Binance's, the chart's default source). A
/// session the ticker names ([`session_choice`]) is carried with the market.
fn resolve_symbol(symbol: &str) -> Option<VenueSymbol> {
    let (symbol, session) = session_choice::split(symbol);
    let (source, rest) = venue::resolve(symbol, api_keys::stock_source_looked_up())?;
    Some(VenueSymbol::new(source, &rest).in_session(session))
}

/// Compiles `source` and runs it once over every bar (historical phase) with the user's input
/// overrides (by input id; anything absent runs at its default). Returns the chart output and the
/// runtime failure that stopped the run early, if any: the output is whatever the script had drawn
/// up to that bar, and empty for a script with syntax/type errors. `import`s resolve against the
/// Pine Studio's library scripts.
#[cfg(test)]
pub fn run_script_checked(
    source: &str,
    bars: &[Kline],
    symbol: &SymbolInfo,
    inputs: &HashMap<String, InputValue>,
) -> (VisualOutput, Option<Diagnostic>) {
    let hold = SeriesHold::default();
    run_holding(source, bars, symbol, inputs, None, hold)
}

/// The run itself, reading `request.*` series through `hold`. `visible_range` is the chart's first
/// and last visible bar opening times; the chart host reruns a script that reads
/// `chart.left_visible_bar_time` or `chart.right_visible_bar_time` when it changes.
fn run_holding(
    source: &str,
    bars: &[Kline],
    symbol: &SymbolInfo,
    inputs: &HashMap<String, InputValue>,
    visible_range: Option<(i64, i64)>,
    hold: SeriesHold,
) -> (VisualOutput, Option<Diagnostic>) {
    let program = compiler::compile(source, Limits::default(), &LibraryRegistry);
    if !program.is_valid() || program.statements.is_empty() {
        let failure = program
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
            .cloned();
        return (
            VisualOutput {
                overlay: false,
                bar_count: 0,
                ..Default::default()
            },
            failure,
        );
    }
    let mut session = Session::new(
        program,
        inputs.clone(),
        Limits::default(),
        None,
        symbol.clone(),
        Some(Box::new(KlineSecurityDataProvider::holding(hold))),
        visible_range,
    );
    // History loads the way the Swift controller does: the bar length and last bar index are
    // known from the first bar on, so `timeframe.*` and `barstate.islast` read correctly.
    let failure = match session.load_history(bars, None, None) {
        Err(RunError::Script(diagnostic)) => Some(diagnostic),
        Ok(_) | Err(RunError::Rejection) => None,
    };
    (session.output(), failure)
}

#[cfg(test)]
mod tests {
    use degenview_market_core::DataSource;

    #[test]
    fn a_refusal_for_asking_too_often_is_kept_for_the_scripts_error_and_nothing_else_is() {
        use degenview_market::error::{ErrorKind, ProviderError};
        let limited = ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited);
        super::REFUSED.set(None);
        assert_eq!(
            super::noting_refusal(Err(limited.clone())),
            Err(limited.clone())
        );
        assert_eq!(super::REFUSED.take(), Some(limited));
        let unknown = ProviderError::new(DataSource::Bybit, ErrorKind::UnknownSymbol);
        assert_eq!(super::noting_refusal(Err(unknown.clone())), Err(unknown));
        assert_eq!(super::REFUSED.take(), None);
    }

    #[test]
    fn a_refusal_is_told_for_its_own_series_until_that_one_is_asked_again() {
        use super::{KlineSecurityDataProvider, SecurityDataProvider, SecurityKey, SeriesDepth};
        use degenview_market::error::{ErrorKind, ProviderError};
        let key = |interval| SecurityKey {
            symbol: "NOSUCHVENUE:THING".to_owned(),
            interval,
            depth: SeriesDepth::Chart,
        };
        let provider = KlineSecurityDataProvider::default();
        for interval in [60.0, 3_600.0] {
            let limited = ProviderError::new(DataSource::Bybit, ErrorKind::RateLimited);
            provider.note_unserved(&key(interval), Some(limited));
        }
        // Asked again, the hour's series fails for another reason: the symbol names no market.
        assert_eq!(provider.candles(&key(3_600.0)), None);
        assert_eq!(provider.unserved_reason(&key(3_600.0)), None);
        assert_eq!(
            provider.unserved_reason(&key(60.0)).as_deref(),
            Some("Rate limited by the provider")
        );
    }

    #[test]
    fn a_script_can_ask_for_a_yahoo_stock_by_its_slug() {
        // A ticker that names extended hours asks for them below a day, and not from a day up.
        let named = resolve_symbol("yahoo:MSFT@extended").unwrap();
        assert_eq!(named.grid(), Grid::UsExtended);
        assert_eq!(
            named.clone().for_timeframe(Timeframe::DAY_1),
            VenueSymbol::new(DataSource::Yahoo, "MSFT")
        );
        assert_eq!(
            resolve_symbol("BINANCE:BTCUSDT@extended"),
            Some(VenueSymbol::new(DataSource::Binance, "BTCUSDT"))
        );
        assert_eq!(
            resolve_symbol("yahoo:MSFT"),
            Some(VenueSymbol::new(DataSource::Yahoo, "MSFT"))
        );
        assert_eq!(
            resolve_symbol("ALPACA:MSFT"),
            Some(VenueSymbol::new(DataSource::Alpaca, "MSFT"))
        );
    }

    use super::*;

    #[test]
    fn every_sources_prefix_names_it_and_a_bare_symbol_is_binance() {
        for source in DataSource::ALL {
            let written = format!("{}:Abc", source.watchlist_slug().to_lowercase());
            assert_eq!(
                resolve_symbol(&written),
                Some(VenueSymbol::new(source, "Abc"))
            );
        }
        assert_eq!(resolve_symbol("NOWHERE:Abc"), None);
        assert_eq!(
            resolve_symbol("BTCUSDT"),
            Some(VenueSymbol::new(DataSource::Binance, "BTCUSDT"))
        );
    }

    #[test]
    fn a_late_markets_requested_candle_settles_its_delay_later() {
        let current = settle_ms_of("YAHOO:^GSPC").expect("settles");
        assert_eq!(settle_ms_of("YAHOO:^VIX"), Some(current + 15 * 60_000));
        assert_eq!(
            settle_ms_of("YAHOO:^VIX@renko(traditional,1,false,close)"),
            Some(current + 15 * 60_000)
        );
        assert_eq!(settle_ms_of("COINGECKO:bitcoin"), None);
    }

    /// A requested Renko of a late market builds no brick from the candle its data is still
    /// inside of, as the market's own chart does not.
    #[test]
    fn a_late_markets_constructed_request_waits_for_its_data() {
        const MINUTE: i64 = 60_000;
        let candles: Vec<Kline> = [10.0, 13.0]
            .into_iter()
            .enumerate()
            .map(|(index, close)| Kline {
                close,
                open: close,
                high: close,
                low: close,
                ..bar(index as i64 * MINUTE)
            })
            .map(|kline| Kline {
                close_time: kline.open_time + MINUTE - 1,
                ..kline
            })
            .collect();
        let renko = |symbol: &str| format!("{symbol}@renko(traditional,1,false,close)");
        // Five minutes after the last candle closed by the clock.
        let now = 7 * MINUTE;
        let late = construct(&renko("YAHOO:^VIX"), candles.clone(), now);
        let current = construct(&renko("YAHOO:^GSPC"), candles.clone(), now);
        let forming = construct(&renko("YAHOO:^GSPC"), candles, MINUTE + 1);
        assert_eq!(late, forming);
        assert_ne!(late, current);
    }

    fn bar(open_time: i64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 999,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    const TWO_AM: i64 = 7_200_000;

    fn seconds(start: i64, count: i64) -> Vec<Kline> {
        (0..count).map(|index| bar(start + index * 1_000)).collect()
    }

    #[test]
    fn the_fetch_starts_where_the_target_bucket_that_holds_the_window_opens() {
        let fifty_nine = Timeframe::new(59, degenview_market_core::TimeUnit::Second).unwrap();
        // 7,200 s is 2 s into a bucket that opened at 7,198 s.
        assert_eq!(intrabar_start(Grid::Utc, fifty_nine, TWO_AM), 7_198_000);
        assert_eq!(intrabar_start(Grid::Utc, fifty_nine, 7_198_000), 7_198_000);
    }

    #[test]
    fn a_history_that_starts_inside_a_bucket_loses_that_fragment_not_its_first_seconds() {
        let fifty_nine = Timeframe::new(59, degenview_market_core::TimeUnit::Second).unwrap();
        let plan = DataSource::Okx.plan(fifty_nine).unwrap();
        // OKX's 1 s history begins at 02:00:00, 2 s after the bucket that holds it opened.
        let folded = fold_intrabars(plan, seconds(TWO_AM, 200));
        assert_eq!(folded[0].open_time, 7_257_000, "the first whole bucket");
        assert!(folded.iter().all(|candle| candle.open_time >= 7_257_000));
        // From the start of its bucket the first one is whole and stays.
        let whole = fold_intrabars(plan, seconds(7_198_000, 200));
        assert_eq!(whole[0].open_time, 7_198_000);
    }

    #[test]
    fn a_source_with_the_length_itself_has_nothing_to_fold() {
        let plan = DataSource::Okx.plan(Timeframe::MINUTE_1).unwrap();
        let minutes: Vec<Kline> = (0..5).map(|index| bar(TWO_AM + index * 60_000)).collect();
        assert_eq!(fold_intrabars(plan, minutes.clone()), minutes);
    }

    #[test]
    fn intrabars_that_arrived_are_used_without_asking_for_the_series() {
        let got = intrabars_or_series(Ok(Some(vec![bar(0)])), || {
            panic!("the series is not asked for")
        });
        assert_eq!(got.map(|bars| bars.len()), Some(1));
    }

    #[test]
    fn a_source_with_nothing_to_build_them_from_gives_its_own_series() {
        let got = intrabars_or_series(Ok(None), || Some(vec![bar(0), bar(1_000)]));
        assert_eq!(got.map(|bars| bars.len()), Some(2));
    }

    #[test]
    fn a_source_that_did_not_answer_gives_nothing_not_its_newest_candles() {
        let failed = ProviderError::http(
            degenview_market_core::DataSource::Binance,
            degenview_market::ports::http::Error::Status(503),
        );
        let got = intrabars_or_series(Err(failed), || panic!("the series is not asked for"));
        assert_eq!(got, None);
    }

    /// A run at the script's default inputs.
    fn run_script(source: &str, bars: &[Kline], symbol: &SymbolInfo) -> VisualOutput {
        run_script_checked(source, bars, symbol, &HashMap::new()).0
    }

    fn bars() -> Vec<Kline> {
        (0..5)
            .map(|i| Kline {
                open_time: i as i64 * 3_600_000,
                close_time: (i as i64 + 1) * 3_600_000,
                open: 100.0 + i as f64,
                high: 105.0 + i as f64,
                low: 95.0 + i as f64,
                close: 102.0 + i as f64,
                volume: 1_000.0,
            })
            .collect()
    }

    fn candle(open_time: i64) -> Kline {
        Kline {
            open_time,
            close_time: open_time + 3_599_999,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 1.0,
        }
    }

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;

    fn span(first: i64, last: i64) -> Option<ChartSpan> {
        Some(ChartSpan {
            start_ms: first,
            end_ms: last,
            spacing_ms: HOUR,
        })
    }

    #[test]
    fn a_series_reaches_back_past_the_charts_first_bar() {
        let chart = span(1_000 * HOUR, 3_000 * HOUR);
        // 2,000 hourly candles open in the span, one more for the one that holds its end, and the
        // warm-up before the first bar.
        assert_eq!(
            series_count(SeriesDepth::Chart, Timeframe::HOUR_1, chart),
            2_000 + 1 + WARM_UP_CANDLES
        );
        assert_eq!(
            series_count(SeriesDepth::Chart, Timeframe::HOUR_1, None),
            500
        );
        // A short chart still asks for enough history for a long average of the timeframe.
        assert_eq!(
            series_count(SeriesDepth::Chart, Timeframe::DAY_1, span(0, 20 * DAY)),
            500
        );
    }

    #[test]
    fn a_count_never_comes_from_the_length_of_a_month() {
        // A year of chart: months are 28 days at the shortest, so 14 of them are never too few
        // (12 or 13 open in it), however the calendar falls.
        let chart = span(0, 365 * DAY);
        let months = series_count(SeriesDepth::Chart, Timeframe::MONTH_1, chart);
        assert_eq!(months, DEFAULT_SERIES_CANDLES);
        // Weekday-only days still number at most one per day.
        let days = series_count(SeriesDepth::Chart, Timeframe::DAY_1, chart);
        assert_eq!(days, 365 + 1 + WARM_UP_CANDLES);
    }

    #[test]
    fn calc_bars_count_is_the_count_and_a_series_has_a_ceiling() {
        let chart = span(1_000 * HOUR, 3_000 * HOUR);
        assert_eq!(
            series_count(SeriesDepth::Newest(50), Timeframe::HOUR_1, chart),
            50
        );
        assert_eq!(
            series_count(
                SeriesDepth::Newest(MAX_SERIES_CANDLES),
                Timeframe::MONTH_1,
                chart
            ),
            MAX_SERIES_CANDLES
        );
        let long = span(0, 100_000 * HOUR);
        assert_eq!(
            series_count(SeriesDepth::Chart, Timeframe::MINUTE_1, long),
            MAX_SERIES_CANDLES
        );
    }

    fn refusal(kind: ErrorKind) -> ProviderError {
        ProviderError::new(DataSource::Binance, kind)
    }

    #[test]
    fn a_source_that_serves_the_range_is_asked_for_nothing_else() {
        let served = ranged_or_newest(
            || Ok(vec![candle(0)]),
            || panic!("the newest candles are not needed"),
        );
        assert_eq!(served, Some(vec![candle(0)]));
    }

    #[test]
    fn a_source_without_a_range_or_with_nothing_in_it_gives_its_newest_candles() {
        let newest = || Ok(vec![candle(5 * HOUR)]);
        let expected = Some(vec![candle(5 * HOUR)]);
        for kind in [ErrorKind::NoTimeRange, ErrorKind::NoData] {
            assert_eq!(ranged_or_newest(|| Err(refusal(kind)), newest), expected);
        }
        assert_eq!(ranged_or_newest(|| Ok(Vec::new()), newest), expected);
    }

    #[test]
    fn a_range_that_failed_is_not_answered_with_the_newest_candles() {
        for kind in [ErrorKind::RateLimited, ErrorKind::Interrupted] {
            let answer = ranged_or_newest(
                || Err(refusal(kind)),
                || panic!("older bars would be left empty without a word"),
            );
            assert_eq!(answer, None);
        }
    }

    #[test]
    fn a_run_that_asks_for_own_data_is_marked_and_so_is_the_one_after_it() {
        let hold = SeriesHold::default();
        let provider = KlineSecurityDataProvider::holding(hold.clone());
        let ask = |symbol: &str| {
            provider.candles(&SecurityKey {
                symbol: symbol.to_owned(),
                ..series_key(86_400.0, SeriesDepth::Newest(1))
            })
        };
        assert!(!hold.read_own_data());
        // Asked for is enough: the series need not exist yet.
        let _ = ask("CUSTOM:NOT_THERE");
        assert!(hold.read_own_data());
        assert!(hold.succeeding().read_own_data());
        hold.retire();
        assert!(hold.read_own_data());
    }

    fn series_key(seconds: f64, depth: SeriesDepth) -> SecurityKey {
        SecurityKey {
            symbol: "BINANCE:ETHUSDT".to_owned(),
            interval: seconds,
            depth,
        }
    }

    /// `count` candles of `length` ms, the first opening at `start`.
    fn held(start: i64, length: i64, count: i64) -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                close_time: start + (index + 1) * length - 1,
                ..candle(start + index * length)
            })
            .collect()
    }

    /// A chart of minute bars from `start` to `end`.
    fn minutes(start: i64, end: i64) -> Option<ChartSpan> {
        Some(ChartSpan {
            start_ms: start,
            end_ms: end,
            spacing_ms: 60_000,
        })
    }

    fn no_older(_: &Older) -> Result<Vec<Kline>, ProviderError> {
        panic!("older candles were fetched")
    }

    fn opens(reach: Reach) -> (i64, i64, usize) {
        let Reach::Series(candles) = reach else {
            panic!("no series: {reach:?}");
        };
        let first = candles.first().expect("candles").open_time;
        let last = candles.last().expect("candles").open_time;
        (first, last, candles.len())
    }

    /// A page of older minute bars does not change which 500 hourly candles the chart reads, so
    /// nothing is asked of the source.
    #[test]
    fn a_chart_that_pages_in_older_bars_keeps_the_higher_series_it_holds() {
        let hourly = held(0, HOUR, 600);
        let key = series_key(3_600.0, SeriesDepth::Chart);
        let end = 600 * HOUR;
        for start in [end - HOUR * 10, end - HOUR * 100] {
            let reach =
                KlineSecurityDataProvider::reach(&key, minutes(start, end), &hourly, no_older);
            assert_eq!(opens(reach), (100 * HOUR, 599 * HOUR, 500));
        }
    }

    #[test]
    fn a_series_that_reaches_too_little_gets_only_the_older_candles() {
        let hourly = held(1_000 * HOUR, HOUR, 500);
        let key = series_key(3_600.0, SeriesDepth::Chart);
        let chart = minutes(800 * HOUR, 1_500 * HOUR);
        // 700 hours of chart, the one that holds its end and the warm-up.
        let wanted = 701 + WARM_UP_CANDLES;
        let reach = KlineSecurityDataProvider::reach(&key, chart, &hourly, |older| {
            assert_eq!(older.span, 0..1_001 * HOUR);
            assert_eq!(older.count, wanted - 500 + 1);
            // The newest of them is the first the held series has.
            let count = i64::try_from(older.count).unwrap();
            Ok(held((1_001 - count) * HOUR, HOUR, count))
        });
        let first = (1_000 - (wanted as i64 - 500)) * HOUR;
        assert_eq!(opens(reach), (first, 1_499 * HOUR, wanted));
    }

    /// A venue can shape the first candle of an answer by where its request began (Yahoo gives it
    /// less than its volume), so the held one is not left in the middle of a longer series.
    #[test]
    fn the_first_candle_held_is_read_again_with_the_older_ones() {
        let key = series_key(3_600.0, SeriesDepth::Chart);
        let mut hourly = held(1_000 * HOUR, HOUR, 500);
        hourly[0].volume = 0.0;
        let chart = minutes(800 * HOUR, 1_500 * HOUR);
        let reach = KlineSecurityDataProvider::reach(&key, chart, &hourly, |older| {
            assert_eq!(older.span.end, 1_001 * HOUR);
            Ok(held(500 * HOUR, HOUR, 501))
        });
        let Reach::Series(made) = reach else {
            panic!("no series: {reach:?}");
        };
        let at = made
            .iter()
            .position(|c| c.open_time == 1_000 * HOUR)
            .unwrap();
        assert_eq!(made[at].volume, held(0, HOUR, 1)[0].volume);
        assert!(
            made.windows(2)
                .all(|w| w[1].open_time - w[0].open_time == HOUR)
        );
        assert_eq!(made.last(), hourly.last());
    }

    /// A replay stopped inside the held series' first candle has it half formed: an older request
    /// reaching over it would bring the whole one, with what came after the replay's end.
    #[test]
    fn a_first_candle_the_chart_ends_inside_is_not_read_again() {
        let key = series_key(3_600.0, SeriesDepth::Chart);
        let half = held(1_000 * HOUR, HOUR, 1);
        let chart = minutes(800 * HOUR, 1_000 * HOUR + HOUR / 2);
        let reach = KlineSecurityDataProvider::reach(&key, chart, &half, |older| {
            assert_eq!(older.span.end, 1_000 * HOUR);
            let count = i64::try_from(older.count).unwrap();
            Ok(held((1_000 - count) * HOUR, HOUR, count))
        });
        let Reach::Series(made) = reach else {
            panic!("no series: {reach:?}");
        };
        assert_eq!(made.last(), half.last());
        // The one that holds the chart's end and the warm-up before it, as a fetch gives them.
        assert_eq!(made.len(), 201 + WARM_UP_CANDLES);
    }

    #[test]
    fn what_the_source_says_about_older_candles_decides_what_is_made() {
        let hourly = held(1_000 * HOUR, HOUR, 100);
        let key = series_key(3_600.0, SeriesDepth::Chart);
        let chart = minutes(1_000 * HOUR, 1_100 * HOUR);
        let answered = |kind: ErrorKind| {
            KlineSecurityDataProvider::reach(&key, chart, &hourly, |_| Err(refusal(kind)))
        };
        // The market's history starts here.
        assert_eq!(
            answered(ErrorKind::NoOlderData),
            Reach::Series(hourly.clone())
        );
        assert_eq!(answered(ErrorKind::NoData), Reach::Series(hourly.clone()));
        // Newest candles are all it gives, so the whole series it is.
        assert_eq!(answered(ErrorKind::NoTimeRange), Reach::Whole);
        assert_eq!(answered(ErrorKind::RateLimited), Reach::Failed);
    }

    #[test]
    fn intrabars_of_the_chart_follow_where_it_starts() {
        const MINUTE: i64 = 60_000;
        let key = series_key(60.0, SeriesDepth::Chart);
        let minutely = held(10 * HOUR, MINUTE, 120);
        let hours = |start| span(start, 12 * HOUR);
        // Starting later: cut.
        let reach = KlineSecurityDataProvider::reach(&key, hours(11 * HOUR), &minutely, no_older);
        assert_eq!(opens(reach), (11 * HOUR, 12 * HOUR - MINUTE, 60));
        // Starting earlier: only what lies before is fetched.
        let reach = KlineSecurityDataProvider::reach(&key, hours(9 * HOUR), &minutely, |older| {
            assert_eq!(older.span, 9 * HOUR..10 * HOUR + MINUTE);
            assert_eq!(older.timeframe, Timeframe::MINUTE_1);
            Ok(held(9 * HOUR, MINUTE, 60))
        });
        assert_eq!(opens(reach), (9 * HOUR, 12 * HOUR - MINUTE, 180));
    }

    /// A Heikin Ashi of two five-minute intrabars is seeded by the third the fetch brings.
    /// A thinly traded market with nothing finer in a chart's span gives that chart its own newest
    /// candles instead, all of them older. Cutting those where another chart begins left it none.
    #[test]
    fn held_candles_that_all_open_before_the_chart_are_not_cut_to_nothing() {
        let key = series_key(60.0, SeriesDepth::Chart);
        let older = held(0, 60_000, 25);
        let chart = Some(ChartSpan {
            start_ms: 1_000 * HOUR,
            end_ms: 1_100 * HOUR,
            spacing_ms: 900_000,
        });
        let reach = KlineSecurityDataProvider::reach(&key, chart, &older, no_older);
        assert_eq!(reach, Reach::Whole);
    }

    #[test]
    fn intrabars_by_count_are_never_made_of_held_ones() {
        const FIVE: i64 = 5 * 60_000;
        let key = series_key(300.0, SeriesDepth::Newest(2));
        let chart = span(0, 10 * HOUR);
        let reach = KlineSecurityDataProvider::reach(&key, chart, &held(0, FIVE, 120), no_older);
        assert_eq!(reach, Reach::Whole);
    }

    /// OKX reaches 36,000 candles back: a cache that put two requests together would give a
    /// script bars it loses when the same chart is opened again.
    #[test]
    fn nothing_is_made_longer_than_one_request_of_the_venue_gives() {
        const SECOND: i64 = 1_000;
        let key = SecurityKey {
            symbol: "OKX:ETH-USDT".to_owned(),
            ..series_key(1.0, SeriesDepth::Chart)
        };
        let end = 100_000 * SECOND;
        let newest = held(end - 35_000 * SECOND, SECOND, 35_000);
        let longer = minutes(end - 60_000 * SECOND, end);
        let reach = KlineSecurityDataProvider::reach(&key, longer, &newest, no_older);
        assert_eq!(reach, Reach::Whole);
        // Nor cut from one that grew past it.
        let grown = held(end - 40_000 * SECOND, SECOND, 40_000);
        let nearly = minutes(end - 39_000 * SECOND, end);
        let reach = KlineSecurityDataProvider::reach(&key, nearly, &grown, no_older);
        assert_eq!(reach, Reach::Whole);
    }

    /// Kraken serves its newest candles only, how many is not for the app to say. Yahoo answers an
    /// intraday range that ends before a split with the prices from before it, so older candles
    /// asked for by themselves need not fit the held ones.
    #[test]
    fn nothing_is_put_before_candles_of_a_venue_with_no_known_reach() {
        for symbol in ["KRAKEN:ETH/USD", "YAHOO:AAPL"] {
            let key = SecurityKey {
                symbol: symbol.to_owned(),
                ..series_key(3_600.0, SeriesDepth::Chart)
            };
            let hourly = held(1_000 * HOUR, HOUR, 600);
            // Fewer than held: cut.
            let chart = minutes(1_500 * HOUR, 1_600 * HOUR);
            let reach = KlineSecurityDataProvider::reach(&key, chart, &hourly, no_older);
            assert_eq!(opens(reach), (1_100 * HOUR, 1_599 * HOUR, 500), "{symbol}");
            // More: fetched whole.
            let chart = minutes(800 * HOUR, 1_600 * HOUR);
            let reach = KlineSecurityDataProvider::reach(&key, chart, &hourly, no_older);
            assert_eq!(reach, Reach::Whole, "{symbol}");
        }
    }

    /// Alpaca follows its page tokens and Bitvavo pages past a short answer, so a request of
    /// either reaches as far as it counts and older candles can be put before held ones.
    #[test]
    fn venues_that_page_to_the_count_get_only_the_older_candles() {
        for symbol in ["ALPACA:AAPL", "BITVAVO:ETH-EUR"] {
            let key = SecurityKey {
                symbol: symbol.to_owned(),
                ..series_key(3_600.0, SeriesDepth::Chart)
            };
            let hourly = held(1_000 * HOUR, HOUR, 500);
            let chart = minutes(800 * HOUR, 1_500 * HOUR);
            let reach = KlineSecurityDataProvider::reach(&key, chart, &hourly, |older| {
                assert_eq!(older.span, 0..1_001 * HOUR, "{symbol}");
                let count = i64::try_from(older.count).unwrap();
                Ok(held((1_001 - count) * HOUR, HOUR, count))
            });
            let wanted = 701 + WARM_UP_CANDLES;
            assert_eq!(opens(reach).2, wanted, "{symbol}");
        }
    }

    #[test]
    fn compilation_failure_is_reported_as_a_failed_run() {
        let (output, failure) = run_script_checked(
            "//@version=6\nindicator(\"Broken\")\nplot(close",
            &bars(),
            &SymbolInfo::default(),
            &HashMap::new(),
        );

        assert_eq!(output.bar_count, 0);
        let failure = failure.expect("invalid source must not look like a successful empty run");
        assert_eq!(failure.severity, DiagnosticSeverity::Error);
    }

    #[test]
    fn checked_run_exposes_the_chart_visible_range() {
        let (output, failure) = run_holding(
            "//@version=6\nindicator(\"Visible\")\nplot(chart.left_visible_bar_time)\nplot(chart.right_visible_bar_time)",
            &bars(),
            &SymbolInfo::default(),
            &HashMap::new(),
            Some((3_600_000, 10_800_000)),
            SeriesHold::default(),
        );

        assert!(failure.is_none());
        assert_eq!(output.plots[0].values.last(), Some(&Some(3_600_000.0)));
        assert_eq!(output.plots[1].values.last(), Some(&Some(10_800_000.0)));
    }

    #[test]
    fn the_bar_length_is_known_from_the_first_bar() {
        // On bar 0 `timeframe.period` used to read "0S", which `request.security` rejected.
        let source = "//@version=6\nindicator(\"T\")\n\
            higher = input.string(\"D\", \"Higher\", options = [\"60\", \"D\"])\n\
            usable = timeframe.in_seconds(higher) >= timeframe.in_seconds()\n\
            tf = usable ? higher : timeframe.period\n\
            plot(request.security(syminfo.tickerid, tf, ta.ema(close, 3)))";
        let (output, failure) =
            run_script_checked(source, &bars(), &SymbolInfo::default(), &HashMap::new());
        assert!(failure.is_none(), "{:?}", failure.map(|d| d.message));
        assert_eq!(output.plots.len(), 1);
    }

    #[test]
    fn a_strategy_that_reads_its_position_places_and_closes_trades() {
        // `strategy.exit` is placed only while `strategy.position_size > 0`, which read as na.
        let source = "//@version=6\nstrategy(\"T\")\n\
            if bar_index % 20 == 0\n    strategy.entry(\"L\", strategy.long)\n\
            if strategy.position_size > 0\n    \
            strategy.exit(\"X\", \"L\", stop = strategy.position_avg_price - 1, \
            limit = strategy.position_avg_price + 0.5)";
        let many: Vec<Kline> = (0..100)
            .map(|i| Kline {
                open_time: i as i64 * 3_600_000,
                close_time: (i as i64 + 1) * 3_600_000,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect();
        let (output, failure) =
            run_script_checked(source, &many, &SymbolInfo::default(), &HashMap::new());
        assert!(failure.is_none());
        let report = output.strategy.expect("a strategy report");
        assert!(report.trades.len() >= 4, "{} trades", report.trades.len());
    }

    #[test]
    fn mintick_is_inferred_from_low_priced_bars() {
        // Four-decimal prices infer a 0.0001 tick, not the 0.01 default.
        let low_bars: Vec<Kline> = (0..3)
            .map(|i| Kline {
                open_time: i as i64 * 3_600_000,
                close_time: (i as i64 + 1) * 3_600_000,
                open: 0.0001 + i as f64 * 0.0001,
                high: 0.0002 + i as f64 * 0.0001,
                low: 0.0001,
                close: 0.0001 + i as f64 * 0.0001,
                volume: 1_000.0,
            })
            .collect();
        let source = "//@version=6\nindicator(\"T\")\nplot(syminfo.mintick)";
        let output = run_script(source, &low_bars, &SymbolInfo::default());
        let last = output.plots[0].values.last().copied().flatten();
        assert_eq!(last, Some(0.0001));
    }

    #[test]
    fn security_symbols_resolve_to_a_source() {
        assert_eq!(
            resolve_symbol("ETHUSDT"),
            Some(VenueSymbol::new(DataSource::Binance, "ETHUSDT"))
        );
        assert_eq!(
            resolve_symbol("BINANCE:ETHUSDT"),
            Some(VenueSymbol::new(DataSource::Binance, "ETHUSDT"))
        );
        assert_eq!(
            resolve_symbol("COINBASE:BTC-USD"),
            Some(VenueSymbol::new(DataSource::Coinbase, "BTC-USD"))
        );
        assert_eq!(resolve_symbol("NOPE:ETHUSDT"), None);
        // As a script copied from TradingView writes it.
        assert_eq!(
            resolve_symbol("COINBASE:BTCUSD"),
            Some(VenueSymbol::new(DataSource::Coinbase, "BTC-USD"))
        );
    }

    #[test]
    fn security_symbols_name_the_crypto_market_caps_and_every_exchange_the_picker_reads() {
        for (symbol, expected) in [
            ("CRYPTOCAP:TOTAL3", "TOTAL3"),
            ("cryptocap:TOTAL", "TOTAL"),
            ("TOTAL", "TOTAL"),
            ("btc.d", "BTC.D"),
        ] {
            let market = resolve_symbol(symbol).expect(symbol);
            assert_eq!(market.source(), DataSource::CryptoCap, "{symbol}");
            assert_eq!(
                market.source().display_symbol(market.as_str()),
                expected,
                "{symbol}: the venue names the market"
            );
        }
        // A script may name a US exchange, as a watchlist does: Alpaca's with a key, else
        // Yahoo Finance's, which needs none.
        let stores = crate::service::keychain::shared_stores::SharedStores::take();
        assert_eq!(
            resolve_symbol("NASDAQ:AAPL"),
            Some(VenueSymbol::new(DataSource::Yahoo, "AAPL"))
        );
        stores
            .alpaca()
            .save(&api_keys::AlpacaCredentials {
                key_id: "id".into(),
                secret_key: "secret".into(),
            })
            .unwrap();
        assert_eq!(
            resolve_symbol("NASDAQ:AAPL"),
            Some(VenueSymbol::new(DataSource::Alpaca, "AAPL"))
        );
        drop(stores);
        assert_eq!(
            resolve_symbol("KUCOIN:BTC-USDT"),
            Some(VenueSymbol::new(DataSource::KuCoin, "BTC-USDT"))
        );
        assert_eq!(resolve_symbol("POLONIEX:BTCUSDT"), None);
        assert_eq!(
            resolve_symbol("TOTALX"),
            Some(VenueSymbol::new(DataSource::Binance, "TOTALX"))
        );
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;

    #[test]
    fn the_providers_replays_are_its_holds() {
        let cache = SeriesCache::default();
        let hold = SeriesHold::default();
        let provider = KlineSecurityDataProvider::holding(hold.clone());
        cache.seed(&hold, "OKX:ETH-USDT");
        provider.replay_started();
        assert_eq!(cache.live(), 1);
        provider.replay_finished();
        assert_eq!(cache.live(), 0);
    }

    #[test]
    fn the_provider_says_which_grid_a_symbols_market_cuts() {
        let provider = KlineSecurityDataProvider::default();
        assert_eq!(provider.grid("ALPACA:AAPL"), Grid::UsEquities);
        assert_eq!(provider.grid("BINANCE:BTCUSDT"), Grid::Utc);
        assert_eq!(provider.grid("COINBASE:ETH-USD"), Grid::Utc);
        // A symbol that names no market the host knows is not a stock.
        assert_eq!(provider.grid("NOWHERE:XYZ"), Grid::Utc);
    }

    /// Yahoo dates a future's day at the UTC midnight an hour after its session opens (18:00 New
    /// York, 23:00 UTC in December): the candle is stamped after the end of the chart reading it.
    #[test]
    fn a_future_keeps_the_day_its_evening_session_opened() {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        // Tuesday 15 December 2026, 00:00 UTC.
        let tuesday = degenview_market_core::calendar::days_from_civil(2026, 12, 15) * DAY;
        let days: Vec<Kline> = [tuesday - DAY, tuesday]
            .map(|open_time| Kline {
                open_time,
                close_time: open_time + DAY - 1,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .to_vec();
        let key = SecurityKey {
            symbol: "YAHOO:ES=F".to_owned(),
            interval: 86_400.0,
            depth: SeriesDepth::Chart,
        };
        let market = resolve_symbol(&key.symbol).unwrap();
        // The newest day read by a chart of `spacing_ms` bars that ends at `end_ms`, and the end its
        // source is asked to.
        let read_by = |spacing_ms: i64, end_ms: i64| {
            let chart = ChartSpan {
                start_ms: tuesday - 9 * DAY,
                end_ms,
                spacing_ms,
            };
            let span = stamped_span(&market, Timeframe::DAY_1, chart);
            let hold = SeriesHold::default();
            let served = SeriesCache::default().held_by(&hold).candles(
                &key,
                Some(span),
                None,
                end_ms,
                || Some(days.clone()),
                |_| panic!("nothing is held"),
            );
            (served.unwrap().last().unwrap().open_time, span.end_ms)
        };
        let read = |end_ms: i64| read_by(HOUR, end_ms);
        // The bar before the break, and the one of the break: Tuesday has not opened.
        for end_ms in [tuesday - 2 * HOUR, tuesday - HOUR] {
            assert_eq!(read(end_ms), (tuesday - DAY, end_ms));
        }
        // The bars of the evening and of the small hours.
        assert_eq!(read(tuesday), (tuesday, tuesday + 1));
        assert_eq!(read(tuesday + HOUR), (tuesday, tuesday + HOUR));
        // A chart of days or weeks that ends at that midnight ends with Monday.
        for spacing_ms in [DAY, 7 * DAY] {
            assert_eq!(read_by(spacing_ms, tuesday), (tuesday - DAY, tuesday));
        }
        // Hours are stamped when they open.
        let chart = ChartSpan {
            start_ms: 0,
            end_ms: tuesday,
            spacing_ms: HOUR,
        };
        assert_eq!(stamped_span(&market, Timeframe::HOUR_1, chart), chart);
    }

    /// A daily chart stopped in the past (a bar replay) whose source holds the day after its last:
    /// that day opened the evening before the chart's end and is not given to the script.
    #[test]
    fn a_daily_chart_ending_in_the_past_reads_nothing_of_the_next_day() {
        const DAY: i64 = 86_400_000;
        let monday = degenview_market_core::calendar::days_from_civil(2026, 12, 14) * DAY;
        let day = |open_time: i64, close: f64| Kline {
            open_time,
            close_time: open_time + DAY - 1,
            open: close,
            high: close,
            low: close,
            close,
            volume: 1.0,
        };
        struct Days(Vec<Kline>);
        impl SecurityDataProvider for Days {
            fn candles(&self, _: &SecurityKey) -> Option<Vec<Kline>> {
                panic!("the chart's span is known")
            }
            fn candles_over(&self, key: &SecurityKey, chart: ChartSpan) -> Option<Vec<Kline>> {
                let market = resolve_symbol(&key.symbol)?;
                let end_ms = stamped_span(&market, timeframe_of(key.interval)?, chart).end_ms;
                let held = self.0.iter().filter(|day| day.open_time < end_ms);
                Some(held.cloned().collect())
            }
            fn grid(&self, symbol: &str) -> Grid {
                resolve_symbol(symbol).unwrap().grid()
            }
        }
        let source = "//@version=6\nindicator(\"T\")\n\
            plot(request.security(\"YAHOO:ES=F\", \"1D\", barstate.islast ? 1.0 : 0.0, lookahead = barmerge.lookahead_on))\n\
            plot(request.security(\"YAHOO:ES=F\", \"1D\", close, lookahead = barmerge.lookahead_on, calc_bars_count = 1))\n\
            plot(request.security(\"YAHOO:ES=F\", \"1D\", close, calc_bars_count = 1))\n";
        let program = compiler::compile(source, Limits::default(), &LibraryRegistry);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        let mut session = Session::new(
            program,
            HashMap::new(),
            Limits::default(),
            None,
            SymbolInfo::default(),
            Some(Box::new(Days(vec![
                day(monday, 14.0),
                day(monday + DAY, 15.0),
            ]))),
            None,
        );
        let chart = [day(monday - DAY, 1.0), day(monday, 1.0)];
        assert!(session.load_history(&chart, None, None).is_ok());
        let last: Vec<Option<f64>> = session
            .output()
            .plots
            .iter()
            .map(|plot| plot.values.last().copied().flatten())
            .collect();
        assert_eq!(last, [Some(1.0), Some(14.0), Some(14.0)]);
    }
}

#[cfg(test)]
mod call_site_tests {
    use super::*;

    fn bars(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|i| {
                let base = 100.0 + (i as f64 * 0.7).sin() * 10.0;
                Kline {
                    open_time: 1_700_000_000_000 + i as i64 * 86_400_000,
                    close_time: 1_700_000_000_000 + (i as i64 + 1) * 86_400_000 - 1,
                    open: base,
                    high: base + 2.0,
                    low: base - 2.0,
                    close: base + 0.5,
                    volume: 1000.0,
                }
            })
            .collect()
    }

    fn plots(source: &str) -> Vec<Vec<Option<f64>>> {
        let (output, failure) =
            run_script_checked(source, &bars(40), &SymbolInfo::default(), &HashMap::new());
        assert!(failure.is_none(), "{failure:?}");
        output.plots.into_iter().map(|p| p.values).collect()
    }

    #[test]
    fn two_ta_calls_in_one_script_keep_separate_history() {
        let found = plots(
            "//@version=6\nindicator(\"T\", overlay=true)\na = ta.sma(close, 3)\nb = ta.sma(close * 10, 3)\nplot(a)\nplot(b)\n",
        );
        let (a, b) = (&found[0], &found[1]);
        for index in 5..40 {
            let (x, y) = (a[index].unwrap(), b[index].unwrap());
            assert!((y - 10.0 * x).abs() < 1e-6, "bar {index}: {x} vs {y}");
        }
    }

    fn last_plot(source: &str, inputs: &HashMap<String, InputValue>) -> Option<f64> {
        let (output, failure) =
            run_script_checked(source, &bars(40), &SymbolInfo::default(), inputs);
        assert!(failure.is_none(), "{failure:?}");
        output.plots[0].values.last().copied().flatten()
    }

    #[test]
    fn input_calls_read_their_default_or_the_users_override() {
        let source = "//@version=6\nindicator(\"T\")\nlen = input.int(3, \"Length\")\nplot(ta.sma(close, len))\n";
        let default = last_plot(source, &HashMap::new()).expect("the default length computes");
        let mut overrides = HashMap::new();
        overrides.insert("len".to_owned(), InputValue::Int(10));
        let changed = last_plot(source, &overrides).expect("the override computes");
        assert!((default - changed).abs() > 1e-6, "{default} vs {changed}");
    }

    #[test]
    fn colour_and_source_inputs_resolve() {
        let colour = "//@version=6\nindicator(\"T\")\nc = input.color(color.teal, \"c\")\nplot(close, color = c)\n";
        let (output, _) =
            run_script_checked(colour, &bars(5), &SymbolInfo::default(), &HashMap::new());
        assert_eq!(
            output.plots[0].colors.last().copied().flatten(),
            Some(0x0089_7BFF)
        );
        let source = "//@version=6\nindicator(\"T\")\ns = input.source(close, \"s\")\nplot(s)\n";
        let mut overrides = HashMap::new();
        overrides.insert("s".to_owned(), InputValue::Source("open".into()));
        let open = last_plot(source, &overrides).unwrap();
        let close = last_plot(source, &HashMap::new()).unwrap();
        assert!(
            (close - open - 0.5).abs() < 1e-9,
            "close is open + 0.5 in the fixture"
        );
    }

    #[test]
    fn methods_on_a_collection_parameter_resolve() {
        let source = "//@version=6\nindicator(\"T\")\nadd(array<float> items, float v) =>\n    items.push(v)\n    items.size()\nvar array<float> xs = array.new<float>()\nplot(add(xs, close))\n";
        assert_eq!(last_plot(source, &HashMap::new()), Some(40.0));
    }

    #[test]
    fn cum_and_correlation_run_in_a_script() {
        let cum = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.cum(1))\n",
            &HashMap::new(),
        );
        assert_eq!(cum, Some(40.0), "one per bar over forty bars");
        let same = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.correlation(close, close * 2, 10))\n",
            &HashMap::new(),
        )
        .unwrap();
        assert!((same - 1.0).abs() < 1e-9, "{same}");
    }

    #[test]
    fn colour_components_gradients_fixnan_and_timeframe_strings_run() {
        let r = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(color.g(color.teal))\n",
            &HashMap::new(),
        );
        assert_eq!(r, Some(137.0));
        let t = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(color.t(color.new(color.red, 40)))\n",
            &HashMap::new(),
        )
        .unwrap();
        assert!((t - 40.0).abs() < 0.5, "{t}");
        let fixed = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(fixnan(bar_index % 5 == 0 ? close : na))\n",
            &HashMap::new(),
        );
        assert!(fixed.is_some(), "the gaps are filled");
        let tf = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(str.length(timeframe.from_seconds(3600)))\n",
            &HashMap::new(),
        );
        assert_eq!(tf, Some(2.0), "\"60\"");
        let tr = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.tr(true))\n",
            &HashMap::new(),
        );
        assert!(tr.is_some());
        let blended = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(color.r(color.from_gradient(5, 0, 10, color.black, color.white)))\n",
            &HashMap::new(),
        );
        assert_eq!(blended, Some(128.0));
    }

    #[test]
    fn barssince_vwap_dmi_and_runtime_error_run_in_a_script() {
        let since = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.barssince(bar_index == 30))\n",
            &HashMap::new(),
        );
        let index = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(bar_index)\n",
            &HashMap::new(),
        );
        assert_eq!(index, Some(39.0), "the first of forty bars is bar 0");
        assert_eq!(since, Some(9.0), "bar 39 is nine bars after bar 30");
        let vwap = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.vwap(close))\n",
            &HashMap::new(),
        );
        assert!(
            vwap.is_some_and(|v| (90.0..=111.0).contains(&v)),
            "{vwap:?}"
        );
        let dmi = last_plot(
            "//@version=6\nindicator(\"T\")\n[p, m, a] = ta.dmi(5, 5)\nplot(a)\n",
            &HashMap::new(),
        );
        assert!(dmi.is_some_and(|v| (0.0..=100.0).contains(&v)), "{dmi:?}");
        let (_, failure) = run_script_checked(
            "//@version=6\nindicator(\"T\")\nif bar_index == 3\n    runtime.error(\"stop here\")\n",
            &bars(10),
            &SymbolInfo::default(),
            &HashMap::new(),
        );
        let failure = failure.expect("the script stops");
        assert_eq!(
            (failure.code.as_str(), failure.message.as_str()),
            ("PINE4030", "stop here")
        );
    }

    #[test]
    fn the_first_bar_is_bar_zero_and_isfirst() {
        let (output, failure) = run_script_checked(
            "//@version=6\nindicator(\"T\")\nplot(barstate.isfirst ? 1 : 0)\nplot(bar_index)\n",
            &bars(5),
            &SymbolInfo::default(),
            &HashMap::new(),
        );
        assert!(failure.is_none());
        assert_eq!(output.plots[0].values[0], Some(1.0));
        assert_eq!(output.plots[0].values[1], Some(0.0));
        assert_eq!(output.plots[1].values[0], Some(0.0));
        assert_eq!(output.bar_count, 5);
    }

    #[test]
    fn format_time_follows_the_pattern_and_zone() {
        let source = "//@version=6\nindicator(\"T\")\nplot(str.length(str.format_time(1700000000000, \"yyyy-MM-dd HH:mm\", \"UTC\")))\n";
        assert_eq!(last_plot(source, &HashMap::new()), Some(16.0));
        let hours = "//@version=6\nindicator(\"T\")\nplot(str.tonumber(str.format_time(1700000000000, \"HH\", \"UTC+3\")))\n";
        assert_eq!(
            last_plot(hours, &HashMap::new()),
            Some(1.0),
            "22:13 UTC is 01:13 at UTC+3"
        );
    }

    #[test]
    fn timeframe_in_seconds_and_change_run_in_a_script() {
        let secs = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(timeframe.in_seconds(\"60\"))\n",
            &HashMap::new(),
        );
        assert_eq!(secs, Some(3600.0));
        let bar = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(timeframe.in_seconds())\n",
            &HashMap::new(),
        );
        assert_eq!(bar, Some(86_400.0), "the fixture's bars are a day apart");
        let changes = last_plot(
            "//@version=6\nindicator(\"T\")\nplot(ta.cum(timeframe.change(\"1D\") ? 1 : 0))\n",
            &HashMap::new(),
        );
        assert_eq!(
            changes,
            Some(39.0),
            "every daily bar opens a new day but the first, which has no earlier call to compare with"
        );
    }
}
