//! The marks the chart is given at a time: the locked cursor line, the band of bars the logs pane
//! lists, and the bar "Scroll to bar" went to. View state, not saved: they are not drawings, and
//! follow neither templates nor linked charts.

use super::*;

#[derive(Default)]
pub(super) struct TimeMarks {
    /// The time a vertical cursor line is locked at (context menu).
    pub(super) lock: Option<i64>,
    /// The bars the logs pane lists, shown as a band.
    pub(super) logs: Option<(i64, i64)>,
    /// The bar "Scroll to bar" went to and when: a marker shown for a few seconds.
    pub(super) bar: Option<(i64, Instant)>,
}
