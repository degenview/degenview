//! The price alerts drawn on the chart as lines with a tag: what the workspace hands in, and what
//! was done to them for it to take.

use super::*;
use crate::model::alert::AlertId;
use crate::model::alert::line::AlertLine;
use std::collections::HashSet;

/// The chart's alert lines.
#[derive(Default)]
pub(super) struct AlertTags {
    /// The alerts to draw; the workspace fills them each frame.
    pub(super) lines: Vec<AlertLine>,
    /// The market the tags are dragged on.
    pub(super) market: lines::Market,
    /// The alerts whose pill is open (the rest show only their arrow). Never saved.
    pub(super) open: HashSet<AlertId>,
    /// The tag right-clicked since the last request was read.
    pub(super) menu: Option<lines::LineMenu>,
    /// The tags dropped on a new level since the workspace last took them.
    pub(super) moves: Vec<lines::AlertMove>,
    /// The alerts deleted from their pill since the workspace last took them.
    pub(super) deletes: Vec<AlertId>,
}

impl AlertTags {
    /// Takes what the lines drawn this frame were asked for.
    pub(super) fn apply(&mut self, asked: lines::Shown) {
        if asked.menu.is_some() {
            self.menu = asked.menu;
        }
        self.moves.extend(asked.moves);
        for id in asked.toggled {
            if !self.open.remove(&id) {
                self.open.insert(id);
            }
        }
        self.deletes.extend(asked.deleted);
    }
}

impl ChartCard {
    /// The ids of the alerts drawn as lines on this chart, for tests.
    #[cfg(test)]
    pub fn alert_line_ids(&self) -> Vec<u64> {
        self.alerts.lines.iter().map(|line| line.id).collect()
    }

    /// Whether every alert line this chart draws can be dragged, for tests.
    #[cfg(test)]
    pub fn alert_lines_editable(&self) -> bool {
        !self.alerts.lines.is_empty() && self.alerts.lines.iter().all(|line| line.editable)
    }

    /// A tag dropped on `price`, as the pointer would report it, for tests.
    #[cfg(test)]
    pub fn queue_alert_move(&mut self, id: u64, price: f64) {
        self.alerts.moves.push(lines::AlertMove { id, price });
    }

    /// Sets the market the alert tags are dragged on: the last price, which decides the side a
    /// moved alert then watches, the tick a drop lands on, and whether a level may be zero or
    /// less.
    pub fn set_alert_market(&mut self, last: Option<f64>, tick: f64, signed: bool) {
        self.alerts.market = lines::Market {
            last,
            tick,
            signed,
            ..lines::Market::default()
        };
    }

    /// The alert tags dropped on a new level since the last call.
    pub fn take_alert_moves(&mut self) -> Vec<lines::AlertMove> {
        std::mem::take(&mut self.alerts.moves)
    }

    /// The alerts deleted from their pill since the last call.
    pub fn take_alert_deletes(&mut self) -> Vec<AlertId> {
        std::mem::take(&mut self.alerts.deletes)
    }

    /// Opens or shuts the pill of alert `id`, for tests.
    #[cfg(test)]
    pub fn set_alert_open(&mut self, id: AlertId, open: bool) {
        if open {
            self.alerts.open.insert(id);
        } else {
            self.alerts.open.remove(&id);
        }
    }

    /// Sets the price alerts this chart draws as lines.
    pub fn set_alert_lines(&mut self, lines: Vec<AlertLine>) {
        if self.alerts.lines != lines {
            self.alerts.lines = lines;
        }
    }
}
