//! Candles carried between the markets and timeframes the charts show (`service::preload`).
//!
//! A chart that leaves a series hands it to the cache, and one waiting for its first answer draws
//! what the cache holds. That is only ever drawn: [`Chart::candles`], which orders, alerts, MCP
//! and exports read, holds nothing the provider has not sent since the chart took its market.

use super::Chart;
use crate::service::preload::{SeriesCache, SeriesKey};
use crate::workspace::ChartWorkspace;
use degenview_market_core::{InstrumentId, Kline, Timeframe};

/// A chart's side of the cache.
#[derive(Default)]
pub(in crate::workspace) struct CachedCandles {
    /// Drawn in place of the candles until the first answer.
    preview: Option<Vec<Kline>>,
    /// Whether a fetch has answered for the market and timeframe held.
    answered: bool,
    /// The series the chart has just left and when it was last seen, for the cache.
    left: Option<(SeriesKey, Vec<Kline>, i64)>,
}

impl CachedCandles {
    /// The candles to draw for a chart that holds `candles`: the cached ones while it waits for
    /// its own. Takes the field, not the chart, whose card the drawing changes meanwhile.
    pub(in crate::workspace) fn drawn<'a>(&'a self, candles: &'a [Kline]) -> &'a [Kline] {
        self.preview.as_deref().unwrap_or(candles)
    }
}

impl Chart {
    /// Sets the candles aside for the cache. Called before the market or timeframe changes, while
    /// the chart still says which series they are.
    pub(in crate::workspace) fn set_aside_candles(&mut self) {
        let (true, Some(timeframe), Some(seen_ms)) =
            (self.cached.answered, self.data_timeframe, self.last_data_ms)
        else {
            return;
        };
        // The lines of a prediction market's choices are not in the candles.
        if self.candles.is_empty() || !self.pm_series.is_empty() {
            return;
        }
        let key = SeriesKey::new(&InstrumentId::new(self.source, &self.symbol), timeframe);
        self.cached.left = Some((key, std::mem::take(&mut self.candles), seen_ms));
    }

    /// Draws what the cache holds, if the chart is waiting with nothing to show.
    fn show_cached(&mut self, cache: &SeriesCache, timeframe: Timeframe, now_ms: i64) {
        let waiting = self.inbox.is_some()
            && !self.cached.answered
            && self.cached.preview.is_none()
            && self.candles.is_empty()
            && self.pm_series.is_empty();
        if !waiting {
            return;
        }
        let key = SeriesKey::new(&InstrumentId::new(self.source, &self.symbol), timeframe);
        self.cached.preview = cache.get(&key, now_ms);
    }

    /// The provider has answered: its candles are the chart's.
    pub(super) fn note_answer(&mut self) {
        self.cached.answered = true;
        self.end_preview();
    }

    /// The request failed. The cached candles stay unless the live feed has brought some.
    pub(super) fn note_failure(&mut self) {
        if !self.candles.is_empty() {
            self.end_preview();
        }
    }

    /// The candles held are going: nothing was answered for what comes next.
    pub(super) fn forget_cached(&mut self) {
        self.cached.preview = None;
        self.cached.answered = false;
    }

    fn end_preview(&mut self) {
        if self.cached.preview.take().is_some() {
            // Scripts that ran over the cached bars would take the difference for live ticks.
            self.chart.restart_scripts();
        }
    }
}

impl ChartWorkspace {
    /// Shares the app's cache with this tab; without it the tab has one of its own.
    pub fn set_series_cache(&mut self, cache: &SeriesCache) {
        self.series_cache = cache.clone();
    }

    /// Takes what the charts have left into the cache, then gives the waiting ones what it has.
    /// In that order, so two charts that swap markets find each other's.
    pub(super) fn exchange_cached_candles(&mut self) {
        for chart in &mut self.charts {
            if let Some((key, candles, seen_ms)) = chart.cached.left.take() {
                self.series_cache.put(key, candles, seen_ms);
            }
        }
        let now_ms = crate::clock::now_ms();
        for chart in &mut self.charts {
            let timeframe = chart.timeframe_in(self.shared_timeframe);
            chart.show_cached(&self.series_cache, timeframe, now_ms);
        }
    }
}

#[cfg(test)]
mod tests;
