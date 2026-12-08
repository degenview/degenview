//! Each window's own cursor in the field it is typing into.
//!
//! Every window draws with one egui context, which keys a text field's cursor, selection and undo
//! history by the field's id alone. The same field open in two windows (the symbol picker, a
//! sidebar's box) then shares them: the window with the shorter text pulls the cursor back to its
//! end, and what is typed in the other lands back to front. Fields have ids of their own all over
//! the app, so the context keeps them apart here instead of each field having to.

use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Id, ViewportId};
use std::collections::HashMap;

/// Call once for the app's context.
pub fn install(ctx: &egui::Context) {
    ctx.add_plugin(OwnTextState::default());
}

/// What each window's focused field held when the window last drew it.
#[derive(Default)]
struct OwnTextState {
    held: HashMap<ViewportId, (Id, TextEditState)>,
}

impl egui::Plugin for OwnTextState {
    fn debug_name(&self) -> &'static str {
        "own_text_state"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        if let Some((id, state)) = self.held.get(&ctx.viewport_id())
            && ctx.memory(|memory| memory.focused()) == Some(*id)
        {
            state.clone().store(ctx, *id);
        }
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        let window = ctx.viewport_id();
        let focused = ctx
            .memory(|memory| memory.focused())
            .and_then(|id| Some((id, TextEditState::load(ctx, id)?)));
        let Some((id, mut state)) = focused else {
            self.held.remove(&window);
            return;
        };
        let held_here = self.held.get(&window).is_some_and(|(held, _)| *held == id);
        let held_elsewhere = self
            .held
            .iter()
            .any(|(other, (held, _))| *other != window && *held == id);
        // A window that takes up a field another one is typing into starts an undo history of its
        // own: the shared one is that window's.
        if !held_here && held_elsewhere {
            let cursor = state.cursor;
            state = TextEditState::default();
            state.cursor = cursor;
            state.clone().store(ctx, id);
        }
        self.held.insert(window, (id, state));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::Screen;

    /// One frame of a window holding a focused field with the id every window gives it.
    fn frame(screen: &mut Screen, window: ViewportId, text: &mut String, typed: &str) {
        let events = if typed.is_empty() {
            Vec::new()
        } else {
            vec![egui::Event::Text(typed.to_owned())]
        };
        screen.run_in(window, events, |ui| {
            let field = ui.add(egui::TextEdit::singleline(text).id(Id::unique("field")));
            field.request_focus();
        });
    }

    #[test]
    fn typing_in_one_window_is_not_moved_by_the_same_field_in_another() {
        let mut screen = Screen::new(egui::vec2(300.0, 200.0));
        install(&screen.ctx);
        let other_window = ViewportId::from_hash_of("another window");
        let (mut here, mut there) = (String::new(), String::new());
        for _ in 0..2 {
            frame(&mut screen, ViewportId::ROOT, &mut here, "");
            frame(&mut screen, other_window, &mut there, "");
        }
        for letter in ["e", "t", "h"] {
            frame(&mut screen, ViewportId::ROOT, &mut here, letter);
            // The other window redraws between two keys, its own box still empty.
            frame(&mut screen, other_window, &mut there, "");
        }
        assert_eq!(here, "eth");
        assert_eq!(there, "");
    }
}
