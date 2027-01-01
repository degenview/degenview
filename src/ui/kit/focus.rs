//! Keyboard focus for the modal dialogs and sheets: where it starts when one opens, the ring drawn
//! once the keyboard has moved it, and which keys what lies under them may act on.

use crate::ui::kit::sheet::window_id;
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

/// Where the modal `id` keeps its `state` in the window drawing now. Every window draws with one
/// context and counts its own frames, so a modal open in two must not share what goes by them.
fn state_key(ctx: &egui::Context, id: Id, state: &str) -> Id {
    window_id(ctx, id).with(state)
}

/// Whether what was last drawn in frame `last` of this window is still up in `frame`: drawn in this
/// very frame (egui may run one twice) or the one before. A window closed and opened again under the
/// same id counts its frames from zero, so a later `last` is not of this window's life.
pub fn is_still_up(last: u64, frame: u64) -> bool {
    frame.checked_sub(last).is_some_and(|passed| passed <= 1)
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
    let key = state_key(ctx, id, "focus-state");
    let frame = ctx.cumulative_frame_nr();
    let (last, mut placed, mut keyboard): (u64, bool, bool) = ctx
        .data(|data| data.get_temp(key))
        .unwrap_or((u64::MAX, false, false));
    let opening = !is_still_up(last, frame);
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

/// Whether a menu or popup is up in this window, a text field's right-click menu among them.
pub fn any_menu_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_any_open(ctx) || crate::ui::kit::text_edit::menu::any_open(ctx)
}

/// Whether Esc was pressed for what nothing lies over. While a popup, sheet or dialog is up the
/// press is its own. Whatever lies under them must ask this: one drawn later in the frame has not
/// spent the press yet, and not every sheet spends it at all.
pub fn escape_uncovered(ctx: &egui::Context) -> bool {
    !egui::Popup::is_any_open(ctx)
        && ctx.memory(|memory| memory.top_modal_layer().is_none())
        && ctx.input(|input| input.key_pressed(Key::Escape))
}

/// Takes this frame's press of Esc, whatever is held with it: egui lets go of a drag on any Esc,
/// so one spent on a drag must be gone however it was pressed.
pub fn take_escape(ctx: &egui::Context) -> bool {
    take_press(ctx, Key::Escape)
}

/// [`take_escape`] for Return.
pub fn take_return(ctx: &egui::Context) -> bool {
    take_press(ctx, Key::Enter)
}

fn take_press(ctx: &egui::Context, taken: Key) -> bool {
    ctx.input_mut(|input| {
        let pressed = input.key_pressed(taken);
        input.events.retain(|event| {
            !matches!(
                event,
                egui::Event::Key { key, pressed: true, .. } if *key == taken
            )
        });
        pressed
    })
}

/// Remembers whether a text field has the focus, for [`was_typing`] on the next frame. Call it
/// every frame, after drawing what may hold one.
pub fn note_typing(ctx: &egui::Context, id: Id) {
    let noted = (ctx.cumulative_frame_nr(), ctx.text_edit_focused());
    let key = state_key(ctx, id, "typing");
    ctx.data_mut(|data| data.insert_temp(key, noted));
}

/// Whether a text field had the focus on the previous frame. egui takes the focus off a field on
/// the very press of Esc, before anything is drawn, so only this says the press ended typing.
pub fn was_typing(ctx: &egui::Context, id: Id) -> bool {
    let key = state_key(ctx, id, "typing");
    let noted: Option<(u64, bool)> = ctx.data(|data| data.get_temp(key));
    noted.is_some_and(|(frame, typing)| typing && is_still_up(frame, ctx.cumulative_frame_nr()))
}

/// Remembers that the modal `id` was drawn this frame, and whether it was the one on top, for
/// [`default_enter`] on the next. Call it inside the modal's body, every frame.
pub fn note_modal(ui: &egui::Ui, id: Id) {
    let on_top = ui.memory(|memory| memory.allows_interaction(ui.layer_id()));
    let noted = (ui.ctx().cumulative_frame_nr(), on_top);
    let key = state_key(ui.ctx(), id, "modal");
    ui.ctx().data_mut(|data| data.insert_temp(key, noted));
}

/// Whether Return, pressed with nothing else to take it, is the answer of the modal `id`'s main
/// button, and spends the press. This is the one place a key is read instead of a button's
/// response, and only for a modal whose buttons have no focus to read it from: the keyboard has
/// not moved the focus (a focused button answers Return itself), no field is being typed into
/// (Return ends a line there), no popup is open (it is the popup's), and no modal lies over this
/// one. The modal must have been drawn on the frame before ([`note_modal`]), so the Return that
/// opened it is gone. `ready` is for what the modal knows more: a sheet nobody asked for waits a
/// moment first, so a key pressed for something else does not answer it.
///
/// Ask before [`start_on`] in a frame, since both read what the frame before left.
pub fn default_enter(ctx: &egui::Context, id: Id, ready: bool) -> bool {
    let key = state_key(ctx, id, "modal");
    let noted: Option<(u64, bool)> = ctx.data(|data| data.get_temp(key));
    let live =
        noted.is_some_and(|(frame, on_top)| on_top && frame + 1 == ctx.cumulative_frame_nr());
    live && ready
        && ctx.memory(|memory| memory.focused().is_none())
        && !was_typing(ctx, id)
        && !any_menu_open(ctx)
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter))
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

#[cfg(test)]
mod tests {
    use super::testing::key;
    use super::*;
    use eframe::egui::{Event, Modal, Pos2, Rect, Vec2};

    const SHEET: &str = "default-enter";

    /// One frame of a modal with a text field and a button; whether Return was its default answer.
    struct Sheet {
        ctx: egui::Context,
        text: String,
        field: Option<Id>,
        button: Option<Id>,
    }

    impl Sheet {
        fn new() -> Self {
            Self {
                ctx: egui::Context::default(),
                text: String::new(),
                field: None,
                button: None,
            }
        }

        fn frame(&mut self, events: Vec<Event>) -> bool {
            let id = Id::unique(SHEET);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0))),
                events,
                ..Default::default()
            };
            let mut answered = false;
            let mut output = self.ctx.run_ui(raw, |ui| {
                answered = default_enter(ui.ctx(), id, true);
                start_on(ui.ctx(), id, None);
                Modal::new(id).show(ui.ctx(), |ui| {
                    note_modal(ui, id);
                    self.field = Some(ui.text_edit_singleline(&mut self.text).id);
                    self.button = Some(ui.button("Answer").id);
                });
                note_typing(ui.ctx(), id);
            });
            output.textures_delta.clear();
            answered
        }
    }

    /// The same sheet up in two windows, typed into in one: Esc ends the typing there, and the other
    /// window, which drew in between and counts other frames, neither hides that nor takes it on.
    #[test]
    fn a_sheet_in_two_windows_is_typed_into_in_one() {
        use eframe::egui::{RawInput, ViewportId, ViewportInfo};
        let windows = ["typed in", "other"].map(ViewportId::from_hash_of);
        let id = Id::unique(SHEET);
        let ctx = egui::Context::default();
        let mut text = String::new();
        let mut frame = |window: ViewportId| {
            let raw = RawInput {
                viewport_id: window,
                viewports: windows
                    .map(|window| (window, ViewportInfo::default()))
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let mut typing = false;
            let mut output = ctx.run_ui(raw, |ui| {
                typing = was_typing(ui.ctx(), id);
                let field = ui.text_edit_singleline(&mut text);
                if window == windows[0] {
                    field.request_focus();
                }
                note_typing(ui.ctx(), id);
            });
            output.textures_delta.clear();
            typing
        };
        for _ in 0..5 {
            frame(windows[0]);
        }
        for _ in 0..3 {
            assert!(!frame(windows[1]), "nobody types here");
            assert!(frame(windows[0]), "typed into on the frame before");
        }
    }

    #[test]
    fn return_answers_for_a_modal_with_nothing_focused() {
        let mut sheet = Sheet::new();
        assert!(
            !sheet.frame(vec![key(Key::Enter, Modifiers::NONE)]),
            "the opening frame"
        );
        assert!(
            sheet.frame(vec![key(Key::Enter, Modifiers::NONE)]),
            "the modal was drawn on the frame before"
        );
        assert!(!sheet.frame(Vec::new()), "a press answers once");
    }

    #[test]
    fn return_ends_a_line_instead_of_answering_while_typing() {
        let mut sheet = Sheet::new();
        for _ in 0..3 {
            sheet.frame(Vec::new());
        }
        let field = sheet.field.expect("drawn");
        sheet.ctx.memory_mut(|memory| memory.request_focus(field));
        sheet.frame(Vec::new());
        sheet.frame(Vec::new());
        assert!(
            !sheet.frame(vec![key(Key::Enter, Modifiers::NONE)]),
            "in the field"
        );
        // The field gave the focus up with that Return, so the next one is the sheet's.
        assert!(
            sheet.frame(vec![key(Key::Enter, Modifiers::NONE)]),
            "left the field"
        );
    }

    #[test]
    fn a_focused_button_answers_for_itself() {
        let mut sheet = Sheet::new();
        for _ in 0..3 {
            sheet.frame(Vec::new());
        }
        let button = sheet.button.expect("drawn");
        sheet.ctx.memory_mut(|memory| memory.request_focus(button));
        sheet.frame(Vec::new());
        assert!(!sheet.frame(vec![key(Key::Enter, Modifiers::NONE)]));
    }
}
