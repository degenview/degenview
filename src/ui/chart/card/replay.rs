//! What a replay lets the chart show: nothing of the market, its prices now or its events from
//! after the time it has reached.

use super::*;

/// A replay that starts before all the candles a chart holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayGap {
    /// Older candles are being fetched.
    Loading,
    /// The market or the chart's history does not reach that far.
    Unavailable,
}

/// Where a replay has got to. Empty on a live chart.
#[derive(Default)]
pub(super) struct ReplayLimits {
    /// The last time the lines may reach.
    pub(super) cutoff: Option<i64>,
    /// When the replayed bar is over: compared markets show nothing that had not happened by then.
    pub(super) end: Option<i64>,
    /// Why a replay leaves the plot with nothing, to say so in its place.
    pub(super) gap: Option<ReplayGap>,
}

impl ReplayLimits {
    /// Whether a replay cuts the series: what the market does now is then not the chart's to show.
    pub(super) fn cuts(&self) -> bool {
        self.cutoff.is_some()
    }
}

impl ChartCard {
    pub fn set_series_cutoff(&mut self, cutoff: Option<i64>) {
        // A replay start picked in history leaves the plot empty past its newest bar. With the
        // bars back that would be empty space in the middle of the present.
        let lifted = cutoff.is_none() && self.replay.cuts();
        if lifted && self.viewport.horizontal.right_offset < 0.0 {
            self.viewport.horizontal.follow_latest();
        }
        self.replay.cutoff = cutoff;
    }

    pub fn set_replay_end(&mut self, end_ms: Option<i64>) {
        self.replay.end = end_ms;
    }

    pub fn set_replay_gap(&mut self, gap: Option<ReplayGap>) {
        self.replay.gap = gap;
    }
}
