//! What is painted over the text: one function per mark. The order they are painted in is
//! [`super::paint_over`]'s.

use super::Scene;
use crate::model::editor_theme::SurfaceColor;
use crate::pine_studio::editor::page::Page;
use crate::pine_studio::editor::{EditorState, syntax};
use crate::ui::theme;
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity};
use eframe::egui::{Rect, Response, Stroke, Ui, Vec2, pos2, text::CCursor};

/// Underlines the problems, and says what is wrong with the one under the pointer. Returns whether
/// anything is underlined.
pub(super) fn problems(
    ui: &Ui,
    state: &EditorState,
    scene: &Scene<'_>,
    response: &Response,
) -> bool {
    // A failure with no place in the text has nothing to underline.
    let placed_failures = state
        .runtime_problems
        .iter()
        .filter(|failure| failure.range.end.offset != 0);
    let mut underlined: Vec<(Rect, &str)> = Vec::new();
    for problem in state.diagnostics.iter().chain(placed_failures) {
        if let Some(rect) = underline_rect(&state.source, scene.page, problem) {
            let color = scene.look.surface(match problem.severity {
                DiagnosticSeverity::Error => SurfaceColor::DiagnosticError,
                DiagnosticSeverity::Warning => SurfaceColor::DiagnosticWarning,
            });
            ui.painter().line_segment(
                [rect.left_bottom(), rect.right_bottom()],
                Stroke::new(1.0, color),
            );
            underlined.push((rect, &problem.message));
        }
    }
    if let Some(pointer) = ui.input(|input| input.pointer.hover_pos())
        && response.hovered()
    {
        let hits: Vec<&(Rect, &str)> = underlined
            .iter()
            .filter(|(rect, _)| rect.expand2(Vec2::new(0.0, 2.0)).contains(pointer))
            .collect();
        if let Some((anchor, _)) = hits.first() {
            let messages: Vec<&str> = hits.iter().map(|(_, message)| *message).collect();
            tooltip_at(response, *anchor, messages.join("\n"));
        }
    }
    !underlined.is_empty()
}

/// A tooltip that hangs off a place in the text, not off the whole editor, whose bottom edge is
/// where a plain `on_hover_text` would put it.
pub(super) fn tooltip_at(response: &Response, anchor: Rect, text: String) {
    let mut at_text = response.clone();
    at_text.interact_rect = anchor;
    at_text.on_hover_text(text);
}

/// The place that was just jumped to, where the jump was to one character.
pub(super) fn spot_flash(ui: &Ui, scene: &Scene<'_>) {
    if let Some(flash) = scene.flash.filter(|flash| !flash.whole_line) {
        let placed = scene.place_of(flash);
        let size = Vec2::new(scene.page.char_width * 1.2, placed.height());
        ui.painter().rect_filled(
            Rect::from_min_size(placed.min - Vec2::new(2.0, 0.0), size).expand(3.0),
            4.0,
            theme::with_alpha(theme::YELLOW, 0.35 * flash.strength()),
        );
    }
}

/// The screen rect a diagnostic underlines: its start to its end on the first line it touches
/// (one character wide when empty).
fn underline_rect(source: &str, page: &Page, diagnostic: &Diagnostic) -> Option<Rect> {
    let start = syntax::compiled_utf16_to_char_index(source, diagnostic.range.start.offset);
    let mut end =
        syntax::compiled_utf16_to_char_index(source, diagnostic.range.end.offset).max(start);
    // Underline only the first line of a multi-line range.
    let line_end = source
        .chars()
        .skip(start)
        .position(|c| c == '\n')
        .map_or(source.chars().count(), |n| start + n);
    end = end.min(line_end);
    if end == start {
        end = (start + 1).min(line_end.max(start + 1));
    }
    let a = page.galley.pos_from_cursor(CCursor::new(start));
    let b = page.galley.pos_from_cursor(CCursor::new(end));
    if (a.min.y - b.min.y).abs() > 1.0 {
        return None;
    }
    let right = b.min.x.max(a.min.x + 4.0);
    Some(Rect::from_min_max(a.min, pos2(right, a.max.y)).translate(page.origin.to_vec2()))
}
