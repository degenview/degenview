//! Saving a drawing template from the floating toolbar: the dialog that asks for its name, and
//! the "Replace?" question it shares with the properties dialog.

use crate::i18n::tr;
use crate::model::chart::template::TemplateId;
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::template::{DrawingTemplate, DrawingTemplates, TemplateBook};
use crate::model::{Caps, Drawing, Tool};
use crate::ui::icons::Icon;
use crate::ui::{
    kit::{self, dialog},
    theme,
};
use eframe::egui::{self, Id, Key, vec2};

/// The question whether to save over a template.
pub(in crate::ui) fn replace_question_id() -> Id {
    Id::unique("drawing-template-replace")
}

/// "Replace “name”?": a template of `tool` already has the name typed. `None` until answered.
pub(in crate::ui) fn ask_to_replace(
    ctx: &egui::Context,
    tool: Tool,
    name: &str,
) -> Option<dialog::Outcome> {
    let title = tr!("Replace “{name}”?", name = name);
    let detail = if tool.caps().has(Caps::TEXT) {
        tr!(
            "A template with that name already exists. Replacing it gives it this drawing's style and text. Drawings that already use it keep theirs."
        )
    } else {
        tr!(
            "A template with that name already exists. Replacing it gives it this drawing's style. Drawings that already use it keep theirs."
        )
    };
    let spec = dialog::Dialog::new(
        Icon::Templates,
        theme::text_secondary(),
        &title,
        detail,
        tr!("Replace"),
    );
    dialog::show(ctx, replace_question_id(), &spec, |_| {})
}

/// A drawing's look waiting for a name. It holds what will be saved, so the drawing may change or
/// go while the dialog is open.
pub struct TemplateSaveDialog {
    tool: Tool,
    style: DrawingStyle,
    text: Option<String>,
    name: String,
    error: Option<String>,
    /// The template the name belongs to, while asking whether to save over it.
    replacing: Option<TemplateId>,
    focus: bool,
}

impl TemplateSaveDialog {
    /// For `drawing`, with a name none of `book`'s templates has; `None` for a drawing without a
    /// style to save.
    pub fn new(drawing: &Drawing, book: &TemplateBook) -> Option<Self> {
        let tool = drawing.tool()?;
        let style = *drawing.style()?;
        let name = book.free_name(
            tool,
            &tr!("My {tool}", tool = crate::i18n::in_sentence(tool.label())),
        );
        Some(Self {
            tool,
            style,
            text: DrawingTemplate::text_of(drawing),
            name,
            error: None,
            replacing: None,
            focus: true,
        })
    }

    /// Draws the dialog, saving when accepted. Whether it stays open.
    pub fn show(&mut self, ctx: &egui::Context, templates: &mut dyn DrawingTemplates) -> bool {
        if let Some(id) = self.replacing {
            return self.show_replace(ctx, templates, id);
        }
        let mut spec = dialog::Dialog::new(
            Icon::Templates,
            theme::text_secondary(),
            tr!("Save as Template"),
            "",
            tr!("Save"),
        );
        spec.accept_enabled = !self.name.trim().is_empty();
        spec.focus_body = true;
        let mut entered = false;
        let outcome = dialog::show(ctx, Id::unique("drawing-template-save"), &spec, |ui| {
            ui.add_space(10.0);
            let id = Id::unique("drawing-template-save-name");
            let width = ui.available_width() - 16.0;
            let focused = ui.memory(|memory| memory.has_focus(id));
            let response = kit::field_frame(focused)
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 0))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(width, 24.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            kit::plain_field(
                                ui,
                                id,
                                &mut self.name,
                                tr!("Template name"),
                                12.0,
                                kit::REGULAR,
                                width,
                            )
                        },
                    )
                    .inner
                })
                .inner;
            if std::mem::take(&mut self.focus) {
                response.request_focus();
            }
            entered = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if let Some(error) = &self.error {
                ui.add_space(6.0);
                ui.label(kit::text(
                    error,
                    kit::size::SUBHEADLINE,
                    kit::REGULAR,
                    kit::RED,
                ));
            }
        });
        match outcome {
            Some(dialog::Outcome::Accepted) => self.submit(templates),
            Some(_) => false,
            None if entered && !self.name.trim().is_empty() => self.submit(templates),
            None => true,
        }
    }

    /// Saves under the name typed, or asks first when a template already has it. Whether the
    /// dialog stays open.
    fn submit(&mut self, templates: &mut dyn DrawingTemplates) -> bool {
        if let Some(existing) = templates.book().named(self.tool, &self.name) {
            self.replacing = Some(existing.id);
            return true;
        }
        let saved = templates.save(&self.name, self.tool, &self.style, self.text.clone());
        self.keep_open_on_error(saved.map(|_| ()))
    }

    fn show_replace(
        &mut self,
        ctx: &egui::Context,
        templates: &mut dyn DrawingTemplates,
        id: TemplateId,
    ) -> bool {
        let Some(name) = templates
            .book()
            .get(id)
            .map(|template| template.name.clone())
        else {
            // Deleted in another window while the question was open.
            self.back_to_name();
            return true;
        };
        match ask_to_replace(ctx, self.tool, &name) {
            None => true,
            Some(dialog::Outcome::Accepted) => {
                let saved = templates.save_over(id, &self.style, self.text.clone());
                self.keep_open_on_error(saved)
            }
            Some(_) => {
                self.back_to_name();
                true
            }
        }
    }

    fn back_to_name(&mut self) {
        self.replacing = None;
        self.focus = true;
    }

    fn keep_open_on_error(&mut self, saved: Result<(), String>) -> bool {
        let Err(error) = saved else {
            return false;
        };
        self.error = Some(error);
        self.back_to_name();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Anchor;
    use crate::store::Store;
    use crate::store::drawing_template::DrawingTemplateStore;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_name_in_use_asks_before_saving_over_it() {
        let mut store = DrawingTemplateStore::new(Arc::new(Mutex::new(
            Store::open_in_memory().expect("store"),
        )));
        let anchor = |time_ms, price| Anchor { time_ms, price };
        let mut drawing = Drawing::build(
            Tool::Rectangle,
            1,
            &[anchor(0, 1.0), anchor(10, 2.0)],
            Tool::Rectangle.default_style(),
        )
        .expect("rectangle");
        drawing.set_text("old");
        let mut first = TemplateSaveDialog::new(&drawing, store.book()).expect("dialog");
        assert!(!first.submit(&mut store), "saved, so it closes");

        drawing.set_text("new");
        let mut second = TemplateSaveDialog::new(&drawing, store.book()).expect("dialog");
        assert_eq!(second.name, "My rectangle 2");
        second.name = " my RECTANGLE ".into();
        assert!(second.submit(&mut store), "it stays open to ask");
        assert!(second.replacing.is_some());
        assert_eq!(store.book().saved().len(), 1);
        assert_eq!(store.book().saved()[0].text.as_deref(), Some("old"));
    }
}
