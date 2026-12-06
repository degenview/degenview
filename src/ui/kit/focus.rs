//! Keyboard focus for the modal dialogs and sheets: where it starts when one opens, the ring drawn
//! once the keyboard has moved it, and which keys what lies under them may act on.

use eframe::egui::{self, Id, Key, Modifiers, Painter, Rect, Response, Stroke, StrokeKind};

/// Whether the field of `response` just lost the focus to Esc, and spends the press, so that
/// nothing under or around the field acts on it too. Ask right after drawing the field, before
/// acting on its `lost_focus`.
///
/// egui takes the focus off a field on the press of Esc before anything is drawn, so a field never
/// has the focus and the key at once: testing `has_focus` for it is never true.
pub fn left_by_escape(response: &Response) -> bool {
    response.lost_focus()
        && response
            .ctx
            .input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
}

/// Puts the focus on `first` from the frame after a modal opens, and leaves it alone afterwards.
/// The request repeats until the button has the focus. A modal that was not drawn on the previous
/// frame is a new one, so call this on every frame it is drawn and on no other.
///
/// The opening frame asks for nothing. egui lays a modal out in a sizing pass the first time only,
/// so a modal it has drawn before is live at once, and a button focused in that frame would answer
/// the very Enter that asked for the modal. From the next frame on that key is gone, and a press is
/// the person's own. Read the answer from the button's response, never from the key.
///
/// Returns whether the keyboard has moved the focus since the modal opened: only then is the ring
/// drawn, so a mouse user opens a clean modal.
pub fn start_on(ctx: &egui::Context, id: Id, first: Option<Id>) -> bool {
    let key = id.with("focus-state");
    let frame = ctx.cumulative_frame_nr();
    let (last, mut placed, mut keyboard): (u64, bool, bool) = ctx
        .data(|data| data.get_temp(key))
        .unwrap_or((u64::MAX, false, false));
    let opening = last == u64::MAX || frame > last + 1;
    if opening {
        (placed, keyboard) = (false, false);
    }
    if let Some(first) = first
        && !placed
        && !opening
    {
        if ctx.memory(|memory| memory.has_focus(first)) {
            placed = true;
        } else {
            ctx.memory_mut(|memory| memory.request_focus(first));
        }
    }
    keyboard |= ctx.input(|input| {
        input.key_pressed(egui::Key::Tab)
            || input.key_pressed(egui::Key::ArrowLeft)
            || input.key_pressed(egui::Key::ArrowRight)
    });
    ctx.data_mut(|data| data.insert_temp(key, (frame, placed, keyboard)));
    keyboard
}

/// Whether a key press is for what `ui` draws: nothing is being typed into, and no modal is over
/// it. A shortcut read straight from the input must ask this, since egui hands every widget the same
/// keys, the ones under a dialog included. The modal is the one of the previous frame.
pub fn keys_reach(ui: &egui::Ui) -> bool {
    !ui.ctx().egui_wants_keyboard_input()
        && ui.memory(|memory| memory.allows_interaction(ui.layer_id()))
}

/// [`keys_reach`] for a shortcut held with a modifier. Only a text field has a use for those
/// (Option and a letter types a character on a Mac), so a focused button or chart does not keep
/// them.
pub fn chords_reach(ui: &egui::Ui) -> bool {
    !ui.ctx().text_edit_focused() && ui.memory(|memory| memory.allows_interaction(ui.layer_id()))
}

/// Whether Esc was pressed for what lies under any popup. While one is open the press is its
/// own. Whatever reads Esc before the popups are drawn must ask this: [`crate::ui::kit::show_popup`]
/// spends the press only once its popup is drawn.
pub fn escape_below_popups(ctx: &egui::Context) -> bool {
    !egui::Popup::is_any_open(ctx) && ctx.input(|input| input.key_pressed(Key::Escape))
}

/// Takes this frame's press of Esc, whatever is held with it: egui lets go of a drag on any Esc,
/// so one spent on a drag must be gone however it was pressed.
pub fn take_escape(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| {
        let pressed = input.key_pressed(egui::Key::Escape);
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                }
            )
        });
        pressed
    })
}

/// Remembers whether a text field has the focus, for [`was_typing`] on the next frame. Call it
/// every frame, after drawing what may hold one.
pub fn note_typing(ctx: &egui::Context, id: Id) {
    let noted = (ctx.cumulative_frame_nr(), ctx.text_edit_focused());
    ctx.data_mut(|data| data.insert_temp(id.with("typing"), noted));
}

/// Whether a text field had the focus on the previous frame. egui takes the focus off a field on
/// the very press of Esc, before anything is drawn, so only this says the press ended typing.
pub fn was_typing(ctx: &egui::Context, id: Id) -> bool {
    let noted: Option<(u64, bool)> = ctx.data(|data| data.get_temp(id.with("typing")));
    noted.is_some_and(|(frame, typing)| typing && ctx.cumulative_frame_nr() <= frame + 1)
}

/// The ring around a focused button of corner `radius` in `rect`. Never blue: it is the ink
/// colour.
pub fn paint_ring(painter: &Painter, rect: Rect, radius: f32) {
    painter.rect_stroke(
        rect.expand(2.0),
        radius + 2.0,
        Stroke::new(1.5, crate::ui::theme::ink(80)),
        StrokeKind::Outside,
    );
}

/// Drives a field that keeps what is typed until it is left, for tests.
#[cfg(test)]
pub mod testing {
    use eframe::egui::{self, Event, Id, Key, Modifiers, Ui};

    pub fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// Focuses the field `edit` and types `typed` over its text, if given. `frame` runs one frame
    /// of `ctx` with the events it is handed.
    pub fn type_into(
        ctx: &egui::Context,
        edit: Id,
        typed: Option<&str>,
        mut frame: impl FnMut(Vec<Event>),
    ) {
        frame(Vec::new());
        ctx.memory_mut(|memory| memory.request_focus(edit));
        frame(Vec::new());
        frame(Vec::new());
        if let Some(typed) = typed {
            frame(vec![key(Key::A, Modifiers::COMMAND)]);
            frame(vec![Event::Text(typed.into())]);
        }
        assert!(ctx.memory(|memory| memory.has_focus(edit)), "in the field");
    }

    /// Tabs to the one field `draw` draws, types in it and presses Esc. Says whether the press was
    /// still there for what lies around the field.
    pub fn tab_then_escape(mut draw: impl FnMut(&mut Ui)) -> bool {
        let ctx = egui::Context::default();
        let mut left_over = false;
        let mut frame = |events: Vec<Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                draw(ui);
                left_over |= ui.input(|input| input.key_pressed(Key::Escape));
            });
            output.textures_delta.clear();
        };
        frame(Vec::new());
        frame(vec![key(Key::Tab, Modifiers::NONE)]);
        frame(Vec::new());
        frame(vec![Event::Text("1".into())]);
        assert!(
            ctx.memory(|memory| memory.focused()).is_some(),
            "in a field"
        );
        frame(vec![key(Key::Escape, Modifiers::NONE)]);
        frame(Vec::new());
        left_over
    }

    /// Types into the field `edit` that `draw` draws, then presses `pressed`. Returns what `draw`
    /// handed back on the way, and whether Esc was still there for what lies around the field.
    pub fn type_then_press<T>(
        edit: Id,
        typed: Option<&str>,
        pressed: Key,
        mut draw: impl FnMut(&mut Ui) -> Option<T>,
    ) -> (Vec<T>, bool) {
        let ctx = egui::Context::default();
        let mut made = Vec::new();
        let mut left_over = false;
        let mut frame = |events: Vec<Event>| {
            let raw = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                made.extend(draw(ui));
                left_over |= ui.input(|input| input.key_pressed(Key::Escape));
            });
            output.textures_delta.clear();
        };
        type_into(&ctx, edit, typed, &mut frame);
        frame(vec![key(pressed, Modifiers::NONE)]);
        // egui reports the focus as lost on this frame too.
        frame(Vec::new());
        (made, left_over)
    }
}
