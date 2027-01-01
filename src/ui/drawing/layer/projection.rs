//! Where the chart's times and prices are on screen, for one frame and one pane.

use super::snap;
use super::text::TextMeasure;
use crate::model::chart::viewport::BarWidths;
use crate::model::chart::viewport::zoom::Slots;
use crate::model::{Anchor, MagnetMode, PriceFormat};
use crate::ui::chart::card::PriceScale;
use crate::ui::drawing::render::TimeIndex;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Calendar;
use eframe::egui::{Pos2, Rect};
use std::sync::Arc;

/// Anchor <-> screen mapping for the current frame.
pub(in crate::ui) struct Projection<'a> {
    pub plot: Rect,
    /// Where what the chart paints over the plot's top ends (the header and the values line
    /// under it): a note that has to be read stays below.
    pub header_bottom: f32,
    /// Physical pixels per point, for the shapes that are painted as images or laid on whole
    /// pixels.
    pub pixels_per_point: f32,
    /// How the chart writes a price: the fib labels, the ruler's readout and the arrow's
    /// price labels follow it.
    pub format: PriceFormat,
    /// What one point of the market's price is worth, in its money: a position is sized by it.
    pub point_value: f64,
    pub scale: &'a PriceScale,
    pub times: TimeIndex<'a>,
    /// The market's own candles, cut at the replay cursor: the drawn bars, except on a price-based
    /// chart type, whose bars may never have traded. What says whether the price reached a level
    /// (a position, a forecast) reads these.
    pub market: &'a [Kline],
    /// The clock `market` follows, which the bars of a price-based chart do not.
    pub market_clock: Option<Calendar>,
    /// Global index of the first shown candle.
    pub start: usize,
    pub slot_width: f32,
    pub lead: f32,
    /// Uneven slots (Volume Candles).
    pub widths: Option<Arc<BarWidths>>,
    /// Sizes text with the painting context, for the shapes sized to their text.
    pub measure: TextMeasure,
    /// The script pane this maps (its instance id): `scale` is then the pane's own value scale and
    /// `plot` the part of the pane its values are drawn in. `None` for the price plot.
    pub pane: Option<u64>,
}

/// Everything a projected shape depends on besides the drawing: when it changes, cached
/// screen shapes are rebuilt.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct ProjectionKey {
    pane: Option<u64>,
    plot: Rect,
    /// A window moved to another display keeps its points and changes its pixels.
    pixels_per_point: f32,
    slot_width: f32,
    start: usize,
    lead: f32,
    /// The units before the first bar shown and of every bar, which uneven slots move.
    widths: Option<(u64, u64)>,
    /// Another market's prices can be the same numbers; a position's amounts are not.
    point_value: u64,
    /// The scale's range, its screen span, and whether it is logarithmic or inverted: turning
    /// the scale over moves every shape and leaves the rest of the tuple as it was.
    price: (f64, f64, f32, f32, bool, bool),
    drawn: SeriesKey,
    /// Apart from `drawn`: on a price-based chart a tick can change the market's candle and no bar.
    market: SeriesKey,
}

/// A series' length, first and last times, and its newest bar's open, high, low, close and volume:
/// a regression is fitted to prices, a VWAP and a profile to prices and volume, and the live bar
/// changes them without changing the bars' count or times.
#[derive(Clone, Copy, PartialEq)]
struct SeriesKey {
    len: usize,
    times: (i64, i64),
    newest: [u64; 5],
}

impl SeriesKey {
    fn of(bars: &[Kline]) -> Self {
        let first = bars.first().map_or(0, |bar| bar.open_time);
        let last = bars.last();
        Self {
            len: bars.len(),
            times: (first, last.map_or(0, |bar| bar.open_time)),
            newest: last.map_or([0; 5], |bar| {
                [bar.open, bar.high, bar.low, bar.close, bar.volume].map(f64::to_bits)
            }),
        }
    }
}

impl Projection<'_> {
    /// The open of the market's candle that holds `time_ms`: on a price-based chart the bars drawn
    /// are others, and one of them may have opened days before.
    pub(super) fn market_open(&self, time_ms: i64) -> i64 {
        TimeIndex::new(self.market, self.market_clock).open_of(time_ms)
    }

    /// The middle of the bar that holds `time_ms`.
    pub(in crate::ui) fn x(&self, time_ms: i64) -> f32 {
        self.x_at_index(self.times.index_of(time_ms))
    }

    /// Where the bar at (fractional) `index` of the bars the chart draws sits on screen.
    pub(in crate::ui) fn x_at_index(&self, index: f64) -> f32 {
        self.slots().centre(index)
    }

    /// The width of the slot of the bar at (fractional) `index`.
    pub(in crate::ui) fn width_at(&self, index: f64) -> f32 {
        self.slots().width_of(index.round())
    }

    /// [`Self::width_at`] of the bar at `time_ms`.
    pub(in crate::ui) fn width_at_time(&self, time_ms: i64) -> f32 {
        self.width_at(self.times.index_of(time_ms))
    }

    /// The (fractional) bar index at screen position `x`.
    pub(in crate::ui) fn index_at(&self, x: f32) -> f64 {
        self.slots().at(x) - 0.5
    }

    pub(in crate::ui) fn time(&self, x: f32) -> i64 {
        self.times.time_at(self.index_at(x))
    }

    pub(in crate::ui) fn point(&self, anchor: Anchor) -> Pos2 {
        Pos2::new(self.x(anchor.time_ms), self.scale.y(anchor.price))
    }

    /// Where an anchor of a drawing is: on its bar where `on_bars`
    /// ([`Drawing::stands_on_bars`]), else where it was put.
    pub(in crate::ui) fn place(&self, anchor: Anchor, on_bars: bool) -> Pos2 {
        if on_bars {
            self.point(anchor)
        } else {
            self.exact_point(anchor)
        }
    }

    /// The inverse of [`Self::anchor`]: where an anchor that belongs to no bar is
    /// (`Geometry::stands_on_bars`), between two bars too.
    pub(in crate::ui) fn exact_point(&self, anchor: Anchor) -> Pos2 {
        Pos2::new(
            self.x_at_index(self.times.place_of(anchor.time_ms)),
            self.scale.y(anchor.price),
        )
    }

    pub(in crate::ui) fn anchor(&self, point: Pos2) -> Anchor {
        Anchor {
            time_ms: self.time(point.x),
            price: self.scale.price(point.y),
        }
    }

    /// What the pointer at `point` points at: the anchor on the bar the crosshair's column
    /// stands on, at that bar's open (also before the first bar and after the last), and whether
    /// the magnet took the price from the bar. [`Self::anchor`] is for a screen point worked out
    /// from a shape's own size, which belongs to no bar.
    pub(in crate::ui) fn bar_anchor(&self, point: Pos2, magnet: MagnetMode) -> (Anchor, bool) {
        let column = self
            .slots()
            .middle_under(point.x, (self.plot.left(), self.plot.right()));
        // A script pane has no candle to snap to: its values are the script's own.
        if self.pane.is_none()
            && let Some(snapped) = snap::snap(point, column, self, magnet)
        {
            return (snapped, true);
        }
        let anchor = Anchor {
            time_ms: self.bar_time(column),
            price: self.scale.price(point.y),
        };
        (anchor, false)
    }

    /// `shaped`, a point held square or to an angle from `from`, moved onto the middle of the bar
    /// that takes it, its height following so that the shape stays, as TradingView's. A shape
    /// with any width keeps a bar of it, so that there is something to see: the next bar over, or
    /// the one on the other side at the plot's edge. A point straight above `from` stays there.
    pub(in crate::ui) fn on_column(&self, from: Pos2, shaped: Pos2) -> Pos2 {
        let slots = self.slots();
        let within = (self.plot.left(), self.plot.right());
        let mut x = slots.middle_under(shaped.x, within);
        let was = shaped.x - from.x;
        if was.abs() <= 0.5 {
            return Pos2::new(x, shaped.y);
        }
        if (x - from.x).abs() <= 0.5 {
            // By bar, not by distance: a wide slot swallows a step of an ordinary one.
            let own = slots.at(from.x).floor();
            let beside = |step: f64| slots.middle_under(slots.centre(own + step), within);
            let step = f64::from(was.signum());
            x = beside(step);
            if (x - from.x).abs() <= 0.5 {
                x = beside(-step);
            }
        }
        let scale = ((x - from.x) / was).abs();
        Pos2::new(x, from.y + (shaped.y - from.y) * scale)
    }

    /// The open of the bar whose slot holds `x`, on screen or not.
    pub(in crate::ui) fn bar_time(&self, x: f32) -> i64 {
        self.times.time_at(self.index_at(x).round())
    }

    /// Whole bar slots from the one holding `from` to the one holding `to`.
    pub(super) fn slots_between(&self, from: f32, to: f32) -> f64 {
        self.index_at(to).round() - self.index_at(from).round()
    }

    fn slots(&self) -> Slots {
        Slots {
            first: self.start as f64 - f64::from(self.lead),
            left: f64::from(self.plot.left()),
            width: f64::from(self.slot_width),
            widths: self.widths.clone(),
        }
    }

    pub(super) fn key(&self) -> ProjectionKey {
        ProjectionKey {
            pane: self.pane,
            plot: self.plot,
            pixels_per_point: self.pixels_per_point,
            slot_width: self.slot_width,
            widths: self.widths.as_ref().map(|widths| {
                let units = |slot: usize| widths.units_at(slot as f64).to_bits();
                (units(self.start), units(self.times.bars().len()))
            }),
            start: self.start,
            lead: self.lead,
            point_value: self.point_value.to_bits(),
            price: (
                self.scale.minimum,
                self.scale.maximum,
                self.scale.top,
                self.scale.height,
                self.scale.logarithmic,
                self.scale.inverted,
            ),
            drawn: SeriesKey::of(self.times.bars()),
            market: SeriesKey::of(self.market),
        }
    }

    /// The pointer clamped into the plot.
    pub(super) fn clamp(&self, point: Pos2) -> Pos2 {
        Pos2::new(
            point.x.clamp(self.plot.left(), self.plot.right()),
            point.y.clamp(self.plot.top(), self.plot.bottom()),
        )
    }
}
