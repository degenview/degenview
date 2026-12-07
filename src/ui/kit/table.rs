//! A read-only table: a hairline-bordered rounded frame holding a header band and zebra rows, drawn by hand so the columns, the padding and the figures line up the way
//! SwiftUI's inset `Table` does. Rows are virtualised; a table narrower than its columns' minimum
//! widths scrolls sideways instead of clipping.

use crate::ui::kit::{self, BOLD, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder,
    pos2, vec2,
};
use std::borrow::Cow;

pub const ROW_HEIGHT: f32 = 36.0;
/// The row height of a page's roomier table (the Broker tab's positions): a little taller than
/// [`ROW_HEIGHT`], with the larger cells of `figure_large` and `text_cell_large`, since the page has
/// the room.
pub const LARGE_ROW_HEIGHT: f32 = 44.0;
/// The size of a cell's text, and the point-larger one of a table that fills a page of its own.
const TEXT_SIZE: f32 = size::CALLOUT;
const LARGE_TEXT_SIZE: f32 = size::BODY;
pub const HEADER_HEIGHT: f32 = 28.0;
/// Space between the panel's edge and the table.
const MARGIN_X: f32 = 12.0;
const MARGIN_Y: f32 = 8.0;
const RADIUS: f32 = 8.0;
/// Space between a cell's edge and its content.
pub const CELL_PAD: f32 = 10.0;
/// The footer bar under the table (`kit::footer_bar`'s height), which the table leaves room for.
pub const FOOTER_HEIGHT: f32 = 45.0;

/// One column: its header, the narrowest it may get, how much of the spare width it takes and
/// which edge its content sits against.
#[derive(Clone, Debug)]
pub struct Col {
    pub title: Cow<'static, str>,
    pub min: f32,
    pub grow: f32,
    pub right: bool,
}

pub const fn col(title: &'static str, min: f32, grow: f32, right: bool) -> Col {
    Col {
        title: Cow::Borrowed(title),
        min,
        grow,
        right,
    }
}

/// A column whose header is only known when the table is built — a statement's own column name,
/// for one. A fixed header uses [`col`], which borrows it without allocating.
pub fn owned_col(title: impl Into<String>, min: f32, grow: f32, right: bool) -> Col {
    Col {
        title: Cow::Owned(title.into()),
        min,
        grow,
        right,
    }
}

/// Each column's `(left, width)` across `width`: every column gets its minimum and the spare
/// room is shared by `grow`. A table with nothing growable gives the spare room to the last
/// column.
pub fn column_spans(cols: &[Col], width: f32) -> Vec<(f32, f32)> {
    let minimum: f32 = cols.iter().map(|col| col.min).sum();
    let spare = (width - minimum).max(0.0);
    let total_grow: f32 = cols.iter().map(|col| col.grow).sum();
    let mut left = 0.0;
    cols.iter()
        .enumerate()
        .map(|(index, col)| {
            let extra = if total_grow > 0.0 {
                spare * col.grow / total_grow
            } else if index + 1 == cols.len() {
                spare
            } else {
                0.0
            };
            let span = (left, col.min + extra);
            left += span.1;
            span
        })
        .collect()
}

/// The room left for a table above the footer.
pub fn table_height(ui: &Ui) -> f32 {
    (ui.available_height() - FOOTER_HEIGHT).max(80.0)
}

/// Draws the table inset from a panel's edges, leaving room for the footer bar under it. `cell`
/// fills one cell of `row` / `col`, in a child `Ui` already laid out for the column's alignment
/// and clipped to the cell.
pub fn show(
    ui: &mut Ui,
    scope: &str,
    cols: &[Col],
    rows: usize,
    cell: impl FnMut(&mut Ui, usize, usize),
) {
    let area_height = table_height(ui);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), area_height), Sense::hover());
    let frame = area.shrink2(vec2(MARGIN_X, MARGIN_Y));
    draw(ui, frame, scope, cols, rows, ROW_HEIGHT, cell);
}

/// The same table over all the room that is left, edge to edge with what is above it.
pub fn fill(
    ui: &mut Ui,
    scope: &str,
    cols: &[Col],
    rows: usize,
    cell: impl FnMut(&mut Ui, usize, usize),
) {
    let (frame, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    draw(ui, frame, scope, cols, rows, ROW_HEIGHT, cell);
}

/// The height a table of `rows` rows takes, drawn with the roomy rows of [`LARGE_ROW_HEIGHT`] or the
/// standard ones: what [`show_rows`] gives a page's table.
fn height_for_rows(rows: usize, largest: bool) -> f32 {
    HEADER_HEIGHT + 2.0 * MARGIN_Y + rows as f32 * row_height(largest)
}

/// [`show`] at the height its own rows need instead of all the room that is left, and without the
/// room a footer would take: a page that stacks two tables gives each one the room for every row it
/// has, so the page scrolls as one and no row is left out of a table that cannot grow.
///
/// The table spans the page's column edge to edge, so its box lines up with the card above it and
/// with the headings beside it: only the room its rows need above and below is taken out. A page
/// with a table narrower than its other boxes would look like two columns.
pub fn show_rows(
    ui: &mut Ui,
    scope: &str,
    cols: &[Col],
    rows: usize,
    largest: bool,
    cell: impl FnMut(&mut Ui, usize, usize),
) {
    let height = height_for_rows(rows, largest);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let frame = area.shrink2(vec2(0.0, MARGIN_Y));
    draw(ui, frame, scope, cols, rows, row_height(largest), cell);
}

/// The height of one row: the roomy [`LARGE_ROW_HEIGHT`] for a table that is a page's own, the
/// standard [`ROW_HEIGHT`] for the rest.
fn row_height(largest: bool) -> f32 {
    if largest {
        LARGE_ROW_HEIGHT
    } else {
        ROW_HEIGHT
    }
}

fn draw(
    ui: &mut Ui,
    frame: Rect,
    scope: &str,
    cols: &[Col],
    rows: usize,
    row_height: f32,
    mut cell: impl FnMut(&mut Ui, usize, usize),
) {
    // A column is never narrower than its header, which is longer in some languages.
    let fitted: Vec<Col> = cols
        .iter()
        .map(|col| Col {
            min: col.min.max(header_width(ui, col.title.as_ref())),
            ..col.clone()
        })
        .collect();
    let cols = fitted.as_slice();
    let minimum: f32 = cols.iter().map(|col| col.min).sum();
    let content_width = frame.width().max(minimum);
    let spans = column_spans(cols, content_width);
    let stroke = Stroke::new(1.0, theme::separator());

    let mut body = ui.new_child(
        UiBuilder::new()
            .max_rect(frame)
            .layout(Layout::top_down(Align::Min)),
    );
    body.set_clip_rect(frame.intersect(ui.clip_rect()));
    body.spacing_mut().item_spacing = vec2(0.0, 0.0);
    ScrollArea::horizontal()
        .id_salt((scope, "x"))
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(&mut body, |ui| {
            ui.set_min_width(content_width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            header(ui, cols, &spans, content_width, frame.top());
            ScrollArea::vertical()
                .id_salt((scope, "y"))
                .auto_shrink([false, false])
                .show_rows(ui, row_height, rows, |ui, range| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    for index in range {
                        row(
                            ui,
                            cols,
                            &spans,
                            content_width,
                            row_height,
                            index,
                            frame,
                            &mut cell,
                        );
                    }
                });
        });
    // The border goes over the rows, so a square zebra band never pokes out of a rounded corner.
    ui.painter()
        .rect_stroke(frame, RADIUS, stroke, egui::StrokeKind::Inside);
}

/// The width a column needs to show `title` on one line, with its padding.
fn header_width(ui: &Ui, title: &str) -> f32 {
    if title.is_empty() {
        return 0.0;
    }
    let galley = kit::galley(
        ui,
        title,
        size::CAPTION + 1.0,
        SEMIBOLD,
        theme::text_secondary(),
        f32::INFINITY,
    );
    galley.size().x + 2.0 * CELL_PAD
}

/// The width a column needs to show `tag` (see [`tag`]) with its padding.
pub fn tag_width(ui: &Ui, text: &str) -> f32 {
    kit::galley(ui, text, 10.5, BOLD, theme::text_primary(), f32::INFINITY)
        .size()
        .x
        + 14.0
        + 2.0 * CELL_PAD
}

/// The width a column needs for the widest of `texts` as [`text_cell`] draws them, never less
/// than `min`: a column is sized from its words in the language in use.
pub fn texts_width<'a>(ui: &Ui, min: f32, texts: impl IntoIterator<Item = &'a str>) -> f32 {
    texts_width_at(ui, min, TEXT_SIZE, texts)
}

/// [`texts_width`] for the cells of a page's roomier table ([`show_rows`] with `largest`).
pub fn texts_width_large<'a>(ui: &Ui, min: f32, texts: impl IntoIterator<Item = &'a str>) -> f32 {
    texts_width_at(ui, min, LARGE_TEXT_SIZE, texts)
}

fn texts_width_at<'a>(
    ui: &Ui,
    min: f32,
    cell: f32,
    texts: impl IntoIterator<Item = &'a str>,
) -> f32 {
    texts
        .into_iter()
        .map(|text| {
            let colour = theme::text_primary();
            let galley = kit::galley(ui, text, cell, MEDIUM, colour, f32::INFINITY);
            // The first column is padded a little more.
            galley.size().x + 2.0 * CELL_PAD + 6.0
        })
        .fold(min, f32::max)
}

/// The width of a column that holds the tags `tags` (see [`tag`]): `min`, or what the widest tag needs
/// in the language in use, whichever is more. A tag column is sized from its words, never from a
/// number tuned to English.
pub fn tags_width<'a>(ui: &Ui, min: f32, tags: impl IntoIterator<Item = &'a str>) -> f32 {
    tags.into_iter()
        .map(|tag| tag_width(ui, tag))
        .fold(min, f32::max)
}

/// The same for a column of status badges (`kit::status_badge`).
pub fn badges_width<'a>(ui: &Ui, min: f32, labels: impl IntoIterator<Item = &'a str>) -> f32 {
    labels
        .into_iter()
        .map(|label| kit::status_badge_size(ui, label).x + 2.0 * CELL_PAD)
        .fold(min, f32::max)
}

fn header(ui: &mut Ui, cols: &[Col], spans: &[(f32, f32)], width: f32, frame_top: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEADER_HEIGHT), Sense::hover());
    let painter = ui.painter();
    let top_corners = if rect.top() <= frame_top + 1.0 {
        CornerRadius {
            nw: RADIUS as u8 - 1,
            ne: RADIUS as u8 - 1,
            sw: 0,
            se: 0,
        }
    } else {
        CornerRadius::ZERO
    };
    painter.rect_filled(rect, top_corners, theme::quaternary(0.5));
    painter.hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, theme::separator()),
    );
    for (col, &(left, span)) in cols.iter().zip(spans) {
        if col.title.is_empty() {
            continue;
        }
        let galley = kit::galley(
            ui,
            col.title.as_ref(),
            size::CAPTION + 1.0,
            SEMIBOLD,
            theme::text_secondary(),
            span - 2.0 * CELL_PAD,
        );
        let x = if col.right {
            rect.left() + left + span - CELL_PAD - galley.size().x
        } else {
            rect.left() + left + CELL_PAD
        };
        painter.galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            theme::text_secondary(),
        );
    }
}

/// One row of a table. The layout of the grid comes with it (its columns, their spans and the row
/// height), so a row is drawn from the table's own measurements rather than from numbers of its own.
#[allow(clippy::too_many_arguments)]
fn row(
    ui: &mut Ui,
    cols: &[Col],
    spans: &[(f32, f32)],
    width: f32,
    row_height: f32,
    index: usize,
    frame: Rect,
    cell: &mut impl FnMut(&mut Ui, usize, usize),
) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let hovered = ui.rect_contains_pointer(rect.intersect(frame));
    let fill = if hovered {
        Some(kit::primary(0.06))
    } else if index % 2 == 1 {
        Some(theme::quaternary(0.28))
    } else {
        None
    };
    if let Some(fill) = fill {
        // The band that touches the frame's bottom follows its rounded corners.
        let corners = if rect.bottom() >= frame.bottom() - 1.0 {
            CornerRadius {
                nw: 0,
                ne: 0,
                sw: RADIUS as u8 - 1,
                se: RADIUS as u8 - 1,
            }
        } else {
            CornerRadius::ZERO
        };
        ui.painter().rect_filled(rect, corners, fill);
    }
    for (column, (col, &(left, span))) in cols.iter().zip(spans).enumerate() {
        let pad = if column == 0 {
            CELL_PAD + 4.0
        } else {
            CELL_PAD
        };
        let right_pad = if column + 1 == cols.len() {
            CELL_PAD + 2.0
        } else {
            CELL_PAD
        };
        let bounds = Rect::from_min_max(
            pos2(rect.left() + left + pad, rect.top()),
            pos2(rect.left() + left + span - right_pad, rect.bottom()),
        );
        if bounds.width() <= 0.0 {
            continue;
        }
        let layout = if col.right {
            Layout::right_to_left(Align::Center)
        } else {
            Layout::left_to_right(Align::Center)
        };
        ui.scope_builder(UiBuilder::new().max_rect(bounds).layout(layout), |ui| {
            ui.set_clip_rect(bounds.intersect(ui.clip_rect()));
            ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
            cell(ui, index, column);
        });
    }
    // A cell that draws nothing leaves its scope's rect at the middle of the row (centred, no
    // height), and a scope moves the cursor to its own end: the next row would start half a row
    // too high. Always continue from the row's own bottom.
    ui.advance_cursor_after_rect(rect);
}

// MARK: Cells

/// A figure at `size` pt and `weight`, cut with an ellipsis rather than overflowing.
fn figure_at(ui: &mut Ui, size: f32, weight: f32, text: &str, color: Color32) {
    ui.add(egui::Label::new(kit::text(text, size, weight, color)).truncate());
}

/// A figure: the proportional face at the table's size, cut with an ellipsis rather than
/// overflowing.
pub fn figure(ui: &mut Ui, text: &str, color: Color32) {
    figure_at(ui, TEXT_SIZE, REGULAR, text, color);
}

/// [`figure`] of a page's roomier table ([`show_rows`] with `largest`).
pub fn figure_large(ui: &mut Ui, text: &str, color: Color32) {
    figure_at(ui, LARGE_TEXT_SIZE, REGULAR, text, color);
}

/// A figure that carries the row's result: a touch heavier.
pub fn figure_bold(ui: &mut Ui, text: &str, color: Color32) {
    figure_at(ui, TEXT_SIZE, SEMIBOLD, text, color);
}

/// [`figure_bold`] of a table that fills a page of its own.
pub fn figure_bold_large(ui: &mut Ui, text: &str, color: Color32) {
    figure_at(ui, LARGE_TEXT_SIZE, SEMIBOLD, text, color);
}

/// Plain text at the table's size, truncated.
pub fn text_cell(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(kit::text(text, TEXT_SIZE, MEDIUM, color)).truncate());
}

/// [`text_cell`] of a table that fills a page of its own.
pub fn text_cell_large(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(egui::Label::new(kit::text(text, LARGE_TEXT_SIZE, MEDIUM, color)).truncate());
}

/// `PaperSideChip`: BUY / SELL / LONG / SHORT / TP / SL on a tinted capsule.
pub fn tag(ui: &mut Ui, text: &str, tint: Color32) {
    let galley = kit::galley(ui, text, 10.5, BOLD, tint, f32::INFINITY);
    let size = vec2(galley.size().x + 14.0, galley.size().y + 4.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, size.y / 2.0, theme::with_alpha(tint, 0.14));
    ui.painter().galley(rect.min + vec2(7.0, 2.0), galley, tint);
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLS: [Col; 3] = [
        col("A", 100.0, 2.0, false),
        col("B", 50.0, 0.0, true),
        col("C", 80.0, 1.0, true),
    ];

    #[test]
    fn columns_take_their_minimum_and_share_the_spare_room_by_weight() {
        let spans = column_spans(&COLS, 330.0);
        // 100 spare: A gets 2/3, C 1/3, B none.
        assert_eq!(spans[0], (0.0, 100.0 + 100.0 * 2.0 / 3.0));
        assert_eq!(spans[1].1, 50.0);
        assert!((spans[2].1 - (80.0 + 100.0 / 3.0)).abs() < 1e-3);
        let last = spans.last().unwrap();
        assert!((last.0 + last.1 - 330.0).abs() < 1e-3, "fills the width");
    }

    #[test]
    fn a_narrow_table_keeps_the_minimums() {
        let spans = column_spans(&COLS, 10.0);
        assert_eq!(spans[0], (0.0, 100.0));
        assert_eq!(spans[1], (100.0, 50.0));
        assert_eq!(spans[2], (150.0, 80.0));
    }

    #[test]
    fn with_nothing_growable_the_last_column_takes_the_spare_room() {
        let cols = [col("A", 40.0, 0.0, false), col("B", 40.0, 0.0, false)];
        let spans = column_spans(&cols, 200.0);
        assert_eq!(spans[0], (0.0, 40.0));
        assert_eq!(spans[1], (40.0, 160.0));
    }

    #[test]
    fn the_grid_draws_rows_and_cells() {
        let ctx = egui::Context::default();
        let mut cells = 0;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                show(ui, "test-grid", &COLS, 3, |ui, _, _| {
                    cells += 1;
                    figure(ui, "1.00", Color32::WHITE);
                });
            });
            output.textures_delta.clear();
        }
        assert!(cells >= 3, "the cells ran: {cells}");
    }
    /// A table that fills a page of its own draws its rows `LARGE_ROW_HEIGHT` apart, not at the
    /// app's own table size: a page with one table has the room to breathe.
    #[test]
    fn a_large_table_draws_its_rows_a_large_row_height_apart() {
        let ctx = egui::Context::default();
        let tops = std::cell::RefCell::new(Vec::new());
        for _ in 0..2 {
            tops.borrow_mut().clear();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                show_rows(ui, "large-grid", &COLS, 4, true, |ui, _, column| {
                    if column == 0 {
                        tops.borrow_mut().push(ui.max_rect().top());
                    }
                    figure_large(ui, "1.00", Color32::WHITE);
                });
            });
            output.textures_delta.clear();
        }
        let tops = tops.into_inner();
        assert!(tops.len() >= 3, "the rows were drawn: {tops:?}");
        for pair in tops.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(
                (gap - LARGE_ROW_HEIGHT).abs() < 0.01,
                "a row starts {gap} below the one before it, not {LARGE_ROW_HEIGHT}: {tops:?}"
            );
        }
    }

    /// A table's height follows its rows: a page that stacks two gives each one the room its rows
    /// take, and a table with no rows is its header and its margins.
    #[test]
    fn a_tables_height_is_its_header_and_its_rows() {
        let header = HEADER_HEIGHT + 2.0 * MARGIN_Y;
        assert_eq!(height_for_rows(0, false), header);
        assert_eq!(height_for_rows(3, false), header + 3.0 * ROW_HEIGHT);
        assert_eq!(height_for_rows(3, true), header + 3.0 * LARGE_ROW_HEIGHT);
    }

    /// A row whose last cell draws nothing (a finished order has no buttons) must not pull the
    /// rows after it up: every row starts one row height below the one before.
    #[test]
    fn rows_stay_one_row_height_apart_when_the_last_cell_is_empty() {
        let ctx = egui::Context::default();
        let tops = std::cell::RefCell::new(Vec::new());
        for _ in 0..2 {
            tops.borrow_mut().clear();
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                show(ui, "gap-grid", &COLS, 5, |ui, row, column| match column {
                    0 => {
                        tops.borrow_mut().push((row, ui.max_rect().top()));
                        figure(ui, "x", Color32::WHITE);
                    }
                    // Rows 1 and 2 draw nothing in the last column, as a finished order does.
                    2 if row == 0 || row > 2 => figure(ui, "y", Color32::WHITE),
                    _ => {}
                });
            });
            output.textures_delta.clear();
        }
        let tops = tops.into_inner();
        assert!(tops.len() >= 4, "the rows were drawn: {tops:?}");
        for pair in tops.windows(2) {
            let gap = pair[1].1 - pair[0].1;
            assert!(
                (gap - ROW_HEIGHT).abs() < 0.01,
                "row {} starts {gap} below row {}, not {ROW_HEIGHT}: {tops:?}",
                pair[1].0,
                pair[0].0
            );
        }
    }
}
