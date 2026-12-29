//! A colour swatch for the last price's line: when no colour has been picked it shows the up and
//! down colours split diagonally, so the user sees that the default follows the price change.
//! Once a colour is picked it shows that single colour and the caller hides the note below it.

use crate::ui::kit::color_picker;
use crate::ui::kit::menu::{menu_frame, show_popup};
use crate::ui::theme;
use eframe::egui::{
    self, Color32, CursorIcon, Mesh, Painter, Rect, Sense, Shape, Stroke, StrokeKind, Ui, Vec2,
};
use eframe::emath::GuiRounding;

/// Paints a swatch split diagonally into `up_color` (top-left) and `down_color` (bottom-right),
/// with a hairline along the split.
fn paint_split_swatch(painter: &Painter, rect: Rect, up_color: Color32, down_color: Color32) {
    let rect = rect.round_to_pixels(painter.ctx().pixels_per_point());
    let lt = rect.left_top();
    let rt = rect.right_top();
    let rb = rect.right_bottom();
    let lb = rect.left_bottom();
    let mut up_mesh = Mesh::default();
    up_mesh.colored_vertex(lt, up_color);
    up_mesh.colored_vertex(rt, up_color);
    up_mesh.colored_vertex(rb, up_color);
    up_mesh.add_triangle(0, 1, 2);
    painter.add(Shape::mesh(up_mesh));
    let mut down_mesh = Mesh::default();
    down_mesh.colored_vertex(lt, down_color);
    down_mesh.colored_vertex(rb, down_color);
    down_mesh.colored_vertex(lb, down_color);
    down_mesh.add_triangle(0, 1, 2);
    painter.add(Shape::mesh(down_mesh));
    // Hairline along the split.
    painter.line_segment([lt, rb], Stroke::new(1.0, theme::ink(36)));
}

/// A colour swatch for the last price's line: when no colour has been picked it shows the up and
/// down colours split diagonally, so the user sees that the default follows the price change.
/// Once a colour is picked it shows that single colour; the caller hides its note below when
/// `picked` is `Some`.
pub fn split_color_well(
    ui: &mut Ui,
    size: Vec2,
    name: &str,
    up_color: Color32,
    down_color: Color32,
    picked: Option<Color32>,
    alpha: egui::color_picker::Alpha,
) -> Option<Color32> {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response =
        crate::ui::accessibility::label(response, name).on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    match picked {
        Some(color) => {
            color_picker::paint_swatch(painter, rect, color, 6.0);
            if response.hovered() || response.has_focus() {
                painter.rect_stroke(
                    rect.expand(1.5),
                    6.0,
                    Stroke::new(
                        2.0,
                        theme::with_alpha(
                            crate::ui::kit::ACCENT,
                            if response.has_focus() { 0.9 } else { 0.55 },
                        ),
                    ),
                    StrokeKind::Outside,
                );
            }
        }
        None => {
            paint_split_swatch(painter, rect, up_color, down_color);
            if response.hovered() {
                painter.rect_stroke(
                    rect.expand(1.5),
                    6.0,
                    Stroke::new(2.0, theme::with_alpha(crate::ui::kit::ACCENT, 0.55)),
                    StrokeKind::Outside,
                );
            }
        }
    }
    let mut picked_out = None;
    let anchor_id = response.id.with("picker-anchor");
    let popup_id = egui::Popup::default_response_id(&response);
    let anchor = if egui::Popup::is_id_open(ui.ctx(), popup_id) {
        ui.data_mut(|data| *data.get_temp_mut_or(anchor_id, rect))
    } else {
        ui.data_mut(|data| data.insert_temp(anchor_id, rect));
        rect
    };
    let popup = egui::Popup::from_toggle_button_response(&response)
        .anchor(anchor)
        .frame(menu_frame().inner_margin(egui::Margin::same(12)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    show_popup(&response, popup, |ui| {
        let mut value = picked.map_or([255, 0, 0, 255], |c| c.to_srgba_unmultiplied());
        if color_picker::show(ui, &mut value, alpha) {
            picked_out = Some(Color32::from_rgba_unmultiplied(
                value[0], value[1], value[2], value[3],
            ));
        }
    });
    picked_out
}
