//! The one description of what part of a chart the user is looking at.
//!
//! Every pan, zoom and scale gesture edits a [`ChartViewport`]; the plot, the grid, the series,
//! indicators, Pine visuals, drawings and the crosshair all read the window and the price range it
//! resolves to. Nothing keeps an offset of its own, and nothing here touches data: a viewport only
//! says which bars and which prices are on screen.
//!
//! Horizontal state is continuous: the offset counts bars and the chart follows the pointer by
//! fractions of one; how many fit counts ordinary slot widths (see [`axis`]). Vertical state is either automatic (the visible bars decide the range) or manual (the
//! user has placed the range). Everything is pure so the gestures can be tested without a window.

use serde::{Deserialize, Serialize};

pub mod axis;
pub mod bar_widths;
pub mod ease;
pub use axis::BarAxis;
pub use bar_widths::BarWidths;

/// The default number of bars across the plot.
pub const DEFAULT_VISIBLE: usize = 120;
/// The fewest bars the plot may show.
pub const MIN_VISIBLE: usize = 20;
/// The least a view fitted to a range shows, as TradingView's does.
pub const MIN_ZOOM: usize = 2;
/// The bars that stay on screen when the chart is panned all the way into the empty space past
/// the newest one, as in TradingView's Lightweight Charts. Far enough to reach whatever a script
/// or a drawing put ahead within the candles shown.
pub const MIN_BARS_AHEAD: usize = 2;
/// The most bars `set_visible` restores from a saved layout.
pub const MAX_RESTORED_VISIBLE: usize = 2000;
/// How far the price axis may stretch the automatic range.
pub const ZOOM_LIMITS: (f64, f64) = (0.25, 20.0);
/// A manual range may not shrink below this share of its centre, so the scale never degenerates.
const MIN_RELATIVE_SPAN: f64 = 1e-9;

/// A price span, `minimum < maximum`, in price units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriceRange {
    pub minimum: f64,
    pub maximum: f64,
}

impl PriceRange {
    pub fn new(minimum: f64, maximum: f64) -> Self {
        Self { minimum, maximum }
    }

    /// Whether the range can be drawn on a scale of this kind.
    pub fn is_valid(&self, logarithmic: bool) -> bool {
        self.minimum.is_finite()
            && self.maximum.is_finite()
            && self.maximum > self.minimum
            && (!logarithmic || self.minimum > 0.0)
    }

    /// The range in the scale's own space: the prices, or their logarithms.
    fn in_scale_space(&self, logarithmic: bool) -> (f64, f64) {
        if logarithmic {
            (self.minimum.ln(), self.maximum.ln())
        } else {
            (self.minimum, self.maximum)
        }
    }

    fn from_scale_space(low: f64, high: f64, logarithmic: bool) -> Option<Self> {
        let range = if logarithmic {
            Self::new(low.exp(), high.exp())
        } else {
            Self::new(low, high)
        };
        range.is_valid(logarithmic).then_some(range)
    }

    /// Ease both bounds in the same coordinates the price axis draws in.
    pub fn interpolate(self, to: Self, progress: f64, logarithmic: bool) -> Self {
        if self == to || !self.is_valid(logarithmic) || !to.is_valid(logarithmic) {
            return to;
        }
        let (low, high) = self.in_scale_space(logarithmic);
        let (end_low, end_high) = to.in_scale_space(logarithmic);
        Self::from_scale_space(
            low + (end_low - low) * progress,
            high + (end_high - high) * progress,
            logarithmic,
        )
        .unwrap_or(to)
    }

    /// The range moved by `fraction` of its own height (positive moves toward higher prices), in
    /// the scale's space. `None` where the result could not be drawn.
    pub fn shifted(&self, fraction: f64, logarithmic: bool) -> Option<Self> {
        if !self.is_valid(logarithmic) || !fraction.is_finite() {
            return None;
        }
        let (low, high) = self.in_scale_space(logarithmic);
        let delta = (high - low) * fraction;
        Self::from_scale_space(low + delta, high + delta, logarithmic)
    }

    /// The range stretched by `factor` about its centre (above 1 shows more), in the scale's space.
    pub fn scaled(&self, factor: f64, logarithmic: bool) -> Option<Self> {
        if !self.is_valid(logarithmic) || !factor.is_finite() || factor <= 0.0 {
            return None;
        }
        let (low, high) = self.in_scale_space(logarithmic);
        let (mid, half) = ((low + high) / 2.0, (high - low) / 2.0 * factor);
        let next = Self::from_scale_space(mid - half, mid + half, logarithmic)?;
        // A span lost to rounding is not a scale either.
        let centre = ((next.minimum + next.maximum) / 2.0)
            .abs()
            .max(f64::MIN_POSITIVE);
        ((next.maximum - next.minimum) / centre >= MIN_RELATIVE_SPAN).then_some(next)
    }
}

/// How the price axis picks its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalViewport {
    /// The axis drag's stretch of the automatic range about its centre; `1.0` is none.
    pub zoom: f64,
    /// The range the user placed by dragging the chart. While set, the visible bars no longer
    /// decide the range (autoscale is off) until it is cleared.
    pub manual: Option<PriceRange>,
}

impl Default for VerticalViewport {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            manual: None,
        }
    }
}

impl VerticalViewport {
    pub fn is_auto(&self) -> bool {
        self.manual.is_none()
    }

    /// Whether nothing differs from a freshly opened chart.
    pub fn is_default(&self) -> bool {
        self.is_auto() && self.zoom == 1.0
    }

    /// The range to draw, given what autoscale would show: the manual range if there is one, else
    /// the automatic one stretched by `zoom` about its centre.
    pub fn resolve(&self, auto: PriceRange, logarithmic: bool) -> PriceRange {
        if let Some(manual) = self.manual.filter(|range| range.is_valid(logarithmic)) {
            return manual;
        }
        if self.zoom == 1.0 {
            return auto;
        }
        auto.scaled(1.0 / self.zoom, logarithmic).unwrap_or(auto)
    }

    /// Back to autoscale at the natural scale.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes the chart by the body and moves it `dy` points down the plot of `height`: prices and
    /// overlays follow the pointer. `origin` is the range shown when the drag began, so a drag is
    /// always measured from its start and never accumulates. Autoscale goes off.
    pub fn pan(&mut self, origin: PriceRange, dy: f32, height: f32, logarithmic: bool) {
        if height <= 0.0 {
            return;
        }
        // Screen y grows downward, prices upward: following the pointer down shows higher prices.
        let fraction = f64::from(dy) / f64::from(height);
        if let Some(range) = origin.shifted(fraction, logarithmic) {
            self.manual = Some(range);
        }
    }

    /// Drags the price axis from `origin`: `factor` is how much more of the range is shown. In
    /// autoscale it stretches the automatic range; on a manual range it stretches that range about
    /// its centre.
    pub fn stretch(&mut self, origin: &VerticalViewport, factor: f64, logarithmic: bool) {
        match origin.manual {
            Some(manual) => {
                if let Some(range) = manual.scaled(factor, logarithmic) {
                    self.manual = Some(range);
                }
            }
            None => {
                self.zoom = (origin.zoom / factor).clamp(ZOOM_LIMITS.0, ZOOM_LIMITS.1);
                self.manual = None;
            }
        }
    }
}

/// Where the bars sit across the plot, and how many fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalViewport {
    /// Ordinary slot widths across the plot, not counting the free slots past the newest: the
    /// bars in view, where every slot is even.
    pub visible: usize,
    /// How far the view is scrolled back from the newest bar, in bars. Positive shows older
    /// history; negative scrolls past the newest bar into empty space. Fractional while dragging.
    pub right_offset: f64,
}

impl Default for HorizontalViewport {
    fn default() -> Self {
        Self {
            visible: DEFAULT_VISIBLE,
            right_offset: 0.0,
        }
    }
}

impl HorizontalViewport {
    /// The offsets the view may take: back until the oldest [`MIN_VISIBLE`] slot widths of bars
    /// are left at the right of the plot, forward until only [`MIN_BARS_AHEAD`] bars of the
    /// series remain on screen.
    pub fn offset_limits<'a>(&self, axis: impl Into<BarAxis<'a>>) -> (f64, f64) {
        let axis = axis.into();
        let oldest = axis
            .offset_at((self.floor() + axis.reserved) as f64)
            .max(0.0);
        let first_kept = axis.units_at(axis.total as f64 - MIN_BARS_AHEAD as f64);
        // Never past zero: two bars wider than the plot must not push a chart off its newest.
        let furthest = axis.offset_at(first_kept + self.slots(&axis)).min(0.0);
        (furthest, oldest.max(furthest))
    }

    /// The least slot widths zooming leaves: [`MIN_VISIBLE`], or [`MIN_ZOOM`] while a range
    /// fitted the view tighter than that, so that it zooms both ways from where it is.
    pub fn floor(&self) -> usize {
        if self.visible < MIN_VISIBLE {
            MIN_ZOOM
        } else {
            MIN_VISIBLE
        }
    }

    /// Shows exactly `count` slot widths, down to [`MIN_ZOOM`].
    pub fn fit<'a>(&mut self, count: usize, axis: impl Into<BarAxis<'a>>) {
        let axis = axis.into();
        self.visible = count.clamp(MIN_ZOOM, Self::max_visible(axis));
    }

    /// The units across the plot: the bars' share and the free slots.
    fn slots(&self, axis: &BarAxis<'_>) -> f64 {
        (self.visible + axis.reserved) as f64
    }

    /// Whether the newest bar is held where the right margin puts it.
    pub fn follows_latest(&self) -> bool {
        self.right_offset.abs() < 1e-6
    }

    /// Puts the newest bar where the right margin puts it, keeping the zoom.
    pub fn follow_latest(&mut self) {
        self.right_offset = 0.0;
    }

    /// Whether the newest bar's centre is inside the plot, with `reserved` free slots past it.
    /// Scrolled back far enough and it leaves on the right; the left edge is only crossed by an
    /// offset [`offset_limits`](Self::offset_limits) would not allow.
    pub fn shows_newest(&self, reserved: usize) -> bool {
        self.right_offset < reserved as f64 + 0.5 && self.right_offset > 0.5 - self.visible as f64
    }

    /// The offset moved no further than needed for at least one bar to be in view: what a picture
    /// of the chart keeps, which may show fewer bars than a chart does.
    pub fn keeping_a_bar<'a>(self, axis: impl Into<BarAxis<'a>>) -> Self {
        let axis = axis.into();
        let last = axis.units_at(axis.total as f64) - 1.0;
        let least = axis.offset_at(last + self.slots(&axis));
        let most = axis.offset_at((1 + axis.reserved) as f64);
        Self {
            right_offset: self.right_offset.clamp(least, most.max(least)),
            ..self
        }
    }

    /// Keeps the offset a number the window can use and inside its limits.
    pub fn clamp<'a>(&mut self, axis: impl Into<BarAxis<'a>>) {
        let (low, high) = self.offset_limits(axis);
        self.right_offset = if self.right_offset.is_finite() {
            self.right_offset.clamp(low, high)
        } else {
            0.0
        };
    }

    /// Drags the chart `dx` points to the right from where it was when the drag began at
    /// `origin`, over ordinary slots `slot_width` points wide. The chart follows the pointer
    /// exactly: dragging right reveals older bars. Fractions of a bar are kept.
    pub fn pan<'a>(&mut self, origin: f64, dx: f32, slot_width: f32, axis: impl Into<BarAxis<'a>>) {
        let axis = axis.into();
        if slot_width > 0.0 && slot_width.is_finite() {
            self.right_offset = axis.moved(origin, f64::from(dx) / f64::from(slot_width));
        }
        self.clamp(axis);
    }

    /// The most slot widths the plot may show: enough for all the bars, but never fewer than the
    /// default, so a market with little history (a young pool, a coarse timeframe) keeps the same
    /// bar width as a deep one and leaves the free space on the left instead of jumping to fit.
    pub fn max_visible<'a>(axis: impl Into<BarAxis<'a>>) -> usize {
        let axis = axis.into();
        (axis.units_at(axis.total as f64).ceil() as usize).max(DEFAULT_VISIBLE)
    }

    pub fn set_visible<'a>(&mut self, count: usize, axis: impl Into<BarAxis<'a>>) {
        let axis = axis.into();
        self.visible = count.clamp(self.floor(), Self::max_visible(axis));
        self.clamp(axis);
    }

    /// Shows `count` slot widths (within the limits of [`set_visible`](Self::set_visible)) while
    /// what is at `anchor` stays where it is on the plot, so the bar under the pointer does not
    /// slide. `anchor` is the fraction of the plot's width, 0 at its left edge and 1 at its right
    /// (where the newest bar rests, and where [`set_visible`](Self::set_visible) alone keeps it).
    pub fn zoom_at<'a>(&mut self, count: usize, anchor: f64, axis: impl Into<BarAxis<'a>>) {
        let axis = axis.into();
        let anchor = if anchor.is_finite() {
            anchor.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let before = self.slots(&axis);
        // The offset moves before it is clamped: `set_visible` clamping the old one first would
        // eat a negative offset (the view in the empty space past the newest bar) on zooming in.
        let offset = self.right_offset;
        self.visible = count.clamp(self.floor(), Self::max_visible(axis));
        // The right edge moves so that what lies `1 - anchor` from it stays put.
        self.right_offset = axis.moved(offset, (1.0 - anchor) * (before - self.slots(&axis)));
        self.clamp(axis);
    }

    /// Drags the time axis: `factor` is how much more is shown, the newest bar staying put.
    pub fn stretch<'a>(
        &mut self,
        origin_visible: usize,
        factor: f64,
        axis: impl Into<BarAxis<'a>>,
    ) {
        if factor.is_finite() && factor > 0.0 {
            let wanted = (origin_visible as f64 * factor).round() as usize;
            self.set_visible(wanted, axis);
        }
    }
}

/// How far a drag must stray vertically before it takes the price range with it, so a drag meant
/// to scroll through time does not switch autoscale off by hand jitter. The distance already
/// travelled counts once it does: the chart never lags the pointer.
pub const VERTICAL_ENGAGE: f32 = 4.0;

/// One drag of the chart body, from the press to the release. Everything is measured from where
/// the drag began, so the chart stays under the pointer and no event is counted twice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanGesture {
    offset: f64,
    shown: PriceRange,
    vertical: VerticalViewport,
    engaged: bool,
}

impl PanGesture {
    /// Starts a drag over `view`, whose price axis shows `shown`.
    pub fn begin(view: &ChartViewport, shown: PriceRange) -> Self {
        Self {
            offset: view.horizontal.right_offset,
            shown,
            vertical: view.vertical,
            engaged: false,
        }
    }

    /// `bars` arrived after the newest bar while the drag was under way: the offset it measures
    /// from counts them, or the chart would jump by that many bars.
    pub fn arrived(&mut self, bars: f64) {
        self.offset += bars;
    }

    /// Applies the pointer's total movement since the press. `slot_width` and `plot_height` are
    /// the plot's current measures, `axis` the bars it shows.
    #[allow(clippy::too_many_arguments)]
    pub fn update<'a>(
        &mut self,
        view: &mut ChartViewport,
        (dx, dy): (f32, f32),
        slot_width: f32,
        plot_height: f32,
        axis: impl Into<BarAxis<'a>>,
        logarithmic: bool,
    ) {
        view.horizontal.pan(self.offset, dx, slot_width, axis);
        self.engaged |= dy.abs() >= VERTICAL_ENGAGE;
        if self.engaged {
            view.vertical = self.vertical;
            view.vertical.pan(self.shown, dy, plot_height, logarithmic);
        }
    }
}

/// The whole view of one chart.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChartViewport {
    pub horizontal: HorizontalViewport,
    pub vertical: VerticalViewport,
    /// The right margin is left out of the plot: a range was fitted that is shorter than the
    /// margin and the tightest zoom together.
    pub margin_folded: bool,
}

impl ChartViewport {
    /// Back to the newest bars at the natural scale.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The state a layout keeps beyond the bar count and the axis stretch it already has.
    pub fn saved(&self) -> SavedViewport {
        SavedViewport {
            right_offset: self.horizontal.right_offset,
            price_range: self.vertical.manual,
            margin_folded: self.margin_folded,
        }
    }

    /// Restores what [`Self::saved`] kept, refusing numbers a scale cannot use.
    pub fn restore(&mut self, saved: SavedViewport) {
        self.horizontal.right_offset = if saved.right_offset.is_finite() {
            saved.right_offset
        } else {
            0.0
        };
        self.vertical.manual = saved.price_range.filter(|range| range.is_valid(false));
        self.margin_folded = saved.margin_folded;
    }
}

/// The part of the viewport a saved chart keeps next to its bar count and axis stretch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedViewport {
    /// Bars scrolled back from the newest; negative is empty space past it.
    #[serde(default)]
    pub right_offset: f64,
    /// A price range the user placed, when autoscale was off.
    #[serde(default)]
    pub price_range: Option<PriceRange>,
    /// The right margin was left out for a range too short to share the plot with it.
    #[serde(default)]
    pub margin_folded: bool,
}

pub mod zoom;

#[cfg(test)]
mod tests;
