//! The text itself: the field and its layout, the scrolling a frame asks for, and what is painted
//! behind and over the text.

mod behind;
mod layout;
mod over;
mod values;

use super::page::Page;
use super::reveal::Flash;
use super::{
    EditorState, GutterRows, TEXT_INSET, carets, find, indent_guides, navigation, swatches,
};
use crate::model::editor_theme::SurfaceColor;
use crate::pine_studio::editor::color_sites::ColorMap;
use crate::ui::editor_appearance::{Appearance, EditorFont};
use eframe::egui::{
    self, Margin, Rangef, Rect, Response, Shape, SurrenderFocusOn, TextBuffer, Ui, UiBuilder, Vec2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditOutput,
};
use layout::TextLayout;
use std::ops::Range;

/// Room kept under the last line, so it can be scrolled clear of the status bar and the
/// horizontal scrollbar.
const END_CLEARANCE: f32 = 28.0;
/// How far below the caret's line a scroll to the caret keeps visible.
const CARET_CLEARANCE: f32 = 14.0;

/// What one frame paints around the text: where the text is, and what there is to mark in it.
struct Scene<'a> {
    page: &'a Page,
    look: &'a Appearance,
    code: &'a EditorFont,
    /// The visible width, which the bands run across.
    width: Rangef,
    caret: Option<CCursorRange>,
    /// What the find bar looks for, as ranges of characters.
    matches: &'a [Range<usize>],
    /// Where a jump landed, while it still shows.
    flash: Option<Flash>,
}

impl Scene<'_> {
    /// The caret, while nothing is selected.
    fn bare_caret(&self) -> Option<CCursor> {
        self.caret
            .filter(|range| range.primary == range.secondary)
            .map(|range| range.primary)
    }

    /// The zero-based line of the caret, while nothing is selected.
    fn caret_line(&self) -> Option<usize> {
        self.bare_caret().map(|caret| self.page.line_of(caret))
    }

    fn place_of(&self, flash: Flash) -> Rect {
        self.page.caret_rect(CCursor::new(flash.index))
    }
}

pub(super) fn text_view(
    ui: &mut Ui,
    state: &mut EditorState,
    area: Rect,
    look: &Appearance,
    code: &EditorFont,
    edited: &mut bool,
) -> GutterRows {
    let id = state.id;
    let font = code.code(ui.ctx());
    let char_width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, ' '));
    let metrics = swatches::Metrics::new(font.size, char_width);
    state.swatches.metrics = metrics;
    let targets = state.reveal.begin(ui.ctx(), id, &state.source);
    let matches = if state.find.open {
        find::matches(&state.source, &state.find.query)
    } else {
        Vec::new()
    };
    let mut layout = TextLayout::new(
        state.analysis(),
        font,
        code.line_height_points(),
        metrics.gap,
        look,
    );

    let mut pane = ui.new_child(UiBuilder::new().max_rect(area));
    pane.set_clip_rect(area.intersect(ui.clip_rect()));
    let scroll = egui::ScrollArea::both()
        .id_salt(("script-editor-scroll", id))
        .auto_shrink([false, false])
        .show_viewport(&mut pane, |ui, viewport| {
            // The text field paints the selection and the caret from the visuals, so this ui
            // (and the extra carets, which read the same) wears the theme's.
            ui.visuals_mut().selection.bg_fill = look.surface(SurfaceColor::Selection);
            ui.visuals_mut().text_cursor.stroke.color = look.surface(SurfaceColor::Caret);
            // Decorations that sit behind the text are painted into a slot reserved first.
            let behind = ui.painter().add(Shape::Noop);
            let size = Vec2::new(
                viewport.width().max(ui.available_width()),
                viewport.height(),
            );
            let field = show_field(ui, state, &mut layout, size);
            let response = &field.response.response;
            *edited |= response.changed();
            // Text typed this frame was analysed for its layout: whatever looks at it next,
            // the next frame included, finds that done.
            let (shown, typed) = layout.finish();
            if let Some(typed) = typed {
                state.keep_analysis(typed);
            }
            let page = Page {
                galley: field.galley.clone(),
                origin: field.galley_pos,
                char_width,
            };
            carets::resolve(ui.ctx(), state, &page);
            navigation::hover(ui, state, response, &page);
            if let Some(rename) = &mut state.nav.rename {
                rename.hang(&page);
            }
            navigation::context_menu(ui.ctx(), state, response, &page);

            let moved = note_caret(state, &page, field.cursor_range);
            // A caret move keeps its line, and some room under it, in view: egui alone stops at
            // the viewport's edge, which leaves the last line cut off.
            let follow = moved.filter(|_| response.has_focus()).map(|caret| {
                Rect::from_min_max(caret.min, caret.max + Vec2::new(0.0, CARET_CLEARANCE))
            });
            targets.scroll(ui, &page, follow);

            let scene = Scene {
                page: &page,
                look,
                code,
                width: ui.clip_rect().x_range(),
                caret: field.cursor_range,
                matches: &matches,
                flash: targets.flash.filter(|flash| !flash.is_over()),
            };
            let shapes = paint_behind(ui, state, &scene);
            ui.painter().set(behind, Shape::Vec(shapes));
            paint_over(ui, state, &scene, &shown.colors, response);
            GutterRows {
                rows: page.rows(),
                caret_line: scene.caret_line(),
            }
        });
    state.reveal.finish();
    #[cfg(test)]
    {
        state.placement.scroll_y = scroll.state.clamped_offset().y;
    }
    scroll.inner
}

/// The marks behind the text, bottom first.
fn paint_behind(ui: &Ui, state: &EditorState, scene: &Scene<'_>) -> Vec<Shape> {
    let mut shapes = Vec::new();
    behind::stop_line(state, scene, &mut shapes);
    behind::profiled_code(state, scene, &mut shapes);
    behind::current_line(scene, &mut shapes);
    behind::find_matches(state, scene, &mut shapes);
    behind::occurrences(state, scene, &mut shapes);
    behind::brackets(state, scene, &mut shapes);
    let caret = scene.caret.map(|range| range.primary.index.0);
    shapes.extend(indent_guides::shapes(
        &state.source,
        scene.page,
        caret,
        scene.look,
    ));
    shapes.extend(carets::selections(state, scene.page, ui.visuals()));
    behind::line_flash(scene, &mut shapes);
    shapes
}

/// The marks over the text, bottom first.
fn paint_over(
    ui: &mut Ui,
    state: &mut EditorState,
    scene: &Scene<'_>,
    colors: &ColorMap,
    response: &Response,
) {
    ui.painter()
        .extend(carets::heads(state, scene.page, ui.visuals()));
    swatches::paint(ui, state, scene.page, colors, scene.look);
    // What is wrong with a name matters more than its value.
    if !over::problems(ui, state, scene, response) {
        values::hovered(ui, state, scene, response);
    }
    values::inline(ui, state, scene);
    over::spot_flash(ui, scene);
}

/// Notes where the caret is for the panels that hang from it. Returns its place when it moved.
fn note_caret(state: &mut EditorState, page: &Page, cursor: Option<CCursorRange>) -> Option<Rect> {
    let caret = cursor.map(|range| range.primary);
    let index = caret.map(|caret| caret.index.0);
    let moved = index != state.placement.caret_index;
    state.placement.caret = caret.map(|caret| page.caret_rect(caret));
    state.placement.caret_index = index;
    state.placement.caret.filter(|_| moved)
}

/// The text field, at least `size` large.
fn show_field(
    ui: &mut Ui,
    state: &mut EditorState,
    layout: &mut TextLayout<'_>,
    size: Vec2,
) -> TextEditOutput {
    let font = layout.font.clone();
    let mut layouter =
        |ui: &Ui, text: &dyn TextBuffer, _wrap: f32| layout.lay_out(ui, text.as_str());
    let field = crate::ui::kit::TextEdit::multiline(&mut state.source)
        .id(state.id)
        .font(font)
        .frame(egui::Frame::NONE)
        .margin(Margin {
            left: TEXT_INSET as i8,
            right: TEXT_INSET as i8,
            top: TEXT_INSET as i8,
            bottom: (TEXT_INSET + END_CLEARANCE) as i8,
        })
        .desired_width(f32::INFINITY)
        .min_size(size)
        .lock_focus(true)
        .layouter(&mut layouter)
        .own_context_menu();
    show_then_surrender(ui, state.id, field)
}

/// Shows the editor's field so that a click elsewhere takes its keyboard only once it has been
/// drawn. egui 0.37 drops the focus before the field reads it and collapses the selection in the
/// same pass; a menu row (Cut, Copy) or the menu strip, which hands the keyboard back, then found
/// nothing selected.
fn show_then_surrender(
    ui: &mut Ui,
    id: egui::Id,
    field: crate::ui::kit::TextEdit<'_>,
) -> TextEditOutput {
    let ctx = ui.ctx().clone();
    let surrender_on = ctx.options(|options| options.input_options.surrender_focus_on);
    ctx.options_mut(|options| options.input_options.surrender_focus_on = SurrenderFocusOn::Never);
    let output = field.show(ui);
    ctx.options_mut(|options| options.input_options.surrender_focus_on = surrender_on);
    let elsewhere = match surrender_on {
        SurrenderFocusOn::Presses => ui.input(|input| input.pointer.any_pressed()),
        SurrenderFocusOn::Clicks => ui.input(|input| input.pointer.any_click()),
        SurrenderFocusOn::Never => false,
    };
    if elsewhere && !output.response.response.hovered() {
        ui.memory_mut(|memory| memory.surrender_focus(id));
    }
    output
}
