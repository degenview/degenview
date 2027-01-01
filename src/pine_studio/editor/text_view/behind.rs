//! What is painted behind the text: one function per band or highlight. The order they are painted
//! in is [`super::paint_behind`]'s.

use super::Scene;
use crate::model::editor_theme::SurfaceColor;
use crate::pine_studio::editor::{EditorState, edit_ops};
use crate::ui::theme;
use eframe::egui::{Color32, Rangef, Rect, Shape, Stroke, StrokeKind};

/// A band across the whole visible width.
fn band(scene: &Scene<'_>, rows: Rangef, color: Color32) -> Shape {
    Shape::rect_filled(Rect::from_x_y_ranges(scene.width, rows), 0.0, color)
}

/// The line a stopped script is at.
pub(super) fn stop_line(state: &EditorState, scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    let Some(stop) = state.marks.debug.stop else {
        return;
    };
    let Some(row) = scene.page.line(stop.line.saturating_sub(1)) else {
        return;
    };
    let color = if stop.error {
        theme::editor_debug_error_background()
    } else if stop.innermost {
        theme::editor_debug_line_background()
    } else {
        theme::editor_debug_caller_background()
    };
    shapes.push(band(scene, row, color));
}

/// The code the pointer is on in the profile column, first line to last.
pub(super) fn profiled_code(state: &EditorState, scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    let Some((first, last)) = state.gutter.profile_hover else {
        return;
    };
    let page = scene.page;
    let last = last.saturating_sub(1).min(page.last_line());
    if let Some(first) = page.line(first.saturating_sub(1))
        && let Some(last) = page.line(last)
    {
        let rows = Rangef::new(first.min, last.max.max(first.min));
        shapes.push(band(scene, rows, theme::profiler_block()));
    }
}

/// The caret's line, while nothing is selected.
pub(super) fn current_line(scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    if let Some(row) = scene.caret_line().and_then(|line| scene.page.line(line)) {
        let color = scene.look.surface(SurfaceColor::CurrentLine);
        shapes.push(band(scene, row, color));
    }
}

pub(super) fn find_matches(state: &EditorState, scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    for (index, span) in scene.matches.iter().enumerate() {
        if let Some(rect) = scene.page.span_rect(span) {
            let color = scene.look.surface(if index == state.find.current {
                SurfaceColor::FindMatchActive
            } else {
                SurfaceColor::FindMatch
            });
            shapes.push(Shape::rect_filled(rect, 2.0, color));
        }
    }
}

/// The name at the caret and its other uses, while nothing is selected.
pub(super) fn occurrences(state: &EditorState, scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    let Some(caret) = scene.bare_caret() else {
        return;
    };
    let strong = scene.look.surface(SurfaceColor::WordHighlight);
    for (index, span) in edit_ops::occurrences(&state.source, caret.index.0)
        .iter()
        .enumerate()
    {
        if let Some(rect) = scene.page.span_rect(span) {
            // The token under the caret is stronger than the others (by 115/178).
            let color = if index == 0 {
                strong
            } else {
                strong.gamma_multiply(115.0 / 178.0)
            };
            shapes.push(Shape::rect_filled(rect, 2.0, color));
        }
    }
}

/// The bracket at the caret and its partner, or the bracket alone, in the error colour, when it has
/// none.
pub(super) fn brackets(state: &EditorState, scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    let Some(caret) = scene.bare_caret() else {
        return;
    };
    let Some((position, partner)) = edit_ops::bracket_match(&state.source, caret.index.0) else {
        return;
    };
    let character = |at: usize| scene.page.span_rect(&(at..at + 1));
    let Some(partner) = partner else {
        let color = theme::with_alpha(scene.look.surface(SurfaceColor::DiagnosticError), 0.3);
        shapes.extend(character(position).map(|rect| Shape::rect_filled(rect, 2.0, color)));
        return;
    };
    let fill = scene.look.surface(SurfaceColor::BracketMatch);
    let border = scene.look.surface(SurfaceColor::BracketMatchBorder);
    for rect in [position, partner].into_iter().filter_map(character) {
        shapes.push(Shape::rect_filled(rect, 2.0, fill));
        if border.a() > 0 {
            shapes.push(Shape::rect_stroke(
                rect,
                2.0,
                Stroke::new(1.0, border),
                StrokeKind::Inside,
            ));
        }
    }
}

/// The line that was just jumped to, where the jump was to a whole line.
pub(super) fn line_flash(scene: &Scene<'_>, shapes: &mut Vec<Shape>) {
    if let Some(flash) = scene.flash.filter(|flash| flash.whole_line) {
        let color = theme::with_alpha(theme::YELLOW, 0.38 * flash.strength());
        shapes.push(band(scene, scene.place_of(flash).y_range(), color));
    }
}
