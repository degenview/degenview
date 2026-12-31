//! Painter helpers for chart drawings. Everything here works in screen space
//! (`Pos2`) so it is independent of the drawing model: `chart_card` projects
//! anchors through its time/price scales and hands the results to these helpers.

use crate::i18n::{tr, tr_n};
use crate::model::chart::sync::usual_spacing;
use crate::model::{Anchor, PriceFormat};
use crate::ui::chart::canvas::Backdrop;
use crate::ui::chart::price_text;
use crate::ui::theme;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::{Calendar, Resolved};
use degenview_market_core::market::line;
use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};

pub const HANDLE_RADIUS: f32 = 4.5;

/// How far from a line the pointer still picks it, on top of half the line's width, and how far
/// from a handle's middle it still takes the handle. Both are TradingView's for a mouse.
pub const HIT_TOLERANCE: f32 = 3.0;
pub const HANDLE_REACH: f32 = 8.0;

/// Which part of a two-corner ruler the pointer is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulerPart {
    Corner(RulerCorner),
    Edge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RulerCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl RulerCorner {
    pub const ALL: [RulerCorner; 4] = [
        RulerCorner::TopLeft,
        RulerCorner::TopRight,
        RulerCorner::BottomLeft,
        RulerCorner::BottomRight,
    ];

    pub fn is_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    pub fn is_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    pub fn position(self, rect: Rect) -> Pos2 {
        Pos2::new(
            if self.is_left() {
                rect.left()
            } else {
                rect.right()
            },
            if self.is_top() {
                rect.top()
            } else {
                rect.bottom()
            },
        )
    }
}

/// What a ruler measures. Pure data so the numbers are testable without a painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RulerReadout {
    pub price_delta: f64,
    pub percent: f64,
    pub bars: usize,
    pub span_secs: i64,
}

impl RulerReadout {
    /// `start`/`end` are the anchors in drawing order; `bars` is inclusive of both ends.
    pub fn new(start_price: f64, end_price: f64, bars: usize, span_secs: i64) -> Self {
        let price_delta = end_price - start_price;
        let percent = if start_price != 0.0 {
            price_delta / start_price.abs() * 100.0
        } else {
            0.0
        };
        Self {
            price_delta,
            percent,
            bars,
            span_secs: span_secs.abs(),
        }
    }

    /// A flat move counts as up, like the Swift card header's 0% change.
    pub fn is_upward(&self) -> bool {
        self.price_delta >= 0.0
    }

    fn sign(&self) -> &'static str {
        if self.price_delta < 0.0 { "-" } else { "+" }
    }

    pub fn percent_text(&self) -> String {
        format!("{}{:.2}%", self.sign(), self.percent.abs())
    }

    pub fn price_text(&self, format: PriceFormat) -> String {
        format!("{}{}", self.sign(), format.format(self.price_delta.abs()))
    }

    pub fn bars_text(&self) -> String {
        tr_n!(self.bars, "{count} bar", "{count} bars")
    }

    /// Empty under a minute, which the smallest candle still outlasts.
    pub fn duration_text(&self) -> String {
        duration(self.span_secs)
    }

    /// "23 bars · 1d 14h", or just the bars when there is no duration to report.
    pub fn coverage_text(&self) -> String {
        let duration = self.duration_text();
        if duration.is_empty() {
            self.bars_text()
        } else {
            tr!(
                "{bars} · {duration}",
                bars = self.bars_text(),
                duration = duration
            )
        }
    }
}

/// What an arrow measures between its two ends: the ruler's numbers plus the signed period
/// count and the on-screen angle. Pure, so the text is tested without a painter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowReadout {
    pub ruler: RulerReadout,
    /// The signed number of bars from the first end to the second (negative when it points back).
    pub periods: i64,
    /// The arrow's direction on screen in degrees, counter-clockwise from the +x axis
    /// (so an arrow rising to the right reads positive). This is the visual angle; TradingView
    /// does not document its own formula.
    pub angle_deg: f32,
}

impl ArrowReadout {
    pub fn new(
        start_price: f64,
        end_price: f64,
        bars: usize,
        periods: i64,
        span_secs: i64,
        start: Pos2,
        end: Pos2,
    ) -> Self {
        let delta = end - start;
        let angle_deg = if delta.length() > 1e-3 {
            (-delta.y).atan2(delta.x).to_degrees()
        } else {
            0.0
        };
        Self {
            ruler: RulerReadout::new(start_price, end_price, bars, span_secs),
            periods,
            angle_deg,
        }
    }

    /// The text lines for the enabled statistics, price and percent first.
    pub fn lines(
        &self,
        stats: &crate::model::drawings::style::ArrowStats,
        format: PriceFormat,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        match (stats.price_range, stats.percent) {
            (true, true) => lines.push(format!(
                "{} ({})",
                self.ruler.price_text(format),
                self.ruler.percent_text()
            )),
            (true, false) => lines.push(self.ruler.price_text(format)),
            (false, true) => lines.push(self.ruler.percent_text()),
            (false, false) => {}
        }
        let mut span = Vec::new();
        if stats.bars {
            span.push(self.ruler.bars_text());
        }
        if stats.time {
            let duration = self.ruler.duration_text();
            if !duration.is_empty() {
                span.push(duration);
            }
        }
        if !span.is_empty() {
            lines.push(span.join(" · "));
        }
        let mut shape = Vec::new();
        if stats.distance {
            shape.push(tr!(
                "{periods} periods",
                periods = format!("{:+}", self.periods)
            ));
        }
        if stats.angle {
            shape.push(format!("{:.0}°", self.angle_deg));
        }
        if !shape.is_empty() {
            lines.push(shape.join(" · "));
        }
        lines
    }
}

/// "1d 14h", "3h 5m", "42m"; empty below one minute.
pub fn duration(secs: i64) -> String {
    let minutes = secs / 60;
    if minutes < 1 {
        return String::new();
    }
    let (days, hours, mins) = (minutes / 1440, (minutes / 60) % 24, minutes % 60);
    match (days, hours, mins) {
        (0, 0, m) => tr!("{minutes}m", minutes = m),
        (0, h, 0) => tr!("{hours}h", hours = h),
        (0, h, m) => tr!("{hours}h {minutes}m", hours = h, minutes = m),
        (d, 0, _) => tr!("{days}d", days = d),
        (d, h, _) => tr!("{days}d {hours}h", days = d, hours = h),
    }
}

/// Maps times to the bars of a chart and back. A time is on the bar that holds it, the latest one
/// to open no later, whichever timeframe the time was set on ([`Self::index_of`]). Outside the data
/// the bars are those the series' calendar has there (so a stock's future skips its nights,
/// weekends and holidays), so a drawing anchored in the future or before the first bar still has a
/// position. A series whose bars follow no clock (a price-based chart) goes on at the average
/// interval, and a line of points at the usual spacing at that end, as linked charts count it
/// ([`usual_spacing`]).
pub struct TimeIndex<'a> {
    candles: &'a [Kline],
    /// How long a bar lasts before the oldest one and past the newest.
    spacing_before: f64,
    spacing_after: f64,
    calendar: Option<Calendar>,
}

impl<'a> TimeIndex<'a> {
    pub fn new(candles: &'a [Kline], calendar: Option<Calendar>) -> Self {
        let interval = match (candles.first(), candles.last()) {
            (Some(first), Some(last)) if candles.len() > 1 && last.open_time > first.open_time => {
                (last.open_time - first.open_time) as f64 / (candles.len() - 1) as f64
            }
            _ => 60_000.0,
        };
        let points = candles.len() > 1 && line::is_points(candles);
        let at = |newest| {
            if points {
                usual_spacing(candles, newest)
            } else {
                interval
            }
        };
        Self {
            candles,
            spacing_before: at(false),
            spacing_after: at(true),
            calendar,
        }
    }

    /// Bars from the one opening at `from` to `time_ms`, past either end of the data,
    /// where without a calendar a bar lasts `interval`.
    fn steps(&self, from: i64, time_ms: i64, interval: f64) -> f64 {
        match self.calendar {
            Some(calendar) => calendar.steps(from, time_ms),
            None => (time_ms - from) as f64 / interval,
        }
    }

    /// The inverse of `steps`.
    fn open_after(&self, from: i64, steps: f64, interval: f64) -> i64 {
        match self.calendar {
            Some(calendar) => calendar.after(from, steps),
            None => from + (steps * interval).round() as i64,
        }
    }

    pub fn len(&self) -> usize {
        self.candles.len()
    }

    /// The candle at `index`, if there is one.
    pub fn bar(&self, index: usize) -> Option<&'a Kline> {
        self.candles.get(index)
    }

    /// Every bar the chart draws (constructed, and cut at the replay cursor).
    pub fn bars(&self) -> &'a [Kline] {
        self.candles
    }

    /// Whole bars from the candle opening at `from` to the one that holds `time_ms`, on the
    /// calendar. The slack is for rounding: a bar's own open is never on the bar before. It is a
    /// part of a bar, seconds of a month, so a count it rounded up is held to that bar's open.
    fn counted(calendar: Calendar, from: i64, time_ms: i64) -> f64 {
        let steps = calendar.steps(from, time_ms);
        let bars = (steps + 1e-6).floor();
        if bars > steps && calendar.after(from, bars) > time_ms {
            bars - 1.0
        } else {
            bars
        }
    }

    /// Whole bars from the first candle to `time_ms`, before it.
    fn before(&self, first: &Kline, time_ms: i64) -> f64 {
        match self.calendar {
            Some(calendar) => Self::counted(calendar, first.open_time, time_ms),
            // The average interval changes with every candle and page of history, so a time stored
            // some bars away is only near that many now.
            None => self
                .steps(first.open_time, time_ms, self.spacing_before)
                .round()
                .min(-1.0),
        }
    }

    /// Whole bars from the last candle to `time_ms`, at or after its open.
    fn past(&self, last: &Kline, time_ms: i64) -> f64 {
        if let Some(calendar) = self.calendar {
            return Self::counted(calendar, last.open_time, time_ms);
        }
        // A price-based chart has several bars to a candle's time, so its bars' ends say nothing,
        // and a line's point has none.
        let ends = !line::is_points(self.candles)
            && ((last.close_time - last.open_time) as f64) < self.spacing_after;
        if ends && time_ms <= last.close_time {
            0.0
        } else {
            self.steps(last.open_time, time_ms, self.spacing_after)
                .round()
        }
    }

    /// The index of the candle that holds `time_ms`, a whole number: below zero before the first
    /// candle, and past the last one counted on.
    pub fn index_of(&self, time_ms: i64) -> f64 {
        let (Some(first), Some(last)) = (self.candles.first(), self.candles.last()) else {
            return 0.0;
        };
        let opened = |time: i64| {
            self.candles
                .partition_point(|candle| candle.open_time <= time)
        };
        // A candle's own stamp is that candle, whatever else the time could say.
        let stamped = opened(time_ms);
        if stamped > 0 && self.candles[stamped - 1].open_time == time_ms {
            return (stamped - 1) as f64;
        }
        let Resolved { at, is_date } = self.calendar.map_or(
            Resolved {
                at: time_ms,
                is_date: false,
            },
            |calendar| calendar.resolve(time_ms),
        );
        let taken = opened(at);
        if taken == 0 {
            // A stock's date whose session the loaded history begins within is on the first bar
            // there is of it, as it is once the day before is loaded. Only a shorter bar's open
            // says which session it is in: a longer one's is a date too.
            let begins_in_it = is_date
                && self.calendar.is_some_and(|calendar| {
                    let grid = calendar.grid;
                    grid.is_us_session()
                        && calendar.timeframe.is_intraday()
                        && grid.session_day(first.open_time) == grid.session_day(at)
                });
            return if begins_in_it {
                0.0
            } else {
                self.before(first, at)
            };
        }
        let index = (taken - 1) as f64;
        if taken == self.candles.len() {
            return index + self.past(last, at);
        }
        // A date before its first trade: the candle before it is another day's.
        let next = is_date
            && self.calendar.is_some_and(|calendar| {
                Self::counted(calendar, self.candles[taken - 1].open_time, at) >= 1.0
            });
        if next { index + 1.0 } else { index }
    }

    /// The open of the candle that holds `time_ms`.
    pub fn open_of(&self, time_ms: i64) -> i64 {
        self.time_at(self.index_of(time_ms))
    }

    /// Where `time_ms` lies between candle opens, for a place that belongs to no candle (a
    /// picture's corner): candle `i` is at `i`, and times between two are spread evenly.
    pub fn place_of(&self, time_ms: i64) -> f64 {
        let (Some(first), Some(last)) = (self.candles.first(), self.candles.last()) else {
            return 0.0;
        };
        let count = self.candles.len();
        let taken = self
            .candles
            .partition_point(|candle| candle.open_time <= time_ms);
        if taken == 0 {
            self.steps(first.open_time, time_ms, self.spacing_before)
        } else if taken == count {
            (count - 1) as f64 + self.steps(last.open_time, time_ms, self.spacing_after)
        } else {
            let (lower, upper) = (&self.candles[taken - 1], &self.candles[taken]);
            let width = (upper.open_time - lower.open_time).max(1) as f64;
            (taken - 1) as f64 + (time_ms - lower.open_time) as f64 / width
        }
    }

    /// The time of a point that was at `was` and is put at `now`: a point still on its candle keeps
    /// the time it had, which another timeframe may need, as on TradingView.
    pub fn kept(&self, was: i64, now: i64) -> i64 {
        if self.index_of(was) == self.index_of(now) {
            was
        } else {
            now
        }
    }

    /// Inverse of `place_of`.
    pub fn time_at(&self, index: f64) -> i64 {
        let (Some(first), Some(last)) = (self.candles.first(), self.candles.last()) else {
            return 0;
        };
        let top = (self.candles.len() - 1) as f64;
        if index <= 0.0 {
            self.open_after(first.open_time, index, self.spacing_before)
        } else if index >= top {
            self.open_after(last.open_time, index - top, self.spacing_after)
        } else {
            let lower = index.floor() as usize;
            let (a, b) = (&self.candles[lower], &self.candles[lower + 1]);
            a.open_time
                + ((index - lower as f64) * (b.open_time - a.open_time) as f64).round() as i64
        }
    }

    /// Candles covered by a span between two times, inclusive of both ends.
    pub fn bars_between(&self, first_ms: i64, second_ms: i64) -> usize {
        (self.index_of(second_ms) - self.index_of(first_ms)).abs() as usize + 1
    }
}

/// Ruler anchors with `corner` dragged to `to`, the opposite corner left in place.
/// Each axis is written to whichever stored anchor owns that edge, so the stored
/// start/end — and with them the measured direction — keep their meaning, and
/// dragging a corner past the opposite one flips the box without a special case.
pub fn resize_ruler(a: Anchor, b: Anchor, corner: RulerCorner, to: Anchor) -> (Anchor, Anchor) {
    let (mut a, mut b) = (a, b);
    if corner.is_left() == (a.time_ms <= b.time_ms) {
        a.time_ms = to.time_ms;
    } else {
        b.time_ms = to.time_ms;
    }
    if corner.is_top() == (a.price >= b.price) {
        a.price = to.price;
    } else {
        b.price = to.price;
    }
    (a, b)
}

/// The neutral that marks a drawing on a chart painted `backdrop`: a gray that stands off it,
/// whatever the drawing's own colour and the app's theme.
pub(super) fn mark_color(backdrop: Color32) -> Color32 {
    backdrop.lerp_to_gamma(price_text::on_color(backdrop), 0.6)
}

/// What a grab point looks like.
#[derive(Clone, Copy, Debug)]
pub(super) enum HandleGlyph {
    /// A point of the drawing, or a corner that resizes both ways: a ring.
    Point,
    /// A side that changes one extent: a rounded square.
    Side,
}

/// One grab point: the chart's own colour inside a thin neutral outline. `see_through` marks a
/// control point, which lets what is under it show.
pub(super) fn draw_handle(
    painter: &Painter,
    at: Pos2,
    glyph: HandleGlyph,
    see_through: bool,
    backdrop: Color32,
) {
    let fill = if see_through {
        theme::with_alpha_byte(backdrop, 120)
    } else {
        backdrop
    };
    let outline = Stroke::new(1.5, mark_color(backdrop));
    match glyph {
        HandleGlyph::Point => {
            painter.circle(at, HANDLE_RADIUS, fill, outline);
        }
        HandleGlyph::Side => {
            let square = Rect::from_center_size(at, Vec2::splat(2.0 * HANDLE_RADIUS));
            painter.rect(square, 2.0, fill, outline, StrokeKind::Middle);
        }
    }
}

/// A ruler rectangle with its readout card. Green when measured upward, red downward.
pub fn draw_ruler(
    painter: &Painter,
    plot: Rect,
    rect: Rect,
    readout: &RulerReadout,
    format: PriceFormat,
    dashed_draft: bool,
    // The chart's backdrop, while the ruler shows its handles.
    handles_on: Option<Backdrop>,
) {
    let color = if readout.is_upward() {
        theme::up()
    } else {
        theme::down()
    };
    let clipped = painter.with_clip_rect(plot);
    clipped.rect_filled(rect, 0.0, theme::with_alpha_byte(color, 36));
    if dashed_draft {
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ];
        clipped.add(egui::Shape::dashed_line(
            &corners,
            Stroke::new(1.0, color),
            4.0,
            3.0,
        ));
    } else {
        clipped.rect_stroke(rect, 0.0, Stroke::new(1.0, color), StrokeKind::Inside);
    }
    if let Some(backdrop) = handles_on {
        for corner in RulerCorner::ALL {
            let at = corner.position(rect);
            draw_handle(&clipped, at, HandleGlyph::Point, false, backdrop.at(at.y));
        }
    }

    // Readout card: centred under the box (above it when there is no room).
    let lines = [
        format!(
            "{} ({})",
            readout.percent_text(),
            readout.price_text(format)
        ),
        readout.coverage_text(),
    ];
    let card_size = Vec2::new(150.0, 38.0);
    let mut top = rect.bottom() + 6.0;
    if top + card_size.y > plot.bottom() {
        top = (rect.top() - 6.0 - card_size.y).max(plot.top());
    }
    let left = (rect.center().x - card_size.x / 2.0)
        .clamp(plot.left(), (plot.right() - card_size.x).max(plot.left()));
    let card = Rect::from_min_size(Pos2::new(left, top), card_size);
    painter.rect(
        card,
        4.0,
        theme::chrome().gamma_multiply(0.95),
        Stroke::new(1.0, color),
        StrokeKind::Inside,
    );
    painter.text(
        card.center_top() + Vec2::new(0.0, 12.0),
        Align2::CENTER_CENTER,
        &lines[0],
        FontId::monospace(10.0),
        color,
    );
    painter.text(
        card.center_bottom() - Vec2::new(0.0, 11.0),
        Align2::CENTER_CENTER,
        &lines[1],
        FontId::monospace(9.0),
        theme::text_secondary(),
    );
}

/// Hit-test a ruler rectangle: corners resize, edges move, the interior is not a
/// target so a new measurement can start inside an old one.
pub fn hit_ruler(rect: Rect, pointer: Pos2) -> Option<RulerPart> {
    for corner in RulerCorner::ALL {
        if corner.position(rect).distance(pointer) <= HANDLE_REACH {
            return Some(RulerPart::Corner(corner));
        }
    }
    let outer = rect.expand(HIT_TOLERANCE);
    let inner = rect.shrink(HIT_TOLERANCE);
    (outer.contains(pointer) && !inner.contains(pointer)).then_some(RulerPart::Edge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::chart::sync::TimeAxis;
    use degenview_market_core::Timeframe;
    use degenview_market_core::calendar::days_from_civil;
    use degenview_market_core::market::bucket::Grid;

    #[test]
    fn readout_up_and_down() {
        let up = RulerReadout::new(100.0, 104.23, 10, 3600);
        assert!(up.is_upward());
        assert_eq!(up.percent_text(), "+4.23%");
        let down = RulerReadout::new(100.0, 90.0, 1, 30);
        assert!(!down.is_upward());
        assert_eq!(down.percent_text(), "-10.00%");
        assert_eq!(down.coverage_text(), "1 bar");
    }

    #[test]
    fn the_ruler_writes_its_price_as_the_chart_does() {
        use crate::model::SmallPrices;
        let tiny = RulerReadout::new(0.000_001, 0.000_003_78, 3, 60);
        assert_eq!(tiny.price_text(PriceFormat::AUTO), "+0.0₅278");
        let written = PriceFormat {
            decimals: None,
            small: SmallPrices::Decimals,
            in_units: false,
        };
        assert_eq!(tiny.price_text(written), "+0.00000278");
        let down = RulerReadout::new(67_432.19, 65_000.0, 3, 60);
        assert_eq!(down.price_text(PriceFormat::AUTO), "-2,432");
        let pinned = PriceFormat {
            decimals: Some(2),
            small: SmallPrices::ZeroCount,
            in_units: false,
        };
        assert_eq!(down.price_text(pinned), "-2,432.19");
    }

    #[test]
    fn an_arrow_reads_out_only_the_statistics_that_are_on() {
        use crate::model::drawings::style::ArrowStats;
        let up = ArrowReadout::new(
            100.0,
            110.0,
            11,
            10,
            36_000,
            Pos2::new(0.0, 100.0),
            Pos2::new(100.0, 0.0),
        );
        assert!((up.angle_deg - 45.0).abs() < 1e-3);
        assert!(
            up.lines(&ArrowStats::default(), PriceFormat::AUTO)
                .is_empty()
        );
        let all = ArrowStats {
            price_range: true,
            percent: true,
            bars: true,
            time: true,
            distance: true,
            angle: true,
            ..ArrowStats::default()
        };
        assert_eq!(
            up.lines(&all, PriceFormat::AUTO),
            vec![
                "+10.00 (+10.00%)".to_owned(),
                "11 bars · 10h".to_owned(),
                "+10 periods · 45°".to_owned()
            ]
        );
        let only_percent = ArrowStats {
            percent: true,
            ..ArrowStats::default()
        };
        assert_eq!(
            up.lines(&only_percent, PriceFormat::AUTO),
            vec!["+10.00%".to_owned()]
        );
        // Pointing back and down: negative periods, an angle in the third quadrant.
        let back = ArrowReadout::new(
            110.0,
            100.0,
            3,
            -2,
            30,
            Pos2::new(100.0, 0.0),
            Pos2::new(0.0, 100.0),
        );
        assert!((back.angle_deg + 135.0).abs() < 1e-3);
        let lines = back.lines(&all, PriceFormat::AUTO);
        assert!(lines[0].starts_with("-10"), "{lines:?}");
        assert!(
            lines[1] == "3 bars",
            "under a minute shows no duration: {lines:?}"
        );
        assert!(lines[2].starts_with("-2 periods"), "{lines:?}");
        // A zero-length arrow has a defined angle.
        let dot = ArrowReadout::new(1.0, 1.0, 1, 0, 0, Pos2::ZERO, Pos2::ZERO);
        assert_eq!(dot.angle_deg, 0.0);
    }

    #[test]
    fn flat_move_is_upward_and_signed() {
        let flat = RulerReadout::new(100.0, 100.0, 2, 0);
        assert!(flat.is_upward());
        assert_eq!(flat.percent_text(), "+0.00%");
    }

    #[test]
    fn zero_start_has_zero_percent() {
        assert_eq!(RulerReadout::new(0.0, 5.0, 1, 0).percent, 0.0);
    }

    #[test]
    fn durations() {
        assert_eq!(duration(59), "");
        assert_eq!(duration(42 * 60), "42m");
        assert_eq!(duration(3 * 3600 + 5 * 60), "3h 5m");
        assert_eq!(duration(3 * 3600), "3h");
        assert_eq!(duration(86_400 + 14 * 3600), "1d 14h");
        assert_eq!(duration(2 * 86_400), "2d");
    }

    #[test]
    fn coverage_joins_bars_and_duration() {
        let readout = RulerReadout::new(1.0, 2.0, 23, 86_400 + 14 * 3600);
        assert_eq!(readout.coverage_text(), "23 bars · 1d 14h");
    }

    fn candles(times: &[i64]) -> Vec<Kline> {
        times
            .iter()
            .map(|time| Kline {
                open_time: *time,
                close_time: *time + 59_999,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 0.0,
            })
            .collect()
    }

    #[test]
    fn a_place_round_trips_inside_and_outside() {
        let data = candles(&[1_000, 2_000, 3_000, 4_000]);
        let index = TimeIndex::new(&data, None);
        assert_eq!(index.place_of(1_000), 0.0);
        assert_eq!(index.place_of(3_500), 2.5);
        assert_eq!(index.place_of(5_000), 4.0);
        assert_eq!(index.place_of(0), -1.0);
        for time in [0, 1_000, 2_250, 4_000, 6_000] {
            assert_eq!(index.time_at(index.place_of(time)), time);
        }
    }

    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;

    fn date(month: i64, day: i64) -> i64 {
        days_from_civil(2026, month, day) * DAY
    }

    /// The opens of `count` bars of a chart from `first` on.
    fn opens(calendar: Calendar, first: i64, count: i64) -> Vec<i64> {
        (0..count)
            .map(|bar| calendar.after(first, bar as f64))
            .collect()
    }

    /// The charts of one market from Monday 3 August 2026 on, twelve weeks of them: the hours
    /// from `open` on that day, longer bars stamped `stamp` after the UTC midnight of their date.
    fn charts(grid: Grid, open: i64, stamp: i64) -> Vec<(Calendar, Vec<i64>)> {
        let monday = date(8, 3);
        let (hours, four_hours) = if grid == Grid::Utc {
            (24 * 84, 6 * 84)
        } else {
            (7 * 60, 2 * 60)
        };
        let days = if grid == Grid::Utc { 84 } else { 60 };
        [
            (Timeframe::HOUR_1, monday + open, hours),
            (Timeframe::HOUR_4, monday + open, four_hours),
            (Timeframe::DAY_1, monday + stamp, days),
            (Timeframe::WEEK_1, monday + stamp, 12),
            // August began on a Saturday.
            (Timeframe::MONTH_1, date(8, 1) + stamp, 3),
        ]
        .map(|(timeframe, first, count)| {
            let calendar = Calendar { grid, timeframe };
            (calendar, opens(calendar, first, count))
        })
        .into()
    }

    /// A point set on any bar of any chart is, on every other one, on the last bar that had
    /// started to trade by then, and on its own bar where it was set. A chart that has loaded
    /// only some of the bars counts on to the same one.
    #[test]
    fn a_time_is_on_the_bar_that_holds_it_on_every_timeframe() {
        for (grid, open, stamp) in [
            (Grid::Utc, 0, 0),
            // New York midnight (Alpaca) and UTC midnight (Yahoo), Labor Day in between.
            (Grid::UsEquities, 13 * HOUR + HOUR / 2, 4 * HOUR),
            (Grid::UsEquities, 13 * HOUR + HOUR / 2, 0),
        ] {
            let charts = charts(grid, open, stamp);
            for (set_on, times) in &charts {
                for (calendar, bars) in &charts {
                    let starts: Vec<i64> = bars.iter().map(|&bar| calendar.opens_at(bar)).collect();
                    let whole = candles(bars);
                    let part = bars.len() / 3..bars.len() * 2 / 3;
                    let some = &whole[part.clone()];
                    for &time in times {
                        let traded = set_on.opens_at(time);
                        if traded < starts[0] || traded >= starts[starts.len() - 1] {
                            continue;
                        }
                        let wanted = (starts.partition_point(|&start| start <= traded) - 1) as f64;
                        let case = format!(
                            "{grid:?}+{stamp} {time} of {:?} on {:?}",
                            set_on.timeframe, calendar.timeframe
                        );
                        let index = TimeIndex::new(&whole, Some(*calendar));
                        assert_eq!(index.index_of(time), wanted, "{case}");
                        let index = TimeIndex::new(some, Some(*calendar));
                        let counted = wanted - part.start as f64;
                        assert_eq!(index.index_of(time), counted, "{case}, not all loaded");
                    }
                }
            }
        }
    }

    #[test]
    fn a_date_whose_first_bars_are_missing_is_the_first_bar_there_is() {
        let hourly = |grid| Calendar {
            grid,
            timeframe: Timeframe::HOUR_1,
        };
        // Wednesday's last bar, then a Thursday whose 09:30 bar had no trade.
        let half = HOUR / 2;
        let data = candles(&[
            date(9, 2) + 19 * HOUR + half,
            date(9, 3) + 14 * HOUR + half,
            date(9, 3) + 15 * HOUR + half,
        ]);
        let index = TimeIndex::new(&data, Some(hourly(Grid::UsEquities)));
        for stamp in [0, 4 * HOUR] {
            assert_eq!(index.index_of(date(9, 3) + stamp), 1.0);
        }
        // A moment of trading with no bar of its own is on the one before.
        assert_eq!(index.index_of(date(9, 3) + 13 * HOUR + half), 0.0);
        // The history may begin within that day: the same bar then, as with the day before loaded.
        let begun = candles(&[date(9, 3) + 14 * HOUR + half, date(9, 3) + 15 * HOUR + half]);
        let index = TimeIndex::new(&begun, Some(hourly(Grid::UsEquities)));
        for stamp in [0, 4 * HOUR] {
            assert_eq!(index.index_of(date(9, 3) + stamp), 0.0);
        }
        // An earlier date is still counted back to: the 09:30 slot and Wednesday's seven bars.
        assert_eq!(index.index_of(date(9, 2)), -8.0);
        // A market whose hours nobody modelled: its day is stamped at midnight too.
        let data = candles(&[date(9, 2) + 14 * HOUR, date(9, 3) + 7 * HOUR]);
        let index = TimeIndex::new(&data, Some(hourly(Grid::Utc)));
        assert_eq!(index.index_of(date(9, 3)), 1.0);
    }

    /// Two seconds is less than the slack a month's count is given.
    #[test]
    fn a_time_just_before_a_bar_opens_is_on_the_bar_before_it() {
        let monthly = Calendar {
            grid: Grid::Utc,
            timeframe: Timeframe::MONTH_1,
        };
        let data = candles(&[date(8, 1), date(9, 1)]);
        let index = TimeIndex::new(&data, Some(monthly));
        assert_eq!(index.index_of(date(11, 1) - 2_000), 2.0);
        assert_eq!(index.index_of(date(11, 1)), 3.0);
        assert_eq!(index.index_of(date(8, 1) - 2_000), -1.0);
    }

    #[test]
    fn a_bar_past_uneven_ones_is_read_back_as_itself() {
        let data = candles(&[0, 700, 2_000, 2_001, 3_700, 5_333, 7_001, 7_002]);
        let index = TimeIndex::new(&data, None);
        for bar in -40..60 {
            let bar = f64::from(bar);
            assert_eq!(index.index_of(index.time_at(bar)), bar);
        }
    }

    /// Without a calendar a point past the data is stored some average intervals away, and the
    /// average is another one after the next page of history.
    #[test]
    fn a_time_past_the_data_stays_on_its_bar_when_the_average_changes() {
        let held = candles(&[100_000, 160_000, 220_000, 280_000]);
        let stored = TimeIndex::new(&held, None).time_at(23.0);
        // An older page with a gap in it: 60 seconds a bar become 61.5.
        let paged = candles(&[34_000, 100_000, 160_000, 220_000, 280_000]);
        let index = TimeIndex::new(&paged, None);
        assert_eq!(index.index_of(stored), 24.0);
        // And one before the data, with a newer candle that came late.
        let stored = TimeIndex::new(&held, None).time_at(-20.0);
        let grown = candles(&[100_000, 160_000, 220_000, 280_000, 345_000]);
        assert_eq!(TimeIndex::new(&grown, None).index_of(stored), -20.0);
    }

    #[test]
    fn a_time_inside_the_last_bar_is_on_it_without_a_calendar() {
        // The average is over half a bar more than a bar, as over a weekend.
        let data = candles(&[0, 60_000, 200_000]);
        let index = TimeIndex::new(&data, None);
        assert_eq!(index.index_of(200_000 + 59_000), 2.0);
        assert_eq!(index.index_of(300_000), 3.0);
        assert_eq!(
            index.index_of(-10_000),
            -1.0,
            "never on a bar that opens later"
        );
    }

    /// 17:00 seen on a chart of regular hours, whose last bar opened at 15:30.
    #[test]
    fn the_hours_after_a_close_are_on_its_last_bar_past_the_data_too() {
        let hourly = Calendar {
            grid: Grid::UsEquities,
            timeframe: Timeframe::HOUR_1,
        };
        let open = |day: i64| date(9, day) + 13 * HOUR + HOUR / 2;
        let data = candles(&opens(hourly, open(3), 7));
        let index = TimeIndex::new(&data, Some(hourly));
        assert_eq!(data[6].open_time, date(9, 3) + 19 * HOUR + HOUR / 2);
        // 17:00 on Thursday, 05:00 on Friday, then Friday's open.
        assert_eq!(index.index_of(date(9, 3) + 21 * HOUR), 6.0);
        assert_eq!(index.index_of(date(9, 4) + 9 * HOUR), 6.0);
        assert_eq!(index.index_of(open(4)), 7.0);
        // Friday's evening and the weekend of Labor Day: Friday's last bar.
        assert_eq!(index.index_of(date(9, 7) + 15 * HOUR), 13.0);
        // Before the first bar: Wednesday at 17:00 and Thursday at 05:00.
        assert_eq!(index.index_of(date(9, 2) + 21 * HOUR), -1.0);
        assert_eq!(index.index_of(date(9, 3) + 9 * HOUR), -1.0);
    }

    #[test]
    fn a_line_runs_past_its_ends_as_linked_charts_count_it() {
        // A gap after the oldest point, and a newest one stamped when it was taken, which closes
        // when the ask on it was read.
        let mut data: Vec<Kline> = candles(&[0, 9_000, 10_000, 11_000, 12_000, 13_000, 14_700])
            .into_iter()
            .map(|bar| Kline {
                close_time: bar.open_time,
                ..bar
            })
            .collect();
        let mut unasked = data.clone();
        data[6].close_time += 700;
        let index = TimeIndex::new(&data, None);
        // When the ask was read says nothing about where a time falls.
        unasked[6].close_time = unasked[6].open_time;
        for after in [0, 300, 600, 700, 1_600] {
            let time = data[6].open_time + after;
            assert_eq!(
                index.index_of(time),
                TimeIndex::new(&unasked, None).index_of(time),
                "{after} ms after the newest point"
            );
        }
        assert_eq!(index.time_at(-2.0), -2_000);
        assert_eq!(index.time_at(9.0), 17_700);
        let linked = TimeAxis::new(&data);
        for slot in [-2.0, 9.0] {
            assert_eq!(Some(index.time_at(slot) as f64), linked.time_at(slot));
            // A point stored there is on the bar the linked charts mark.
            assert_eq!(index.index_of(index.time_at(slot)), slot);
        }
    }

    #[test]
    fn bars_between_is_inclusive() {
        let data = candles(&[0, 1_000, 2_000, 3_000]);
        let index = TimeIndex::new(&data, None);
        assert_eq!(index.bars_between(1_000, 2_000), 2);
        assert_eq!(index.bars_between(2_000, 2_000), 1);
        assert_eq!(index.bars_between(3_000, 0), 4);
    }

    #[test]
    fn time_index_survives_empty_and_single() {
        assert_eq!(TimeIndex::new(&[], None).index_of(5), 0.0);
        let one = candles(&[10_000]);
        let index = TimeIndex::new(&one, None);
        assert_eq!(index.index_of(10_000), 0.0);
        assert_eq!(index.time_at(1.0), 70_000);
    }

    #[test]
    fn resize_ruler_flips_past_opposite_corner() {
        let a = Anchor {
            time_ms: 100,
            price: 10.0,
        };
        let b = Anchor {
            time_ms: 200,
            price: 20.0,
        };
        // Drag the bottom-left (earliest, lowest) corner left and down.
        let (a2, b2) = resize_ruler(
            a,
            b,
            RulerCorner::BottomLeft,
            Anchor {
                time_ms: 50,
                price: 5.0,
            },
        );
        assert_eq!((a2.time_ms, a2.price), (50, 5.0));
        assert_eq!((b2.time_ms, b2.price), (200, 20.0));
        // Drag the same corner past the top-right: the anchor that owned it moves, the
        // other stays, and the box now reads as flipped.
        let (a3, b3) = resize_ruler(
            a,
            b,
            RulerCorner::BottomLeft,
            Anchor {
                time_ms: 300,
                price: 30.0,
            },
        );
        assert_eq!((a3.time_ms, a3.price), (300, 30.0));
        assert_eq!((b3.time_ms, b3.price), (200, 20.0));
    }

    #[test]
    fn ruler_hit_prefers_corners_and_skips_interior() {
        let rect = Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(110.0, 60.0));
        assert_eq!(
            hit_ruler(rect, Pos2::new(11.0, 11.0)),
            Some(RulerPart::Corner(RulerCorner::TopLeft))
        );
        assert_eq!(
            hit_ruler(rect, Pos2::new(60.0, 10.0)),
            Some(RulerPart::Edge)
        );
        assert_eq!(hit_ruler(rect, Pos2::new(60.0, 35.0)), None);
    }
}
