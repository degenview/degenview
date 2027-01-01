//! The Allocation card: a donut of the portfolio's split with its legend. The donut sweeps in,
//! hovering a slice (or its legend row) lifts it and dims the rest, and the centre reads the
//! total until a slice is hovered. The geometry is pure and tested; the painting follows it.

use super::{Instead, fitted, loaded, reveal};
use crate::i18n::{tr, tr_n};
use crate::model::portfolio::card::CardData;
use crate::model::portfolio::format::PortfolioValueFormatter;
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::portfolio::charts::allocation::{Slice, slice_at, slices};
use crate::ui::portfolio::charts::arc;
use crate::ui::portfolio::text_stack::TextStack;
use crate::ui::theme;
use eframe::egui::{
    self, Align, Color32, Galley, Id, Painter, Pos2, Rect, Shape, Stroke, Ui, Vec2,
};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

const LEGEND_ROW: f32 = 26.0;
const MIN_DONUT: f32 = 76.0;
const MAX_DONUT: f32 = 230.0;
/// A gap between slices, in radians.
const SLICE_GAP: f32 = 0.028;

/// Where the donut and the legend go in a card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub donut: Rect,
    pub legend: Rect,
}

/// Donut beside its legend unless the card is taller than it is wide, then above it.
pub(super) fn layout(area: Rect) -> Layout {
    let pad = 12.0;
    let inner = area.shrink(pad);
    if inner.width() >= 210.0 && inner.width() >= inner.height() * 0.95 {
        let share = if inner.width() >= 330.0 { 0.5 } else { 0.42 };
        let size = inner
            .height()
            .clamp(MIN_DONUT, MAX_DONUT)
            .min(inner.width() * share);
        let gap = if inner.width() >= 330.0 { 28.0 } else { 16.0 };
        let legend_room = (inner.width() - size - gap).clamp(96.0, 280.0);
        let used = size + gap + legend_room;
        let left = inner.left() + (inner.width() - used).max(0.0) / 2.0;
        let donut = Rect::from_min_size(
            Pos2::new(left, inner.center().y - size / 2.0),
            Vec2::splat(size),
        );
        let legend = Rect::from_min_max(
            Pos2::new(donut.right() + gap, inner.top()),
            Pos2::new((left + used).min(inner.right()), inner.bottom()),
        );
        Layout { donut, legend }
    } else {
        let size = (inner.height() * 0.5)
            .clamp(MIN_DONUT, MAX_DONUT)
            .min(inner.width());
        let donut = Rect::from_min_size(
            Pos2::new(inner.center().x - size / 2.0, inner.top() + 4.0),
            Vec2::splat(size),
        );
        let legend = Rect::from_min_max(
            Pos2::new(inner.left(), donut.bottom() + 14.0),
            inner.right_bottom(),
        );
        Layout { donut, legend }
    }
}

/// How many legend rows fit `height`, keeping one row for "+N more" when some are cut.
pub(super) fn visible_rows(height: f32, total: usize) -> usize {
    let fit = (height / LEGEND_ROW).floor().max(0.0) as usize;
    if total <= fit {
        total
    } else {
        fit.saturating_sub(1)
    }
}

pub(super) fn paint(
    ui: &Ui,
    area: Rect,
    id: Id,
    data: &CardData,
    pointer: Option<Pos2>,
) -> Result<(), Instead> {
    loaded(data)?;
    let slices = slices(&data.holdings);
    if slices.is_empty() {
        return Err(Instead::Nothing {
            icon: Icon::PieChart,
            title: tr!("No Allocations"),
            detail: tr!("Priced holdings appear here."),
        });
    }
    let layout = layout(area);
    let ring = Ring::inside(layout.donut);
    // Legend rows are placed first so a pointer over one lifts its slice too.
    let legend = Legend::new(layout, slices.len());
    let hovered = pointer.and_then(|pointer| {
        slice_at(
            &slices,
            pointer - ring.centre,
            ring.radius,
            ring.width / 2.0 + 6.0,
        )
        .or_else(|| (0..legend.rows).find(|row| legend.row(*row).contains(pointer)))
    });
    let progress = reveal(ui.ctx(), id.with("sweep"), 0.7);
    let painter = ui.painter_at(area);
    ring.paint(ui.ctx(), &painter, id, &slices, hovered, progress);
    let inner = layout.donut.width() - ring.width * 2.0 - 22.0;
    if inner >= 40.0 {
        centre_lines(ui, data, hovered.and_then(|index| slices.get(index)), inner).paint(
            &painter,
            ring.centre,
            Align::Center,
        );
    }
    legend.paint(ui, &painter, &slices, data.formatter, hovered, progress);
    Ok(())
}

/// The donut's ring of slices.
struct Ring {
    centre: Pos2,
    /// To the middle of the stroke.
    radius: f32,
    width: f32,
}

impl Ring {
    fn inside(donut: Rect) -> Self {
        let width = (donut.width() * 0.1).clamp(8.0, 20.0);
        Self {
            centre: donut.center(),
            radius: donut.width() / 2.0 - width / 2.0 - 3.0,
            width,
        }
    }

    /// The slices up to `progress` of the whole turn. The hovered one thickens and the others
    /// dim, both over a moment.
    fn paint(
        &self,
        ctx: &egui::Context,
        painter: &Painter,
        id: Id,
        slices: &[Slice],
        hovered: Option<usize>,
        progress: f32,
    ) {
        let gap = if slices.len() > 1 { SLICE_GAP } else { 0.0 };
        let sweep_end = -PI / 2.0 + TAU * progress;
        let mut start = -PI / 2.0;
        for (index, slice) in slices.iter().enumerate() {
            let end = start + slice.share as f32 * TAU;
            let lifted = hovered == Some(index);
            let focus = ctx.animate_value_with_time(
                id.with(("focus", index)),
                if lifted { 1.0 } else { 0.0 },
                0.12,
            );
            let dim = ctx.animate_value_with_time(
                id.with(("dim", index)),
                if hovered.is_some() && !lifted {
                    0.3
                } else {
                    1.0
                },
                0.12,
            );
            let visible_end = (end - gap).min(sweep_end);
            if visible_end > start {
                let points = arc(self.centre, self.radius, start + gap / 2.0, visible_end);
                if points.len() >= 2 {
                    painter.add(Shape::line(
                        points,
                        Stroke::new(self.width + 4.0 * focus, slice.color.gamma_multiply(dim)),
                    ));
                }
            }
            start = end;
        }
    }
}

/// The donut's middle: the hovered slice, or the total and the asset count.
fn centre_lines(ui: &Ui, data: &CardData, hovered: Option<&Slice>, width: f32) -> TextStack {
    let (primary, secondary) = (theme::text_primary(), theme::text_secondary());
    let line = |text: &str, size: f32, weight: f32, color: Color32| {
        fitted(ui, text, size, 9.0, weight, color, width)
    };
    let f = data.formatter;
    let Some(slice) = hovered else {
        let count = tr_n!(data.holdings.len(), "{count} asset", "{count} assets");
        return TextStack::new(
            2.0,
            [
                line(&f.money(data.total_value), 16.0, kit::SEMIBOLD, primary),
                line(&count, 10.5, kit::REGULAR, secondary),
            ],
        );
    };
    let value = slice
        .value
        .map_or_else(|| "—".to_owned(), |value| f.money(value));
    TextStack::new(
        2.0,
        [
            line(&slice.label, 11.0, kit::SEMIBOLD, slice.color),
            line(&f.percent(slice.share, 1), 18.0, kit::SEMIBOLD, primary),
            line(&value, 10.5, kit::REGULAR, secondary),
        ],
    )
}

/// Where the legend's rows go. Beside the donut they centre on it; under it they start right
/// below.
struct Legend {
    area: Rect,
    top: f32,
    /// How many slices get a row; the rest are counted in one more.
    rows: usize,
}

impl Legend {
    fn new(layout: Layout, slices: usize) -> Self {
        let area = layout.legend;
        let rows = visible_rows(area.height(), slices);
        let used = rows as f32 * LEGEND_ROW + if rows < slices { LEGEND_ROW } else { 0.0 };
        let offset = if area.left() >= layout.donut.right() {
            ((area.height() - used) / 2.0).max(0.0)
        } else {
            0.0
        };
        Self {
            area,
            top: area.top() + offset,
            rows,
        }
    }

    fn row(&self, index: usize) -> Rect {
        Rect::from_min_size(
            Pos2::new(self.area.left(), self.top + index as f32 * LEGEND_ROW),
            Vec2::new(self.area.width(), LEGEND_ROW),
        )
    }

    fn paint(
        &self,
        ui: &Ui,
        painter: &Painter,
        slices: &[Slice],
        formatter: PortfolioValueFormatter,
        hovered: Option<usize>,
        progress: f32,
    ) {
        let columns = LegendColumns::fitting(ui, slices, self.rows);
        for (index, slice) in slices.iter().take(self.rows).enumerate() {
            let active = hovered == Some(index);
            let row = self.row(index);
            if active {
                painter.rect_filled(row.shrink2(Vec2::new(0.0, 1.0)), 6.0, theme::ink(10));
            }
            let fade = if hovered.is_none() || active {
                1.0
            } else {
                0.45
            };
            let share = kit::galley(
                ui,
                &formatter.percent(slice.share, 1),
                11.5,
                kit::MEDIUM,
                if active {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                }
                .gamma_multiply(fade),
                columns.percent + 4.0,
            );
            columns.paint_row(ui, painter, row, slice, share, (fade, progress));
        }
        if self.rows < slices.len() {
            let more = kit::galley(
                ui,
                &tr!("+{hidden} more", hidden = slices.len() - self.rows),
                11.0,
                kit::REGULAR,
                theme::text_tertiary(),
                self.area.width(),
            );
            let middle = self.row(self.rows).center().y;
            painter.galley(
                Pos2::new(self.area.left() + 24.0, middle - more.size().y / 2.0),
                more,
                Color32::PLACEHOLDER,
            );
        }
    }
}

/// The widths every legend row keeps, so each track and each number lines up: a dot and a name,
/// a bar on a shared track when the legend is wide enough, and the share in a column of its own.
struct LegendColumns {
    name: f32,
    percent: f32,
    /// The biggest share: its bar fills the track.
    widest: f64,
}

impl LegendColumns {
    fn fitting(ui: &Ui, slices: &[Slice], rows: usize) -> Self {
        let width = |text: &str, size: f32| {
            kit::galley(ui, text, size, kit::MEDIUM, Color32::WHITE, f32::INFINITY)
                .size()
                .x
        };
        Self {
            percent: width("100.0%", 11.5),
            name: slices
                .iter()
                .take(rows)
                .map(|slice| width(&slice.label, 12.0))
                .fold(0.0, f32::max)
                .clamp(30.0, 92.0),
            widest: slices
                .iter()
                .map(|slice| slice.share)
                .fold(f64::EPSILON, f64::max),
        }
    }

    fn paint_row(
        &self,
        ui: &Ui,
        painter: &Painter,
        row: Rect,
        slice: &Slice,
        share: Arc<Galley>,
        (fade, progress): (f32, f32),
    ) {
        let middle = row.center().y;
        let color = slice.color.gamma_multiply(fade);
        painter.circle_filled(Pos2::new(row.left() + 11.0, middle), 3.5, color);
        let percent_right = row.right() - 8.0;
        painter.galley(
            Pos2::new(
                percent_right - share.size().x,
                middle - share.size().y / 2.0,
            ),
            share,
            Color32::PLACEHOLDER,
        );
        let label_left = row.left() + 24.0;
        let track = Rect::from_min_max(
            Pos2::new(label_left + self.name + 12.0, middle - 2.0),
            Pos2::new(percent_right - self.percent - 12.0, middle + 2.0),
        );
        let has_bar = track.width() >= 36.0;
        let label = kit::galley(
            ui,
            &slice.label,
            12.0,
            kit::MEDIUM,
            theme::text_primary().gamma_multiply(fade),
            if has_bar {
                self.name + 2.0
            } else {
                (percent_right - self.percent - 8.0 - label_left).max(20.0)
            },
        );
        painter.galley(
            Pos2::new(label_left, middle - label.size().y / 2.0),
            label,
            Color32::PLACEHOLDER,
        );
        if has_bar {
            painter.rect_filled(track, 2.0, theme::ink(9));
            let length = track.width() * (slice.share / self.widest) as f32 * progress;
            let fill = Rect::from_min_size(track.min, Vec2::new(length.max(4.0), 4.0));
            painter.rect_filled(fill, 2.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_legends_keep_a_row_for_the_remainder() {
        assert_eq!(visible_rows(240.0, 9), 9);
        assert_eq!(visible_rows(80.0, 9), 2);
        assert_eq!(visible_rows(0.0, 9), 0);
    }
}
