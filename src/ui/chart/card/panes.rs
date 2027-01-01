//! The script panes under the price chart, as the card keeps them between frames. How they are
//! folded and shared out is each script's own (`PineInstance::pane`) and saved with it.

use super::*;

#[derive(Default)]
pub(super) struct Panes {
    /// The scripts that had a pane at the last frame, top to bottom.
    pub(super) ids: Vec<u64>,
    /// The pane that fills the chart, if one does. View state, not saved.
    pub(super) maximized: Option<u64>,
    /// The line between panes being dragged. View state, not saved.
    pub(super) drag: Option<pane_divider::PaneDrag>,
    /// The last output each pane drew while its script was shown, by instance id. A hidden script
    /// does not run, but its pane keeps the scale its drawings are laid on, so they stay where
    /// they were drawn (TradingView keeps drawing them).
    pub(super) scales: HashMap<u64, Arc<VisualOutput>>,
}

impl Panes {
    /// The panes a layout drew are the card's panes; a maximized one that is gone is dropped.
    pub(super) fn keep_in_step(&mut self, drawn: &[PaneSpec]) {
        self.ids = drawn.iter().map(|pane| pane.id).collect();
        if self.maximized.is_some_and(|id| !self.ids.contains(&id)) {
            self.maximized = None;
        }
    }
}
