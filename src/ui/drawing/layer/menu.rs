//! What floats over the chart around a drawing: the compact toolbar above the selection and the
//! right-click menus. Both only ask for changes (`DrawingCommand`s and the frame's other
//! outputs); the workspace applies them through its undo stack like any other edit.

use super::edit::{self, Part};
use super::{DrawingFrame, DrawingLayer, Projection};
use crate::i18n::{tr, tr_c};
use crate::model::chart::kind::LineDash;
use crate::model::chart::template::TemplateId;
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::synced::Reach;
use crate::model::drawings::template::TemplateBook;
use crate::model::{Anchor, Caps, Drawing, DrawingCommand, Geometry, MagnetMode, Tool};
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::sync;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, shortcut, theme};
use eframe::egui::{
    self, Color32, Id, LayerId, Order, Pos2, Rect, Stroke, Ui, Vec2, color_picker::Alpha, pos2,
    vec2,
};

/// The least width of the right-click menu.
const MENU_WIDTH: f32 = 220.0;
/// A step past any stack: bring to front and send to back move by this much and are clamped.
const TO_EXTREME: i32 = 1_000_000;
/// Font sizes the toolbar's size menu offers for a text box.
const FONT_SIZES: [f32; 10] = [10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0, 48.0];
/// Stroke widths the toolbar's width menu offers.
const WIDTHS: [f32; 9] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 20.0, 40.0];

/// How far the toolbar stays from the edges of its plot and of the window.
const TOOLBAR_MARGIN: f32 = 4.0;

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

/// The opacities the toolbar offers.
const OPACITIES: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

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
    Link(super::LinkRequest),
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
                .and_then(|screen| screen.grid.as_ref()?.cell_at(point))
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

    /// Duplicates the selection (the keyboard shortcut's way in).
    /// Duplicates `ids` the next time the chart is drawn.
    pub(in crate::ui) fn request_clone(&mut self, ids: Vec<u64>) {
        self.pending_clone = Some(ids);
    }

    /// Drops a request the chart cannot answer now, rather than copying out of the blue later.
    pub(in crate::ui) fn forget_clone_request(&mut self) {
        self.pending_clone = None;
    }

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

    // MARK: Toolbar

    /// The screen bounds of a drawing, for placing the toolbar.
    fn bounds_of(&mut self, drawing: &Drawing, proj: &Projection) -> Option<Rect> {
        match drawing {
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                self.screen(drawing, proj).map(|screen| screen.bounds)
            }
            Drawing::Ruler { .. } | Drawing::Unreadable(_) => None,
        }
    }

    fn toolbar(&mut self, ui: &Ui, proj: &Projection, frame: &mut DrawingFrame) {
        if self.gesture.is_some()
            || frame.preview.is_some()
            || frame.selected.is_empty()
            || self.menu.is_some()
            || self.is_editing_text()
        {
            return;
        }
        let selected: Vec<&Drawing> = frame
            .drawings
            .iter()
            .filter(|drawing| frame.is_selected(drawing.id()) && frame.shows(drawing))
            .collect();
        if selected.is_empty() {
            return;
        }
        let mut bounds: Option<Rect> = None;
        for drawing in &selected {
            if let Some(rect) = self.bounds_of(drawing, proj) {
                bounds = Some(bounds.map_or(rect, |all| all.union(rect)));
            }
        }
        // A shape running off the plot keeps its toolbar over the part that is showing.
        let Some(bounds) = bounds
            .map(|rect| rect.intersect(proj.plot))
            .filter(|rect| rect.is_positive())
        else {
            return;
        };
        let single = (selected.len() == 1).then(|| selected[0].clone());
        let ids: Vec<u64> = selected.iter().map(|drawing| drawing.id()).collect();
        let all_locked = selected.iter().all(|drawing| drawing.locked());
        // What restyles several leaves the locked ones as they are.
        let unlocked: Vec<&Drawing> = selected
            .iter()
            .copied()
            .filter(|drawing| !drawing.locked())
            .collect();
        let mut action: Option<Action> = None;
        let mut restyled: Vec<Drawing> = Vec::new();

        let window = ui.ctx().content_rect();
        // As large as it was last drawn; not known the first time, when egui only measures it.
        let size = egui::AreaState::load(ui.ctx(), toolbar_layer().id)
            .and_then(|state| state.size)
            .unwrap_or_default();
        let shown = egui::Area::new(toolbar_layer().id)
            .order(toolbar_layer().order)
            .fixed_pos(toolbar_corner(size, bounds, proj.plot, window))
            // Also what it is clipped to: a toolbar wider than its chart reaches past it.
            .constrain_to(window)
            // Drags too: egui gives one that starts by the area's edge to the chart behind it
            // otherwise.
            .sense(egui::Sense::click_and_drag())
            .show(ui.ctx(), |ui| {
                ui.set_max_width(window.width() - 2.0 * TOOLBAR_MARGIN);
                egui::Frame::new()
                    .fill(theme::with_alpha(theme::surface(), 0.97))
                    .stroke(Stroke::new(1.0, theme::border()))
                    .corner_radius(9.0)
                    .inner_margin(egui::Margin::symmetric(5, 4))
                    .shadow(egui::Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_black_alpha(70),
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
                        ui.spacing_mut().interact_size.y = 26.0;
                        // Further rows only in a window narrower than the toolbar.
                        ui.horizontal_wrapped(|ui| {
                            // A locked drawing resists edits: only the lock itself, hiding,
                            // copying and deleting are offered.
                            if let Some(drawing) = single.as_ref().filter(|d| !d.locked()) {
                                // First in the row, as on TradingView.
                                if let Some(templates) = frame.templates
                                    && let Some(chosen) = template_menu(ui, drawing, templates)
                                {
                                    action = Some(chosen);
                                }
                                restyled.extend(style_controls(ui, drawing));
                                if has_style_controls(drawing) {
                                    divider(ui);
                                }
                                if drawing.edits_text_in_place()
                                    && icons::button(
                                        ui,
                                        Icon::TextFormat,
                                        26.0,
                                        theme::text_primary(),
                                        if drawing.text().is_empty() {
                                            tr!("Add text")
                                        } else {
                                            tr!("Edit text")
                                        },
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::EditText);
                                }
                                if let Some(op) = self.table_controls(ui, drawing) {
                                    action = Some(Action::Table(op));
                                }
                                if let Some(op) = image_controls(ui, drawing) {
                                    action = Some(Action::Image(op));
                                }
                                if let Some(request) = link_controls(ui, drawing) {
                                    action = Some(Action::Link(request));
                                }
                                if is_price_line(drawing)
                                    && icons::button(
                                        ui,
                                        Icon::Bell,
                                        26.0,
                                        theme::text_primary(),
                                        tr!("Add alert at this price"),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::Alert);
                                }
                                if icons::button(
                                    ui,
                                    Icon::Sliders,
                                    26.0,
                                    theme::text_primary(),
                                    tr!("Settings"),
                                )
                                .clicked()
                                {
                                    action = Some(Action::Settings);
                                }
                            }
                            if single.is_none() {
                                restyled = group_style_controls(ui, &unlocked);
                                if unlocked.iter().any(|d| has_look_controls(d)) {
                                    divider(ui);
                                }
                            }
                            let lock_icon = if all_locked {
                                Icon::LockFill
                            } else {
                                Icon::LockOpen
                            };
                            let lock_tip = if all_locked {
                                tr!("Unlock")
                            } else {
                                tr!("Lock")
                            };
                            let lock_color = if all_locked {
                                kit::ACCENT
                            } else {
                                theme::text_primary()
                            };
                            if icons::button(ui, lock_icon, 26.0, lock_color, lock_tip).clicked() {
                                action = Some(Action::ToggleLock);
                            }
                            if icons::button(
                                ui,
                                Icon::EyeSlash,
                                26.0,
                                theme::text_primary(),
                                tr!("Hide"),
                            )
                            .clicked()
                            {
                                action = Some(Action::Hide);
                            }
                            if icons::button(
                                ui,
                                Icon::CopyDoc,
                                26.0,
                                theme::text_primary(),
                                tr!("Duplicate"),
                            )
                            .clicked()
                            {
                                action = Some(Action::Duplicate);
                            }
                            if icons::button(ui, Icon::Trash, 26.0, kit::RED, tr!("Delete"))
                                .clicked()
                            {
                                action = Some(Action::Delete);
                            }
                        });
                    });
            });
        // Other controls than last time: place it by the size it now has before anyone sees it.
        if (shown.response.rect.size() - size).abs().max_elem() > 0.5 {
            ui.ctx().request_discard("the drawing toolbar changed size");
        }

        frame
            .commands
            .extend(restyled.into_iter().map(|drawing| DrawingCommand::Style {
                id: drawing.id(),
                drawing,
                remember: ids.len() == 1,
            }));
        if let Some(action) = action {
            self.run(action, &ids, None, frame, proj);
        }
    }

    /// The toolbar's controls for a table: rows and columns to add, and (with a cell selected)
    /// to delete, and the pin. Returns the one pressed.
    fn table_controls(&self, ui: &mut Ui, drawing: &Drawing) -> Option<TableOp> {
        let Some(Geometry::Table(table)) = drawing.geometry() else {
            return None;
        };
        let has_cell = self.table_cell.is_some_and(|(id, ..)| id == drawing.id());
        let mut op = None;
        let mut chip =
            |ui: &mut Ui, label: &str, selected: bool, enabled: bool, wanted: TableOp| {
                if enabled && kit::value_chip(ui, label, selected).clicked() {
                    op = Some(wanted);
                }
            };
        chip(
            ui,
            tr!("+ Row"),
            false,
            table.row_count() < crate::model::annotation::table::MAX_ROWS,
            TableOp::AddRow,
        );
        chip(
            ui,
            tr!("+ Column"),
            false,
            table.column_count() < crate::model::annotation::table::MAX_COLUMNS,
            TableOp::AddColumn,
        );
        chip(
            ui,
            tr!("− Row"),
            false,
            has_cell && table.row_count() > 1,
            TableOp::DeleteRow,
        );
        chip(
            ui,
            tr!("− Column"),
            false,
            has_cell && table.column_count() > 1,
            TableOp::DeleteColumn,
        );
        chip(
            ui,
            if table.screen.is_some() {
                tr!("Pinned to screen")
            } else {
                tr!("Pin to screen")
            },
            table.screen.is_some(),
            true,
            TableOp::TogglePin,
        );
        divider(ui);
        op
    }

    /// `drawing`, a picture, after `op`; `None` when it changes nothing or has to be asked of
    /// the workspace instead.
    fn image_edit(
        &mut self,
        drawing: &Drawing,
        op: ImageOp,
        frame: &mut DrawingFrame,
    ) -> Option<Drawing> {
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
                let corner = super::table_shapes::origin(table, proj);
                if table.screen.is_some() {
                    table.at = Anchor {
                        time_ms: proj.bar_time(corner.x),
                        ..proj.anchor(corner)
                    };
                    table.screen = None;
                } else {
                    table.screen = Some(super::table_shapes::pinned_at(corner, proj));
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

    // MARK: Menu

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
                    chosen = self.menu_items(ui, state.target, &ids, frame, &mut widest);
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

    /// The menu rows for `target`; returns the one picked.
    fn menu_items(
        &mut self,
        ui: &mut Ui,
        target: Target,
        ids: &[u64],
        frame: &DrawingFrame,
        widest: &mut f32,
    ) -> Option<Action> {
        let mut chosen = None;
        let mut item = |ui: &mut Ui,
                        icon: Icon,
                        label: &str,
                        hint: Option<String>,
                        enabled: bool,
                        destructive: bool,
                        action: Action| {
            let row = kit::menu_width_for_rows(ui, &[(label, hint.as_deref())], 0.0);
            *widest = widest.max(row - kit::MENU_FRAME_MARGIN);
            if kit::menu_item_with_shortcut(ui, icon, label, hint.as_deref(), enabled, destructive)
            {
                chosen = Some(action);
            }
        };
        {
            let part = target.part;
            let drawings: Vec<&Drawing> = frame
                .drawings
                .iter()
                .filter(|drawing| ids.contains(&drawing.id()))
                .collect();
            let single = drawings.len() == 1;
            let first = drawings.first().copied();
            let all_locked = drawings.iter().all(|drawing| drawing.locked());
            let editable = drawings.iter().any(|drawing| !drawing.locked());
            let has_style = single && first.is_some_and(|d| d.style().is_some());
            let can_paste = match (&frame.style_clipboard, first) {
                (Some((tool, _)), Some(drawing)) => {
                    editable
                        && drawings.iter().all(|d| d.tool() == Some(*tool))
                        && drawing.style().is_some()
                }
                _ => false,
            };
            let properties = single && first.is_some_and(|d| !d.locked());
            item(
                ui,
                Icon::Sliders,
                tr!("Settings…"),
                Some("↩".into()),
                properties,
                false,
                Action::Settings,
            );
            if let Some(drawing) = first.filter(|d| single && is_price_line(d)) {
                item(
                    ui,
                    Icon::Bell,
                    tr!("Add alert at this price"),
                    None,
                    !drawing.locked(),
                    false,
                    Action::Alert,
                );
            }
            if matches!(
                first.filter(|_| single).and_then(|d| d.geometry()),
                Some(Geometry::Image(_))
            ) {
                let unlocked = first.is_some_and(|d| !d.locked());
                item(
                    ui,
                    Icon::ImageTool,
                    tr!("Replace image…"),
                    None,
                    unlocked,
                    false,
                    Action::Image(ImageOp::Replace),
                );
                item(
                    ui,
                    Icon::ImageTool,
                    tr!("Reset aspect ratio"),
                    None,
                    unlocked,
                    false,
                    Action::Image(ImageOp::ResetShape),
                );
                item(
                    ui,
                    Icon::CopyDoc,
                    tr!("Copy image"),
                    None,
                    true,
                    false,
                    Action::Image(ImageOp::Copy),
                );
                kit::menu_separator(ui);
            }
            if matches!(
                first.filter(|_| single).and_then(|d| d.geometry()),
                Some(Geometry::Card { .. })
            ) {
                let unlocked = first.is_some_and(|d| !d.locked());
                item(
                    ui,
                    Icon::ArrowUpRightSquare,
                    tr!("Open link"),
                    None,
                    true,
                    false,
                    Action::Link(super::LinkRequest::Open),
                );
                item(
                    ui,
                    Icon::CopyDoc,
                    tr!("Copy link"),
                    None,
                    true,
                    false,
                    Action::Link(super::LinkRequest::Copy),
                );
                item(
                    ui,
                    Icon::Link,
                    tr!("Replace link…"),
                    None,
                    unlocked,
                    false,
                    Action::Link(super::LinkRequest::Replace),
                );
                item(
                    ui,
                    Icon::Cycle,
                    tr!("Fetch preview…"),
                    None,
                    unlocked,
                    false,
                    Action::Link(super::LinkRequest::Fetch),
                );
                kit::menu_separator(ui);
            }
            if let Some(Geometry::Table(table)) =
                first.filter(|_| single).and_then(|d| d.geometry())
            {
                let unlocked = first.is_some_and(|d| !d.locked());
                let has_cell = self
                    .table_cell
                    .is_some_and(|(id, ..)| first.is_some_and(|d| d.id() == id));
                item(
                    ui,
                    Icon::Plus,
                    tr!("Add row"),
                    None,
                    unlocked && table.row_count() < crate::model::annotation::table::MAX_ROWS,
                    false,
                    Action::Table(TableOp::AddRow),
                );
                item(
                    ui,
                    Icon::Plus,
                    tr!("Add column"),
                    None,
                    unlocked && table.column_count() < crate::model::annotation::table::MAX_COLUMNS,
                    false,
                    Action::Table(TableOp::AddColumn),
                );
                item(
                    ui,
                    Icon::Minus,
                    tr!("Delete row"),
                    None,
                    unlocked && has_cell && table.row_count() > 1,
                    false,
                    Action::Table(TableOp::DeleteRow),
                );
                item(
                    ui,
                    Icon::Minus,
                    tr!("Delete column"),
                    None,
                    unlocked && has_cell && table.column_count() > 1,
                    false,
                    Action::Table(TableOp::DeleteColumn),
                );
                item(
                    ui,
                    Icon::TableTool,
                    if table.screen.is_some() {
                        tr!("Pin to chart")
                    } else {
                        tr!("Pin to screen")
                    },
                    None,
                    unlocked,
                    false,
                    Action::Table(TableOp::TogglePin),
                );
                kit::menu_separator(ui);
            }
            if let Some(drawing) = first.filter(|d| single && d.edits_text_in_place()) {
                item(
                    ui,
                    Icon::TextFormat,
                    if drawing.text().is_empty() {
                        tr!("Add text")
                    } else {
                        tr!("Edit text")
                    },
                    None,
                    !drawing.locked(),
                    false,
                    Action::EditText,
                );
            }
            item(
                ui,
                Icon::CopyDoc,
                tr!("Copy"),
                Some(shortcut::COPY.label()),
                true,
                false,
                Action::Copy,
            );
            item(
                ui,
                Icon::CopyDoc,
                tr!("Duplicate"),
                Some(shortcut::DUPLICATE_DRAWING.label()),
                true,
                false,
                Action::Duplicate,
            );
            kit::menu_separator(ui);
            item(
                ui,
                Icon::CopyDoc,
                tr!("Copy style"),
                None,
                has_style,
                false,
                Action::CopyStyle,
            );
            item(
                ui,
                Icon::Palette,
                tr!("Paste style"),
                None,
                can_paste,
                false,
                Action::PasteStyle,
            );
            kit::menu_separator(ui);
            let (lock_icon, lock_label) = if all_locked {
                (Icon::LockOpen, tr!("Unlock"))
            } else {
                (Icon::LockFill, tr!("Lock"))
            };
            item(
                ui,
                lock_icon,
                lock_label,
                None,
                true,
                false,
                Action::ToggleLock,
            );
            item(
                ui,
                Icon::EyeSlash,
                tr!("Hide"),
                None,
                true,
                false,
                Action::Hide,
            );
            // A script pane's drawings belong to their chart: there is nothing to share them with.
            if drawings
                .iter()
                .all(|drawing| drawing.filing().is_some() && drawing.pane().is_none())
            {
                kit::menu_separator(ui);
                for reach in sync::REACHES {
                    let current = drawings
                        .iter()
                        .all(|drawing| drawing.filing().and_then(|filing| filing.reach) == reach);
                    item(
                        ui,
                        if current {
                            Icon::Check
                        } else {
                            sync::icon(reach)
                        },
                        sync::label(reach),
                        None,
                        true,
                        false,
                        Action::Share(reach),
                    );
                }
            }
            kit::menu_separator(ui);
            item(
                ui,
                Icon::BringForward,
                tr!("Bring forward"),
                None,
                true,
                false,
                Action::Forward,
            );
            item(
                ui,
                Icon::SendBackward,
                tr!("Send backward"),
                None,
                true,
                false,
                Action::Backward,
            );
            item(
                ui,
                Icon::BringForward,
                tr!("Bring to front"),
                None,
                true,
                false,
                Action::ToFront,
            );
            item(
                ui,
                Icon::SendBackward,
                tr!("Send to back"),
                None,
                true,
                false,
                Action::ToBack,
            );
            if single && let Some(drawing) = first {
                let vertices = vertex_kind(drawing);
                if let Some((minimum, count)) = vertices {
                    kit::menu_separator(ui);
                    item(
                        ui,
                        Icon::Plus,
                        tr!("Add vertex here"),
                        None,
                        !drawing.locked() && part == Part::Body,
                        false,
                        Action::AddVertex,
                    );
                    let index = match part {
                        Part::Anchor(index) => Some(index),
                        _ => None,
                    };
                    item(
                        ui,
                        Icon::Minus,
                        tr!("Remove vertex"),
                        None,
                        !drawing.locked() && index.is_some() && count > minimum,
                        false,
                        Action::RemoveVertex(index.unwrap_or(0)),
                    );
                }
            }
            kit::menu_separator(ui);
            item(
                ui,
                Icon::Trash,
                tr!("Delete"),
                Some("⌫".into()),
                // Several can be removed even when all are locked: that is asked about.
                editable || !single,
                true,
                Action::Delete,
            );
        }
        chosen
    }

    // MARK: Actions

    /// Turns a picked action into commands and outputs on `frame`.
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
        let replace = |frame: &mut DrawingFrame, drawing: Drawing| {
            frame.commands.push(DrawingCommand::Replace {
                id: drawing.id(),
                drawing,
            });
        };
        match action {
            Action::SaveTemplate => frame.save_template = targets.first().cloned(),
            Action::DefaultStyle | Action::ApplyTemplate(_) => {
                for drawing in targets.iter().filter(|d| !d.locked()) {
                    let mut changed = drawing.clone();
                    if let Action::ApplyTemplate(id) = action {
                        if let Some(template) = frame.templates.and_then(|book| book.get(id)) {
                            template.apply_to(&mut changed);
                        }
                    } else if let Some(tool) = changed.tool() {
                        changed.set_style(tool.default_style());
                    }
                    if changed != *drawing {
                        frame.commands.push(DrawingCommand::Style {
                            id: changed.id(),
                            drawing: changed,
                            remember: true,
                        });
                    }
                }
            }
            Action::Settings => {
                if let [drawing] = &targets[..] {
                    frame.open_properties = Some(drawing.id());
                }
            }
            Action::EditText => {
                if let [drawing] = &targets[..] {
                    self.begin_text_edit(drawing.id(), frame, proj);
                }
            }
            Action::Link(request) => {
                if let [drawing] = &targets[..]
                    && matches!(drawing.geometry(), Some(Geometry::Card { .. }))
                    && (!drawing.locked()
                        || matches!(request, super::LinkRequest::Open | super::LinkRequest::Copy))
                {
                    frame.link_request = Some((drawing.id(), request));
                }
            }
            Action::Image(op) => {
                if let [drawing] = &targets[..]
                    && !drawing.locked()
                    && let Some(changed) = self.image_edit(drawing, op, frame)
                {
                    replace(frame, changed);
                }
            }
            Action::Table(op) => {
                if let [drawing] = &targets[..]
                    && !drawing.locked()
                    && let Some(changed) = self.table_edit(drawing, op, proj)
                {
                    replace(frame, changed);
                }
            }
            Action::Alert => {
                if let [drawing] = &targets[..] {
                    frame.alert_price = drawing.anchors().first().map(|anchor| anchor.price);
                }
            }
            Action::Copy => {
                // The workspace owns the clipboard: it copies the selection it holds.
                frame.copy_requested = true;
            }
            Action::Duplicate => {
                let mut created = Vec::new();
                for drawing in targets.iter().filter(|d| !d.is_ruler()) {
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
            Action::CopyStyle => {
                if let [drawing] = &targets[..]
                    && let (Some(tool), Some(style)) = (drawing.tool(), drawing.style())
                {
                    frame.style_copied = Some((tool, *style));
                }
            }
            Action::PasteStyle => {
                if let Some((tool, style)) = frame.style_clipboard {
                    for drawing in targets
                        .iter()
                        .filter(|d| !d.locked() && d.tool() == Some(tool))
                    {
                        let mut changed = drawing.clone();
                        changed.set_style(style);
                        frame.commands.push(DrawingCommand::Style {
                            id: changed.id(),
                            drawing: changed,
                            remember: true,
                        });
                    }
                }
            }
            Action::ToggleLock => {
                let lock = !targets.iter().all(Drawing::locked);
                for drawing in targets.iter().filter(|d| d.locked() != lock) {
                    let mut changed = drawing.clone();
                    changed.set_locked(lock);
                    replace(frame, changed);
                }
            }
            Action::Hide => {
                for drawing in &targets {
                    let mut changed = drawing.clone();
                    changed.set_hidden(true);
                    replace(frame, changed);
                }
                frame.select = Some(Vec::new());
            }
            Action::Share(reach) => {
                frame.share_requested = Some((targets.iter().map(Drawing::id).collect(), reach));
            }
            Action::Forward | Action::Backward | Action::ToFront | Action::ToBack => {
                let step = match action {
                    Action::Forward => 1,
                    Action::Backward => -1,
                    Action::ToFront => TO_EXTREME,
                    _ => -TO_EXTREME,
                };
                // One command, so that what moves together keeps its order.
                frame.commands.push(DrawingCommand::Reorder {
                    ids: targets.iter().map(Drawing::id).collect(),
                    step,
                });
            }
            Action::AddVertex => {
                if let ([drawing], Some((_, point))) = (&targets[..], at)
                    && let Some(screen) = self.screen(drawing, proj)
                {
                    let path = screen
                        .lines
                        .first()
                        .map(|path| (path.clone(), false))
                        .or_else(|| screen.outlines.first().map(|path| (path.clone(), true)));
                    if let Some((path, closed)) = path
                        && let Some(segment) = nearest_segment(&path, closed, point)
                        && let Some(changed) = edit::with_inserted_vertex(
                            drawing,
                            segment,
                            proj.bar_anchor(point, MagnetMode::Off).0,
                        )
                    {
                        replace(frame, changed);
                    }
                }
            }
            Action::RemoveVertex(index) => {
                if let [drawing] = &targets[..]
                    && let Some(changed) = edit::without_vertex(drawing, index)
                {
                    replace(frame, changed);
                }
            }
            Action::Delete => {
                let ids: Vec<u64> = targets.iter().map(Drawing::id).collect();
                frame.remove(&ids);
            }
        }
    }
}

/// The top left corner of a toolbar of `size` for a selection at `bounds` in `plot`: centred above
/// the selection, or below it when there is no room, inside the plot. One larger than the plot
/// keeps to the plot's right and bottom edges, clear of the axes there, and reaches over what is
/// on the other side as far as `window` goes; only then does it cover the axes too.
fn toolbar_corner(size: Vec2, bounds: Rect, plot: Rect, window: Rect) -> Pos2 {
    const GAP: f32 = 8.0;
    let (plot, window) = (plot.shrink(TOOLBAR_MARGIN), window.shrink(TOOLBAR_MARGIN));
    let along = |wanted: f32, length: f32, plot: egui::Rangef, window: egui::Rangef| {
        wanted.max(plot.min).min(plot.max - length).max(window.min)
    };
    let above = bounds.top() - GAP - size.y;
    let y = if above > plot.top() {
        above
    } else {
        bounds.bottom() + GAP
    };
    pos2(
        along(
            bounds.center().x - size.x / 2.0,
            size.x,
            plot.x_range(),
            window.x_range(),
        ),
        along(y, size.y, plot.y_range(), window.y_range()),
    )
}

/// The vertex limits of a path or polyline: its minimum and its current count.
/// Whether the drawing marks one price: a horizontal line or ray, or a crossline. An alert needs
/// a price that does not change with time, so a sloped line offers none. On a script pane the
/// line marks a value of the script, not a price.
/// Where the floating toolbar lies.
pub(in crate::ui) fn toolbar_layer() -> LayerId {
    LayerId::new(kit::CHART_FLOAT_ORDER, Id::unique("drawing-toolbar"))
}

pub(super) fn is_price_line(drawing: &Drawing) -> bool {
    drawing.pane().is_none()
        && matches!(
            drawing.tool(),
            Some(Tool::HorizontalLine | Tool::HorizontalRay | Tool::Crossline)
        )
}

fn vertex_kind(drawing: &Drawing) -> Option<(usize, usize)> {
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

/// The toolbar's Templates button and its menu: save the drawing's look, go back to the tool's
/// built-in one, or take a saved template of the tool. Returns what was picked.
fn template_menu(ui: &mut Ui, drawing: &Drawing, templates: &TemplateBook) -> Option<Action> {
    let tool = drawing.tool()?;
    drawing.style()?;
    // The menu belongs to this drawing: it does not stay open over another one selected.
    ui.push_id(("drawing-templates", drawing.id()), |ui| {
        let button = icons::button(
            ui,
            Icon::Templates,
            26.0,
            theme::text_primary(),
            tr!("Templates"),
        );
        let save = tr!("Save as template…");
        let reset = tr!("Reset to the default style");
        let none = tr!("No saved templates yet");
        let saved = templates.for_tool(tool);
        let mut labels = vec![save, reset];
        labels.extend(saved.iter().map(|template| template.name.as_str()));
        if saved.is_empty() {
            labels.push(none);
        }
        let width = kit::menu_width_for(ui, &labels, 0.0);
        let mut chosen = None;
        let popup = kit::menu_popup(&button).width(width);
        kit::show_popup(&button, popup, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            if kit::menu_item(ui, Icon::Plus, save, true, false) {
                chosen = Some(Action::SaveTemplate);
            }
            if kit::menu_item(ui, Icon::Undo, reset, true, false) {
                chosen = Some(Action::DefaultStyle);
            }
            kit::menu_separator(ui);
            // Names alone, as on TradingView: no icon repeated down the list.
            if saved.is_empty() {
                let mut row = kit::MenuRow::new(none);
                row.enabled = false;
                kit::menu_row(ui, row);
            }
            for template in &saved {
                if kit::menu_row(ui, kit::MenuRow::new(&template.name)).clicked() {
                    chosen = Some(Action::ApplyTemplate(template.id));
                }
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        chosen
    })
    .inner
}

/// The toolbar's controls for a picture: opacity, the shape lock, replace. Returns the one used.
fn image_controls(ui: &mut Ui, drawing: &Drawing) -> Option<ImageOp> {
    let Some(Geometry::Image(image)) = drawing.geometry() else {
        return None;
    };
    let mut op = None;
    let labels: Vec<String> = OPACITIES
        .iter()
        .map(|value| format!("{:.0}%", value * 100.0))
        .collect();
    let current = OPACITIES
        .iter()
        .enumerate()
        .min_by(|a, b| {
            (a.1 - image.opacity)
                .abs()
                .total_cmp(&(b.1 - image.opacity).abs())
        })
        .map_or(0, |(index, _)| index);
    if let Some(index) = kit::menu_picker_fitted(ui, 62.0, &labels, current, true) {
        op = Some(ImageOp::Opacity(OPACITIES[index]));
    }
    if kit::value_chip(ui, tr!("Keep shape"), image.keep_aspect).clicked() {
        op = Some(ImageOp::ToggleShapeLock);
    }
    if kit::value_chip(ui, tr!("Reset shape"), false).clicked() {
        op = Some(ImageOp::ResetShape);
    }
    if kit::value_chip(ui, tr!("Replace"), false).clicked() {
        op = Some(ImageOp::Replace);
    }
    divider(ui);
    op
}

/// The chips of a link card's toolbar. Fetching a preview is offered only while the card has none:
/// once it is loaded there is nothing to ask for.
pub(super) fn link_chips(drawing: &Drawing) -> Vec<(&'static str, super::LinkRequest)> {
    use super::LinkRequest;
    let mut chips = vec![
        (tr!("Open"), LinkRequest::Open),
        (tr!("Copy link"), LinkRequest::Copy),
        (tr!("Replace"), LinkRequest::Replace),
    ];
    if matches!(drawing.geometry(), Some(Geometry::Card { card, .. }) if card.meta.is_none()) {
        chips.push((tr!("Preview"), LinkRequest::Fetch));
    }
    chips
}

/// The toolbar's controls for a link card: open, copy, replace, fetch the preview. Returns the
/// one used.
fn link_controls(ui: &mut Ui, drawing: &Drawing) -> Option<super::LinkRequest> {
    if !matches!(drawing.geometry(), Some(Geometry::Card { .. })) {
        return None;
    }
    let mut request = None;
    for (label, asked) in link_chips(drawing) {
        if kit::value_chip(ui, label, false).clicked() {
            request = Some(asked);
        }
    }
    divider(ui);
    request
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(7.0, 20.0), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, theme::separator()),
    );
}

/// Whether `style_controls` draws anything for `drawing`, so the divider after them has something
/// to divide. A picture or a post has caps (a Content page) but no colours or lines.
pub(super) fn has_style_controls(drawing: &Drawing) -> bool {
    let Some(tool) = drawing.tool() else {
        return false;
    };
    let caps = tool.caps();
    [
        Caps::COLOR,
        Caps::FILL,
        Caps::BOX,
        Caps::AUTO_TEXT,
        Caps::WIDTH,
        Caps::DASH,
        Caps::VWAP,
        Caps::PROFILE,
        Caps::BARS,
    ]
    .into_iter()
    .any(|cap| caps.has(cap))
        || (drawing.edits_text_in_place() && !drawing.text().is_empty())
}

/// One of the looks every kind of drawing may have, as the toolbar sets it: on one drawing or on
/// every drawing of a selection that has it.
#[derive(Clone, Copy, Debug)]
enum Look {
    Line([u8; 4]),
    Fill([u8; 4]),
    Border([u8; 4]),
    Text([u8; 4]),
    Width(f32),
    Dash(LineDash),
}

/// Which [`Look`] a control is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LookKind {
    Line,
    Fill,
    Border,
    Text,
    Width,
    Dash,
}

impl LookKind {
    const ALL: [Self; 6] = [
        Self::Line,
        Self::Fill,
        Self::Border,
        Self::Text,
        Self::Width,
        Self::Dash,
    ];

    fn applies(self, drawing: &Drawing) -> bool {
        let Some(tool) = drawing.tool().filter(|_| drawing.style().is_some()) else {
            return false;
        };
        let caps = tool.caps();
        match self {
            Self::Line => caps.has(Caps::COLOR),
            Self::Fill => caps.has(Caps::FILL),
            Self::Border => caps.has(Caps::BOX),
            // A drawing with text has its colour at hand; the rest of the text's look is in
            // Settings.
            Self::Text => has_text(drawing),
            Self::Width => caps.has(Caps::WIDTH),
            Self::Dash => caps.has(Caps::DASH),
        }
    }
}

impl Look {
    fn apply(self, drawing: &Drawing, style: &mut DrawingStyle) {
        match self {
            Self::Line(color) => {
                if let Some(tool) = drawing.tool() {
                    style.recolor(color, tool.caps());
                }
            }
            Self::Fill(color) => {
                style.fill.color = color;
                style.fill.enabled = true;
            }
            Self::Border(color) => {
                style.border.color = color;
                style.border.enabled = true;
            }
            Self::Text(color) => style.recolor_text(color),
            Self::Width(width) => style.stroke.width = width,
            Self::Dash(dash) => style.stroke.dash = dash,
        }
    }
}

fn has_text(drawing: &Drawing) -> bool {
    drawing
        .tool()
        .is_some_and(|tool| tool.caps().has(Caps::AUTO_TEXT))
        || (drawing.edits_text_in_place() && !drawing.text().is_empty())
}

fn has_look_controls(drawing: &Drawing) -> bool {
    LookKind::ALL.into_iter().any(|kind| kind.applies(drawing))
}

/// The control of one look, shown when any of `drawings` has it. Where they differ it says so (a
/// swatch of two of their colours, "Mixed" in a list) until something is picked.
fn look_control(ui: &mut Ui, drawings: &[&Drawing], kind: LookKind) -> Option<Look> {
    let styles: Vec<DrawingStyle> = drawings
        .iter()
        .filter(|drawing| kind.applies(drawing))
        .filter_map(|drawing| drawing.style().copied())
        .collect();
    let first = *styles.first()?;
    match kind {
        LookKind::Line => {
            color_look(ui, tr!("Line color"), &styles, |s| s.stroke.color).map(Look::Line)
        }
        LookKind::Fill => {
            color_look(ui, tr!("Fill color"), &styles, |s| s.fill.color).map(Look::Fill)
        }
        LookKind::Border => {
            color_look(ui, tr!("Border color"), &styles, |s| s.border.color).map(Look::Border)
        }
        LookKind::Text => {
            color_look(ui, tr!("Text color"), &styles, |s| s.text.color).map(Look::Text)
        }
        LookKind::Width => {
            let labels: Vec<String> = WIDTHS
                .iter()
                .map(|width| format!("{width:.0} px"))
                .collect();
            let selected = if styles.iter().all(|s| s.stroke.width == first.stroke.width) {
                WIDTHS
                    .iter()
                    .enumerate()
                    .min_by(|a, b| {
                        (a.1 - first.stroke.width)
                            .abs()
                            .total_cmp(&(b.1 - first.stroke.width).abs())
                    })
                    .map_or(0, |(index, _)| index)
            } else {
                labels.len()
            };
            list_look(ui, 70.0, &labels, selected).map(|index| Look::Width(WIDTHS[index]))
        }
        LookKind::Dash => {
            let labels: Vec<String> = LineDash::ALL
                .iter()
                .map(|dash| crate::model::labels::line_dash(*dash).to_owned())
                .collect();
            let selected = if styles.iter().all(|s| s.stroke.dash == first.stroke.dash) {
                LineDash::ALL
                    .iter()
                    .position(|dash| *dash == first.stroke.dash)
                    .unwrap_or(0)
            } else {
                labels.len()
            };
            list_look(ui, 78.0, &labels, selected).map(|index| Look::Dash(LineDash::ALL[index]))
        }
    }
}

fn color_look(
    ui: &mut Ui,
    name: &str,
    styles: &[DrawingStyle],
    color: impl Fn(&DrawingStyle) -> [u8; 4],
) -> Option<[u8; 4]> {
    let first = color(styles.first()?);
    let size = vec2(24.0, 20.0);
    match styles.iter().map(&color).find(|other| *other != first) {
        Some(other) => {
            let two =
                [first, other].map(|[r, g, b, a]| Color32::from_rgba_unmultiplied(r, g, b, a));
            kit::color_well_split(ui, size, name, two, Alpha::OnlyBlend)
        }
        None => kit::color_well(ui, size, name, first, Alpha::OnlyBlend),
    }
}

/// A pull-down of looks; `selected` past the last row reads "Mixed".
fn list_look(ui: &mut Ui, min_width: f32, labels: &[String], selected: usize) -> Option<usize> {
    if selected < labels.len() {
        return kit::menu_picker_fitted(ui, min_width, labels, selected, true);
    }
    let mixed = tr!("Mixed");
    let mut measured = labels.to_vec();
    measured.push(mixed.to_owned());
    let width = kit::fitted_picker_width(ui, min_width, &measured);
    kit::menu_picker_hinted(ui, width, labels, selected, true, mixed)
}

/// The toolbar's controls for several drawings: the looks any of them has. Returns those it
/// restyled.
fn group_style_controls(ui: &mut Ui, drawings: &[&Drawing]) -> Vec<Drawing> {
    let mut picked = None;
    for kind in LookKind::ALL {
        if let Some(look) = look_control(ui, drawings, kind) {
            picked = Some((kind, look));
        }
    }
    let Some((kind, look)) = picked else {
        return Vec::new();
    };
    // Every drawing the control speaks for, changed or not: a colour being dragged restyles the
    // same ones each frame, which keeps it one undo step.
    drawings
        .iter()
        .filter(|drawing| kind.applies(drawing))
        .filter_map(|drawing| {
            let mut style = *drawing.style()?;
            look.apply(drawing, &mut style);
            let mut changed = (*drawing).clone();
            changed.set_style(style);
            Some(changed)
        })
        .collect()
}

/// The toolbar's style controls for one drawing: colours, thickness and pattern, only those its
/// tool has. Returns the drawing restyled when the user changed something.
fn style_controls(ui: &mut Ui, drawing: &Drawing) -> Option<Drawing> {
    let tool = drawing.tool()?;
    let caps = tool.caps();
    let style = *drawing.style()?;
    let mut next: DrawingStyle = style;
    let look = |ui: &mut Ui, next: &mut DrawingStyle, kind: LookKind| {
        if let Some(look) = look_control(ui, &[drawing], kind) {
            look.apply(drawing, next);
        }
    };
    for kind in [
        LookKind::Line,
        LookKind::Fill,
        LookKind::Border,
        LookKind::Text,
    ] {
        look(ui, &mut next, kind);
    }
    if caps.has(Caps::BOX) && has_text(drawing) {
        let labels: Vec<String> = FONT_SIZES.iter().map(|size| format!("{size:.0}")).collect();
        let selected = FONT_SIZES
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1 - style.text.size)
                    .abs()
                    .total_cmp(&(b.1 - style.text.size).abs())
            })
            .map_or(0, |(index, _)| index);
        if let Some(index) = kit::menu_picker_fitted(ui, 56.0, &labels, selected, true) {
            next.text.size = FONT_SIZES[index];
        }
        if kit::value_chip(ui, tr_c!("bold button", "B"), style.text.bold).clicked() {
            next.text.bold = !style.text.bold;
        }
        if kit::value_chip(ui, tr_c!("italic button", "I"), style.text.italic).clicked() {
            next.text.italic = !style.text.italic;
        }
    }
    for kind in [LookKind::Width, LookKind::Dash] {
        look(ui, &mut next, kind);
    }
    if caps.has(Caps::WAVE) {
        use crate::model::pattern::elliott::Degree;
        let labels: Vec<String> = Degree::ALL
            .iter()
            .map(|degree| format!("{}  {}", degree.label(), degree.sample()))
            .collect();
        let selected = Degree::ALL
            .iter()
            .position(|degree| *degree == style.pattern.degree)
            .unwrap_or(0);
        if let Some(index) = kit::menu_picker_fitted(ui, 176.0, &labels, selected, true) {
            next.pattern.degree = Degree::ALL[index];
        }
        if kit::value_chip(ui, tr!("Labels"), style.pattern.labels).clicked() {
            next.pattern.labels = !style.pattern.labels;
        }
    }
    if caps.has(Caps::PATTERN) {
        if kit::value_chip(ui, tr!("Names"), style.pattern.labels).clicked() {
            next.pattern.labels = !style.pattern.labels;
        }
        if kit::value_chip(ui, tr!("Ratios"), style.pattern.ratios).clicked() {
            next.pattern.ratios = !style.pattern.ratios;
        }
    }
    if caps.has(Caps::POSITION) {
        if kit::value_chip(ui, tr!("Compact"), style.position.compact).clicked() {
            next.position.compact = !style.position.compact;
        }
        if kit::value_chip(ui, tr!("Always stats"), style.position.always_stats).clicked() {
            next.position.always_stats = !style.position.always_stats;
        }
    }
    if caps.has(Caps::VWAP) {
        use crate::model::chart::kind::PriceSource;
        let labels: Vec<String> = PriceSource::ALL
            .iter()
            .map(|source| crate::model::labels::price_source(*source).to_owned())
            .collect();
        let selected = PriceSource::ALL
            .iter()
            .position(|source| *source == style.vwap.source)
            .unwrap_or(0);
        if let Some(index) = kit::menu_picker_fitted(ui, 84.0, &labels, selected, true) {
            next.vwap.source = PriceSource::ALL[index];
        }
    }
    if caps.has(Caps::PROFILE) {
        use crate::model::forecast::style::ProfileVolume;
        let labels: Vec<String> = ProfileVolume::ALL
            .iter()
            .map(|volume| volume.label().to_owned())
            .collect();
        let selected = ProfileVolume::ALL
            .iter()
            .position(|volume| *volume == style.profile.volume)
            .unwrap_or(0);
        if let Some(index) = kit::menu_picker_fitted(ui, 92.0, &labels, selected, true) {
            next.profile.volume = ProfileVolume::ALL[index];
        }
    }
    // A bars pattern's mode and reflections are its geometry's, not its style's.
    let mut pattern = None;
    if caps.has(Caps::BARS)
        && let Some(Geometry::Bars(current)) = drawing.geometry()
    {
        use crate::model::pattern::bars::BarsMode;
        let mut edited = current.clone();
        let labels: Vec<String> = BarsMode::ALL
            .iter()
            .map(|mode| mode.label().to_owned())
            .collect();
        let selected = BarsMode::ALL
            .iter()
            .position(|mode| *mode == current.mode)
            .unwrap_or(0);
        if let Some(index) = kit::menu_picker_fitted(ui, 112.0, &labels, selected, true) {
            edited.mode = BarsMode::ALL[index];
        }
        if kit::value_chip(ui, tr!("Mirrored"), current.mirrored).clicked() {
            edited.mirrored = !current.mirrored;
        }
        if kit::value_chip(ui, tr!("Flipped"), current.flipped).clicked() {
            edited.flipped = !current.flipped;
        }
        pattern = (edited != *current).then_some(edited);
    }
    (next != style || pattern.is_some()).then(|| {
        let mut changed = drawing.clone();
        changed.set_style(next);
        if let Some(pattern) = pattern
            && let Some(geometry) = changed.geometry_mut()
        {
            *geometry = Geometry::Bars(pattern);
        }
        changed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn the_toolbar_is_placed_in_its_plot_then_in_the_window_and_never_leaps() {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0));
        let plots = [
            Rect::from_min_max(pos2(0.0, 40.0), pos2(530.0, 700.0)),
            Rect::from_min_max(pos2(300.0, 40.0), pos2(800.0, 700.0)),
            Rect::from_min_max(pos2(650.0, 400.0), pos2(1130.0, 780.0)),
        ];
        for plot in plots {
            for across in [0.02, 0.5, 0.98] {
                let at = plot.min + plot.size() * vec2(across, 0.5);
                let bounds = Rect::from_center_size(at, vec2(20.0, 30.0));
                let mut before: Option<Pos2> = None;
                for width in 30..=1192 {
                    let size = vec2(width as f32, 36.0);
                    let toolbar =
                        Rect::from_min_size(toolbar_corner(size, bounds, plot, window), size);
                    let case = format!("{plot:?} {across} {toolbar:?}");
                    assert!(window.contains_rect(toolbar), "{case}");
                    assert!(toolbar.bottom() < bounds.top(), "{case}");
                    if size.x <= plot.width() - 2.0 * TOOLBAR_MARGIN {
                        assert!(plot.contains_rect(toolbar), "{case}");
                    } else if toolbar.left() > TOOLBAR_MARGIN {
                        assert!(toolbar.right() <= plot.right(), "clear of the axis: {case}");
                    }
                    if let Some(before) = before {
                        assert!(before.distance(toolbar.min) <= 1.01, "{case}");
                    }
                    before = Some(toolbar.min);
                }
            }
        }
    }
}
