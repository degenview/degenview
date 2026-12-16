//! The bars across the plot while a zoom eases from one view to another.
//!
//! A zoom edits the real viewport at once, so every other reader (linked charts, saved layouts,
//! Pine range queries) sees the destination. Only the drawn projection travels. It is described
//! here in the same terms as the viewport: a span in slots and a right offset in bars.

use super::BarAxis;

/// How long a zoom takes to settle, in seconds.
pub const DURATION: f64 = 0.18;

/// A cubic ease-out: fast at first, settling at the end. `t` is clamped to 0 to 1.
pub fn cubic_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The ends of one horizontal transition. Spans count slots across the plot, the free slots
/// past the newest bar included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalEase {
    pub from_span: f64,
    pub from_offset: f64,
    pub to_span: f64,
    pub to_offset: f64,
}

impl HorizontalEase {
    /// The span and right offset `progress` of the way (0 to 1).
    ///
    /// Spacing, the reciprocal of the span, is what is interpolated, so it changes at a constant
    /// rate in screen terms. The right edge moves by the matching share of the span change, which
    /// keeps the zoom's anchor under the pointer all the way, over uneven slots too.
    pub fn at(&self, progress: f64, axis: BarAxis<'_>) -> (f64, f64) {
        let span = 1.0 / ((1.0 - progress) / self.from_span + progress / self.to_span);
        let share = progress * span / self.to_span;
        let shift = axis.right_edge(self.from_offset) - axis.right_edge(self.to_offset);
        (span, axis.moved(self.from_offset, shift * share))
    }

    /// `bars` arrived at the newest end while the view held on to its bars: offsets count from
    /// the newest bar, so both ends move with it.
    pub fn arrived(&mut self, bars: f64) {
        self.from_offset += bars;
        self.to_offset += bars;
    }
}
