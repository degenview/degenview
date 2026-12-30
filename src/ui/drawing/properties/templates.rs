//! Saved styles: the template bar and menu, the name prompt and a template's row in the menu.

use super::{DrawingProperties, Notice, PAGE_MARGIN, Prompt};
use crate::i18n::tr;
use crate::model::chart::template::TemplateId;
use crate::model::drawings::template::{DrawingTemplate, style_for};
use crate::model::{Caps, Tool};
use crate::store::drawing_template::DrawingTemplateStore;
use crate::ui::icons::Icon;
use crate::ui::{
    kit::{self, dialog, sheet},
    theme,
};
use eframe::egui::{self, Id, Key, Sense, Ui, pos2, vec2};

/// The least width of the Template menu; a language whose rows are longer widens it.
const MENU_WIDTH: f32 = 250.0;

/// The question whether to save over a template.
pub(super) fn replace_question_id() -> Id {
    Id::unique("drawing-template-replace")
}

/// The words of the Template menu's fixed rows: they label the rows and size the menu.
struct MenuText {
    save: &'static str,
    none: &'static str,
    make_default: String,
    reset: &'static str,
    forget: &'static str,
}

impl MenuText {
    fn new(tool: Tool) -> Self {
        Self {
            save: tr!("Save as template…"),
            none: tr!("No saved templates yet"),
            make_default: tr!(
                "Make this the default {tool}",
                tool = crate::i18n::in_sentence(tool.label())
            ),
            reset: tr!("Reset to the default style"),
            forget: tr!("Forget my default"),
        }
    }

    /// The menu as wide as its longest row needs, and at least `MENU_WIDTH`.
    fn width(&self, ui: &Ui) -> f32 {
        let rows = [
            self.save,
            self.none,
            self.make_default.as_str(),
            self.reset,
            self.forget,
        ];
        kit::menu_width_for(ui, &rows, 0.0).max(MENU_WIDTH)
    }
}

impl DrawingProperties {
    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
        });
    }

    /// The row under the page: the Template menu, a name prompt when one is wanted, and what
    /// the last template action did.
    pub(super) fn template_bar(&mut self, ui: &mut Ui, templates: &mut DrawingTemplateStore) {
        // Only tools with a style have anything to save.
        if self.draft.style().is_none() {
            return;
        }
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(sheet::INSET, 10))
            .show(ui, |ui| {
                ui.set_width(self.width - 2.0 * PAGE_MARGIN);
                if self.prompt.is_some() {
                    self.prompt_row(ui, templates);
                    return;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let button = kit::push_button(ui, Some(Icon::Layers), tr!("Template"), true);
                    let width = MenuText::new(self.tool).width(ui);
                    let popup = egui::Popup::menu(&button)
                        .frame(kit::menu_frame())
                        .width(width);
                    kit::show_popup(&button, popup, |ui| self.template_menu(ui, templates));
                    if self.notice.is_none() && templates.load_error().is_some() {
                        ui.add(
                            egui::Label::new(kit::text(
                                tr!("Saved templates could not be read, so none are changed."),
                                kit::size::SUBHEADLINE,
                                kit::REGULAR,
                                kit::RED,
                            ))
                            .truncate(),
                        );
                    }
                    if let Some(notice) = &self.notice {
                        let color = if notice.error {
                            kit::RED
                        } else {
                            theme::text_secondary()
                        };
                        ui.add(
                            egui::Label::new(kit::text(
                                &notice.text,
                                kit::size::SUBHEADLINE,
                                kit::REGULAR,
                                color,
                            ))
                            .truncate(),
                        );
                    }
                });
            });
    }

    fn template_menu(&mut self, ui: &mut Ui, templates: &mut DrawingTemplateStore) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let tool = self.tool;
        let text = MenuText::new(tool);
        if kit::menu_item(ui, Icon::Plus, text.save, true, false) {
            let name = templates.book().free_name(
                tool,
                &tr!("My {tool}", tool = crate::i18n::in_sentence(tool.label())),
            );
            self.prompt = Some(Prompt {
                rename: None,
                name,
                error: None,
                focus: true,
                replace: None,
            });
            ui.close();
        }
        kit::menu_separator(ui);
        let saved: Vec<(TemplateId, String)> = templates
            .book()
            .for_tool(tool)
            .iter()
            .map(|template| (template.id, template.name.clone()))
            .collect();
        if saved.is_empty() {
            kit::menu_item(ui, Icon::Layers, text.none, false, false);
        }
        for (id, name) in saved {
            match template_row(ui, &name) {
                Some(RowAction::Apply) => {
                    if let Some(template) = templates.book().get(id) {
                        self.apply_template(template);
                        self.say(tr!("Applied “{name}”", name = name), false);
                    }
                    ui.close();
                }
                Some(RowAction::Rename) => {
                    self.prompt = Some(Prompt {
                        rename: Some(id),
                        name: name.clone(),
                        error: None,
                        focus: true,
                        replace: None,
                    });
                    ui.close();
                }
                Some(RowAction::Delete) => {
                    match templates.delete(id) {
                        Ok(()) => self.say(tr!("Deleted “{name}”", name = name), false),
                        Err(error) => self.say(error, true),
                    }
                    ui.close();
                }
                None => {}
            }
        }
        kit::menu_separator(ui);
        if kit::menu_item(ui, Icon::Check, &text.make_default, true, false) {
            match templates.set_default(tool, &self.style(), self.draft.visibility()) {
                Ok(()) => self.say(
                    tr!(
                        "New {tool} drawings start with this style",
                        tool = crate::i18n::in_sentence(tool.label())
                    ),
                    false,
                ),
                Err(error) => self.say(error, true),
            }
            ui.close();
        }
        if kit::menu_item(ui, Icon::Undo, text.reset, true, false) {
            let style = style_for(tool, templates.defaults());
            self.set_style(style);
            self.say(tr!("Back to the default style"), false);
            ui.close();
        }
        let has_default = templates.defaults().contains_key(&tool);
        if kit::menu_item(ui, Icon::Trash, text.forget, has_default, false) {
            match self.forget_default(templates) {
                Ok(()) => self.say(
                    tr!("New drawings start with the built-in style again"),
                    false,
                ),
                Err(error) => self.say(error, true),
            }
            ui.close();
        }
    }

    /// Gives the draft everything the template saved, as TradingView does: its style, its text
    /// in place of the draft's, and the timeframes it is shown on. The chart shows the result at
    /// once, and Cancel takes it back.
    pub(super) fn apply_template(&mut self, template: &DrawingTemplate) {
        self.set_style(template.style);
        if let Some(text) = &template.text {
            self.draft.set_text(text);
        }
        self.draft.set_visibility(template.visibility);
    }

    /// The text a template saved from the draft holds: the draft's, or `None` for a tool without
    /// any.
    fn text_to_save(&self) -> Option<String> {
        let has_text = self.tool.caps().has(Caps::TEXT);
        has_text.then(|| self.draft.text().to_owned())
    }

    /// Forgets the tool's default. The look on show stays on the drawing, and OK must not
    /// remember it again.
    pub(super) fn forget_default(
        &mut self,
        templates: &mut DrawingTemplateStore,
    ) -> Result<(), String> {
        templates.reset_default(self.tool)?;
        self.look_baseline = self.draft.style().copied();
        self.visibility_baseline = self.draft.visibility();
        Ok(())
    }

    /// The name field of "Save as template" and "Rename".
    fn prompt_row(&mut self, ui: &mut Ui, templates: &mut DrawingTemplateStore) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let id = Id::unique("drawing-template-name");
        let mut done: Option<bool> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let focused = ui.memory(|memory| memory.has_focus(id));
            let response = kit::field_frame(focused)
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(8, 0))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(210.0, 22.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            kit::plain_field(
                                ui,
                                id,
                                &mut prompt.name,
                                tr!("Template name"),
                                12.0,
                                kit::REGULAR,
                                210.0,
                            )
                        },
                    )
                    .inner
                })
                .inner;
            if prompt.focus {
                response.request_focus();
                prompt.focus = false;
            }
            let enter = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            let label = if prompt.rename.is_some() {
                tr!("Rename")
            } else {
                tr!("Save")
            };
            if kit::push_button(ui, None, label, true).clicked() || enter {
                done = Some(true);
            }
            if kit::push_button(ui, None, tr!("Cancel"), true).clicked() {
                done = Some(false);
            }
        });
        if let Some(error) = &prompt.error {
            ui.label(kit::text(
                error,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                kit::RED,
            ));
        }
        match done {
            Some(true) => self.submit_prompt(templates),
            Some(false) => self.prompt = None,
            None => {}
        }
        self.replace_dialog(ui.ctx(), templates);
    }

    /// Saves or renames as the prompt asks. A new template whose name a saved one already has
    /// is not refused: the prompt asks first whether to save over it.
    pub(super) fn submit_prompt(&mut self, templates: &mut DrawingTemplateStore) {
        let tool = self.tool;
        let style = self.style();
        let text = self.text_to_save();
        let visibility = self.draft.visibility();
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        let name = prompt.name.clone();
        let result = match prompt.rename {
            Some(id) => templates
                .rename(id, &name)
                .map(|()| tr!("Renamed to “{name}”", name = name.trim())),
            None => {
                if let Some(existing) = templates.book().named(tool, &name) {
                    prompt.replace = Some(existing.id);
                    return;
                }
                templates
                    .save(&name, tool, &style, text, visibility)
                    .map(|_| tr!("Saved “{name}”", name = name.trim()))
            }
        };
        match result {
            Ok(text) => {
                self.prompt = None;
                self.say(text, false);
            }
            Err(error) => prompt.error = Some(error),
        }
    }

    /// Whether the dialog asking to save over a template is open.
    pub(super) fn asking_to_replace(&self) -> bool {
        self.prompt
            .as_ref()
            .is_some_and(|prompt| prompt.replace.is_some())
    }

    /// "Replace “name”?": a template of this tool already has the name typed. Replace gives it
    /// this drawing's style, text and timeframes, keeping its name; Cancel goes back to the name.
    fn replace_dialog(&mut self, ctx: &egui::Context, templates: &mut DrawingTemplateStore) {
        let Some(id) = self.prompt.as_ref().and_then(|prompt| prompt.replace) else {
            return;
        };
        let Some(name) = templates
            .book()
            .get(id)
            .map(|template| template.name.clone())
        else {
            // Deleted in another window while the question was open.
            if let Some(prompt) = &mut self.prompt {
                prompt.replace = None;
            }
            return;
        };
        let title = tr!("Replace “{name}”?", name = name);
        let detail = if self.tool.caps().has(Caps::TEXT) {
            tr!(
                "A template with that name already exists. Replacing it gives it this drawing's style, text and timeframes. Drawings that already use it keep theirs."
            )
        } else {
            tr!(
                "A template with that name already exists. Replacing it gives it this drawing's style and timeframes. Drawings that already use it keep theirs."
            )
        };
        let spec = dialog::Dialog::new(
            Icon::Layers,
            theme::text_secondary(),
            &title,
            detail,
            tr!("Replace"),
        );
        let Some(outcome) = dialog::show(ctx, replace_question_id(), &spec, |_| {}) else {
            return;
        };
        let style = self.style();
        let text = self.text_to_save();
        let visibility = self.draft.visibility();
        if outcome == dialog::Outcome::Accepted {
            match templates.save_over(id, &style, text, visibility) {
                Ok(()) => {
                    self.prompt = None;
                    self.say(tr!("Replaced “{name}”", name = name), false);
                    return;
                }
                Err(error) => {
                    if let Some(prompt) = &mut self.prompt {
                        prompt.error = Some(error);
                    }
                }
            }
        }
        if let Some(prompt) = &mut self.prompt {
            prompt.replace = None;
            prompt.focus = true;
        }
    }
}

/// What a click on a template's row asks for.
enum RowAction {
    Apply,
    Rename,
    Delete,
}

/// One saved template in the menu: its name, and a pencil and a bin that show on hover.
fn template_row(ui: &mut Ui, name: &str) -> Option<RowAction> {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
    let response =
        crate::ui::accessibility::label(response, tr!("Apply template {name}", name = name));
    let hovered = response.hovered();
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 5.0, theme::selected_tint(true));
    }
    let color = theme::text_primary();
    let galley = kit::galley(ui, name, kit::size::BODY, kit::REGULAR, color, width - 84.0);
    ui.painter().galley(
        pos2(rect.left() + 12.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    let bin =
        egui::Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(20.0, 20.0));
    let pencil = bin.translate(vec2(-24.0, 0.0));
    if hovered {
        for (spot, icon) in [(pencil, Icon::Pencil), (bin, Icon::Trash)] {
            crate::ui::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(spot.center(), vec2(12.0, 12.0)),
                icon,
                theme::text_primary(),
            );
        }
    }
    if !response.clicked() {
        return None;
    }
    let at = response.interact_pointer_pos()?;
    Some(if bin.contains(at) {
        RowAction::Delete
    } else if pencil.contains(at) {
        RowAction::Rename
    } else {
        RowAction::Apply
    })
}
