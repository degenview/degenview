//! Picking bars on a chart: a replay's start, or the range of bars the logs pane lists.

use crate::ui::{ChartCard, PickKind, ReplayChartFrame};
use crate::workspace::ChartWorkspace;

/// What a click or a drag over the bars is for during this frame.
pub(super) struct Picks {
    /// Select portion has the pointer: nothing is picked meanwhile, and the pick waits.
    portion: bool,
    replay_start: bool,
    replay_open: bool,
    logs: LogsPick,
}

/// The logs pane's drag over bars, which only the chart it shows takes.
struct LogsPick {
    chart: Option<u64>,
    picking: bool,
    /// The bars the pane lists (ms, first and last).
    range: Option<(i64, i64)>,
}

impl Picks {
    /// Whether a mode of the whole tab has the pointer, so the grid's edges do not.
    pub(super) fn hold_pointer(&self) -> bool {
        self.portion || self.replay_start || self.logs.picking
    }

    /// Tells a card which of its bars are marked and what a pick on it is for.
    pub(super) fn show_on(&self, chart_id: u64, card: &mut ChartCard) {
        card.set_snapshot_select(self.portion);
        let range = self
            .logs
            .range
            .filter(|_| self.logs.chart == Some(chart_id));
        card.set_logs_range(range);
        card.set_pick_kind(if self.logs_pick_on(chart_id) {
            PickKind::LogsRange
        } else {
            PickKind::Replay
        });
    }

    /// What the card's replay overlay works with this frame.
    pub(super) fn frame(&self, chart_id: u64) -> ReplayChartFrame {
        ReplayChartFrame {
            selecting: (self.replay_start || self.logs_pick_on(chart_id)) && !self.portion,
            active: self.replay_open,
            picked_ms: None,
            picked_range: None,
        }
    }

    fn logs_pick_on(&self, chart_id: u64) -> bool {
        self.logs.picking && self.logs.chart == Some(chart_id)
    }
}

/// What was picked. One pick is open at a time, so the last card to answer is the one.
#[derive(Default)]
pub(super) struct Picked {
    logs_range: Option<(i64, i64)>,
    /// The chart and the bar its replay is to start at.
    replay_start: Option<(u64, i64)>,
}

impl Picked {
    pub(super) fn collect(&mut self, chart_id: u64, frame: &ReplayChartFrame) {
        self.logs_range = frame.picked_range.or(self.logs_range);
        if let Some(picked_ms) = frame.picked_ms {
            self.replay_start = Some((chart_id, picked_ms));
        }
    }
}

impl ChartWorkspace {
    /// Reads what is being picked, and ends the logs' pick where a replay's start is picked too.
    pub(super) fn read_picks(&mut self) -> Picks {
        let replay_start = self.replay.is_selecting_start();
        // A replay's start wins if both were somehow asked for.
        if replay_start {
            self.context.logs.picking = false;
        }
        let logs = &self.context.logs;
        Picks {
            portion: self.is_selecting_portion(),
            replay_start,
            replay_open: self.replay.is_active(),
            logs: LogsPick {
                chart: logs.chart,
                picking: logs.picking,
                range: logs
                    .view
                    .filter
                    .range
                    .map(|range| (range.from_ms, range.to_ms)),
            },
        }
    }

    pub(super) fn apply_picked(&mut self, picked: Picked) {
        if let Some((from_ms, to_ms)) = picked.logs_range {
            self.context.logs.view.set_range(from_ms, to_ms);
            self.context.logs.picking = false;
        }
        if let Some((chart_id, picked_ms)) = picked.replay_start {
            let (symbol, timeline) = self
                .charts
                .iter()
                .find(|chart| chart.id == chart_id)
                .map(|chart| {
                    (
                        chart.symbol.clone(),
                        chart.candles.iter().map(|kline| kline.open_time).collect(),
                    )
                })
                .unwrap_or_default();
            self.start_replay_on(Some(chart_id), picked_ms, &symbol, timeline);
        }
    }
}
