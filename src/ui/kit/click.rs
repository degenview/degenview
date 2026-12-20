//! Where a click was made.

use eframe::egui::{self, PointerButton, Pos2, Response};

/// Where this frame's click of `button` on `response` was made: the place the button came up.
/// egui's `interact_pointer_pos` is the pointer's latest, which a move arriving in the same frame
/// has carried elsewhere. A click with no button behind it (a long touch) has only that.
pub fn position(ui: &egui::Ui, response: &Response, button: PointerButton) -> Option<Pos2> {
    ui.input(|input| {
        input.events.iter().rev().find_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: released,
                pressed: false,
                ..
            } if *released == button => Some(*pos),
            _ => None,
        })
    })
    .or_else(|| response.interact_pointer_pos())
}
