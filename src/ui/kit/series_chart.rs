//! Several series against the same periods in a narrow space: bars side by side, lines and dots,
//! with a few figures down the right edge, a legend under them and each period's figures on hover.

use crate::ui::kit::{self, column_chart::zero_line, size};
use crate::ui::theme;
use eframe::egui::{self, Align2, Color32, FontId, Id, Rect, Sense, Shape, Stroke, Ui, pos2, vec2};

const LABEL_HEIGHT: f32 = 16.0;
/// Room for the figures at the right.
const AXIS_WIDTH: f32 = 44.0;
/// The share of a period's slot its bars take together.
const BARS: f32 = 0.62;
const MAX_BAR: f32 = 16.0;
/// Room above and below the plot, so a dot or line at an end is not cut.
const INSET: f32 = 6.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mark {
    Bar,
    Line,
    Dot,
}

pub struct Series {
    pub name: String,
    pub colour: Color32,
    pub mark: Mark,
    /// One per period; `None` where nothing was reported.
    pub values: Vec<Option<f64>>,
    /// What each value says on hover.
    pub texts: Vec<String>,
    /// Scaled by itself, not read against the figures at the right: a percentage beside money.
    pub own_scale: bool,
}

/// Draws the chart across the width on offer, its plot `height` tall. `axis` words the figures at
/// the right.
pub fn show(
    ui: &mut Ui,
    id: Id,
    labels: &[String],
    series: &[Series],
    height: f32,
    axis: impl Fn(f64) -> String,
) {
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if labels.is_empty() {
        return;
    }
    let plot = Rect::from_min_max(
        area.min + vec2(0.0, INSET),
        area.max - vec2(AXIS_WIDTH, LABEL_HEIGHT + INSET),
    );
    let shared = || {
        series
            .iter()
            .filter(|series| !series.own_scale)
            .flat_map(|series| series.values.iter().flatten().copied())
    };
    let (zero, scale) = zero_line(shared(), plot.height());
    let zero = plot.top() + zero;
    let painter = ui.painter().clone();
    painter.hline(plot.x_range(), zero, Stroke::new(1.0, theme::separator()));

    // The ends of what is read against the right edge, and zero.
    let high = shared().fold(0.0_f64, f64::max);
    let low = shared().fold(0.0_f64, f64::min);
    let ends = [high, low].into_iter().filter(|value| *value != 0.0);
    for value in std::iter::once(0.0).chain(ends) {
        painter.text(
            pos2(area.right(), zero - (value * scale) as f32),
            Align2::RIGHT_CENTER,
            axis(value),
            FontId::proportional(size::CAPTION),
            theme::text_tertiary(),
        );
    }

    let slot = plot.width() / labels.len() as f32;
    let bars = series.iter().filter(|s| s.mark == Mark::Bar).count().max(1);
    let width = (slot * BARS / bars as f32).min(MAX_BAR);
    let centre = |index: usize| plot.left() + slot * (index as f32 + 0.5);
    for (index, label) in labels.iter().enumerate() {
        painter.text(
            pos2(centre(index), area.bottom()),
            Align2::CENTER_BOTTOM,
            label,
            FontId::proportional(size::CAPTION),
            theme::text_tertiary(),
        );
    }

    let mut bar = 0;
    for series in series {
        let (zero, scale) = if series.own_scale {
            let (own, scale) = zero_line(series.values.iter().flatten().copied(), plot.height());
            (plot.top() + own, scale)
        } else {
            (zero, scale)
        };
        let point = |index: usize, value: f64| pos2(centre(index), zero - (value * scale) as f32);
        let values = series.values.iter().take(labels.len()).enumerate();
        match series.mark {
            Mark::Bar => {
                let offset = (bar as f32 - (bars - 1) as f32 / 2.0) * width;
                bar += 1;
                for (index, value) in values {
                    let Some(value) = value else { continue };
                    let end = point(index, *value).y;
                    let x = centre(index) + offset;
                    painter.rect_filled(
                        Rect::from_x_y_ranges(
                            x - width / 2.0 + 0.5..=x + width / 2.0 - 0.5,
                            zero.min(end)..=zero.max(end).max(zero.min(end) + 1.0),
                        ),
                        1.0,
                        series.colour,
                    );
                }
            }
            Mark::Line | Mark::Dot => {
                // A gap breaks the line: it never spans a period nothing was reported for.
                let mut run = Vec::new();
                let mut runs = Vec::new();
                for (index, value) in values {
                    match value {
                        Some(value) => run.push(point(index, *value)),
                        None => runs.push(std::mem::take(&mut run)),
                    }
                }
                runs.push(run);
                let radius = if series.mark == Mark::Dot { 4.5 } else { 2.0 };
                for run in runs {
                    for &at in &run {
                        painter.circle_filled(at, radius, series.colour);
                    }
                    if series.mark == Mark::Line && run.len() > 1 {
                        painter.add(Shape::line(run, Stroke::new(1.5, series.colour)));
                    }
                }
            }
        }
    }

    for (index, label) in labels.iter().enumerate() {
        let cell = Rect::from_x_y_ranges(
            centre(index) - slot / 2.0..=centre(index) + slot / 2.0,
            area.y_range(),
        );
        ui.interact(cell, id.with(index), Sense::hover())
            .on_hover_ui(|ui| {
                ui.label(label);
                for series in series {
                    if let Some(text) = series.texts.get(index).filter(|text| !text.is_empty()) {
                        ui.horizontal(|ui| {
                            swatch(ui, series.colour);
                            ui.label(&series.name);
                            ui.label(text);
                        });
                    }
                }
            });
    }

    if series.len() > 1 {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for series in series {
                swatch(ui, series.colour);
                ui.label(kit::text(
                    &series.name,
                    size::CAPTION,
                    kit::REGULAR,
                    theme::text_secondary(),
                ));
                ui.add_space(6.0);
            }
        });
    }
}

fn swatch(ui: &mut Ui, colour: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, colour);
}
