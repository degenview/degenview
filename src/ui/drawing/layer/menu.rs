//! What floats over the chart around a drawing: the compact toolbar above the selection and the
//! right-click menus. Both only ask for changes (`DrawingCommand`s and the frame's other
//! outputs); the workspace applies them through its undo stack like any other edit.

use super::edit::{self, Part};
use super::{DrawingFrame, DrawingLayer, Projection};
use crate::i18n::{tr, tr_c};
use crate::model::chart::kind::LineDash;
use crate::model::chart::template::{TemplateError, TemplateId, clean_name};
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::synced::Reach;
use crate::model::drawings::template::TemplateBook;
use crate::model::{Caps, Drawing, DrawingCommand, Geometry, MagnetMode, Tool};
use crate::ui::drawing::geometry as geo;
use crate::ui::drawing::sync;
use crate::ui::icons::{self, Icon};
use crate::ui::{chart::series, kit, shortcut, theme};
use eframe::egui::{
    self, Align2, Color32, Id, Order, Pos2, Rect, Stroke, Ui, color_picker::Alpha, pos2, vec2,
};

/// The least width of the right-click menu.
const MENU_WIDTH: f32 = 220.0;
/// A step past any stack: bring to front and send to back move by this much and are clamped.
const TO_EXTREME: i32 = 1_000_000;
/// Font sizes the toolbar's size menu offers for a text box.
const FONT_SIZES: [f32; 10] = [10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 32.0, 48.0];
/// Stroke widths the toolbar's width menu offers.
const WIDTHS: [f32; 9] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 20.0, 40.0];

/// The open menu: where it was opened and which drawing (and which part of it) it is about.
/// A right-click on empty chart belongs to the chart's own menu, not this one.
pub(super) struct MenuState {
    at: Pos2,
    target: Target,
}

/// The name being asked for by the toolbar's Templates menu, while its popup is open.
#[derive(Default)]
pub(super) struct TemplatePrompt {
    pub(super) drawing_id: u64,
    pub(super) name: String,
    pub(super) error: Option<String>,
    pub(super) focus: bool,
}

/// What the quick Templates menu asked for, applied after the toolbar has drawn.
enum TemplateChoice {
    Save {
        drawing_id: u64,
        name: String,
    },
    ApplyDefault {
        drawing_id: u64,
        tool: Tool,
    },
    Apply {
        drawing_id: u64,
        template_id: TemplateId,
    },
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

    /// Draws what floats over the chart: the toolbar and the open menu.
    pub(in crate::ui) fn overlay(&mut self, ui: &Ui, proj: &Projection, frame: &mut DrawingFrame) {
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
            self.template_prompt = None;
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
        // Above the selection, or below it when there is no room.
        let above = bounds.top() - 8.0 > proj.plot.top() + 40.0;
        let (anchor, pivot) = if above {
            (
                pos2(bounds.center().x, bounds.top() - 8.0),
                Align2::CENTER_BOTTOM,
            )
        } else {
            (
                pos2(bounds.center().x, bounds.bottom() + 8.0),
                Align2::CENTER_TOP,
            )
        };
        let single = (selected.len() == 1).then(|| selected[0].clone());
        let ids: Vec<u64> = selected.iter().map(|drawing| drawing.id()).collect();
        let all_locked = selected.iter().all(|drawing| drawing.locked());
        let template_target = single
            .as_ref()
            .filter(|drawing| !drawing.locked() && drawing.style().is_some())
            .and_then(|drawing| drawing.tool().map(|_| drawing.id()));
        if self
            .template_prompt
            .as_ref()
            .is_some_and(|prompt| Some(prompt.drawing_id) != template_target)
        {
            self.template_prompt = None;
        }
        let templates = frame.templates;
        let mut template_choice: Option<TemplateChoice> = None;
        let mut action: Option<Action> = None;
        let mut restyled: Option<Drawing> = None;

        egui::Area::new(Id::unique("drawing-toolbar"))
            .order(Order::Foreground)
            .pivot(pivot)
            .fixed_pos(anchor)
            .constrain_to(proj.plot.shrink(4.0))
            .interactable(true)
            .show(ui.ctx(), |ui| {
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
                        ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
                        ui.horizontal(|ui| {
                            // A locked drawing resists edits: only the lock itself, hiding,
                            // copying and deleting are offered.
                            if let Some(drawing) = single.as_ref().filter(|d| !d.locked()) {
                                restyled = style_controls(ui, drawing);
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
                                self.template_controls(
                                    ui,
                                    drawing,
                                    templates,
                                    &mut template_choice,
                                );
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

        if let Some(choice) = template_choice {
            match choice {
                TemplateChoice::Save { drawing_id, name } => {
                    if let Some(drawing) = frame.drawings.iter().find(|d| d.id() == drawing_id) {
                        frame.template_save = Some(super::TemplateSaveRequest {
                            drawing_id,
                            name,
                            drawing: drawing.clone(),
                        });
                    }
                }
                TemplateChoice::ApplyDefault { drawing_id, tool } => {
                    let updated = frame
                        .drawings
                        .iter()
                        .find(|d| d.id() == drawing_id && !d.locked())
                        .and_then(|drawing| {
                            let mut changed = drawing.clone();
                            changed.set_style(frame.style_for(tool));
                            (changed != *drawing).then_some(changed)
                        });
                    if let Some(drawing) = updated {
                        frame.commands.push(DrawingCommand::Style {
                            id: drawing_id,
                            drawing,
                        });
                    }
                }
                TemplateChoice::Apply {
                    drawing_id,
                    template_id,
                } => {
                    let updated =
                        templates
                            .and_then(|book| book.get(template_id))
                            .and_then(|template| {
                                frame
                                    .drawings
                                    .iter()
                                    .find(|d| d.id() == drawing_id && !d.locked())
                                    .and_then(|drawing| {
                                        let mut changed = drawing.clone();
                                        (template.apply_to(&mut changed) && changed != *drawing)
                                            .then_some(changed)
                                    })
                            });
                    if let Some(drawing) = updated {
                        frame.commands.push(DrawingCommand::Style {
                            id: drawing_id,
                            drawing,
                        });
                    }
                }
            }
        }
        if let Some(drawing) = restyled {
            frame.commands.push(DrawingCommand::Style {
                id: drawing.id(),
                drawing,
            });
        }
        if let Some(action) = action {
            self.run(action, &ids, None, frame, proj);
        }
    }

    /// The floating toolbar's Templates button and its popup menu for `drawing`.
    fn template_controls(
        &mut self,
        ui: &mut Ui,
        drawing: &Drawing,
        templates: Option<&TemplateBook>,
        choice: &mut Option<TemplateChoice>,
    ) {
        let Some(tool) = drawing.tool().filter(|_| drawing.style().is_some()) else {
            return;
        };
        let prompt = &mut self.template_prompt;
        ui.push_id(("drawing-templates", drawing.id()), |ui| {
            quick_templates(ui, drawing, tool, templates, prompt, choice);
        });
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
                // Where the corner is now stays where it is: only what it is tied to changes.
                let corner = super::table_shapes::origin(table, proj);
                if table.screen.is_some() {
                    table.at = proj.anchor(corner);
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
        let Some(state) = self.menu.take() else {
            return;
        };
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
        let outside = pressed.is_some_and(|point| !area.response.rect.contains(point));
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
            if drawings.iter().all(|drawing| drawing.filing().is_some()) {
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

/// The quick Templates button and its menu for `drawing` of `tool`: saving a new template,
/// applying the tool's default style, and the saved templates of that tool.
fn quick_templates(
    ui: &mut Ui,
    drawing: &Drawing,
    tool: Tool,
    templates: Option<&TemplateBook>,
    prompt: &mut Option<TemplatePrompt>,
    choice: &mut Option<TemplateChoice>,
) {
    let button = icons::button(
        ui,
        Icon::Layers,
        26.0,
        theme::text_primary(),
        tr!("Templates"),
    );
    let wanted = button.clicked()
        || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&button));
    if !wanted {
        if prompt
            .as_ref()
            .is_some_and(|prompt| prompt.drawing_id == drawing.id())
        {
            *prompt = None;
        }
        return;
    }
    let saved: Vec<(TemplateId, String)> = templates
        .map(|book| {
            book.for_tool(tool)
                .into_iter()
                .map(|template| (template.id, template.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let save_label = tr!("Save as template…");
    let default_label = tr!("Apply default template");
    let none_label = tr!("No saved templates yet");
    let prompt_open = prompt
        .as_ref()
        .is_some_and(|prompt| prompt.drawing_id == drawing.id());
    let mut labels: Vec<&str> = vec![save_label, default_label, none_label];
    labels.extend(saved.iter().map(|(_, name)| name.as_str()));
    if prompt_open {
        labels.extend([tr!("Template name"), tr!("Save"), tr!("Cancel")]);
    }
    let width = kit::menu_width_for(ui, &labels, 0.0);
    let popup = kit::menu_popup(&button).width(width);
    let shown = kit::show_popup(&button, popup, |ui| {
        ui.set_width(width - kit::MENU_FRAME_MARGIN);
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        if prompt_open {
            prompt_row(ui, drawing, tool, templates, prompt, choice);
            return;
        }
        if kit::menu_item(ui, Icon::Plus, save_label, true, false) {
            let base = tr!("My {tool}", tool = crate::i18n::in_sentence(tool.label()));
            let name = templates.map_or(base.clone(), |book| book.free_name(tool, &base));
            *prompt = Some(TemplatePrompt {
                drawing_id: drawing.id(),
                name,
                error: None,
                focus: true,
            });
        }
        if kit::menu_item(ui, Icon::Undo, default_label, true, false) {
            *choice = Some(TemplateChoice::ApplyDefault {
                drawing_id: drawing.id(),
                tool,
            });
            ui.close();
        }
        kit::menu_separator(ui);
        if saved.is_empty() {
            kit::menu_item(ui, Icon::Layers, none_label, false, false);
        }
        for (id, name) in &saved {
            if kit::menu_item(ui, Icon::Layers, name, true, false) {
                *choice = Some(TemplateChoice::Apply {
                    drawing_id: drawing.id(),
                    template_id: *id,
                });
                ui.close();
            }
        }
    });
    if shown.is_none()
        && prompt
            .as_ref()
            .is_some_and(|prompt| prompt.drawing_id == drawing.id())
    {
        *prompt = None;
    }
}

/// The inline name prompt of the quick Templates menu: a field, Save and Cancel.
fn prompt_row(
    ui: &mut Ui,
    drawing: &Drawing,
    tool: Tool,
    templates: Option<&TemplateBook>,
    prompt: &mut Option<TemplatePrompt>,
    choice: &mut Option<TemplateChoice>,
) {
    let mut save_as: Option<String> = None;
    let mut cancelled = false;
    {
        let Some(active) = prompt
            .as_mut()
            .filter(|active| active.drawing_id == drawing.id())
        else {
            return;
        };
        let id = Id::unique(("drawing-template-quick-name", drawing.id()));
        let field_width = (ui.available_width() - 16.0).max(120.0);
        let focused = ui.memory(|memory| memory.has_focus(id));
        let response = kit::field_frame(focused)
            .corner_radius(6.0)
            .inner_margin(egui::Margin::symmetric(8, 0))
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(
                    vec2(field_width, 22.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        kit::plain_field(
                            ui,
                            id,
                            &mut active.name,
                            tr!("Template name"),
                            12.0,
                            kit::REGULAR,
                            field_width,
                        )
                    },
                )
                .inner
            })
            .inner;
        if active.focus {
            response.request_focus();
            active.focus = false;
        }
        let enter = response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        ui.add_space(6.0);
        let mut submitted: Option<bool> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            if kit::push_button(ui, None, tr!("Save"), true).clicked() || enter {
                submitted = Some(true);
            }
            if kit::push_button(ui, None, tr!("Cancel"), true).clicked() {
                submitted = Some(false);
            }
        });
        if let Some(error) = &active.error {
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(kit::text(
                    error,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    kit::RED,
                ))
                .wrap(),
            );
        }
        match submitted {
            Some(true) => {
                let name = active.name.clone();
                match clean_name(&name) {
                    Err(error) => active.error = Some(error.message()),
                    Ok(cleaned) => {
                        if templates.is_some_and(|book| book.named(tool, &cleaned).is_some()) {
                            active.error = Some(TemplateError::DuplicateName.message());
                        } else {
                            active.error = None;
                            save_as = Some(cleaned);
                        }
                    }
                }
            }
            Some(false) => cancelled = true,
            None => {}
        }
    }
    if let Some(name) = save_as {
        *choice = Some(TemplateChoice::Save {
            drawing_id: drawing.id(),
            name,
        });
        *prompt = None;
        ui.close();
    } else if cancelled {
        *prompt = None;
    }
}

/// Whether the drawing marks one price: a horizontal line or ray, or a crossline. An alert needs
/// a price that does not change with time, so a sloped line offers none.
pub(super) fn is_price_line(drawing: &Drawing) -> bool {
    matches!(
        drawing.tool(),
        Some(Tool::HorizontalLine | Tool::HorizontalRay | Tool::Crossline)
    )
}

/// The vertex limits of a path or polyline: its minimum and its current count.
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

/// The toolbar's style controls for one drawing: colours, thickness and pattern, only those its
/// tool has. Returns the drawing restyled when the user changed something.
fn style_controls(ui: &mut Ui, drawing: &Drawing) -> Option<Drawing> {
    let tool = drawing.tool()?;
    let caps = tool.caps();
    let style = *drawing.style()?;
    let mut next: DrawingStyle = style;
    if caps.has(Caps::COLOR)
        && let Some(picked) = kit::color_well(
            ui,
            vec2(24.0, 20.0),
            tr!("Line color"),
            series::color(style.stroke.color),
            Alpha::OnlyBlend,
        )
    {
        next.stroke.color = picked.to_srgba_unmultiplied();
        if !caps.has(Caps::WIDTH) && !caps.has(Caps::BOX) {
            next.text.color = next.stroke.color;
        }
        // A wave's labels are in its line's colour until they are given one of their own.
        if caps.has(Caps::WAVE) && style.text.color == style.stroke.color {
            next.text.color = next.stroke.color;
        }
    }
    if caps.has(Caps::FILL)
        && let Some(picked) = kit::color_well(
            ui,
            vec2(24.0, 20.0),
            tr!("Fill color"),
            series::color(style.fill.color),
            Alpha::OnlyBlend,
        )
    {
        next.fill.color = picked.to_srgba_unmultiplied();
        next.fill.enabled = true;
    }
    if caps.has(Caps::BOX)
        && let Some(picked) = kit::color_well(
            ui,
            vec2(24.0, 20.0),
            tr!("Border color"),
            series::color(style.border.color),
            Alpha::OnlyBlend,
        )
    {
        next.border.color = picked.to_srgba_unmultiplied();
        next.border.enabled = true;
    }
    // A drawing with text has its colour at hand; the rest of the text's look is in Settings.
    let has_text =
        caps.has(Caps::AUTO_TEXT) || (drawing.edits_text_in_place() && !drawing.text().is_empty());
    if has_text
        && let Some(picked) = kit::color_well(
            ui,
            vec2(24.0, 20.0),
            tr!("Text color"),
            series::color(style.text.color),
            Alpha::OnlyBlend,
        )
    {
        next.text.color = picked.to_srgba_unmultiplied();
    }
    if caps.has(Caps::BOX) && has_text {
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
    if caps.has(Caps::WIDTH) {
        let labels: Vec<String> = WIDTHS
            .iter()
            .map(|width| format!("{width:.0} px"))
            .collect();
        let selected = WIDTHS
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1 - style.stroke.width)
                    .abs()
                    .total_cmp(&(b.1 - style.stroke.width).abs())
            })
            .map_or(0, |(index, _)| index);
        if let Some(index) = kit::menu_picker_fitted(ui, 70.0, &labels, selected, true) {
            next.stroke.width = WIDTHS[index];
        }
    }
    if caps.has(Caps::DASH) {
        let labels: Vec<String> = LineDash::ALL
            .iter()
            .map(|dash| crate::model::labels::line_dash(*dash).to_owned())
            .collect();
        let selected = LineDash::ALL
            .iter()
            .position(|dash| *dash == style.stroke.dash)
            .unwrap_or(0);
        if let Some(index) = kit::menu_picker_fitted(ui, 78.0, &labels, selected, true) {
            next.stroke.dash = LineDash::ALL[index];
        }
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
}
