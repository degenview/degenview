//! How long something has been on the screen. Only frames that drew it count: a tab in the
//! background or a minimised window shows nothing.

use std::time::{Duration, Instant};

/// What is shown is drawn twice a second at least. After a longer pause nothing was on the screen.
const LONGEST_FRAME: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default)]
pub struct TimeOnScreen {
    has_begun: bool,
    total: Duration,
    drawn: Option<Instant>,
}

impl TimeOnScreen {
    /// It is drawn now: the time since it was last drawn was time on the screen, but for a pause in
    /// the drawing.
    pub fn draw(&mut self, now: Instant) {
        let since = self
            .drawn
            .map_or(Duration::ZERO, |drawn| now.duration_since(drawn));
        self.has_begun = true;
        self.total += since.min(LONGEST_FRAME);
        self.drawn = Some(now);
    }

    /// Something else takes its place: the time until it is drawn again does not count.
    pub fn cover(&mut self) {
        self.drawn = None;
    }

    /// Whether it was ever drawn.
    pub fn has_begun(&self) -> bool {
        self.has_begun
    }

    pub fn total(&self) -> Duration {
        self.total
    }

    /// When it was drawn last, if it is there.
    pub fn drawn(&self) -> Option<Instant> {
        self.drawn
    }
}
