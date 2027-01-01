//! The compact toolbar above the selection: what it offers and where it floats.

use super::actions::{Action, ImageOp, TableOp};
use super::menu::is_price_line;
use super::style_controls::{
    group_style_controls, has_look_controls, has_style_controls, nearest, style_controls,
};
use super::{DrawingFrame, DrawingLayer, LinkRequest, Projection};
use crate::i18n::tr;
use crate::model::annotation::table::{MAX_COLUMNS, MAX_ROWS};
use crate::model::drawings::template::TemplateBook;
use crate::model::{Drawing, DrawingCommand, Geometry};
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use eframe::egui::{self, Align2, Color32, Id, LayerId, Pos2, Rect, Stroke, Ui, pos2, vec2};

/// The size of the toolbar's buttons.
const BUTTON: f32 = 26.0;
/// The opacities the toolbar offers.
const OPACITIES: [f32; 4] = [1.0, 0.75, 0.5, 0.25];

/// Where the floating toolbar lies.
pub(in crate::ui) fn toolbar_layer() -> LayerId {
    LayerId::new(kit::CHART_FLOAT_ORDER, Id::unique("drawing-toolbar"))
}

/// What the user did on the toolbar this frame.
#[derive(Default)]
struct Picked {
    action: Option<Action>,
    /// The drawings a style control changed.
    restyled: Vec<Drawing>,
}

impl Picked {
    /// Takes what a control asked for, if it was used.
    fn ask(&mut self, action: Option<Action>) {
        if action.is_some() {
            self.action = action;
        }
    }

    /// A button that asks for `action`.
    fn button(&mut self, ui: &mut Ui, icon: Icon, tip: &str, action: Action) {
        self.tinted_button(ui, icon, theme::text_primary(), tip, action);
    }

    fn tinted_button(
        &mut self,
        ui: &mut Ui,
        icon: Icon,
        color: Color32,
        tip: &str,
        action: Action,
    ) {
        if icons::button(ui, icon, BUTTON, color, tip).clicked() {
            self.action = Some(action);
        }
    }
}

impl DrawingLayer {
    /// The screen bounds of a drawing, for placing the toolbar.
    fn bounds_of(&mut self, drawing: &Drawing, proj: &Projection) -> Option<Rect> {
        match drawing {
            Drawing::Brush { .. } | Drawing::Shape { .. } => {
                self.screen(drawing, proj).map(|screen| screen.bounds)
            }
            Drawing::Ruler { .. } | Drawing::Unreadable(_) => None,
        }
    }

    /// Where the toolbar of `selected` goes: above them, or below when there is no room. `None`
    /// while none of them is in view.
    fn toolbar_place(
        &mut self,
        selected: &[&Drawing],
        proj: &Projection,
    ) -> Option<(Pos2, Align2)> {
        let bounds = selected
            .iter()
            .filter_map(|drawing| self.bounds_of(drawing, proj))
            .reduce(Rect::union)?;
        // A shape running off the plot keeps its toolbar over the part that is showing.
        let shown = bounds.intersect(proj.plot);
        if !shown.is_positive() {
            return None;
        }
        let x = shown.center().x;
        let above = shown.top() - 8.0 > proj.plot.top() + 40.0;
        Some(if above {
            (pos2(x, shown.top() - 8.0), Align2::CENTER_BOTTOM)
        } else {
            (pos2(x, shown.bottom() + 8.0), Align2::CENTER_TOP)
        })
    }

    pub(super) fn toolbar(&mut self, ui: &Ui, proj: &Projection, frame: &mut DrawingFrame) {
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
        let Some((anchor, pivot)) = self.toolbar_place(&selected, proj) else {
            return;
        };
        let ids: Vec<u64> = selected.iter().map(|drawing| drawing.id()).collect();
        let mut picked = Picked::default();
        egui::Area::new(toolbar_layer().id)
            .order(toolbar_layer().order)
            .pivot(pivot)
            .fixed_pos(anchor)
            .constrain_to(proj.plot.shrink(4.0))
            .interactable(true)
            .show(ui.ctx(), |ui| {
                toolbar_frame().show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 0.0);
                    ui.horizontal(|ui| {
                        if let [drawing] = selected[..] {
                            // A locked drawing resists edits: only the lock itself, hiding,
                            // copying and deleting are offered.
                            if !drawing.locked() {
                                self.drawing_controls(ui, drawing, frame.templates, &mut picked);
                            }
                        } else {
                            group_controls(ui, &selected, &mut picked);
                        }
                        shared_controls(ui, &selected, &mut picked);
                    });
                });
            });
        let remember = ids.len() == 1;
        let restyled = picked.restyled.into_iter();
        frame
            .commands
            .extend(restyled.map(|drawing| DrawingCommand::Style {
                id: drawing.id(),
                drawing,
                remember,
            }));
        if let Some(action) = picked.action {
            self.run(action, &ids, None, frame, proj);
        }
    }

    /// What the toolbar offers for the one unlocked drawing selected.
    fn drawing_controls(
        &self,
        ui: &mut Ui,
        drawing: &Drawing,
        templates: Option<&TemplateBook>,
        picked: &mut Picked,
    ) {
        // First in the row, as on TradingView.
        picked.ask(templates.and_then(|templates| template_menu(ui, drawing, templates)));
        picked.restyled.extend(style_controls(ui, drawing));
        if has_style_controls(drawing) {
            divider(ui);
        }
        if drawing.edits_text_in_place() {
            picked.button(
                ui,
                Icon::TextFormat,
                edit_text_label(drawing),
                Action::EditText,
            );
        }
        let has_cell = self.table_cell.is_some_and(|(id, ..)| id == drawing.id());
        picked.ask(table_controls(ui, drawing, has_cell).map(Action::Table));
        picked.ask(image_controls(ui, drawing).map(Action::Image));
        picked.ask(link_controls(ui, drawing).map(Action::Link));
        if is_price_line(drawing) {
            picked.button(
                ui,
                Icon::Bell,
                tr!("Add alert at this price"),
                Action::Alert,
            );
        }
        picked.button(ui, Icon::Sliders, tr!("Settings"), Action::Settings);
    }
}

fn toolbar_frame() -> egui::Frame {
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
}

/// What a drawing's own text is asked for with, on the toolbar and in the menu.
pub(super) fn edit_text_label(drawing: &Drawing) -> &'static str {
    if drawing.text().is_empty() {
        tr!("Add text")
    } else {
        tr!("Edit text")
    }
}

/// The looks of several drawings at once. What restyles them leaves the locked ones as they are.
fn group_controls(ui: &mut Ui, selected: &[&Drawing], picked: &mut Picked) {
    let unlocked: Vec<&Drawing> = selected
        .iter()
        .copied()
        .filter(|drawing| !drawing.locked())
        .collect();
    picked.restyled = group_style_controls(ui, &unlocked);
    if unlocked.iter().any(|drawing| has_look_controls(drawing)) {
        divider(ui);
    }
}

/// What every selection is offered, locked or not.
fn shared_controls(ui: &mut Ui, selected: &[&Drawing], picked: &mut Picked) {
    let (icon, tip, color) = if selected.iter().all(|drawing| drawing.locked()) {
        (Icon::LockFill, tr!("Unlock"), kit::ACCENT)
    } else {
        (Icon::LockOpen, tr!("Lock"), theme::text_primary())
    };
    picked.tinted_button(ui, icon, color, tip, Action::ToggleLock);
    picked.button(ui, Icon::EyeSlash, tr!("Hide"), Action::Hide);
    picked.button(ui, Icon::CopyDoc, tr!("Duplicate"), Action::Duplicate);
    picked.tinted_button(ui, Icon::Trash, kit::RED, tr!("Delete"), Action::Delete);
}

/// The controls for a table: rows and columns to add, and (with a cell selected) to delete, and
/// the pin. Returns the one pressed.
fn table_controls(ui: &mut Ui, drawing: &Drawing, has_cell: bool) -> Option<TableOp> {
    let Some(Geometry::Table(table)) = drawing.geometry() else {
        return None;
    };
    let (rows, columns) = (table.row_count(), table.column_count());
    let pinned = table.screen.is_some();
    let pin = if pinned {
        tr!("Pinned to screen")
    } else {
        tr!("Pin to screen")
    };
    let mut op = None;
    for (label, selected, offered, wanted) in [
        (tr!("+ Row"), false, rows < MAX_ROWS, TableOp::AddRow),
        (
            tr!("+ Column"),
            false,
            columns < MAX_COLUMNS,
            TableOp::AddColumn,
        ),
        (
            tr!("− Row"),
            false,
            has_cell && rows > 1,
            TableOp::DeleteRow,
        ),
        (
            tr!("− Column"),
            false,
            has_cell && columns > 1,
            TableOp::DeleteColumn,
        ),
        (pin, pinned, true, TableOp::TogglePin),
    ] {
        if offered && kit::value_chip(ui, label, selected).clicked() {
            op = Some(wanted);
        }
    }
    divider(ui);
    op
}

/// The controls for a picture: opacity, the shape lock, replace. Returns the one used.
fn image_controls(ui: &mut Ui, drawing: &Drawing) -> Option<ImageOp> {
    let Some(Geometry::Image(image)) = drawing.geometry() else {
        return None;
    };
    let labels: Vec<String> = OPACITIES
        .iter()
        .map(|value| format!("{:.0}%", value * 100.0))
        .collect();
    let current = nearest(&OPACITIES, image.opacity);
    let mut op = kit::menu_picker_fitted(ui, 62.0, &labels, current, true)
        .map(|index| ImageOp::Opacity(OPACITIES[index]));
    for (label, selected, wanted) in [
        (
            tr!("Keep shape"),
            image.keep_aspect,
            ImageOp::ToggleShapeLock,
        ),
        (tr!("Reset shape"), false, ImageOp::ResetShape),
        (tr!("Replace"), false, ImageOp::Replace),
    ] {
        if kit::value_chip(ui, label, selected).clicked() {
            op = Some(wanted);
        }
    }
    divider(ui);
    op
}

/// The chips of a link card's toolbar. Fetching a preview is offered only while the card has none:
/// once it is loaded there is nothing to ask for.
pub(super) fn link_chips(drawing: &Drawing) -> Vec<(&'static str, LinkRequest)> {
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
fn link_controls(ui: &mut Ui, drawing: &Drawing) -> Option<LinkRequest> {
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
            BUTTON,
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
