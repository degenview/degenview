//! The portfolio's value over time.

use crate::i18n::datetime;
use crate::i18n::tr;
use crate::model::portfolio::gaps::UnpricedAsset;
use crate::model::portfolio::statistics::PortfolioHistoryRange;
use crate::model::portfolio::{PortfolioCurrency, PortfolioSnapshot};
use crate::ui::kit::loading;
use crate::ui::kit::{
    self,
    time_text::{clock_time, date_time_text},
};
use crate::ui::portfolio::empty;
use crate::ui::portfolio::history_notice;
use crate::ui::theme;
use degenview_market_core::calendar::civil_from_days;
use eframe::egui::{self, Align2, Color32, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, Vec2};

const LEFT_MARGIN: f32 = 12.0;
const RIGHT_MARGIN: f32 = 76.0;
const TOP_MARGIN: f32 = 12.0;
const BOTTOM_MARGIN: f32 = 28.0;
const LABEL_SPACING: f32 = 110.0;

/// The history in `range`, with a live point at today's value ending the line (unless the
/// data is still loading).
pub fn prepared_points(
    snapshots: &[PortfolioSnapshot],
    current_value: f64,
    range: PortfolioHistoryRange,
    now_ms: i64,
    is_loading: bool,
) -> Vec<PortfolioSnapshot> {
    let mut ranged = range.filter(snapshots, now_ms);
    // Days before the first purchase are an empty portfolio, not a value of zero to climb from.
    let first_held = ranged
        .iter()
        .position(|point| point.value != 0.0 || point.net_contributions != 0.0)
        .unwrap_or(ranged.len().saturating_sub(1));
    ranged.drain(..first_held);
    if is_loading {
        return ranged;
    }
    let Some(latest) = ranged.last().or(snapshots.last()).cloned() else {
        return ranged;
    };
    ranged.push(PortfolioSnapshot {
        portfolio_id: latest.portfolio_id,
        timestamp: now_ms,
        value: current_value,
        net_contributions: latest.net_contributions,
        realized_pnl: latest.realized_pnl,
        unrealized_pnl: current_value - latest.net_contributions,
        is_complete: latest.is_complete,
    });
    ranged
}

/// The value range of the chart: padded 8 % either side; a flat line is given a spread of 2.
pub fn value_bounds(points: &[PortfolioSnapshot]) -> Option<(f64, f64)> {
    let minimum = points.iter().map(|p| p.value).fold(f64::INFINITY, f64::min);
    let maximum = points
        .iter()
        .map(|p| p.value)
        .fold(f64::NEG_INFINITY, f64::max);
    if !minimum.is_finite() || !maximum.is_finite() {
        return None;
    }
    let (minimum, maximum) = if minimum == maximum {
        (minimum - 1.0, maximum + 1.0)
    } else {
        (minimum, maximum)
    };
    let padding = (maximum - minimum) * 0.08;
    Some((minimum - padding, maximum + padding))
}

/// Whether the portfolio is above what was put in at this point.
pub fn is_profit(point: &PortfolioSnapshot) -> bool {
    point.value >= point.net_contributions
}

/// The stretches of same-coloured segments, as inclusive index ranges. One polygon per
/// stretch rather than per segment, so adjacent fills show no anti-aliasing seams. Each
/// segment takes the colour of the point it ends on, like the stroke.
pub fn profit_runs(points: &[PortfolioSnapshot]) -> Vec<(usize, usize, bool)> {
    let mut runs = Vec::new();
    if points.len() < 2 {
        return runs;
    }
    let mut run_start = 0;
    for index in 1..points.len() {
        let profit = is_profit(&points[index]);
        let is_last = index == points.len() - 1;
        let next_profit = if is_last {
            profit
        } else {
            is_profit(&points[index + 1])
        };
        if is_last || next_profit != profit {
            runs.push((run_start, index, profit));
            run_start = index;
        }
    }
    runs
}

/// About one label per `LABEL_SPACING` points of width, evenly spread over the points.
pub fn axis_label_indices(count: usize, width: f32) -> Vec<usize> {
    if count <= 1 {
        return vec![0];
    }
    let labels = (width / LABEL_SPACING).floor().max(2.0).min(count as f32) as usize;
    (0..labels)
        .map(|label| ((label as f64 * (count - 1) as f64 / (labels - 1) as f64).round()) as usize)
        .collect()
}

/// The index under a pointer at `x`, snapping to the nearest point.
pub fn hover_index(count: usize, x: f32, plot_left: f32, plot_width: f32) -> Option<usize> {
    if count == 0 {
        return None;
    }
    if count == 1 {
        return Some(0);
    }
    let fraction = ((x - plot_left) / plot_width.max(1.0)).clamp(0.0, 1.0);
    Some((fraction * (count - 1) as f32).round() as usize)
}

/// The label under the time axis: a clock time for a day, a day for weeks, a month for years.
pub fn date_label(range: PortfolioHistoryRange, ms: i64, utc_offset_secs: i64) -> String {
    match range {
        PortfolioHistoryRange::OneDay => clock_time(ms, utc_offset_secs),
        PortfolioHistoryRange::OneWeek | PortfolioHistoryRange::OneMonth => {
            let (year, month, day) =
                civil_from_days((ms + utc_offset_secs * 1_000).div_euclid(86_400_000));
            // "Oct 9"
            datetime::month_day(year, month, day)
        }
        PortfolioHistoryRange::OneYear | PortfolioHistoryRange::All => {
            let (year, month, _) =
                civil_from_days((ms + utc_offset_secs * 1_000).div_euclid(86_400_000));
            // "Oct 2026"
            datetime::month_year_short(year, month)
        }
    }
}

pub struct HistoryInput<'a> {
    pub snapshots: &'a [PortfolioSnapshot],
    pub current_value: f64,
    pub currency: PortfolioCurrency,
    pub range: PortfolioHistoryRange,
    pub privacy: bool,
    pub is_loading: bool,
    pub loading_message: &'a str,
    pub now_ms: i64,
    pub utc_offset_secs: i64,
    /// What the history leaves out and why: when it is empty, this says so instead of calling the
    /// portfolio new.
    pub unpriced: &'a [UnpricedAsset],
}

pub fn show_history(ui: &mut egui::Ui, input: &HistoryInput, height: f32) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter_at(rect);
    let points = prepared_points(
        input.snapshots,
        input.current_value,
        input.range,
        input.now_ms,
        input.is_loading,
    );

    if input.is_loading {
        loading::message(ui, rect, input.loading_message);
        return;
    }
    if input.privacy {
        let label = kit::galley(
            ui,
            tr!("Values hidden"),
            12.0,
            kit::REGULAR,
            theme::text_secondary(),
            rect.width(),
        );
        painter.galley(
            rect.center() - label.size() / 2.0,
            label,
            Color32::PLACEHOLDER,
        );
        return;
    }
    let Some((minimum, maximum)) = value_bounds(&points) else {
        match history_notice::why_empty(input.unpriced) {
            Some(reason) => empty::compact(
                ui,
                rect,
                empty::Scene::History,
                tr!("History Unavailable"),
                &reason,
            ),
            None => empty::compact(
                ui,
                rect,
                empty::Scene::History,
                tr!("No History Yet"),
                tr!("History builds from transaction dates and available market candles."),
            ),
        }
        return;
    };

    let plot = Rect::from_min_max(
        Pos2::new(rect.left() + LEFT_MARGIN, rect.top() + TOP_MARGIN),
        Pos2::new(rect.right() - RIGHT_MARGIN, rect.bottom() - BOTTOM_MARGIN),
    );
    let spread = maximum - minimum;
    let position = |index: usize| -> Pos2 {
        let x = if points.len() == 1 {
            plot.center().x
        } else {
            plot.left() + plot.width() * index as f32 / (points.len() - 1) as f32
        };
        let normalized = ((points[index].value - minimum) / spread) as f32;
        Pos2::new(x, plot.bottom() - plot.height() * normalized)
    };

    // Grid and value labels.
    for tick in 0..=4 {
        let fraction = tick as f32 / 4.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0, theme::grid()),
        );
        painter.text(
            Pos2::new(plot.right() + 6.0, y),
            Align2::LEFT_CENTER,
            input
                .currency
                .format_compact(minimum + spread * f64::from(fraction), spread / 4.0),
            FontId::proportional(10.0),
            ui.visuals().weak_text_color(),
        );
    }

    if points.len() > 1 {
        for (from, to, profit) in profit_runs(&points) {
            let colour = if profit { theme::up() } else { theme::down() };
            let mut mesh = Mesh::default();
            for index in from..=to {
                let top = position(index);
                mesh.colored_vertex(top, colour.gamma_multiply(0.22));
                mesh.colored_vertex(Pos2::new(top.x, plot.bottom()), colour.gamma_multiply(0.02));
            }
            for step in 0..(to - from) {
                let base = (step * 2) as u32;
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base + 1, base + 3, base + 2);
            }
            painter.add(Shape::mesh(mesh));
        }
        for (index, point) in points.iter().enumerate().skip(1) {
            let colour = if is_profit(point) {
                theme::up()
            } else {
                theme::down()
            };
            painter.line_segment(
                [position(index - 1), position(index)],
                Stroke::new(2.25, colour),
            );
        }
    }

    // The live point.
    let last = points.len() - 1;
    let live_colour = if is_profit(&points[last]) {
        theme::up()
    } else {
        theme::down()
    };
    painter.circle_filled(position(last), 3.5, live_colour);

    // Axis labels, a repeated coarse label said once.
    let mut previous: Option<String> = None;
    for index in axis_label_indices(points.len(), plot.width()) {
        let label = date_label(input.range, points[index].timestamp, input.utc_offset_secs);
        if previous.as_deref() == Some(label.as_str()) {
            continue;
        }
        let anchor = if index == 0 && points.len() > 1 {
            Align2::LEFT_TOP
        } else {
            Align2::CENTER_TOP
        };
        painter.text(
            Pos2::new(position(index).x, plot.bottom() + 8.0),
            anchor,
            &label,
            FontId::proportional(10.0),
            ui.visuals().weak_text_color(),
        );
        previous = Some(label);
    }

    // Hover.
    if let Some(pointer) = response
        .hover_pos()
        .filter(|p| plot.expand2(Vec2::new(0.0, 8.0)).contains(*p))
        && let Some(index) = hover_index(points.len(), pointer.x, plot.left(), plot.width())
    {
        let spot = position(index);
        let dash = Stroke::new(1.0, Color32::from_gray(150).gamma_multiply(0.6));
        painter.line_segment(
            [
                Pos2::new(spot.x, plot.top()),
                Pos2::new(spot.x, plot.bottom()),
            ],
            dash,
        );
        painter.line_segment(
            [
                Pos2::new(plot.left(), spot.y),
                Pos2::new(plot.right(), spot.y),
            ],
            dash,
        );
        let tint = if is_profit(&points[index]) {
            theme::up()
        } else {
            theme::down()
        };
        painter.circle(spot, 4.5, tint, Stroke::new(1.5, theme::background()));

        let value = input.currency.format(points[index].value);
        let when = date_time_text(points[index].timestamp, input.utc_offset_secs);
        let value_galley = painter.layout_no_wrap(
            value,
            FontId::proportional(13.0),
            ui.visuals().strong_text_color(),
        );
        let when_galley = painter.layout_no_wrap(
            when,
            FontId::proportional(11.0),
            ui.visuals().weak_text_color(),
        );
        let size = Vec2::new(
            value_galley.size().x.max(when_galley.size().x) + 20.0,
            value_galley.size().y + when_galley.size().y + 14.0,
        );
        let x = crate::ui::kit::fit::keep_within(
            spot.x,
            plot.left() + size.x / 2.0,
            plot.right() - size.x / 2.0,
        );
        let above = spot.y - size.y - 12.0;
        let y = if above >= plot.top() - 4.0 {
            above
        } else {
            spot.y + 12.0
        };
        let tip = Rect::from_min_size(Pos2::new(x - size.x / 2.0, y), size);
        painter.rect_filled(tip, 8.0, theme::chrome().gamma_multiply(0.96));
        painter.rect_stroke(
            tip,
            8.0,
            Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        painter.galley(
            Pos2::new(
                tip.center().x - value_galley.size().x / 2.0,
                tip.top() + 6.0,
            ),
            value_galley.clone(),
            Color32::PLACEHOLDER,
        );
        painter.galley(
            Pos2::new(
                tip.center().x - when_galley.size().x / 2.0,
                tip.top() + 8.0 + value_galley.size().y,
            ),
            when_galley,
            Color32::PLACEHOLDER,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(timestamp: i64, value: f64, contributions: f64) -> PortfolioSnapshot {
        PortfolioSnapshot {
            portfolio_id: 1,
            timestamp,
            value,
            net_contributions: contributions,
            realized_pnl: 0.0,
            unrealized_pnl: 0.0,
            is_complete: true,
        }
    }

    #[test]
    fn the_live_point_ends_the_line_unless_loading() {
        let history = vec![snapshot(1_000, 100.0, 90.0), snapshot(2_000, 110.0, 90.0)];
        let day = 86_400_000;
        let now = 2_000 + day / 2;
        let points = prepared_points(&history, 125.0, PortfolioHistoryRange::OneDay, now, false);
        assert_eq!(points.len(), 3);
        let live = points.last().unwrap();
        assert_eq!(
            (live.timestamp, live.value, live.net_contributions),
            (now, 125.0, 90.0)
        );
        assert_eq!(live.unrealized_pnl, 35.0);
        assert_eq!(
            prepared_points(&history, 125.0, PortfolioHistoryRange::OneDay, now, true).len(),
            2
        );
        // A range with no snapshots still ends at "now", built from the latest known one.
        let far = 400 * day;
        let only_live = prepared_points(&history, 125.0, PortfolioHistoryRange::OneDay, far, false);
        assert_eq!(only_live.len(), 1);
        assert_eq!(only_live[0].net_contributions, 90.0);
        assert!(prepared_points(&[], 5.0, PortfolioHistoryRange::All, 0, false).is_empty());
    }

    #[test]
    fn value_bounds_pad_and_give_a_flat_line_some_height() {
        let (low, high) =
            value_bounds(&[snapshot(0, 100.0, 0.0), snapshot(1, 200.0, 0.0)]).unwrap();
        assert!((low - 92.0).abs() < 1e-9 && (high - 208.0).abs() < 1e-9);
        let (flat_low, flat_high) = value_bounds(&[snapshot(0, 50.0, 0.0)]).unwrap();
        assert!(flat_low < 50.0 && flat_high > 50.0);
        assert!((flat_high - flat_low - 2.0 * 1.16).abs() < 1e-9);
        assert_eq!(value_bounds(&[]), None);
    }

    #[test]
    fn colour_runs_follow_profit_and_loss_without_gaps() {
        // value vs contributions: profit, profit, loss, loss, profit
        let points = vec![
            snapshot(0, 110.0, 100.0),
            snapshot(1, 120.0, 100.0),
            snapshot(2, 90.0, 100.0),
            snapshot(3, 80.0, 100.0),
            snapshot(4, 105.0, 100.0),
        ];
        let runs = profit_runs(&points);
        assert_eq!(runs, vec![(0, 1, true), (1, 3, false), (3, 4, true)]);
        // Each run starts where the previous ended, so the fills meet.
        assert!(runs.windows(2).all(|pair| pair[0].1 == pair[1].0));
        assert!(profit_runs(&points[..1]).is_empty());
        let steady = vec![
            snapshot(0, 110.0, 100.0),
            snapshot(1, 120.0, 100.0),
            snapshot(2, 130.0, 100.0),
        ];
        assert_eq!(profit_runs(&steady), vec![(0, 2, true)]);
    }

    #[test]
    fn hovering_snaps_to_the_nearest_point() {
        assert_eq!(hover_index(0, 5.0, 0.0, 100.0), None);
        assert_eq!(hover_index(1, 5.0, 0.0, 100.0), Some(0));
        assert_eq!(hover_index(11, 0.0, 0.0, 100.0), Some(0));
        assert_eq!(hover_index(11, 54.0, 0.0, 100.0), Some(5));
        assert_eq!(hover_index(11, 56.0, 0.0, 100.0), Some(6));
        assert_eq!(
            hover_index(11, 500.0, 0.0, 100.0),
            Some(10),
            "clamped to the plot"
        );
        assert_eq!(hover_index(11, -50.0, 0.0, 100.0), Some(0));
    }

    #[test]
    fn date_labels_get_coarser_with_the_range() {
        let ms = 1_705_361_400_000; // 2024-01-15 23:30 UTC
        assert_eq!(date_label(PortfolioHistoryRange::OneDay, ms, 0), "23:30");
        assert_eq!(date_label(PortfolioHistoryRange::OneWeek, ms, 0), "Jan 15");
        assert_eq!(
            date_label(PortfolioHistoryRange::OneMonth, ms, 2 * 3_600),
            "Jan 16"
        );
        assert_eq!(
            date_label(PortfolioHistoryRange::OneYear, ms, 0),
            "Jan 2024"
        );
        assert_eq!(date_label(PortfolioHistoryRange::All, ms, 0), "Jan 2024");
    }
}
