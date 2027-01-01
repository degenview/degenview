//! The right-click menu of a drawing, and what floats over the chart around one (with the toolbar
//! in `toolbar.rs`). They only ask for changes (`DrawingCommand`s and the frame's other outputs);
//! the workspace applies them through its undo stack like any other edit.

use super::actions::{Action, ImageOp, TableOp};
use super::edit::Part;
use super::toolbar::edit_text_label;
use super::{DrawingFrame, DrawingLayer, LinkRequest, Projection, actions};
use crate::i18n::tr;
use crate::model::annotation::table::{MAX_COLUMNS, MAX_ROWS, TableData};
use crate::model::{Drawing, Geometry, Tool};
use crate::ui::drawing::sync;
use crate::ui::icons::Icon;
use crate::ui::{kit, shortcut};
use eframe::egui::{self, Id, Order, Pos2, Ui, vec2};

/// The least width of the right-click menu.
const MENU_WIDTH: f32 = 220.0;

/// The open menu: where it was opened and which drawing (and which part of it) it is about.
/// A right-click on empty chart belongs to the chart's own menu, not this one.
pub(super) struct MenuState {
    at: Pos2,
    /// Not shown yet: a press read now is the one that opened it, which a quick click or a
    /// trackpad's tap brings together with its release.
    opening: bool,
    target: Target,
}

#[derive(Clone, Copy)]
struct Target {
    id: u64,
    part: Part,
    point: Pos2,
}

impl DrawingLayer {
    /// Opens the menu for a right-click at `point` when it is on a drawing; on empty chart it
    /// reports the click in `frame.background_click` for the chart's own menu instead.
    pub(super) fn open_menu(&mut self, point: Pos2, frame: &mut DrawingFrame, proj: &Projection) {
        if self.gesture.is_some() || frame.tool != Tool::Cursor {
            return;
        }
        let Some(hit) = self.hit_test(frame, point, proj, true) else {
            frame.background_click = Some(point);
            return;
        };
        if !frame.is_selected(hit.id) {
            frame.select = Some(vec![hit.id]);
        }
        // On a table the cell under the click is the one the menu's row and column entries mean.
        if let Some(drawing) = frame.drawings.iter().find(|drawing| drawing.id() == hit.id)
            && matches!(drawing.geometry(), Some(Geometry::Table(_)))
            && let Some((row, column)) = self
                .screen(drawing, proj)
                .and_then(|screen| screen.table()?.grid.cell_at(point))
        {
            self.table_cell = Some((hit.id, row, column));
        }
        self.menu = Some(MenuState {
            at: point,
            opening: true,
            target: Target {
                id: hit.id,
                part: hit.part,
                point,
            },
        });
    }

    /// Duplicates `ids` the next time the chart is drawn.
    pub(in crate::ui) fn request_clone(&mut self, ids: Vec<u64>) {
        self.pending_clone = Some(ids);
    }

    /// Drops a request the chart cannot answer now, rather than copying out of the blue later.
    pub(in crate::ui) fn forget_clone_request(&mut self) {
        self.pending_clone = None;
    }

    /// Duplicates the selection (the keyboard shortcut's way in).
    pub(super) fn duplicate_selection(&mut self, frame: &mut DrawingFrame, proj: &Projection) {
        let ids = frame.selected.clone();
        self.run(Action::Duplicate, &ids, None, frame, proj);
    }

    /// The pane whose projection [`Self::overlay`] runs on: where the drawing the menu, the text
    /// editor, a waiting copy or the selection is about stands. `None` is the price plot.
    pub(in crate::ui) fn overlay_pane(&self, frame: &DrawingFrame) -> Option<u64> {
        // A text that is not on the chart yet is a draft the editor holds.
        if let Some(pane) = self
            .text_edit
            .as_ref()
            .and_then(super::text_edit::TextEditing::draft_pane)
        {
            return pane;
        }
        let id = self
            .menu
            .as_ref()
            .map(|menu| menu.target.id)
            .or_else(|| self.text_edit.as_ref().map(|editing| editing.id))
            .or_else(|| self.pending_clone.as_ref()?.first().copied())
            .or_else(|| frame.selected.first().copied())?;
        frame
            .drawings
            .iter()
            .find(|drawing| drawing.id() == id)
            .and_then(Drawing::pane)
    }

    /// Draws what floats over the chart: the toolbar and the open menu.
    pub(in crate::ui) fn overlay(&mut self, ui: &Ui, proj: &Projection, frame: &mut DrawingFrame) {
        frame.pane = proj.pane;
        // Asked for from outside the chart (the Object tree's Duplicate): the copies are set
        // beside their originals by this chart's scale, whatever the pointer holds.
        if let Some(ids) = self.pending_clone.take() {
            self.run(Action::Duplicate, &ids, None, frame, proj);
        }
        self.start_pending_cell(frame, proj);
        self.show_text_editor(ui, proj, frame);
        self.toolbar(ui, proj, frame);
        self.show_menu(ui, proj, frame);
    }

    fn show_menu(&mut self, ui: &Ui, proj: &Projection, frame: &mut DrawingFrame) {
        let Some(mut state) = self.menu.take() else {
            return;
        };
        let opening = std::mem::take(&mut state.opening);
        let ctx = ui.ctx();
        let (escape, pressed) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::Escape),
                input
                    .pointer
                    .any_pressed()
                    .then(|| input.pointer.interact_pos())
                    .flatten(),
            )
        });
        let id = state.target.id;
        let ids = if frame.is_selected(id) {
            frame.selected.clone()
        } else {
            vec![id]
        };
        // The drawing may have gone (deleted, undone) since the menu opened.
        if !frame.drawings.iter().any(|drawing| drawing.id() == id) {
            return;
        }
        let mut chosen: Option<Action> = None;
        // The rows' widest, as the last frame drew them: a language with long words widens the
        // menu, which never starts narrower than `MENU_WIDTH`.
        let widest_id = Id::unique("drawing-menu-widest-row");
        let remembered = ctx.data(|data| data.get_temp::<f32>(widest_id));
        let mut widest = 0.0;
        let area = egui::Area::new(Id::unique("drawing-menu"))
            .order(Order::Foreground)
            .fixed_pos(state.at + vec2(4.0, 4.0))
            .constrain(true)
            .show(ctx, |ui| {
                kit::menu_frame().show(ui, |ui| {
                    ui.set_width(MENU_WIDTH.max(remembered.unwrap_or(0.0)));
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    chosen = show_rows(
                        ui,
                        self.menu_sections(state.target, &ids, frame),
                        &mut widest,
                    );
                });
            });
        ctx.data_mut(|data| data.insert_temp(widest_id, widest));
        let outside = !opening && pressed.is_some_and(|point| !area.response.rect.contains(point));
        if escape {
            frame.escape_consumed = true;
        }
        match chosen {
            Some(action) => {
                let at = Some((state.target.part, state.target.point));
                self.run(action, &ids, at, frame, proj);
            }
            None if escape || outside => {}
            None => self.menu = Some(state),
        }
    }

    /// The rows for a click on `target`, when it is about the drawings `ids`: a separator goes
    /// between two sections.
    fn menu_sections(&self, target: Target, ids: &[u64], frame: &DrawingFrame) -> Vec<Vec<Row>> {
        let drawings: Vec<&Drawing> = frame
            .drawings
            .iter()
            .filter(|drawing| ids.contains(&drawing.id()))
            .collect();
        // What only one drawing is offered.
        let single = match drawings[..] {
            [drawing] => Some(drawing),
            _ => None,
        };
        let mut sections = Vec::new();

        let mut first = vec![settings_row(single)];
        first.extend(single.filter(|d| is_price_line(d)).map(|drawing| {
            Row::new(Icon::Bell, tr!("Add alert at this price"), Action::Alert)
                .enabled(!drawing.locked())
        }));
        let content = single.map_or_else(Vec::new, |drawing| self.content_rows(drawing));
        if !content.is_empty() {
            first.extend(content);
            sections.push(std::mem::take(&mut first));
        }
        first.extend(single.filter(|d| d.edits_text_in_place()).map(|drawing| {
            Row::new(Icon::TextFormat, edit_text_label(drawing), Action::EditText)
                .enabled(!drawing.locked())
        }));
        first.extend([
            Row::new(Icon::CopyDoc, tr!("Copy"), Action::Copy).hint(shortcut::COPY.label()),
            Row::new(Icon::CopyDoc, tr!("Duplicate"), Action::Duplicate)
                .hint(shortcut::DUPLICATE_DRAWING.label()),
        ]);
        sections.push(first);
        sections.push(style_rows(&drawings, single, frame));
        sections.push(vec![
            lock_row(&drawings),
            Row::new(Icon::EyeSlash, tr!("Hide"), Action::Hide),
        ]);
        sections.push(share_rows(&drawings));
        sections.push(vec![
            Row::new(Icon::BringForward, tr!("Bring forward"), Action::Forward),
            Row::new(Icon::SendBackward, tr!("Send backward"), Action::Backward),
            Row::new(Icon::BringForward, tr!("Bring to front"), Action::ToFront),
            Row::new(Icon::SendBackward, tr!("Send to back"), Action::ToBack),
        ]);
        sections.push(single.map_or_else(Vec::new, |d| vertex_rows(d, target.part)));
        // Several can be removed even when all are locked: that is asked about.
        let removable = single.is_none_or(|drawing| !drawing.locked());
        sections.push(vec![
            Row::new(Icon::Trash, tr!("Delete"), Action::Delete)
                .hint("⌫".into())
                .enabled(removable)
                .destructive(),
        ]);
        sections.retain(|rows| !rows.is_empty());
        sections
    }

    /// The rows for what a picture, a link card or a table holds.
    fn content_rows(&self, drawing: &Drawing) -> Vec<Row> {
        let unlocked = !drawing.locked();
        match drawing.geometry() {
            Some(Geometry::Image(_)) => image_rows(unlocked),
            Some(Geometry::Card { .. }) => card_rows(unlocked),
            Some(Geometry::Table(table)) => {
                let has_cell = self.table_cell.is_some_and(|(id, ..)| id == drawing.id());
                table_rows(table, unlocked, has_cell)
            }
            _ => Vec::new(),
        }
    }
}

/// One row of the menu.
struct Row {
    icon: Icon,
    label: &'static str,
    /// The keyboard shortcut written at its end.
    hint: Option<String>,
    enabled: bool,
    destructive: bool,
    action: Action,
}

impl Row {
    fn new(icon: Icon, label: &'static str, action: Action) -> Self {
        Self {
            icon,
            label,
            hint: None,
            enabled: true,
            destructive: false,
            action,
        }
    }

    fn hint(mut self, hint: String) -> Self {
        self.hint = Some(hint);
        self
    }

    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// Shows the rows and returns the action of the one picked. `widest` takes the width the longest
/// needs.
fn show_rows(ui: &mut Ui, sections: Vec<Vec<Row>>, widest: &mut f32) -> Option<Action> {
    let mut chosen = None;
    for (index, rows) in sections.into_iter().enumerate() {
        if index > 0 {
            kit::menu_separator(ui);
        }
        for row in rows {
            let hint = row.hint.as_deref();
            let width = kit::menu_width_for_rows(ui, &[(row.label, hint)], 0.0);
            *widest = widest.max(width - kit::MENU_FRAME_MARGIN);
            let (enabled, destructive) = (row.enabled, row.destructive);
            if kit::menu_item_with_shortcut(ui, row.icon, row.label, hint, enabled, destructive) {
                chosen = Some(row.action);
            }
        }
    }
    chosen
}

fn settings_row(single: Option<&Drawing>) -> Row {
    Row::new(Icon::Sliders, tr!("Settings…"), Action::Settings)
        .hint("↩".into())
        .enabled(single.is_some_and(|drawing| !drawing.locked()))
}

fn image_rows(unlocked: bool) -> Vec<Row> {
    let image = |label, op| Row::new(Icon::ImageTool, label, Action::Image(op)).enabled(unlocked);
    vec![
        image(tr!("Replace image…"), ImageOp::Replace),
        image(tr!("Reset aspect ratio"), ImageOp::ResetShape),
        Row::new(
            Icon::CopyDoc,
            tr!("Copy image"),
            Action::Image(ImageOp::Copy),
        ),
    ]
}

fn card_rows(unlocked: bool) -> Vec<Row> {
    let link = |icon, label, request| Row::new(icon, label, Action::Link(request));
    vec![
        link(
            Icon::ArrowUpRightSquare,
            tr!("Open link"),
            LinkRequest::Open,
        ),
        link(Icon::CopyDoc, tr!("Copy link"), LinkRequest::Copy),
        link(Icon::Link, tr!("Replace link…"), LinkRequest::Replace).enabled(unlocked),
        link(Icon::Cycle, tr!("Fetch preview…"), LinkRequest::Fetch).enabled(unlocked),
    ]
}

fn table_rows(table: &TableData, unlocked: bool, has_cell: bool) -> Vec<Row> {
    let (rows, columns) = (table.row_count(), table.column_count());
    let pin = if table.screen.is_some() {
        tr!("Pin to chart")
    } else {
        tr!("Pin to screen")
    };
    let row = |icon, label, op, possible: bool| {
        Row::new(icon, label, Action::Table(op)).enabled(unlocked && possible)
    };
    vec![
        row(Icon::Plus, tr!("Add row"), TableOp::AddRow, rows < MAX_ROWS),
        row(
            Icon::Plus,
            tr!("Add column"),
            TableOp::AddColumn,
            columns < MAX_COLUMNS,
        ),
        row(
            Icon::Minus,
            tr!("Delete row"),
            TableOp::DeleteRow,
            has_cell && rows > 1,
        ),
        row(
            Icon::Minus,
            tr!("Delete column"),
            TableOp::DeleteColumn,
            has_cell && columns > 1,
        ),
        row(Icon::TableTool, pin, TableOp::TogglePin, true),
    ]
}

/// Copy style is for one drawing, Paste style for any number of the tool it was copied from.
fn style_rows(drawings: &[&Drawing], single: Option<&Drawing>, frame: &DrawingFrame) -> Vec<Row> {
    let styled = single.is_some_and(|drawing| drawing.style().is_some());
    let pastes = frame.style_clipboard.is_some_and(|(tool, _)| {
        drawings.iter().any(|drawing| !drawing.locked())
            && drawings.iter().all(|drawing| drawing.tool() == Some(tool))
            && drawings[0].style().is_some()
    });
    vec![
        Row::new(Icon::CopyDoc, tr!("Copy style"), Action::CopyStyle).enabled(styled),
        Row::new(Icon::Palette, tr!("Paste style"), Action::PasteStyle).enabled(pastes),
    ]
}

fn lock_row(drawings: &[&Drawing]) -> Row {
    if drawings.iter().all(|drawing| drawing.locked()) {
        Row::new(Icon::LockOpen, tr!("Unlock"), Action::ToggleLock)
    } else {
        Row::new(Icon::LockFill, tr!("Lock"), Action::ToggleLock)
    }
}

/// How far to share the drawings. A script pane's belong to their chart: there is nothing to
/// share them with.
fn share_rows(drawings: &[&Drawing]) -> Vec<Row> {
    if !drawings
        .iter()
        .all(|drawing| drawing.filing().is_some() && drawing.pane().is_none())
    {
        return Vec::new();
    }
    sync::REACHES
        .into_iter()
        .map(|reach| {
            let current = drawings
                .iter()
                .all(|drawing| drawing.filing().and_then(|filing| filing.reach) == reach);
            let icon = if current {
                Icon::Check
            } else {
                sync::icon(reach)
            };
            Row::new(icon, sync::label(reach), Action::Share(reach))
        })
        .collect()
}

/// Adding a vertex where the menu was opened, and removing the one it was opened on.
fn vertex_rows(drawing: &Drawing, part: Part) -> Vec<Row> {
    let Some((minimum, count)) = actions::vertex_kind(drawing) else {
        return Vec::new();
    };
    let unlocked = !drawing.locked();
    let index = match part {
        Part::Anchor(index) => Some(index),
        _ => None,
    };
    let remove = Action::RemoveVertex(index.unwrap_or(0));
    vec![
        Row::new(Icon::Plus, tr!("Add vertex here"), Action::AddVertex)
            .enabled(unlocked && part == Part::Body),
        Row::new(Icon::Minus, tr!("Remove vertex"), remove)
            .enabled(unlocked && index.is_some() && count > minimum),
    ]
}

/// Whether the drawing marks one price: a horizontal line or ray, or a crossline. An alert needs
/// a price that does not change with time, so a sloped line offers none. On a script pane the
/// line marks a value of the script, not a price.
pub(super) fn is_price_line(drawing: &Drawing) -> bool {
    drawing.pane().is_none()
        && matches!(
            drawing.tool(),
            Some(Tool::HorizontalLine | Tool::HorizontalRay | Tool::Crossline)
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Anchor;

    fn drawing(tool: Tool, id: u64, points: usize, locked: bool) -> Drawing {
        let anchors: Vec<Anchor> = (0..points)
            .map(|index| Anchor {
                time_ms: index as i64 * 60_000,
                price: 100.0 + index as f64,
            })
            .collect();
        let mut drawing = Drawing::sample(tool, id, &anchors, tool.default_style()).unwrap();
        drawing.set_locked(locked);
        drawing
    }

    /// What the menu opened on `part` of the first of `drawings` lets the user pick.
    fn offered(drawings: &[Drawing], part: Part) -> Vec<Action> {
        let ids: Vec<u64> = drawings.iter().map(Drawing::id).collect();
        let target = Target {
            id: ids[0],
            part,
            point: Pos2::ZERO,
        };
        let frame = DrawingFrame::new(drawings, Tool::Cursor, None, 10);
        DrawingLayer::default()
            .menu_sections(target, &ids, &frame)
            .into_iter()
            .flatten()
            .filter(|row| row.enabled)
            .map(|row| row.action)
            .collect()
    }

    #[test]
    fn a_locked_picture_can_be_copied_but_not_changed_or_deleted() {
        let changes = [
            Action::Settings,
            Action::Image(ImageOp::Replace),
            Action::Image(ImageOp::ResetShape),
            Action::Delete,
        ];
        let keeps = [
            Action::Image(ImageOp::Copy),
            Action::Copy,
            Action::Duplicate,
            Action::ToggleLock,
        ];
        for locked in [false, true] {
            let menu = offered(&[drawing(Tool::Image, 1, 1, locked)], Part::Body);
            assert!(keeps.iter().all(|action| menu.contains(action)), "{menu:?}");
            for action in &changes {
                assert_eq!(menu.contains(action), !locked, "{action:?}");
            }
        }
    }

    #[test]
    fn several_locked_drawings_offer_delete_which_is_asked_about() {
        let both = [1, 2].map(|id| drawing(Tool::Rectangle, id, 2, true));
        let menu = offered(&both, Part::Body);
        assert!(menu.contains(&Action::Delete));
        assert!(!menu.contains(&Action::Settings));
        assert!(!offered(&both[..1], Part::Body).contains(&Action::Delete));
    }

    #[test]
    fn a_vertex_is_added_on_a_line_and_removed_where_enough_stay() {
        let path = |points| [drawing(Tool::Path, 1, points, false)];
        let on_line = offered(&path(3), Part::Body);
        assert!(on_line.contains(&Action::AddVertex));
        assert!(!on_line.contains(&Action::RemoveVertex(0)));
        let on_vertex = offered(&path(3), Part::Anchor(1));
        assert!(on_vertex.contains(&Action::RemoveVertex(1)));
        assert!(!on_vertex.contains(&Action::AddVertex));
        assert!(!offered(&path(2), Part::Anchor(1)).contains(&Action::RemoveVertex(1)));
    }
}
