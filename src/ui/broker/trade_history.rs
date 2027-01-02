//! Executions from the MetaTrader account, attached to the candles in the live chart.

use crate::model::chart::viewport::zoom::Slots;
use crate::model::metatrader::{ExecutionPoint, TradeMarkers};
use crate::ui::chart::card::PriceScale;
use crate::ui::drawing::geometry::clip_segment;
use crate::ui::{pine::geometry::arrow_shape, theme};
use degenview_brokers::Side;
use degenview_market_core::Kline;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};
use std::ops::Range;

pub(in crate::ui) fn paint(
    painter: &Painter,
    plot: Rect,
    scale: &PriceScale,
    slots: &Slots,
    bars: &[Kline],
    visible: Range<usize>,
    trades: &TradeMarkers,
) {
    let Some(shown) = bars.get(visible.start..visible.end.min(bars.len())) else {
        return;
    };
    let Some((first, last)) = shown.first().zip(shown.last()) else {
        return;
    };
    let position = |fill: ExecutionPoint| {
        let slot = candle_at(bars, fill.time_ms)?;
        let point = Pos2::new(slots.x(slot as f64 + 0.5), scale.y(fill.price));
        point.is_finite().then_some(point)
    };
    let painter = painter.with_clip_rect(plot);
    let first_link = trades
        .links
        .partition_point(|(_, exit)| exit.time_ms < first.open_time);
    for &(entry, exit) in &trades.links[first_link..] {
        if entry.time_ms > last.close_time {
            continue;
        }
        if let Some((a, b)) = position(entry).zip(position(exit))
            && let Some((from, to)) = clip_segment(a, b, plot)
        {
            let ink = theme::with_alpha(color(entry.side), 0.7);
            painter.extend(Shape::dashed_line(
                &[from, to],
                Stroke::new(1.0, ink),
                4.0,
                4.0,
            ));
        }
    }
    let first_fill = trades
        .fills
        .partition_point(|fill| fill.time_ms < first.open_time);
    for &fill in trades.fills[first_fill..]
        .iter()
        .take_while(|fill| fill.time_ms <= last.close_time)
    {
        if let Some(point) = position(fill).filter(|point| plot.contains(*point)) {
            let ink = color(fill.side);
            let arrow = arrow_shape(point, fill.side == Side::Buy, 12.0);
            if let Some(tail) = arrow.shaft {
                painter.rect_filled(tail, 0.0, ink);
            }
            painter.add(Shape::convex_polygon(
                arrow.head.to_vec(),
                ink,
                Stroke::new(1.0, theme::chrome()),
            ));
        }
    }
}

fn candle_at(bars: &[Kline], time_ms: i64) -> Option<usize> {
    let index = bars
        .partition_point(|bar| bar.open_time <= time_ms)
        .checked_sub(1)?;
    (time_ms <= bars[index].close_time).then_some(index)
}

fn color(side: Side) -> Color32 {
    match side {
        Side::Buy => theme::up(),
        Side::Sell => theme::down(),
    }
}
