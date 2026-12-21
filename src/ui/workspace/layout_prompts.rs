//! The sheets around saved layouts: the name prompt (save, copy, rename), the "save changes?"
//! question before switching layouts, and the error alert. Pure views: the workspace owns the
//! state and acts on what they report.

use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::dialog;
use crate::ui::kit::sheet;
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::theme;
use eframe::egui::{self, Id};

const WIDTH: f32 = 420.0;

/// What happens after a dirty layout is saved or discarded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingLayout {
    Open(u64),
    New,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NamePrompt {
    /// First save of an unnamed layout, optionally followed by switching or starting fresh.
    Save {
        then: Option<PendingLayout>,
    },
    Copy,
    Rename,
}

impl NamePrompt {
    fn title(self) -> &'static str {
        match self {
            Self::Save { .. } => tr!("Save Layout"),
            Self::Copy => tr!("Make a Copy"),
            Self::Rename => tr!("Rename Layout"),
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Save { .. } => tr!("Save the current charts, timeframe and layout under a name."),
            Self::Copy => {
                tr!("The copy keeps what you see now and saves separately from the original.")
            }
            Self::Rename => tr!("The name is also the tab title."),
        }
    }

    fn button(self) -> &'static str {
        match self {
            Self::Rename => tr!("Rename"),
            Self::Save { .. } | Self::Copy => tr!("Save"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Save { .. } => Icon::Layers,
            Self::Copy => Icon::CopyDoc,
            Self::Rename => Icon::Pencil,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NameOutcome {
    Confirm(String),
    Cancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnsavedChoice {
    Save,
    Discard,
    Cancel,
}

/// A name for the layout. `name` is edited in place; `focus` is true on the first frame so the
/// field takes the cursor.
pub fn show_name(
    ctx: &egui::Context,
    prompt: NamePrompt,
    name: &mut String,
    focus: &mut bool,
) -> Option<NameOutcome> {
    let mut outcome = None;
    let field_id = Id::unique("layout-prompt-name");
    let can_confirm = !name.trim().is_empty();
    sheet::show(ctx, Id::unique("layout-name-prompt"), WIDTH, |ui| {
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            sheet::header(
                ui,
                prompt.icon(),
                prompt.title(),
                prompt.message(),
                theme::accent(),
            );
            ui.add_space(20.0);
            let focused = ui.memory(|memory| memory.has_focus(field_id));
            kit::field_frame(focused).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    icons::inline(ui, Icon::Layers, 13.0, theme::text_secondary());
                    let width = ui.available_width();
                    let response = kit::plain_field(
                        ui,
                        field_id,
                        name,
                        tr!("Layout name"),
                        size::BODY,
                        REGULAR,
                        width,
                    );
                    if std::mem::take(focus) {
                        response.request_focus();
                        // Select the suggested name so typing replaces it.
                        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), field_id) {
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(name.chars().count()),
                                )));
                            state.store(ui.ctx(), field_id);
                        }
                    }
                });
            });
            ui.add_space(22.0);
        });
        sheet::footer(ui, |ui| {
            if kit::sheet_button(ui, prompt.button(), true, can_confirm).clicked() {
                outcome = Some(NameOutcome::Confirm(name.trim().to_owned()));
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                outcome = Some(NameOutcome::Cancel);
            }
        });
    });
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        outcome = Some(NameOutcome::Cancel);
    } else if outcome.is_none()
        && can_confirm
        && ctx.input(|input| input.key_pressed(egui::Key::Enter))
    {
        outcome = Some(NameOutcome::Confirm(name.trim().to_owned()));
    }
    outcome
}

/// "Save changes to “X”?" before another layout opens over unsaved edits: Don't Save on the left,
/// Cancel and Save on the right; Return saves, Escape cancels.
pub fn show_unsaved(ctx: &egui::Context, layout_name: &str) -> Option<UnsavedChoice> {
    let title = tr!("Save changes to “{layout}”?", layout = layout_name);
    let mut spec = dialog::Dialog::new(
        Icon::TriangleFill,
        kit::ORANGE,
        &title,
        tr!("Your changes will be lost if you switch layouts without saving."),
        tr!("Save"),
    );
    spec.leading = Some(tr!("Don’t Save"));
    dialog::show(ctx, Id::unique("layout-unsaved"), &spec, |_| {}).map(|outcome| match outcome {
        dialog::Outcome::Accepted => UnsavedChoice::Save,
        dialog::Outcome::Dismissed => UnsavedChoice::Cancel,
        dialog::Outcome::Leading => UnsavedChoice::Discard,
    })
}

/// A layout operation failed; true once the alert is dismissed (OK, Return, Escape, the close
/// button or a click outside).
pub fn show_error(ctx: &egui::Context, message: &str) -> bool {
    let mut spec = dialog::Dialog::new(
        Icon::TriangleFill,
        kit::ORANGE,
        tr!("Layout"),
        message,
        tr!("OK"),
    );
    spec.dismiss = "";
    dialog::show(ctx, Id::unique("layout-error"), &spec, |_| {}).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_name_cannot_be_confirmed() {
        let mut name = String::from("   ");
        let mut focus = false;
        let ctx = egui::Context::default();
        let mut outcome = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            outcome = show_name(ui.ctx(), NamePrompt::Rename, &mut name, &mut focus);
        });
        output.textures_delta.clear();
        assert_eq!(outcome, None);
        assert_eq!(NamePrompt::Rename.button(), "Rename");
        assert_eq!(NamePrompt::Copy.button(), "Save");
    }
}
