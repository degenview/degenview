//! What the last frame left behind: where its parts stood, for the header drawn over them, the
//! next frame's pointer and a snapshot. Written by the live frame alone; a snapshot paints through
//! the same painter and must leave it be.

use super::*;

pub(super) struct LastFrame {
    /// Where the plot area was drawn, in window points: what a snapshot is the size of, and what
    /// Select portion maps a selection from.
    pub(super) body: Rect,
    /// How wide the price axis was, in points (0 while no plot is drawn): the header, drawn after
    /// the body over the plot, keeps its trade pills left of the axis.
    pub(super) axis_width: f32,
    /// The change the header names beside the title.
    pub(super) bar_change: Option<BarChange>,
    /// How far down the status line and legend reached. A cell: the overlays that find out only
    /// read the card.
    pub(super) readouts_bottom: std::cell::Cell<f32>,
    /// Where the navigation and pane buttons stand on the plot.
    pub(super) plot_controls: Vec<Rect>,
    /// Whether the view reached the oldest bar the chart holds, so older ones are wanted.
    pub(super) near_oldest: bool,
    /// Where the plot lay, for [`ChartCard::plot_map`].
    pub(super) view: Option<ViewGeometry>,
}

impl Default for LastFrame {
    fn default() -> Self {
        Self {
            body: Rect::ZERO,
            axis_width: 0.0,
            bar_change: None,
            readouts_bottom: Default::default(),
            plot_controls: Vec::new(),
            near_oldest: false,
            view: None,
        }
    }
}

impl LastFrame {
    /// A new frame is drawn in `body`. What the header reads of a plot is gone until there is one
    /// again; the rest stands as it was last seen.
    pub(super) fn begin(&mut self, body: Rect) {
        self.body = body;
        self.axis_width = 0.0;
        self.bar_change = None;
    }
}
