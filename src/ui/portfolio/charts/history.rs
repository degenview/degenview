//! The portfolio's value over time.

use super::{fill_under, line_in};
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
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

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

/// The colour of the line at a point: above or below what was put in.
pub fn profit_color(point: &PortfolioSnapshot) -> Color32 {
    if is_profit(point) {
        theme::up()
    } else {
        theme::down()
    }
}

/// A history laid out in a rectangle: where each point is, for the line, the axis and the pointer.
/// The page's chart and the grid's card draw the same plot, each with its own trimmings.
pub struct HistoryPlot<'a> {
    pub rect: Rect,
    pub points: &'a [PortfolioSnapshot],
    /// Where each of `points` is.
    pub line: Vec<Pos2>,
}

impl<'a> HistoryPlot<'a> {
    pub fn new(rect: Rect, points: &'a [PortfolioSnapshot], bounds: (f64, f64)) -> Self {
        Self {
            rect,
            points,
            line: line_in(rect, points.iter().map(|point| point.value), bounds),
        }
    }

    /// The line, each stretch in the colour of its profit, over a fill that fades from
    /// `fill.0` to `fill.1` of that colour.
    pub fn paint_line(&self, painter: &egui::Painter, width: f32, fill: (f32, f32)) {
        for (from, to, profit) in profit_runs(self.points) {
            let color = if profit { theme::up() } else { theme::down() };
            fill_under(
                painter,
                &self.line[from..=to],
                self.rect.bottom(),
                color.gamma_multiply(fill.0),
                color.gamma_multiply(fill.1),
            );
        }
        for (step, point) in self.line.windows(2).zip(&self.points[1..]) {
            painter.line_segment([step[0], step[1]], Stroke::new(width, profit_color(point)));
        }
    }

    /// The labels under the time axis: where along it, how each is anchored and what it says. A
    /// coarse label that would repeat is said once.
    pub fn axis_labels(
        &self,
        range: PortfolioHistoryRange,
        utc_offset_secs: i64,
    ) -> Vec<(f32, Align2, String)> {
        let count = self.points.len();
        let mut labels: Vec<(f32, Align2, String)> = Vec::new();
        for index in axis_label_indices(count, self.rect.width()) {
            let label = date_label(range, self.points[index].timestamp, utc_offset_secs);
            if labels.last().is_some_and(|(_, _, last)| *last == label) {
                continue;
            }
            let anchor = if index == 0 && count > 1 {
                Align2::LEFT_TOP
            } else {
                Align2::CENTER_TOP
            };
            labels.push((self.line[index].x, anchor, label));
        }
        labels
    }

    /// The point nearest a pointer that is over the plot, or just above or below it.
    pub fn hovered(&self, pointer: Option<Pos2>) -> Option<usize> {
        let pointer = pointer.filter(|at| self.rect.expand2(Vec2::new(0.0, 8.0)).contains(*at))?;
        hover_index(
            self.points.len(),
            pointer.x,
            self.rect.left(),
            self.rect.width(),
        )
    }
}

pub fn show_history(ui: &mut egui::Ui, input: &HistoryInput, height: f32) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    if input.is_loading {
        loading::message(ui, rect, input.loading_message);
        return;
    }
    let painter = ui.painter_at(rect);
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
    let points = prepared_points(
        input.snapshots,
        input.current_value,
        input.range,
        input.now_ms,
        false,
    );
    let Some(bounds) = value_bounds(&points) else {
        show_empty(ui, rect, input.unpriced);
        return;
    };
    let plot = HistoryPlot::new(
        Rect::from_min_max(
            Pos2::new(rect.left() + LEFT_MARGIN, rect.top() + TOP_MARGIN),
            Pos2::new(rect.right() - RIGHT_MARGIN, rect.bottom() - BOTTOM_MARGIN),
        ),
        &points,
        bounds,
    );
    let weak = ui.visuals().weak_text_color();
    paint_grid(&painter, plot.rect, bounds, input.currency, weak);
    plot.paint_line(&painter, 2.25, (0.22, 0.02));
    // The live point.
    let last = points.len() - 1;
    painter.circle_filled(plot.line[last], 3.5, profit_color(&points[last]));
    for (x, anchor, label) in plot.axis_labels(input.range, input.utc_offset_secs) {
        painter.text(
            Pos2::new(x, plot.rect.bottom() + 8.0),
            anchor,
            label,
            FontId::proportional(10.0),
            weak,
        );
    }
    if let Some(index) = plot.hovered(response.hover_pos()) {
        paint_crosshair(&painter, plot.rect, plot.line[index], &points[index]);
        paint_tip(ui, &painter, &plot, index, input);
    }
}

/// Why there is no line: assets without prices, or a portfolio too new to have a past.
fn show_empty(ui: &mut egui::Ui, rect: Rect, unpriced: &[UnpricedAsset]) {
    match history_notice::why_empty(unpriced) {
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
}

/// Five lines across the plot, each with its value in the right margin.
fn paint_grid(
    painter: &egui::Painter,
    plot: Rect,
    (minimum, maximum): (f64, f64),
    currency: PortfolioCurrency,
    color: Color32,
) {
    let spread = maximum - minimum;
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
            currency.format_compact(minimum + spread * f64::from(fraction), spread / 4.0),
            FontId::proportional(10.0),
            color,
        );
    }
}

/// A line each way through the hovered point, and a dot on it.
fn paint_crosshair(painter: &egui::Painter, plot: Rect, spot: Pos2, point: &PortfolioSnapshot) {
    let guide = Stroke::new(1.0, Color32::from_gray(150).gamma_multiply(0.6));
    painter.line_segment(
        [
            Pos2::new(spot.x, plot.top()),
            Pos2::new(spot.x, plot.bottom()),
        ],
        guide,
    );
    painter.line_segment(
        [
            Pos2::new(plot.left(), spot.y),
            Pos2::new(plot.right(), spot.y),
        ],
        guide,
    );
    painter.circle(
        spot,
        4.5,
        profit_color(point),
        Stroke::new(1.5, theme::background()),
    );
}

/// The hovered point's value and time, above the point or under it where there is no room.
fn paint_tip(
    ui: &egui::Ui,
    painter: &egui::Painter,
    plot: &HistoryPlot,
    index: usize,
    input: &HistoryInput,
) {
    let (spot, point) = (plot.line[index], &plot.points[index]);
    let value = painter.layout_no_wrap(
        input.currency.format(point.value),
        FontId::proportional(13.0),
        ui.visuals().strong_text_color(),
    );
    let when = painter.layout_no_wrap(
        date_time_text(point.timestamp, input.utc_offset_secs),
        FontId::proportional(11.0),
        ui.visuals().weak_text_color(),
    );
    let size = Vec2::new(
        value.size().x.max(when.size().x) + 20.0,
        value.size().y + when.size().y + 14.0,
    );
    let x = kit::fit::keep_within(
        spot.x,
        plot.rect.left() + size.x / 2.0,
        plot.rect.right() - size.x / 2.0,
    );
    let above = spot.y - size.y - 12.0;
    let y = if above >= plot.rect.top() - 4.0 {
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
    let when_top = tip.top() + 8.0 + value.size().y;
    for (galley, top) in [(value, tip.top() + 6.0), (when, when_top)] {
        painter.galley(
            Pos2::new(tip.center().x - galley.size().x / 2.0, top),
            galley,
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
