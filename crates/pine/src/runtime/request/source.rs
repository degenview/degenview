//! The candles a run asks its provider for, and when it asks again.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::compiler::program::SymbolInfo;
use crate::runtime::session::Session;
use crate::runtime::support::{ChartSpan, SecurityDataProvider, SecurityKey};
use crate::runtime::types::BarFlags;
use crate::time;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// How old a series the provider gave may be before a realtime tick asks for it again: the host's
/// own cache answers a second ask inside its 30 s lifetime, so a shorter window would only repeat
/// what it holds.
const LIVE_REFRESH: Duration = Duration::from_secs(30);

/// How long the provider is left alone after it gave no series: one ask a window bounds what a
/// failing provider costs a live chart (each ask spends the host's retries).
const RETRY_AFTER: Duration = Duration::from_secs(15);

/// What the provider answered for one series, and when. A series it gave is a fact about the run
/// and is kept; one it did not give (a failed request, a provider out of reach) is only how things
/// stood at `asked`, so it is asked for again once [`SeriesSource::retry_after`] has passed, and
/// at once after a rebuild. Candles of none (`Some` of an empty list) is an answer, not a failure.
pub(crate) struct SeriesAnswer {
    pub(crate) candles: Option<Arc<Vec<Kline>>>,
    /// The open of the chart's last bar when `candles` were given: they hold nothing newer than
    /// that chart reached.
    reaches: Option<i64>,
    /// Whether the last ask got no answer; `candles` are then the ones kept from before, if any.
    failed: bool,
    asked: Instant,
    /// A tick of a chart bar still forming read `candles`, so the newest of them may be half
    /// formed: the bar's close asks again before it takes them into a request's history.
    read_live: bool,
}

/// What a request finds on the chart bar that asks for a series.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AskedOn {
    /// A historical bar, or one whose series is never refreshed.
    History,
    /// A tick of a realtime bar still forming.
    Tick,
    /// The close of a realtime bar.
    Close,
}

impl AskedOn {
    pub(super) fn bar(flags: &BarFlags) -> Self {
        match (flags.is_realtime, flags.is_confirmed) {
            (false, _) => Self::History,
            (true, false) => Self::Tick,
            (true, true) => Self::Close,
        }
    }
}

/// How far the chart reaches: its first and last bars by open time, and their length as the series
/// now running counts it.
#[derive(Clone, Copy)]
pub(super) struct ChartExtent {
    first: Option<i64>,
    last: Option<i64>,
    grid: Grid,
    bar_seconds: f64,
}

impl ChartExtent {
    fn bar_ms(&self) -> i64 {
        (self.bar_seconds * 1000.0).round() as i64
    }

    /// Where the chart whose last bar opens at `last` ends, exclusive as a provider's range is: the
    /// later of the bar's calendar end (a 31-day month closes a day after "open + 30 days": cut
    /// there the provider never sends that day's candle) and its open plus the chart's length (a
    /// stock's hourly bar opens at :30, off the UTC grid its bucket is cut on).
    fn end_at(&self, last: i64) -> i64 {
        time::bucket::bar_end(self.grid, last, self.bar_seconds).max(last + self.bar_ms())
    }

    /// Where the chart ends, `open_time` standing in for a last bar that is not known.
    pub(super) fn end_or_at(&self, open_time: i64) -> i64 {
        self.end_at(self.last.unwrap_or(open_time))
    }

    /// The time the provider is told the chart covers; None while that is not known.
    fn span(&self) -> Option<ChartSpan> {
        let (start_ms, last) = (self.first?, self.last?);
        (self.bar_seconds > 0.0).then(|| ChartSpan {
            start_ms,
            end_ms: self.end_at(last),
            // The spacing is the nominal length a request's timeframe is compared with.
            spacing_ms: self.bar_ms(),
        })
    }
}

/// The provider of the series the chart does not carry, and what it has answered in this run.
pub(crate) struct SeriesSource {
    provider: Option<Box<dyn SecurityDataProvider>>,
    answers: HashMap<SecurityKey, SeriesAnswer>,
    /// How long a series the provider did not give is not asked for again (see [`SeriesAnswer`]).
    pub(crate) retry_after: Duration,
    /// How old a series the provider gave may be before a realtime tick asks for it again, so a
    /// finer or foreign series learns of the candles that opened since.
    pub(crate) live_refresh: Duration,
}

/// What [`SeriesSource::candles`] gives: the candles, and how long the provider took.
struct Served {
    candles: Option<Arc<Vec<Kline>>>,
    /// None when the provider was not asked.
    waited: Option<Duration>,
}

impl SeriesSource {
    pub(super) fn new(provider: Option<Box<dyn SecurityDataProvider>>) -> Self {
        Self {
            provider,
            answers: HashMap::new(),
            retry_after: RETRY_AFTER,
            live_refresh: LIVE_REFRESH,
        }
    }

    /// Whether there is a provider to ask.
    pub(super) fn is_connected(&self) -> bool {
        self.provider.is_some()
    }

    /// The run goes back to before its first bar: what the provider could not give is asked for
    /// again, what it gave is kept.
    pub(super) fn forget_failures(&mut self) {
        self.answers.retain(|_, answer| answer.candles.is_some());
    }

    /// The history is loaded anew: every answer is dropped, and the provider told.
    pub(super) fn restart(&mut self) {
        self.answers.clear();
        if let Some(provider) = &self.provider {
            provider.replay_started();
        }
    }

    /// The replay is through ([`SecurityDataProvider::replay_finished`]).
    pub(crate) fn replay_finished(&self) {
        if let Some(provider) = &self.provider {
            provider.replay_finished();
        }
    }

    /// What is held for `key`, without asking.
    pub(crate) fn held(&self, key: &SecurityKey) -> Option<&SeriesAnswer> {
        self.answers.get(key)
    }

    /// Drops the answer for `key`, so the next ask reaches the provider.
    pub(crate) fn forget(&mut self, key: &SecurityKey) {
        self.answers.remove(key);
    }

    /// Why the last ask for `key` got nothing, where the provider says.
    pub(super) fn unserved_reason(&self, key: &SecurityKey) -> Option<String> {
        self.provider.as_ref()?.unserved_reason(key)
    }

    /// Where `symbol`'s market cuts its buckets: the chart's own, or the provider's say for another.
    pub(super) fn grid(&self, chart: &SymbolInfo, symbol: &str) -> Grid {
        if is_chart_series(chart, symbol) {
            return chart.grid;
        }
        self.provider
            .as_ref()
            .map_or(Grid::Utc, |provider| provider.grid(symbol))
    }

    /// How late `symbol`'s market is published: the chart's own, or the provider's say for another.
    pub(super) fn delay_ms(&self, chart: &SymbolInfo, symbol: &str) -> i64 {
        if is_chart_series(chart, symbol) {
            return chart.data_delay_ms;
        }
        self.provider
            .as_ref()
            .map_or(0, |provider| provider.data_delay_ms(symbol))
    }

    /// Whether `symbol`'s values are published after the times they describe.
    pub(super) fn is_point_in_time(&self, chart: &SymbolInfo, symbol: &str) -> bool {
        if is_chart_series(chart, symbol) {
            return chart.point_in_time;
        }
        self.provider
            .as_ref()
            .is_some_and(|provider| provider.point_in_time(symbol))
    }

    /// Where the chart ended when the series held for `key` was asked for.
    pub(super) fn asked_end(&self, key: &SecurityKey, chart: &ChartExtent) -> Option<i64> {
        let reaches = self.answers.get(key)?.reaches?;
        (chart.bar_seconds > 0.0).then(|| chart.end_at(reaches))
    }

    /// The provider's candles for `key`: asked once while it answers, and again when the answer is
    /// stale ([`Self::is_stale`]). A refresh the provider fails keeps what the run had.
    fn candles(
        &mut self,
        key: SecurityKey,
        symbol: &SymbolInfo,
        chart: &ChartExtent,
        on: AskedOn,
    ) -> Served {
        let mut previous = None;
        if let Some(known) = self.answers.get_mut(&key) {
            known.read_live |= on == AskedOn::Tick;
        }
        if let Some(known) = self.answers.get(&key) {
            if !self.is_stale(&key, known, symbol, chart, on) {
                return Served {
                    candles: known.candles.clone(),
                    waited: None,
                };
            }
            previous = known
                .candles
                .clone()
                .map(|candles| (candles, known.reaches));
        }
        let asked = Instant::now();
        let answer = self
            .provider
            .as_ref()
            .and_then(|provider| match chart.span() {
                Some(span) => provider.candles_over(&key, span),
                None => provider.candles(&key),
            })
            .map(Arc::new);
        let waited = Some(asked.elapsed());
        let failed = answer.is_none();
        let (candles, reaches) = match (answer, previous) {
            (Some(candles), _) => (Some(candles), chart.last),
            (None, Some((kept, reaches))) => (Some(kept), reaches),
            (None, None) => (None, chart.last),
        };
        self.answers.insert(
            key,
            SeriesAnswer {
                candles: candles.clone(),
                reaches,
                failed,
                asked: Instant::now(),
                read_live: on == AskedOn::Tick,
            },
        );
        Served { candles, waited }
    }

    /// Whether `known`, the answer for `key`, is to be asked for again. One without candles is a
    /// moment, not a fact, and is tried again once [`Self::retry_after`] has passed. One with
    /// candles is stale when the chart has grown past it ([`Self::has_outgrown`]): a bar replay
    /// stepping forward, or a history bar arriving, reaches candles the answer could not hold. On a
    /// realtime bar it is also stale once [`Self::live_refresh`] has passed, since candles open after
    /// it was fetched: the live bar's intrabars (or another symbol's newest candle) would otherwise
    /// stay as they were at the load, and a new live bar would find none.
    fn is_stale(
        &self,
        key: &SecurityKey,
        known: &SeriesAnswer,
        symbol: &SymbolInfo,
        chart: &ChartExtent,
        on: AskedOn,
    ) -> bool {
        let Some(candles) = &known.candles else {
            return known.asked.elapsed() >= self.retry_after;
        };
        on != AskedOn::History && known.asked.elapsed() >= self.live_refresh
            || on == AskedOn::Close && known.read_live
            || self.has_outgrown(key, known, candles, symbol, chart)
    }

    /// Whether the chart has reached candles that `known`, the answer for `key`, may not hold: its
    /// last bar is newer than the one the answer was asked for, and ends after the newest of
    /// `candles` does, or where it does if the answer came before (a day's candle serves all its
    /// hours but the last). A provider that failed to extend the answer is left alone for
    /// [`Self::retry_after`].
    fn has_outgrown(
        &self,
        key: &SecurityKey,
        known: &SeriesAnswer,
        candles: &[Kline],
        symbol: &SymbolInfo,
        chart: &ChartExtent,
    ) -> bool {
        let Some(last) = chart.last.filter(|last| Some(*last) > known.reaches) else {
            return false;
        };
        if known.failed && known.asked.elapsed() < self.retry_after {
            return false;
        }
        candles.last().is_none_or(|newest| {
            let grid = self.grid(symbol, &key.symbol);
            let end = time::bucket::end(grid, newest.open_time, key.interval);
            let reached = chart.end_at(last);
            // A candle asked for while the chart was inside it may be only as far as the chart had
            // come, so it is asked for again on the bar that closes it, not only past it.
            reached > end
                || reached == end && known.reaches.is_none_or(|then| chart.end_at(then) < end)
        })
    }
}

/// Whether `symbol` names the series of `chart` itself. On a price-based chart the chart's bars are
/// constructed ones, so even its own symbol is requested from the provider: `request.security()` on
/// a standard ticker gives the real market data there.
pub(super) fn is_chart_series(chart: &SymbolInfo, symbol: &str) -> bool {
    chart.chart.is_standard() && (symbol.is_empty() || symbol == chart.ticker_id)
}

impl Session {
    /// The provider's candles for `key`, asked for as [`SeriesSource::candles`] says. Waiting for the
    /// provider is not the script's running time.
    pub(crate) fn provider_candles(
        &mut self,
        key: SecurityKey,
        on: AskedOn,
    ) -> Option<Arc<Vec<Kline>>> {
        let chart = self.chart_extent();
        let served = self.requests.source.candles(key, &self.symbol, &chart, on);
        if let (Some(deadline), Some(waited)) = (self.deadline_at.as_mut(), served.waited) {
            *deadline += waited;
        }
        served.candles
    }

    pub(super) fn chart_extent(&self) -> ChartExtent {
        ChartExtent {
            first: self.first_bar_time,
            last: self.last_bar_time,
            grid: self.symbol.grid,
            bar_seconds: self.series.bar_seconds,
        }
    }
}
