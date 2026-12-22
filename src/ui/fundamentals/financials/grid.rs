//! A statement as a chart of one row over a grid of every row: metric names stay at the left and
//! period names at the top while the figures scroll under them.

use super::percent;
use crate::i18n::tr;
use crate::ui::fundamentals::{date, figures, labels};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, column_chart, size};
use crate::ui::theme;
use degenview_fundamentals::{MetricId, PeriodKind, StatementTable, TableCell};
use eframe::egui::{self, Align2, FontId, Id, Rect, Sense, Ui, pos2, vec2};

const LABEL_WIDTH: f32 = 232.0;
const COLUMN_WIDTH: f32 = 96.0;
const ROW_HEIGHT: f32 = 38.0;
const HEADER_HEIGHT: f32 = 26.0;
const CHART_HEIGHT: f32 = 168.0;

pub(super) fn chart(
    ui: &mut Ui,
    table: &StatementTable,
    kind: PeriodKind,
    chosen: Option<MetricId>,
) {
    let Some(row) = table
        .rows
        .iter()
        .find(|row| Some(row.metric) == chosen)
        .or_else(|| table.rows.first())
    else {
        return;
    };
    ui.label(kit::text(
        labels::metric(row.metric),
        size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    let columns: Vec<column_chart::Column> = table
        .columns
        .iter()
        .zip(&row.cells)
        .map(|(column, cell)| column_chart::Column {
            label: labels::column(kind, column.fiscal_year, column.fiscal_part),
            value: cell.as_ref().map(|c| c.observation.value()),
            text: cell.as_ref().map_or_else(String::new, |c| {
                figures::metric(row.metric, c.observation.value())
            }),
        })
        .collect();
    column_chart::show(ui, &columns, CHART_HEIGHT, theme::up());
}

/// The statement: metric names stay at the left and period names at the top while the figures
/// scroll under them.
pub(super) fn grid(
    ui: &mut Ui,
    table: &StatementTable,
    kind: PeriodKind,
    chosen: &mut Option<MetricId>,
    folded: &mut Vec<MetricId>,
    scroll_to_newest: &mut bool,
) {
    // Parts follow the row they belong to, and go when it is folded.
    let mut parent = None;
    let mut shown = Vec::new();
    for (at, row) in table.rows.iter().enumerate() {
        if !row.part {
            parent = Some(row.metric);
        }
        if row.part && parent.is_some_and(|parent| folded.contains(&parent)) {
            continue;
        }
        let has_parts = !row.part && table.rows.get(at + 1).is_some_and(|next| next.part);
        shown.push((row, has_parts));
    }
    let content = vec2(
        LABEL_WIDTH + table.columns.len() as f32 * COLUMN_WIDTH,
        HEADER_HEIGHT + shown.len() as f32 * ROW_HEIGHT,
    );
    // Measured here: on its first, sizing frame the area's own viewport is boundless.
    let newest = (content.x - ui.available_width()).max(0.0);
    let mut area = egui::ScrollArea::both()
        .id_salt("financials-grid")
        .auto_shrink([false, false]);
    if *scroll_to_newest {
        area = area.horizontal_scroll_offset(newest);
    }
    area.show_viewport(ui, |ui, viewport| {
        let (rect, _) = ui.allocate_exact_size(
            vec2(content.x.max(viewport.width()), content.y),
            Sense::hover(),
        );
        let origin = rect.min;
        // Kept being asked until the area is there: its first frame only measures.
        if viewport.min.x >= newest - 1.0 && viewport.width() < content.x + newest {
            *scroll_to_newest = false;
        } else if *scroll_to_newest {
            ui.ctx().request_repaint();
        }
        // The edges of what is visible, in the content's own coordinates.
        let left = origin.x + viewport.min.x;
        let top = origin.y + viewport.min.y;
        let painter = ui.painter().clone();
        let body = Rect::from_min_max(
            pos2(left + LABEL_WIDTH, top + HEADER_HEIGHT),
            pos2(left + viewport.width(), top + viewport.height()),
        );
        for (line, (row, has_parts)) in shown.iter().enumerate() {
            let y = origin.y + HEADER_HEIGHT + line as f32 * ROW_HEIGHT;
            let across = Rect::from_x_y_ranges(left..=left + viewport.width(), y..=y + ROW_HEIGHT);
            if across.bottom() < top + HEADER_HEIGHT || across.top() > top + viewport.height() {
                continue;
            }
            let seen = across.intersect(Rect::from_min_max(
                pos2(left, top + HEADER_HEIGHT),
                pos2(f32::INFINITY, f32::INFINITY),
            ));
            if chosen.is_some_and(|metric| metric == row.metric) {
                painter.rect_filled(seen, 0.0, theme::selected_tint(false));
            }
            painter.hline(across.x_range(), across.bottom(), (1.0, theme::separator()));
            for (index, cell) in row.cells.iter().enumerate() {
                let x = origin.x + LABEL_WIDTH + index as f32 * COLUMN_WIDTH;
                let slot = Rect::from_min_size(pos2(x, y), vec2(COLUMN_WIDTH, ROW_HEIGHT));
                if !slot.intersects(body) {
                    continue;
                }
                value(
                    ui,
                    slot.intersect(body),
                    slot,
                    row.metric,
                    cell.as_ref(),
                    (row.metric, index),
                );
            }
            // The name, over whatever scrolled under it.
            let name = Rect::from_min_max(
                pos2(left, seen.top()),
                pos2(left + LABEL_WIDTH, seen.bottom()),
            );
            painter.rect_filled(
                name.shrink2(vec2(0.0, 0.5)),
                0.0,
                if chosen.is_some_and(|metric| metric == row.metric) {
                    theme::chrome().blend(theme::selected_tint(false))
                } else {
                    theme::chrome()
                },
            );
            let response = ui.interact(
                name,
                Id::unique(("financials-row", row.metric)),
                Sense::click(),
            );
            let response = crate::ui::accessibility::label(response, labels::metric(row.metric));
            if response.clicked() {
                *chosen = Some(row.metric);
                if *has_parts {
                    match folded.iter().position(|metric| *metric == row.metric) {
                        Some(at) => {
                            folded.remove(at);
                        }
                        None => folded.push(row.metric),
                    }
                }
            }
            let clipped = painter.with_clip_rect(name);
            let indent = if row.part { 30.0 } else { 18.0 };
            if *has_parts {
                let chevron = Rect::from_center_size(
                    pos2(left + 8.0, y + ROW_HEIGHT / 2.0),
                    egui::Vec2::splat(10.0),
                );
                let icon = if folded.contains(&row.metric) {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronDown
                };
                icons::paint(&clipped, chevron, icon, theme::text_tertiary());
            }
            let weight = if row.part { kit::REGULAR } else { kit::MEDIUM };
            let words = kit::galley(
                ui,
                labels::metric(row.metric),
                size::CALLOUT,
                weight,
                if row.part {
                    theme::text_secondary()
                } else {
                    theme::text_primary()
                },
                LABEL_WIDTH - indent - 8.0,
            );
            clipped.galley(
                pos2(left + indent, y + (ROW_HEIGHT - words.size().y) / 2.0),
                words,
                theme::text_primary(),
            );
        }
        // The period names, over whatever scrolled under them.
        let band = Rect::from_min_size(pos2(left, top), vec2(viewport.width(), HEADER_HEIGHT));
        painter.rect_filled(band, 0.0, theme::chrome());
        painter.hline(band.x_range(), band.bottom(), (1.0, theme::separator()));
        let headings =
            painter.with_clip_rect(Rect::from_min_max(pos2(left + LABEL_WIDTH, top), band.max));
        for (index, column) in table.columns.iter().enumerate() {
            let right = origin.x + LABEL_WIDTH + (index + 1) as f32 * COLUMN_WIDTH;
            headings.text(
                pos2(right - 10.0, top + HEADER_HEIGHT / 2.0),
                Align2::RIGHT_CENTER,
                labels::column(kind, column.fiscal_year, column.fiscal_part),
                FontId::proportional(size::SUBHEADLINE),
                theme::text_secondary(),
            );
        }
    });
}

/// One figure, with its change from a year before under it. Hovering says where it came from.
fn value(
    ui: &mut Ui,
    visible: Rect,
    slot: Rect,
    metric: MetricId,
    cell: Option<&TableCell>,
    id: (MetricId, usize),
) {
    let painter = ui.painter().with_clip_rect(visible);
    let right = slot.right() - 10.0;
    let Some(cell) = cell else {
        painter.text(
            pos2(right, slot.center().y),
            Align2::RIGHT_CENTER,
            "—",
            FontId::proportional(size::CALLOUT),
            theme::text_tertiary(),
        );
        return;
    };
    let observation = &cell.observation;
    let number = observation.value();
    let colour = if number < 0.0 {
        theme::down()
    } else {
        theme::text_primary()
    };
    let up = if cell.growth.is_some() { 7.0 } else { 0.0 };
    painter.text(
        pos2(right, slot.center().y - up),
        Align2::RIGHT_CENTER,
        figures::metric(metric, number),
        FontId::proportional(size::CALLOUT),
        colour,
    );
    if let Some(growth) = cell.growth {
        painter.text(
            pos2(right, slot.center().y + 8.0),
            Align2::RIGHT_CENTER,
            percent(growth),
            FontId::proportional(size::CAPTION),
            if growth < 0.0 {
                theme::down()
            } else {
                theme::up()
            },
        );
    }
    ui.interact(visible, Id::unique(("financials-cell", id)), Sense::hover())
        .on_hover_ui(|ui| provenance(ui, metric, cell));
}

/// Where a figure came from.
fn provenance(ui: &mut Ui, metric: MetricId, cell: &TableCell) {
    let observation = &cell.observation;
    ui.set_max_width(320.0);
    ui.label(tr!(
        "Period {start} to {end}",
        start = date(observation.start),
        end = date(observation.end)
    ));
    ui.label(tr!(
        "{form} filed {date}",
        form = observation.latest.form,
        date = date(observation.latest.filed)
    ));
    ui.label(tr!(
        "Accession {number}",
        number = observation.latest.accession
    ));
    match &observation.concept {
        Some(concept) => ui.label(concept),
        None => ui.label(tr!("Worked out from other figures")),
    };
    if observation.derived && observation.concept.is_some() {
        ui.label(tr!("Derived from year-to-date figures"));
    }
    if observation.approximate {
        ui.label(tr!("Approximate: share counts differ between periods"));
    }
    if observation.first.value != observation.latest.value {
        ui.label(tr!(
            "First reported as {value}",
            value = figures::metric(metric, observation.first.value)
        ));
    }
}
