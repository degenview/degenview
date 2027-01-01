//! Where the candles a chart holds come from, and how current they are.

use degenview_market_core::Timeframe;

/// What is known of the candles held. It goes with them: a chart that drops its candles starts
/// again with the default.
#[derive(Default)]
pub(in crate::workspace) struct Provenance {
    /// They are another choice's, standing in while the chart's own market has no history
    /// (`Fetched::from_choices`): drawn, but no price of this market (see `market_close`).
    pub(in crate::workspace) borrowed: bool,
    /// They are a first look at the history (see `service::metatrader::Opening`).
    pub(in crate::workspace) partial: bool,
    /// The timeframe they were fetched for. A timeframe chosen since is not theirs until its
    /// answer arrives, and nothing counts down a bar of a length the candles are not.
    pub(in crate::workspace) timeframe: Option<Timeframe>,
    /// Wall-clock time (epoch ms) they last arrived from the provider or its live feed.
    /// Paper trading stamps its quotes with this, never with the time they are read.
    pub(in crate::workspace) last_data_ms: Option<i64>,
    /// When the provider gave the newest of them: [`Self::last_data_ms`], or earlier for an
    /// answer served from what is held.
    pub(in crate::workspace) provided_ms: Option<i64>,
    /// Wall-clock time (epoch ms) they are known to be current as of: when the last fetch that
    /// reached them was begun, or the last live candle arrived. Alerts close a bar by the clock
    /// only once the data covers its close.
    pub(in crate::workspace) as_of_ms: Option<i64>,
    /// When (epoch ms) the live stream last broke. Only an answer whose request began after that
    /// accounts for what the break missed: the gap stands until one arrives.
    pub(in crate::workspace) gap_since_ms: Option<i64>,
    /// The time of the newest trade drawn into them (`apply_trades`): an older one is not drawn,
    /// nor one older than the fetch now out, which is left to its answer.
    pub(in crate::workspace) last_trade_ms: Option<i64>,
}

impl Provenance {
    /// Candles for `timeframe` have just arrived.
    pub(in crate::workspace) fn arrived(&mut self, timeframe: Timeframe, now_ms: i64) {
        self.last_data_ms = Some(now_ms);
        self.provided_ms = Some(now_ms);
        self.timeframe = Some(timeframe);
    }

    /// They are current as of `at_ms`, if they were not known to be current later still.
    pub(in crate::workspace) fn current_as_of(&mut self, at_ms: i64) {
        self.as_of_ms = self.as_of_ms.max(Some(at_ms));
    }

    /// A request begun at `asked_ms` was answered: it closes a gap that opened before it.
    pub(in crate::workspace) fn answered_since(&mut self, asked_ms: i64) {
        if self.gap_since_ms.is_some_and(|broke| asked_ms > broke) {
            self.gap_since_ms = None;
        }
        self.current_as_of(asked_ms);
    }
}
