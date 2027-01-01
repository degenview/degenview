//! The Portfolio Value Chart card: total value over time, coloured by whether the portfolio is
//! above what was put in, with a live point, a dashed line at today's value and a snapped
//! crosshair. The range switch and the headline figures are the card's controls row.

use super::{axis_text, dashed_h, dashed_v, loading_pill, reveal, tone_color, tooltip};
use crate::i18n::tr;
use crate::model::portfolio::PortfolioCurrency;
use crate::model::portfolio::card::{CardData, PortfolioCard};
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::icons::Icon;
use crate::ui::kit::{
    self,
    time_text::{clock_time, date_text},
};
use crate::ui::portfolio::charts::empty_message;
use crate::ui::portfolio::charts::history::{
    HistoryPlot, prepared_points, profit_color, value_bounds,
};
use crate::ui::theme;
use eframe::egui::{Align2, Color32, Id, Painter, Pos2, Rect, Stroke, Ui, Vec2};

const LEFT_MARGIN: f32 = 6.0;
const TOP_MARGIN: f32 = 8.0;
const BOTTOM_MARGIN: f32 = 20.0;
/// A tick for about every this much height.
const TICK_SPACING: f32 = 46.0;

/// How many value ticks fit `height`: at least a floor and a ceiling.
pub(super) fn tick_count(height: f32) -> usize {
    ((height / TICK_SPACING).floor() as usize + 1).clamp(2, 5)
}

/// The plot inside `area`, leaving `label_width` of gutter on the right for the value labels.
pub(super) fn plot_rect(area: Rect, label_width: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(area.left() + LEFT_MARGIN, area.top() + TOP_MARGIN),
        Pos2::new(
            (area.right() - label_width - 6.0).max(area.left() + LEFT_MARGIN + 20.0),
            (area.bottom() - BOTTOM_MARGIN).max(area.top() + TOP_MARGIN + 20.0),
        ),
    )
}

/// The headline: today's total and what the range gained or lost.
pub(super) fn paint_summary(ui: &Ui, row: Rect, card: &PortfolioCard, data: &CardData) {
    let centre_y = row.center().y;
    let total = if data.loading {
        "—".to_owned()
    } else {
        data.formatter.money(data.total_value)
    };
    let galley = super::fitted(
        ui,
        &total,
        17.0,
        12.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        (row.width() * 0.6).max(40.0),
    );
    let width = galley.size().x;
    ui.painter().galley(
        Pos2::new(row.left(), centre_y - galley.size().y / 2.0),
        galley,
        Color32::PLACEHOLDER,
    );
    let Some(change) = data.period_change.filter(|_| !data.loading) else {
        return;
    };
    let tone = data.formatter.tone(Some(change.profit));
    let color = tone_color(tone);
    let arrow = if change.profit >= 0.0 { "↗" } else { "↘" };
    let remaining = row.width() - width - 10.0;
    let full = match change.percentage {
        Some(fraction) => tr!(
            "{arrow} {amount} · {percent}",
            arrow = arrow,
            amount = data.formatter.signed_money(change.profit),
            percent = data.formatter.signed_percent(fraction, 2)
        ),
        None => tr!(
            "{arrow} {amount}",
            arrow = arrow,
            amount = data.formatter.signed_money(change.profit)
        ),
    };
    let short = match change.percentage {
        Some(fraction) => tr!(
            "{arrow} {amount}",
            arrow = arrow,
            amount = data.formatter.signed_percent(fraction, 2)
        ),
        None => full.clone(),
    };
    let probe = kit::galley(ui, &full, 11.0, kit::SEMIBOLD, color, f32::INFINITY);
    let text = if probe.size().x + 14.0 <= remaining {
        full
    } else {
        short
    };
    if remaining > 50.0 {
        super::chip(
            ui,
            Pos2::new(row.left() + width + 10.0, centre_y),
            &text,
            color,
            remaining,
        );
    }
    let _ = card;
}

pub(super) fn paint(
    ui: &Ui,
    area: Rect,
    id: Id,
    card: &PortfolioCard,
    data: &CardData,
    pointer: Option<Pos2>,
) {
    if data.loading {
        loading_pill(ui, area, tr!("Loading market data…"));
        return;
    }
    if data.loading_history && data.history.is_empty() {
        loading_pill(ui, area, tr!("Building history…"));
        return;
    }
    let points = prepared_points(
        &data.history,
        data.total_value,
        card.range,
        data.now_ms,
        false,
    );
    let Some(bounds) = value_bounds(&points) else {
        empty_message(
            ui,
            area,
            Icon::ChartUptrend,
            tr!("No History Yet"),
            tr!("History builds from transaction dates and market candles."),
        );
        return;
    };
    let scale = ValueScale::new(area, bounds, data.formatter);
    let plot = HistoryPlot::new(plot_rect(area, scale.label_width(ui)), &points, bounds);
    let painter = ui.painter_at(area);
    scale.paint(ui, &painter, &plot);

    // The line draws in from the left when the range or the card first appears.
    let progress = reveal(ui.ctx(), id.with(("draw", card.range.title())), 0.55);
    let drawn = Rect::from_min_max(
        area.min,
        Pos2::new(
            plot.rect.left() + plot.rect.width() * progress + 3.0,
            area.bottom(),
        ),
    )
    .intersect(area);
    plot.paint_line(&painter.with_clip_rect(drawn), 2.0, (0.24, 0.0));
    if progress >= 1.0 {
        paint_today(ui, &painter, &plot, &scale);
    }
    for (x, anchor, label) in plot.axis_labels(card.range, data.utc_offset_secs) {
        axis_text(ui, Pos2::new(x, plot.rect.bottom() + 6.0), anchor, &label);
    }
    if let Some(index) = plot.hovered(pointer) {
        paint_crosshair(ui, &painter, &plot, index, data);
    }
}

/// The value axis: a tick every so often, with its value in the gutter unless values are hidden.
struct ValueScale {
    currency: PortfolioCurrency,
    /// The value between two ticks, which decides how finely labels are written.
    step: f64,
    /// Bottom to top.
    labels: Vec<String>,
    privacy: bool,
}

impl ValueScale {
    fn new(area: Rect, (minimum, maximum): (f64, f64), formatter: PortfolioValueFormatter) -> Self {
        let spread = maximum - minimum;
        let ticks = tick_count(area.height() - TOP_MARGIN - BOTTOM_MARGIN);
        let step = spread / (ticks - 1) as f64;
        let labels = (0..ticks)
            .map(|tick| {
                let fraction = tick as f64 / (ticks - 1) as f64;
                formatter
                    .currency
                    .format_compact(minimum + spread * fraction, step)
            })
            .collect();
        Self {
            currency: formatter.currency,
            step,
            labels,
            privacy: formatter.privacy,
        }
    }

    /// The gutter the labels need.
    fn label_width(&self, ui: &Ui) -> f32 {
        if self.privacy {
            return 0.0;
        }
        let widest = self
            .labels
            .iter()
            .map(|label| {
                kit::galley(ui, label, 10.0, kit::REGULAR, Color32::WHITE, f32::INFINITY)
                    .size()
                    .x
            })
            .fold(0.0, f32::max);
        widest + 6.0
    }

    /// Grid and labels, bottom to top. A label the badge of today's value would sit on is left
    /// out: the badge says it better.
    fn paint(&self, ui: &Ui, painter: &Painter, plot: &HistoryPlot) {
        let rect = plot.rect;
        let today = plot.line.last().map_or(rect.bottom(), |spot| spot.y);
        for (tick, label) in self.labels.iter().enumerate() {
            let fraction = tick as f32 / (self.labels.len() - 1) as f32;
            let y = rect.bottom() - rect.height() * fraction;
            painter.line_segment(
                [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                Stroke::new(1.0, theme::grid().gamma_multiply(0.7)),
            );
            if !self.privacy && (y - today).abs() >= 12.0 {
                axis_text(
                    ui,
                    Pos2::new(rect.right() + 6.0, y),
                    Align2::LEFT_CENTER,
                    label,
                );
            }
        }
    }
}

/// Today's value: a dot where the line ends and, unless values are hidden, a dashed line out to a
/// badge in the gutter.
fn paint_today(ui: &Ui, painter: &Painter, plot: &HistoryPlot, scale: &ValueScale) {
    let (Some(spot), Some(point)) = (plot.line.last(), plot.points.last()) else {
        return;
    };
    let color = profit_color(point);
    painter.circle_filled(*spot, 7.0, color.gamma_multiply(0.22));
    painter.circle_filled(*spot, 3.5, color);
    if scale.privacy {
        return;
    }
    let rect = plot.rect;
    dashed_h(
        painter,
        spot.y,
        rect.left(),
        rect.right(),
        Stroke::new(1.0, color.gamma_multiply(0.45)),
    );
    let text = scale.currency.format_compact(point.value, scale.step);
    let galley = kit::galley(ui, &text, 10.0, kit::SEMIBOLD, Color32::WHITE, 80.0);
    let top = kit::fit::keep_within(spot.y - 8.0, rect.top() - 6.0, rect.bottom() - 10.0);
    let badge = Rect::from_min_size(
        Pos2::new(rect.right() + 3.0, top),
        Vec2::new(galley.size().x + 8.0, 16.0),
    );
    painter.rect_filled(badge, 4.0, color);
    painter.galley(
        Pos2::new(badge.left() + 4.0, badge.center().y - galley.size().y / 2.0),
        galley,
        Color32::PLACEHOLDER,
    );
}

/// A dashed line through the hovered point, a dot on it and a tooltip with its figures.
fn paint_crosshair(ui: &Ui, painter: &Painter, plot: &HistoryPlot, index: usize, data: &CardData) {
    let (spot, point) = (plot.line[index], &plot.points[index]);
    let guide = Stroke::new(1.0, theme::text_secondary().gamma_multiply(0.5));
    dashed_v(painter, spot.x, plot.rect.top(), plot.rect.bottom(), guide);
    painter.circle_filled(spot, 6.5, theme::background());
    painter.circle_filled(spot, 4.0, profit_color(point));
    let when = format!(
        "{} · {}",
        date_text(point.timestamp + data.utc_offset_secs * 1_000),
        clock_time(point.timestamp, data.utc_offset_secs)
    );
    let mut lines = vec![
        (
            data.formatter.money(point.value),
            14.0,
            kit::SEMIBOLD,
            theme::text_primary(),
        ),
        (when, 11.0, kit::REGULAR, theme::text_secondary()),
    ];
    if point.net_contributions != 0.0 {
        let versus = point.value - point.net_contributions;
        lines.push((
            tr!(
                "{amount} vs invested",
                amount = data.formatter.signed_money(versus)
            ),
            11.0,
            kit::MEDIUM,
            tone_color(data.formatter.tone(Some(versus))),
        ));
    }
    tooltip(ui, spot, plot.rect.expand2(Vec2::new(8.0, 0.0)), &lines);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_card_still_has_a_floor_and_a_ceiling() {
        assert_eq!(tick_count(10.0), 2);
        assert_eq!(tick_count(120.0), 3);
        assert_eq!(tick_count(1_000.0), 5);
    }

    #[test]
    fn the_plot_leaves_room_for_labels_and_never_inverts() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0));
        let plot = plot_rect(area, 50.0);
        assert!(plot.right() <= area.right() - 50.0);
        assert!(plot.bottom() <= area.bottom() - BOTTOM_MARGIN + 0.01);
        let tiny = Rect::from_min_size(Pos2::ZERO, Vec2::new(40.0, 20.0));
        let plot = plot_rect(tiny, 80.0);
        assert!(plot.width() > 0.0 && plot.height() > 0.0);
    }
}
