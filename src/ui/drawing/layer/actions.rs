//! What the menu and the toolbar ask for, and turning it into commands and outputs on the frame.

use super::edit::{self, Part};
use super::{DrawingFrame, DrawingLayer, LinkRequest, Projection, table_shapes};
use crate::model::chart::template::TemplateId;
use crate::model::drawings::synced::Reach;
use crate::model::{Anchor, Drawing, DrawingCommand, Geometry, MagnetMode};
use crate::ui::drawing::geometry as geo;
use eframe::egui::Pos2;

/// A step past any stack: bring to front and send to back move by this much and are clamped.
const TO_EXTREME: i32 = 1_000_000;

/// What can be done to a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ImageOp {
    /// Choose another picture for the drawing.
    Replace,
    /// Bring the drawing back to the shape of its picture.
    ResetShape,
    Opacity(f32),
    ToggleShapeLock,
    Copy,
}

/// What can be done to the grid of a table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TableOp {
    /// A row after the selected cell's (at the end with none selected).
    AddRow,
    AddColumn,
    DeleteRow,
    DeleteColumn,
    /// Pins the table to the screen, or back to the chart where it now is.
    TogglePin,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    Table(TableOp),
    Image(ImageOp),
    Link(LinkRequest),
    Settings,
    EditText,
    /// A price alert at a horizontal line's price.
    Alert,
    Copy,
    Duplicate,
    CopyStyle,
    PasteStyle,
    /// Asks for a name to save the drawing's look under.
    SaveTemplate,
    /// The tool's built-in look.
    DefaultStyle,
    /// A saved template of the drawing's tool.
    ApplyTemplate(TemplateId),
    ToggleLock,
    Hide,
    /// How far to share it.
    Share(Option<Reach>),
    Forward,
    Backward,
    ToFront,
    ToBack,
    AddVertex,
    RemoveVertex(usize),
    Delete,
}

impl DrawingLayer {
    /// Turns a picked action into commands and outputs on `frame`. `at` is the part and the point
    /// the menu was opened on.
    pub(super) fn run(
        &mut self,
        action: Action,
        ids: &[u64],
        at: Option<(Part, Pos2)>,
        frame: &mut DrawingFrame,
        proj: &Projection,
    ) {
        let targets: Vec<Drawing> = frame
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .cloned()
            .collect();
        // What is done to one drawing alone.
        let single = match &targets[..] {
            [drawing] => Some(drawing),
            _ => None,
        };
        let unlocked = single.filter(|drawing| !drawing.locked());
        let target_ids = || targets.iter().map(Drawing::id).collect::<Vec<u64>>();
        match action {
            Action::Settings => {
                if let Some(drawing) = single {
                    frame.open_properties = Some(drawing.id());
                }
            }
            Action::EditText => {
                if let Some(drawing) = single {
                    self.begin_text_edit(drawing.id(), frame, proj);
                }
            }
            Action::Alert => {
                if let Some(drawing) = single {
                    frame.alert_price = drawing.anchors().first().map(|anchor| anchor.price);
                }
            }
            Action::Link(request) => request_link(single, request, frame),
            Action::Image(op) => {
                // Copying changes nothing, so a locked picture can be copied too.
                let picture = if op == ImageOp::Copy {
                    single
                } else {
                    unlocked
                };
                replace(picture.and_then(|d| image_edit(d, op, frame)), frame);
            }
            Action::Table(op) => {
                replace(unlocked.and_then(|d| self.table_edit(d, op, proj)), frame);
            }
            Action::AddVertex => {
                let spot = single.zip(at);
                let changed = spot.and_then(|(d, (_, point))| self.with_vertex(d, point, proj));
                replace(changed, frame);
            }
            Action::RemoveVertex(index) => {
                replace(single.and_then(|d| edit::without_vertex(d, index)), frame);
            }
            // The workspace owns the clipboard: it copies the selection it holds.
            Action::Copy => frame.copy_requested = true,
            Action::Duplicate => duplicate(&targets, frame, proj),
            Action::CopyStyle => {
                if let Some(drawing) = single
                    && let (Some(tool), Some(style)) = (drawing.tool(), drawing.style())
                {
                    frame.style_copied = Some((tool, *style));
                }
            }
            Action::PasteStyle => paste_style(&targets, frame),
            Action::SaveTemplate => frame.save_template = targets.first().cloned(),
            Action::DefaultStyle => restyle(&targets, frame, |drawing| {
                if let Some(tool) = drawing.tool() {
                    drawing.set_style(tool.default_style());
                }
            }),
            Action::ApplyTemplate(id) => {
                if let Some(template) = frame.templates.and_then(|book| book.get(id)) {
                    restyle(&targets, frame, |drawing| template.apply_to(drawing));
                }
            }
            Action::ToggleLock => {
                let lock = !targets.iter().all(Drawing::locked);
                for drawing in targets.iter().filter(|d| d.locked() != lock) {
                    let mut changed = drawing.clone();
                    changed.set_locked(lock);
                    replace(Some(changed), frame);
                }
            }
            Action::Hide => {
                for drawing in &targets {
                    let mut changed = drawing.clone();
                    changed.set_hidden(true);
                    replace(Some(changed), frame);
                }
                frame.select = Some(Vec::new());
            }
            Action::Share(reach) => frame.share_requested = Some((target_ids(), reach)),
            Action::Forward => reorder(target_ids(), 1, frame),
            Action::Backward => reorder(target_ids(), -1, frame),
            Action::ToFront => reorder(target_ids(), TO_EXTREME, frame),
            Action::ToBack => reorder(target_ids(), -TO_EXTREME, frame),
            Action::Delete => frame.remove(&target_ids()),
        }
    }

    /// `drawing`, a table, after `op`; `None` when it changes nothing. A selected cell stays on
    /// the grid it is in.
    fn table_edit(&mut self, drawing: &Drawing, op: TableOp, proj: &Projection) -> Option<Drawing> {
        let cell = self
            .table_cell
            .filter(|(id, ..)| *id == drawing.id())
            .map(|(_, row, column)| (row, column));
        let mut changed = drawing.clone();
        let Some(Geometry::Table(table)) = changed.geometry_mut() else {
            return None;
        };
        let done = match op {
            TableOp::AddRow => table.insert_row(cell.map(|cell| cell.0)),
            TableOp::AddColumn => table.insert_column(cell.map(|cell| cell.1)),
            TableOp::DeleteRow => cell.is_some_and(|cell| table.delete_row(cell.0)),
            TableOp::DeleteColumn => cell.is_some_and(|cell| table.delete_column(cell.1)),
            TableOp::TogglePin => {
                // Pinned, the corner stays where it is on screen. Let loose, it keeps its height
                // and goes to the middle of the bar it is over, where a table's point stands.
                let corner = table_shapes::origin(table, proj);
                if table.screen.is_some() {
                    table.at = Anchor {
                        time_ms: proj.bar_time(corner.x),
                        ..proj.anchor(corner)
                    };
                    table.screen = None;
                } else {
                    table.screen = Some(table_shapes::pinned_at(corner, proj));
                }
                true
            }
        };
        if let Some((id, row, column)) = self.table_cell.filter(|(id, ..)| *id == drawing.id()) {
            self.table_cell = Some((
                id,
                row.min(table.row_count() - 1),
                column.min(table.column_count() - 1),
            ));
        }
        done.then_some(changed)
    }

    /// `drawing`, a path or polyline, with a vertex more on the segment nearest `point`.
    fn with_vertex(
        &mut self,
        drawing: &Drawing,
        point: Pos2,
        proj: &Projection,
    ) -> Option<Drawing> {
        let screen = self.screen(drawing, proj)?;
        let (path, closed) = match (screen.lines.first(), screen.outlines.first()) {
            (Some(line), _) => (line, false),
            (None, outline) => (outline?, true),
        };
        let segment = nearest_segment(path, closed, point)?;
        let anchor = proj.bar_anchor(point, MagnetMode::Off).0;
        edit::with_inserted_vertex(drawing, segment, anchor)
    }
}

/// Stores the changed drawing, if anything changed.
fn replace(changed: Option<Drawing>, frame: &mut DrawingFrame) {
    if let Some(drawing) = changed {
        frame.commands.push(DrawingCommand::Replace {
            id: drawing.id(),
            drawing,
        });
    }
}

/// Stores a new look, which the tool's next drawing takes too.
fn store_style(drawing: Drawing, frame: &mut DrawingFrame) {
    frame.commands.push(DrawingCommand::Style {
        id: drawing.id(),
        drawing,
        remember: true,
    });
}

/// Gives every unlocked drawing the look `apply` does, storing those it changed.
fn restyle(targets: &[Drawing], frame: &mut DrawingFrame, apply: impl Fn(&mut Drawing)) {
    for drawing in targets.iter().filter(|drawing| !drawing.locked()) {
        let mut changed = drawing.clone();
        apply(&mut changed);
        if changed != *drawing {
            store_style(changed, frame);
        }
    }
}

fn paste_style(targets: &[Drawing], frame: &mut DrawingFrame) {
    let Some((tool, style)) = frame.style_clipboard else {
        return;
    };
    let takers = targets
        .iter()
        .filter(|drawing| !drawing.locked() && drawing.tool() == Some(tool));
    for drawing in takers {
        let mut changed = drawing.clone();
        changed.set_style(style);
        store_style(changed, frame);
    }
}

fn duplicate(targets: &[Drawing], frame: &mut DrawingFrame, proj: &Projection) {
    let mut created = Vec::new();
    for drawing in targets.iter().filter(|drawing| !drawing.is_ruler()) {
        let id = frame.copy_id(drawing.id());
        frame
            .commands
            .push(DrawingCommand::Add(edit::duplicate(drawing, id, proj)));
        created.push(id);
    }
    if !created.is_empty() {
        frame.select = Some(created);
    }
}

/// One command, so that what moves together keeps its order.
fn reorder(ids: Vec<u64>, step: i32, frame: &mut DrawingFrame) {
    frame.commands.push(DrawingCommand::Reorder { ids, step });
}

/// A locked card can still be opened and its link copied.
fn request_link(card: Option<&Drawing>, request: LinkRequest, frame: &mut DrawingFrame) {
    if let Some(drawing) = card
        && matches!(drawing.geometry(), Some(Geometry::Card { .. }))
        && (!drawing.locked() || matches!(request, LinkRequest::Open | LinkRequest::Copy))
    {
        frame.link_request = Some((drawing.id(), request));
    }
}

/// `drawing`, a picture, after `op`; `None` when it changes nothing or has to be asked of
/// the workspace instead.
fn image_edit(drawing: &Drawing, op: ImageOp, frame: &mut DrawingFrame) -> Option<Drawing> {
    let Some(Geometry::Image(image)) = drawing.geometry() else {
        return None;
    };
    match op {
        ImageOp::Replace => {
            frame.replace_request = Some(drawing.id());
            return None;
        }
        ImageOp::Copy => {
            frame.copy_image = Some(image.asset.clone());
            return None;
        }
        _ => {}
    }
    let mut changed = drawing.clone();
    let Some(Geometry::Image(edited)) = changed.geometry_mut() else {
        return None;
    };
    match op {
        ImageOp::Opacity(value) => edited.opacity = value,
        ImageOp::ToggleShapeLock => edited.keep_aspect = !edited.keep_aspect,
        ImageOp::ResetShape => {
            // The same width and top-left corner, the height the picture's own shape gives.
            edited.size[1] = edited.size[0] / edited.aspect();
        }
        ImageOp::Replace | ImageOp::Copy => return None,
    }
    (changed != *drawing).then_some(changed)
}

/// The fewest vertices a path or polyline may have, and how many it has.
pub(super) fn vertex_kind(drawing: &Drawing) -> Option<(usize, usize)> {
    match drawing.geometry()? {
        Geometry::Path { points } => Some((2, points.len())),
        Geometry::Polyline { points, closed } => Some((if *closed { 3 } else { 2 }, points.len())),
        _ => None,
    }
}

/// The index of the segment of a polyline (or closed loop) nearest `point`: the vertex it starts
/// at.
fn nearest_segment(path: &[Pos2], closed: bool, point: Pos2) -> Option<usize> {
    let count = path.len();
    let segments = if closed {
        count
    } else {
        count.saturating_sub(1)
    };
    (0..segments)
        .map(|index| {
            let (a, b) = (path[index], path[(index + 1) % count]);
            (index, geo::distance_to_segment(point, a, b))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn the_nearest_segment_is_the_one_whose_start_a_new_vertex_follows() {
        let path = [pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0)];
        assert_eq!(nearest_segment(&path, false, pos2(50.0, 3.0)), Some(0));
        assert_eq!(nearest_segment(&path, false, pos2(97.0, 60.0)), Some(1));
        // A closed loop also has the segment back to the start.
        assert_eq!(nearest_segment(&path, true, pos2(40.0, 55.0)), Some(2));
        assert_eq!(nearest_segment(&path[..1], false, pos2(0.0, 0.0)), None);
        assert_eq!(nearest_segment(&[], true, pos2(0.0, 0.0)), None);
    }
}
