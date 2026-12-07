//! Scrolling the chart to a bar, and the marker that says which bar it is.
//!
//! The Pine logs pane's "Scroll to bar" uses this. Like the locked cursor line, the marker is view
//! state: neither a drawing nor part of linked navigation, never saved, and gone after a few
//! seconds. The scroll itself only moves the viewport, so it never reruns a script or touches a
//! drawing; linked charts follow through the same time-range sync as any other pan.

use super::{ChartCard, Projection};
use crate::format;
use crate::model::chart::canvas::COLLAPSED_PANE_HEIGHT;
use crate::ui::chart::canvas::{self, CanvasStyle};
use crate::ui::theme;
use degenview_market_core::Kline;
use degenview_market_core::Timeframe;
use degenview_market_core::market::bucket::Grid;
use eframe::egui::{Align2, Color32, Painter, Pos2, Rect, Stroke, Vec2};
use std::time::{Duration, Instant};

/// How long the marker stays up.
pub const MARKER_LIFETIME: Duration = Duration::from_secs(5);

/// How a scroll to a time ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scrolled {
    /// The bar holding the time is on screen, marked.
    Done,
    /// The time is before the oldest bar held: the view went to that bar, and older history may
    /// bring the time within reach.
    BeforeHistory,
    /// There are no bars.
    NoBars,
}

/// The label a marked bar carries: the date for a daily or longer bar, the date and time below,
/// with seconds on a candle shorter than a minute.
pub fn marker_label(open_time_ms: i64, timeframe: Option<Timeframe>, grid: Grid) -> String {
    match timeframe {
        Some(timeframe) if !timeframe.is_intraday() => {
            // Keep the session date for calendar-period labels (daily and longer).
            let full = format::timestamp(grid.dated_ms(open_time_ms));
            full.split(' ').next().unwrap_or(&full).to_owned()
        }
        Some(timeframe) if timeframe.is_subminute() => {
            let offset_secs = crate::model::timezone::effective_offset_secs(open_time_ms);
            format::timestamp_seconds_with_offset(open_time_ms, offset_secs)
        }
        _ => {
            let offset_secs = crate::model::timezone::effective_offset_secs(open_time_ms);
            format::timestamp_with_offset(open_time_ms, offset_secs)
        }
    }
}

impl ChartCard {
    /// Scrolls so the bar holding `time_ms` sits in the middle of the view, and marks it. A time
    /// past the newest bar means the newest. The bars are the ones the chart draws: a price-based
    /// type's constructed bars, where scripts run and write their messages, else `candles`.
    pub fn scroll_to_time(&mut self, time_ms: i64, candles: &[Kline]) -> Scrolled {
        let constructed = self.constructed.clone();
        let candles = constructed
            .as_ref()
            .map_or(candles, |built| built.klines.as_slice());
        let total = candles.len();
        let Some(first) = candles.first() else {
            return Scrolled::NoBars;
        };
        let widths = self.bar_widths(candles);
        let axis = self.bar_axis(total, widths.as_deref());
        // Linked charts follow the move: the frame that draws next measures it from here.
        self.scroll_from.get_or_insert(self.viewport.horizontal);
        let horizontal = &mut self.viewport.horizontal;
        if time_ms < first.open_time {
            horizontal.right_offset = horizontal.offset_limits(axis).1;
            return Scrolled::BeforeHistory;
        }
        let index = candles
            .partition_point(|candle| candle.open_time <= time_ms)
            .saturating_sub(1);
        // The right edge lies half the bars shown (and half a unit), then the free slots, past
        // the bar's middle.
        let past = (horizontal.visible as f64 + 1.0) / 2.0 + axis.reserved as f64;
        horizontal.right_offset = axis.offset_at(axis.units_at(index as f64 + 0.5) + past);
        horizontal.clamp(axis);
        self.bar_marker = Some((candles[index].open_time, Instant::now()));
        Scrolled::Done
    }

    /// How many bars the view is scrolled back from the newest.
    #[cfg(test)]
    pub fn scrolled_back(&self) -> f64 {
        self.viewport.horizontal.right_offset
    }

    /// The open time of the bar the marker stands on, while it is up.
    #[cfg(test)]
    pub fn bar_marker(&self) -> Option<i64> {
        self.bar_marker
            .filter(|(_, since)| since.elapsed() < MARKER_LIFETIME)
            .map(|(time_ms, _)| time_ms)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_bar_marker(
        &self,
        painter: &Painter,
        projection: &Projection,
        plot: Rect,
        rect: Rect,
        pane_rects: &[Rect],
        style: &CanvasStyle,
        main_visible: bool,
        grid: Grid,
    ) {
        let Some((time_ms, since)) = self.bar_marker else {
            return;
        };
        let age = since.elapsed();
        if age >= MARKER_LIFETIME {
            return;
        }
        painter
            .ctx()
            .request_repaint_after(MARKER_LIFETIME - age + Duration::from_millis(20));
        let x = projection.x(time_ms);
        if !x.is_finite() || x < plot.left() || x > plot.right() {
            return;
        }
        let accent = theme::SYSTEM_ACCENT;
        let line = canvas::LineStyle {
            stroke: Stroke::new(1.5, accent),
            dash: crate::model::chart::kind::LineDash::Solid,
        };
        if main_visible {
            canvas::vertical(painter, x, (plot.top(), plot.bottom()), line);
        }
        for pane in pane_rects {
            if pane.height() > COLLAPSED_PANE_HEIGHT {
                canvas::vertical(painter, x, (pane.top(), pane.bottom()), line);
            }
        }
        let label = marker_label(time_ms, self.timeframe, grid);
        let width = (label.chars().count() as f32 * 6.4 + 20.0) * style.time_size / 9.0;
        let tag = Rect::from_center_size(
            Pos2::new(x, rect.bottom() - style.time_axis_height() / 2.0),
            Vec2::new(width, style.time_axis_height() - 6.0),
        )
        .intersect(Rect::from_min_max(
            Pos2::new(plot.left(), plot.bottom()),
            Pos2::new(plot.right(), rect.bottom()),
        ));
        painter.rect_filled(tag, 3.0, accent);
        painter.text(
            tag.center(),
            Align2::CENTER_CENTER,
            label,
            style.time_font(),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candles(count: i64) -> Vec<Kline> {
        (0..count)
            .map(|index| Kline {
                open_time: index * 3_600_000,
                close_time: (index + 1) * 3_600_000 - 1,
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.5,
                volume: 1.0,
            })
            .collect()
    }

    #[test]
    fn a_time_inside_the_bars_centres_its_bar_and_marks_it() {
        let bars = candles(500);
        let mut card = ChartCard::default();
        // 250.5 hours in: the bar that opened at hour 250.
        let outcome = card.scroll_to_time(250 * 3_600_000 + 1_800_000, &bars);
        assert_eq!(outcome, Scrolled::Done);
        let horizontal = card.viewport.horizontal;
        let centre = (499.0 - horizontal.right_offset) - horizontal.visible as f64 / 2.0;
        assert!((centre - 250.0).abs() < 1.0, "centred on {centre}");
        assert_eq!(card.bar_marker(), Some(250 * 3_600_000));
    }

    #[test]
    fn a_time_past_the_newest_bar_means_the_newest() {
        let bars = candles(100);
        let mut card = ChartCard::default();
        assert_eq!(
            card.scroll_to_time(10_000 * 3_600_000, &bars),
            Scrolled::Done
        );
        assert_eq!(card.bar_marker(), Some(99 * 3_600_000));
        assert!(card.viewport.horizontal.right_offset <= 0.0);
    }

    #[test]
    fn a_time_before_the_oldest_bar_goes_to_the_oldest_and_says_so() {
        let bars = candles(500);
        let mut card = ChartCard::default();
        assert_eq!(card.scroll_to_time(-5, &bars), Scrolled::BeforeHistory);
        let (_, oldest) = card.viewport.horizontal.offset_limits(500);
        assert_eq!(card.viewport.horizontal.right_offset, oldest);
        assert_eq!(card.bar_marker(), None, "nothing to mark yet");
    }

    #[test]
    fn a_scroll_over_volume_sized_slots_centres_the_bar_asked_for() {
        use crate::model::chart::canvas::visible_window_of;
        use crate::model::chart::kind::ChartType;
        // The oldest 200 trade a hundred times what the newest 300 do: far wider slots.
        let mut bars = candles(500);
        for bar in &mut bars[..200] {
            bar.volume = 100.0;
        }
        let mut card = ChartCard::default();
        card.set_chart_type(ChartType::VolumeCandles);
        card.set_market_volume(true);
        assert_eq!(card.scroll_to_time(100 * 3_600_000, &bars), Scrolled::Done);
        let widths = card.bar_widths(&bars).expect("volume");
        let horizontal = card.viewport.horizontal;
        let reserved = card.reserved_slots();
        let window = visible_window_of(
            500,
            horizontal.visible,
            horizontal.right_offset,
            reserved,
            Some(&widths),
        );
        assert!((window.start..window.end).contains(&100), "{window:?}");
        let axis = card.bar_axis(500, Some(&widths));
        let left =
            axis.right_edge(horizontal.right_offset) - (horizontal.visible + reserved) as f64;
        let middle = left + horizontal.visible as f64 / 2.0;
        // Half a unit past the bar's middle, as over even slots.
        assert!(
            (middle - widths.units_at(100.5) - 0.5).abs() < 1e-9,
            "{middle}"
        );
    }

    #[test]
    fn linked_charts_are_told_about_the_scroll() {
        use degenview_market_core::DataSource;
        let bars = candles(500);
        let mut card = ChartCard::default();
        card.scroll_to_time(100 * 3_600_000, &bars);
        // The next frame starts from where the view was before the scroll, so it sees the move.
        card.begin_sync_frame();
        card.end_sync_frame(("X", DataSource::Binance), &bars);
        assert!(card.sync_change.is_some());
        // And a frame after that has nothing new to report.
        card.begin_sync_frame();
        card.end_sync_frame(("X", DataSource::Binance), &bars);
        assert!(card.sync_change.is_none());
    }

    #[test]
    fn a_price_based_chart_scrolls_over_the_bars_it_draws() {
        use crate::model::chart::kind::{ChartType, SizeMethod, SizeRule};
        let mut bars = candles(300);
        for (index, bar) in bars.iter_mut().enumerate() {
            let close = 100.0 + ((index * 7) % 23) as f64 * 3.0;
            bar.open = close;
            bar.close = close;
            bar.high = close + 1.0;
            bar.low = close - 1.0;
        }
        let mut card = ChartCard::default();
        let style = card.chart_style_mut();
        style.chart_type = ChartType::Renko;
        style.renko.size = SizeRule {
            method: SizeMethod::Traditional,
            amount: 1.0,
            ..Default::default()
        };
        let built = card
            .constructed_series(
                &bars,
                ChartType::Renko,
                ("BTCUSDT", degenview_market_core::DataSource::Binance),
            )
            .expect("renko builds bars");
        assert_ne!(built.klines.len(), bars.len(), "the series differ");
        let middle = built.klines[built.klines.len() / 2].open_time;
        assert_eq!(card.scroll_to_time(middle, &bars), Scrolled::Done);
        assert_eq!(card.bar_marker(), Some(middle));
        let index = built.klines.partition_point(|bar| bar.open_time <= middle) - 1;
        let expected =
            (built.klines.len() - 1 - index) as f64 - card.viewport.horizontal.visible as f64 / 2.0;
        let (low, high) = card.viewport.horizontal.offset_limits(built.klines.len());
        assert!((card.viewport.horizontal.right_offset - expected.clamp(low, high)).abs() < 1e-9);
    }

    #[test]
    fn no_bars_is_no_scroll() {
        let mut card = ChartCard::default();
        let before = card.viewport.horizontal;
        assert_eq!(card.scroll_to_time(5, &[]), Scrolled::NoBars);
        assert_eq!(card.viewport.horizontal, before);
    }

    #[test]
    fn scrolling_never_touches_scripts_or_the_time_lock() {
        let bars = candles(300);
        let mut card = ChartCard::default();
        card.set_time_lock(Some(5));
        card.add_pine_instance(None, "S", "//@version=6\nindicator(\"S\")\n");
        card.scroll_to_time(100 * 3_600_000, &bars);
        assert_eq!(card.time_lock(), Some(5));
        assert_eq!(card.pine_instances().len(), 1);
    }

    #[test]
    fn a_marker_that_ran_out_is_gone() {
        let card = ChartCard {
            bar_marker: Some((7, Instant::now() - MARKER_LIFETIME - Duration::from_secs(1))),
            ..ChartCard::default()
        };
        assert_eq!(card.bar_marker(), None);
    }

    #[test]
    fn a_chart_of_seconds_writes_its_times_with_seconds() {
        let time = 1_700_000_022_000;
        let mut card = ChartCard::default();
        assert_eq!(card.time_text(time, Grid::Utc), "2023-11-14 22:13");
        card.set_timeframe(Timeframe::MINUTE_1);
        assert_eq!(card.time_text(time, Grid::Utc), "2023-11-14 22:13");
        card.set_timeframe(Timeframe::SECOND_30);
        assert_eq!(card.time_text(time, Grid::Utc), "2023-11-14 22:13:42");
    }

    #[test]
    fn the_label_has_the_detail_of_the_timeframe() {
        let time = 1_700_000_000_000;
        assert_eq!(
            marker_label(time, Some(Timeframe::HOUR_1), Grid::Utc),
            "2023-11-14 22:13"
        );
        assert_eq!(
            marker_label(time, Some(Timeframe::DAY_1), Grid::Utc),
            "2023-11-14"
        );
        assert_eq!(
            marker_label(time, Some(Timeframe::MONTH_1), Grid::Utc),
            "2023-11-14"
        );
        assert_eq!(marker_label(time, None, Grid::Utc), "2023-11-14 22:13");
        assert_eq!(
            marker_label(time + 22_000, Some(Timeframe::SECOND_15), Grid::Utc),
            "2023-11-14 22:13:42"
        );
    }

    #[test]
    fn marker_label_preserves_session_date_on_calendar_bars() {
        // 2026-07-01 00:00:00 UTC
        let july_first_ms = 1_782_864_000_000;
        crate::model::timezone::with_timezone(
            crate::model::timezone::ChartTimezone::NewYork,
            || {
                // Daily bar preserves the session date (2026-07-01), not rolling back to 2026-06-30.
                assert_eq!(
                    marker_label(july_first_ms, Some(Timeframe::DAY_1), Grid::Utc),
                    "2026-07-01"
                );
                // Intraday bar applies the timezone offset (UTC-4 in summer = 2026-06-30 20:00).
                assert_eq!(
                    marker_label(july_first_ms, Some(Timeframe::HOUR_1), Grid::Utc),
                    "2026-06-30 20:00"
                );
            },
        );
    }
}
