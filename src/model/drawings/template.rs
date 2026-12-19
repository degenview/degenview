//! Reusable drawing styles and text. A template is a named copy of one drawing's [`DrawingStyle`]
//! and its text for one tool: its colours, thickness, fill, text style and the words it carries,
//! never its coordinates or visibility, so applying it restyles and retexts a drawing of the same
//! kind and moves nothing. A template saved before templates held text has no text and applying it
//! changes only the style, leaving the drawing's words alone. It follows TradingView's drawing
//! templates (save a drawing's look and words, apply them to another drawing of the same kind,
//! make the look the tool's default).
//!
//! These are not chart appearance templates ([`crate::model::chart::template`]) and share only their
//! naming rules. Pure: no egui types, no storage.

use crate::model::Drawing;
use crate::model::chart::template::{TemplateError, TemplateId, clean_name};
use crate::model::drawings::style::DrawingStyle;
use crate::model::drawings::tool::Tool;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct DrawingTemplate {
    pub id: TemplateId,
    pub name: String,
    pub tool: Tool,
    pub style: DrawingStyle,
    /// The drawing's words, kept to the tool's length. `None` for a template saved before
    /// templates held text: applying it leaves the drawing's text alone. A newer template holds
    /// `Some`, even empty words, which clear the drawing's text when applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl DrawingTemplate {
    /// Gives `drawing` this template's style and, when the template holds text, its text. Another
    /// tool's drawing is left alone.
    pub fn apply_to(&self, drawing: &mut Drawing) -> bool {
        if drawing.tool() != Some(self.tool) {
            return false;
        }
        drawing.set_style(self.style);
        if let Some(text) = &self.text {
            drawing.set_text(text);
        }
        true
    }
}

/// `text` kept to the length `tool`'s drawings can hold.
fn cap_text(tool: Tool, text: &str) -> String {
    text.chars().take(tool.max_text()).collect()
}

/// The user's saved drawing templates, in the order they were made, and every rule about
/// changing them. Names are unique per tool, ignoring case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TemplateBook {
    templates: Vec<DrawingTemplate>,
}

impl TemplateBook {
    pub fn new(templates: Vec<DrawingTemplate>) -> Self {
        Self { templates }
    }

    pub fn saved(&self) -> &[DrawingTemplate] {
        &self.templates
    }

    /// The templates of `tool`, in the order they were made.
    pub fn for_tool(&self, tool: Tool) -> Vec<&DrawingTemplate> {
        self.templates
            .iter()
            .filter(|template| template.tool == tool)
            .collect()
    }

    pub fn get(&self, id: TemplateId) -> Option<&DrawingTemplate> {
        self.templates.iter().find(|template| template.id == id)
    }

    fn name_taken(&self, tool: Tool, name: &str, except: Option<TemplateId>) -> bool {
        let lowered = name.to_lowercase();
        self.templates.iter().any(|template| {
            template.tool == tool
                && Some(template.id) != except
                && template.name.to_lowercase() == lowered
        })
    }

    /// Saves `style` and `text` as a template of `tool` named `name`.
    pub fn save(
        &mut self,
        id: TemplateId,
        name: &str,
        tool: Tool,
        style: DrawingStyle,
        text: &str,
        now: i64,
    ) -> Result<TemplateId, TemplateError> {
        let name = clean_name(name)?;
        if self.name_taken(tool, &name, None) || self.get(id).is_some() {
            return Err(TemplateError::DuplicateName);
        }
        self.templates.push(DrawingTemplate {
            id,
            name,
            tool,
            style: style.sanitized(),
            text: Some(cap_text(tool, text)),
            created_at: now,
            updated_at: now,
        });
        Ok(id)
    }

    /// The template of `tool` that `name` would collide with: the same name once cleaned, ignoring
    /// case. `None` for a name nothing uses, and for one that is not a valid name.
    pub fn named(&self, tool: Tool, name: &str) -> Option<&DrawingTemplate> {
        let name = clean_name(name).ok()?.to_lowercase();
        self.templates
            .iter()
            .find(|template| template.tool == tool && template.name.to_lowercase() == name)
    }

    /// Gives the template `style` and `text`, keeping its name and id. This is saving over a
    /// template.
    pub fn restyle(
        &mut self,
        id: TemplateId,
        style: DrawingStyle,
        text: &str,
        now: i64,
    ) -> Result<(), TemplateError> {
        let template = self
            .templates
            .iter_mut()
            .find(|template| template.id == id)
            .ok_or(TemplateError::Missing)?;
        template.style = style.sanitized();
        template.text = Some(cap_text(template.tool, text));
        template.updated_at = now;
        Ok(())
    }

    pub fn rename(&mut self, id: TemplateId, name: &str, now: i64) -> Result<(), TemplateError> {
        let name = clean_name(name)?;
        let tool = self.get(id).ok_or(TemplateError::Missing)?.tool;
        if self.name_taken(tool, &name, Some(id)) {
            return Err(TemplateError::DuplicateName);
        }
        let template = self
            .templates
            .iter_mut()
            .find(|template| template.id == id)
            .ok_or(TemplateError::Missing)?;
        template.name = name;
        template.updated_at = now;
        Ok(())
    }

    pub fn delete(&mut self, id: TemplateId) -> Result<(), TemplateError> {
        let before = self.templates.len();
        self.templates.retain(|template| template.id != id);
        if self.templates.len() == before {
            return Err(TemplateError::Missing);
        }
        Ok(())
    }

    /// `base`, or `base 2`, `base 3`… the first free name for `tool`.
    pub fn free_name(&self, tool: Tool, base: &str) -> String {
        let base = base.trim();
        if !self.name_taken(tool, base, None) {
            return base.to_owned();
        }
        (2..)
            .map(|number| format!("{base} {number}"))
            .find(|name| !self.name_taken(tool, name, None))
            .unwrap_or_else(|| base.to_owned())
    }
}

/// The style a new drawing of `tool` starts with: the user's default for it, else the built-in.
pub fn style_for(
    tool: Tool,
    defaults: &std::collections::HashMap<Tool, DrawingStyle>,
) -> DrawingStyle {
    defaults
        .get(&tool)
        .copied()
        .unwrap_or_else(|| tool.default_style())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::chart::template::{FIRST_USER_ID, MAX_NAME_CHARS};

    fn style(width: f32) -> DrawingStyle {
        let mut style = Tool::Rectangle.default_style();
        style.stroke.width = width;
        style
    }

    #[test]
    fn templates_are_named_per_tool_and_unique_ignoring_case() {
        let mut book = TemplateBook::default();
        let a = FIRST_USER_ID;
        book.save(a, "  Support zone ", Tool::Rectangle, style(2.0), "", 5)
            .unwrap();
        assert_eq!(book.get(a).unwrap().name, "Support zone");
        assert_eq!(
            book.save(a + 1, "support ZONE", Tool::Rectangle, style(3.0), "", 6),
            Err(TemplateError::DuplicateName)
        );
        // The same name on another tool is fine.
        book.save(a + 1, "Support zone", Tool::Ellipse, style(3.0), "", 6)
            .unwrap();
        assert_eq!(book.for_tool(Tool::Rectangle).len(), 1);
        assert_eq!(book.for_tool(Tool::Ellipse).len(), 1);
        assert!(book.for_tool(Tool::Arc).is_empty());
        // An id in use is not reused.
        assert_eq!(
            book.save(a, "Other", Tool::Rectangle, style(1.0), "", 7),
            Err(TemplateError::DuplicateName)
        );
    }

    #[test]
    fn a_name_finds_the_template_it_would_collide_with() {
        let mut book = TemplateBook::default();
        book.save(1, "Support zone", Tool::Rectangle, style(2.0), "", 5)
            .unwrap();
        assert_eq!(
            book.named(Tool::Rectangle, " support ZONE ").map(|t| t.id),
            Some(1)
        );
        assert!(book.named(Tool::Ellipse, "Support zone").is_none());
        assert!(book.named(Tool::Rectangle, "Resistance").is_none());
        assert!(book.named(Tool::Rectangle, "  ").is_none());
    }

    #[test]
    fn restyling_keeps_the_name_the_id_and_the_creation_time() {
        let mut book = TemplateBook::default();
        book.save(1, "Zone", Tool::Rectangle, style(2.0), "", 5)
            .unwrap();
        book.restyle(1, style(4.0), "", 9).unwrap();
        let template = book.get(1).unwrap();
        assert_eq!(template.name, "Zone");
        assert_eq!(template.style.stroke.width, 4.0);
        assert_eq!((template.created_at, template.updated_at), (5, 9));
        assert_eq!(template.text.as_deref(), Some(""));
        assert_eq!(
            book.restyle(7, style(1.0), "", 9),
            Err(TemplateError::Missing)
        );
    }

    #[test]
    fn bad_names_are_refused() {
        let mut book = TemplateBook::default();
        assert_eq!(
            book.save(1, "  ", Tool::Arc, style(1.0), "", 0),
            Err(TemplateError::EmptyName)
        );
        assert_eq!(
            book.save(1, "a\nb", Tool::Arc, style(1.0), "", 0),
            Err(TemplateError::ControlCharacters)
        );
        assert_eq!(
            book.save(
                1,
                &"x".repeat(MAX_NAME_CHARS + 1),
                Tool::Arc,
                style(1.0),
                "",
                0
            ),
            Err(TemplateError::NameTooLong)
        );
        assert!(book.saved().is_empty());
    }

    #[test]
    fn rename_and_delete_follow_the_same_rules() {
        let mut book = TemplateBook::default();
        book.save(1, "One", Tool::Triangle, style(1.0), "", 0)
            .unwrap();
        book.save(2, "Two", Tool::Triangle, style(2.0), "", 0)
            .unwrap();
        assert_eq!(book.rename(2, "one", 9), Err(TemplateError::DuplicateName));
        assert_eq!(
            book.rename(2, "Two", 9),
            Ok(()),
            "keeping its own name is no clash"
        );
        book.rename(2, "Three", 9).unwrap();
        assert_eq!(book.get(2).unwrap().name, "Three");
        assert_eq!(book.get(2).unwrap().updated_at, 9);
        assert_eq!(book.rename(99, "Nope", 9), Err(TemplateError::Missing));
        book.delete(1).unwrap();
        assert_eq!(book.delete(1), Err(TemplateError::Missing));
        assert_eq!(book.saved().len(), 1);
    }

    #[test]
    fn a_template_holds_a_sanitized_style_and_no_coordinates() {
        let mut book = TemplateBook::default();
        let mut wild = style(2.0);
        wild.stroke.width = f32::NAN;
        book.save(1, "Wild", Tool::Rectangle, wild, "Zone", 0)
            .unwrap();
        assert_eq!(book.get(1).unwrap().style.stroke.width, 2.0);
        let json = serde_json::to_string(book.get(1).unwrap()).unwrap();
        assert!(
            !json.contains("time_ms") && !json.contains("\"price\""),
            "{json}"
        );
    }

    #[test]
    fn a_template_saves_and_restores_its_text_within_the_tools_length() {
        let mut book = TemplateBook::default();
        book.save(1, "Long", Tool::Rectangle, style(2.0), &"x".repeat(700), 0)
            .unwrap();
        assert_eq!(
            book.get(1)
                .unwrap()
                .text
                .as_deref()
                .unwrap()
                .chars()
                .count(),
            Tool::Rectangle.max_text()
        );
        let long = "note".repeat(900);
        book.save(2, "Pin note", Tool::Pin, style(2.0), &long, 0)
            .unwrap();
        let pin = book.get(2).unwrap();
        let pin_text = pin.text.as_deref().expect("text");
        assert_eq!(pin_text.chars().count(), Tool::Pin.max_text());
        assert_eq!(
            pin_text,
            long.chars().take(Tool::Pin.max_text()).collect::<String>()
        );
        // Saving over a template takes the new text, capped to its tool.
        book.restyle(1, style(4.0), "fresh words", 9).unwrap();
        let replaced = book.get(1).unwrap();
        assert_eq!(replaced.style.stroke.width, 4.0);
        assert_eq!(replaced.text.as_deref(), Some("fresh words"));
    }

    #[test]
    fn a_template_saved_before_text_existed_reads_with_no_text() {
        let mut book = TemplateBook::default();
        book.save(1, "Old", Tool::Rectangle, style(2.0), "dropped", 0)
            .unwrap();
        let mut old = serde_json::to_value(book.get(1).unwrap()).unwrap();
        old.as_object_mut().unwrap().remove("text");
        let decoded: DrawingTemplate = serde_json::from_value(old).unwrap();
        assert_eq!(decoded.text, None);
        assert_eq!(decoded.style.stroke.width, 2.0);
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert!(
            encoded.as_object().unwrap().get("text").is_none(),
            "{encoded}"
        );
    }

    #[test]
    fn applying_a_template_sets_the_style_and_text_of_its_own_tool_only() {
        use crate::model::Anchor;
        let mut book = TemplateBook::default();
        let mut thick = style(7.0);
        thick.fill.color = [1, 2, 3, 40];
        book.save(1, "Zone", Tool::Rectangle, thick, "Support", 0)
            .unwrap();
        let template = book.get(1).unwrap();
        let anchors = [
            Anchor {
                time_ms: 0,
                price: 1.0,
            },
            Anchor {
                time_ms: 60_000,
                price: 2.0,
            },
        ];
        let mut rectangle = Drawing::build(
            Tool::Rectangle,
            5,
            &anchors,
            Tool::Rectangle.default_style(),
        )
        .unwrap();
        rectangle.set_text("before");
        assert!(template.apply_to(&mut rectangle));
        assert_eq!(rectangle.style().unwrap().stroke.width, 7.0);
        assert_eq!(rectangle.style().unwrap().fill.color, [1, 2, 3, 40]);
        assert_eq!(rectangle.text(), "Support");

        let mut ellipse =
            Drawing::build(Tool::Ellipse, 6, &anchors, Tool::Ellipse.default_style()).unwrap();
        ellipse.set_text("mine");
        let before = ellipse.clone();
        assert!(!template.apply_to(&mut ellipse));
        assert_eq!(ellipse, before, "another tool is left alone");
    }

    #[test]
    fn a_template_without_text_keeps_the_drawings_words_and_empty_text_clears_them() {
        use crate::model::Anchor;
        let anchors = [
            Anchor {
                time_ms: 0,
                price: 1.0,
            },
            Anchor {
                time_ms: 60_000,
                price: 2.0,
            },
        ];
        let mut book = TemplateBook::default();
        book.save(1, "Empty", Tool::Rectangle, style(7.0), "", 0)
            .unwrap();
        assert_eq!(book.get(1).unwrap().text.as_deref(), Some(""));
        let legacy = DrawingTemplate {
            id: 2,
            name: "Legacy".into(),
            tool: Tool::Rectangle,
            style: style(5.0),
            text: None,
            created_at: 0,
            updated_at: 0,
        };
        let mut rectangle = Drawing::build(
            Tool::Rectangle,
            5,
            &anchors,
            Tool::Rectangle.default_style(),
        )
        .unwrap();
        rectangle.set_text("mine");
        // A template saved before templates held text changes only the style.
        assert!(legacy.apply_to(&mut rectangle));
        assert_eq!(rectangle.style().unwrap().stroke.width, 5.0);
        assert_eq!(rectangle.text(), "mine");
        // A newer template that held no text clears the drawing's words when applied.
        let empty = book.get(1).unwrap();
        assert!(empty.apply_to(&mut rectangle));
        assert_eq!(rectangle.style().unwrap().stroke.width, 7.0);
        assert_eq!(rectangle.text(), "");
    }

    #[test]
    fn free_names_count_up() {
        let mut book = TemplateBook::default();
        assert_eq!(book.free_name(Tool::Arc, "My arc"), "My arc");
        book.save(1, "My arc", Tool::Arc, style(1.0), "", 0)
            .unwrap();
        assert_eq!(book.free_name(Tool::Arc, "My arc"), "My arc 2");
        book.save(2, "My arc 2", Tool::Arc, style(1.0), "", 0)
            .unwrap();
        assert_eq!(book.free_name(Tool::Arc, "my ARC"), "my ARC 3");
        assert_eq!(book.free_name(Tool::Curve, "My arc"), "My arc");
    }

    #[test]
    fn a_tools_style_is_its_default_unless_the_user_chose_one() {
        let mut defaults = std::collections::HashMap::new();
        assert_eq!(
            style_for(Tool::Rectangle, &defaults),
            Tool::Rectangle.default_style()
        );
        defaults.insert(Tool::Rectangle, style(7.0));
        assert_eq!(style_for(Tool::Rectangle, &defaults).stroke.width, 7.0);
        assert_eq!(style_for(Tool::Arc, &defaults), Tool::Arc.default_style());
    }
}
