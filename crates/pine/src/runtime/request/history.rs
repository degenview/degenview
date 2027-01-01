//! Where the history the chart was loaded with ends, for the chart's market and for a requested
//! one.

use crate::runtime::session::Session;

/// The end of the loaded history: where a requested series splits into history and realtime.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoadedHistory {
    /// The close of the history's last bar.
    close: i64,
    /// The clock at the load, if a live bar followed the history and the clock was known. It lies
    /// inside that bar: the series a request reads split there, not where the chart's bars do.
    loaded_at: Option<i64>,
}

impl LoadedHistory {
    pub(crate) fn new(close: i64, loaded_at: Option<i64>) -> Self {
        Self { close, loaded_at }
    }

    /// A history bar that arrived after the load (a bar replay step) closes at `close`: the history
    /// now ends where it does.
    pub(crate) fn extend_to(&mut self, close: i64) {
        self.close = self.close.max(close);
    }

    /// Where the history ends for a market published `delay_ms` late, on a chart whose own is
    /// published `chart_delay_ms` late: with a live bar, as far as its data had got at the load. A
    /// market no later than the chart's had got at least to the chart's last closed bar; a later
    /// one may not have.
    fn end_for(&self, delay_ms: i64, chart_delay_ms: i64) -> i64 {
        match self.loaded_at {
            None => self.close,
            Some(at) if delay_ms > chart_delay_ms => at.saturating_sub(delay_ms),
            Some(at) => self.close.max(at.saturating_sub(delay_ms)),
        }
    }
}

impl Session {
    /// Where the loaded history ends ([`LoadedHistory::end_for`]) for a market published `delay_ms`
    /// late. None until a history is loaded.
    pub(super) fn history_end_for(&self, delay_ms: i64) -> Option<i64> {
        self.loaded_history
            .map(|history| history.end_for(delay_ms, self.symbol.data_delay_ms))
    }

    /// Where the loaded history ends for the chart's own market.
    pub(super) fn history_end(&self) -> Option<i64> {
        self.history_end_for(self.symbol.data_delay_ms)
    }
}
