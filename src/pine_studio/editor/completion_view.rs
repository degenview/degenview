//! The suggestion list: the keys it owns, accepting a suggestion, and drawing the list under
//! the caret.

use super::edit_ops::Edit;
use super::{EditorState, completion, cursor};
use crate::model::editor_theme::{SurfaceColor, SyntaxRole};
use crate::ui::chart::price_text::on_color;
use crate::ui::editor_appearance::{Appearance, EditorFont};
use crate::ui::{shortcut, theme};
use eframe::egui::{
    self, Align2, Event, FontId, Id, Key, Margin, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};

/// Suggestion rows visible at once; longer lists scroll.
pub(super) const COMPLETION_ROWS: usize = 10;
/// The width of the suggestion list's rows.
const COMPLETION_WIDTH: f32 = 412.0;
pub(super) const COMPLETION_ROW_HEIGHT: f32 = 22.0;

/// The suggestions, and whether there should be any.
#[derive(Default)]
pub(super) struct Suggestions {
    /// The list on screen.
    pub(super) list: Option<CompletionView>,
    /// Typing (or `shortcut::COMPLETE`) asked for suggestions; a caret that moves on its own ends
    /// that.
    pub(super) wanted: bool,
    /// They were asked for by key, so they show even where typing alone would show none.
    explicit: bool,
    pub(super) last_caret: Option<usize>,
}

/// The suggestion list as drawn.
pub(super) struct CompletionView {
    pub(super) completion: completion::Completion,
    pub(super) selected: usize,
    pub(super) scroll_to_selected: bool,
}

impl Suggestions {
    /// Closes the list and asks for none until there is typing again.
    pub(super) fn dismiss(&mut self) {
        self.list = None;
        self.wanted = false;
        self.explicit = false;
    }

    /// Shows `next`. The highlighted row is kept while the rows are the same; other rows start at
    /// the first, and the list scrolls back to it.
    fn replace(&mut self, next: completion::Completion) {
        self.list = Some(match self.list.take() {
            Some(old) if old.completion.items == next.items => CompletionView {
                selected: old.selected.min(next.items.len() - 1),
                completion: next,
                scroll_to_selected: old.scroll_to_selected,
            },
            old => CompletionView {
                completion: next,
                selected: 0,
                scroll_to_selected: old.is_some(),
            },
        });
    }
}

/// Handles the keys the suggestion list owns while it is open (↑ ↓ Return Tab Esc), and the
/// explicit invocations (`shortcut::COMPLETE`) always. Returns whether the text changed.
pub(super) fn completion_keys(ctx: &egui::Context, state: &mut EditorState) -> bool {
    let focused = ctx.memory(|memory| memory.has_focus(state.id));
    if !focused {
        return false;
    }
    let mut accept = false;
    ctx.input_mut(|input| {
        let events = std::mem::take(&mut input.events);
        for event in events {
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = &event
            else {
                input.events.push(event);
                continue;
            };
            let plain = !modifiers.command && !modifiers.alt && !modifiers.ctrl && !modifiers.shift;
            if shortcut::COMPLETE.matches_for(shortcut::is_mac(), *key, *modifiers) {
                state.suggestions.wanted = true;
                state.suggestions.explicit = true;
                continue;
            }
            let Some(view) = state.suggestions.list.as_mut().filter(|_| plain) else {
                input.events.push(event);
                continue;
            };
            let count = view.completion.items.len();
            match key {
                Key::ArrowDown => {
                    view.selected = (view.selected + 1) % count;
                    view.scroll_to_selected = true;
                }
                Key::ArrowUp => {
                    view.selected = (view.selected + count - 1) % count;
                    view.scroll_to_selected = true;
                }
                Key::Enter | Key::Tab => accept = true,
                Key::Escape => state.suggestions.dismiss(),
                _ => input.events.push(event),
            }
        }
    });
    accept && accept_completion(ctx, state)
}

/// Replaces the typed prefix with the highlighted suggestion. Returns whether the text changed.
pub(super) fn accept_completion(ctx: &egui::Context, state: &mut EditorState) -> bool {
    let Some(view) = state.suggestions.list.take() else {
        return false;
    };
    state.suggestions.dismiss();
    let Some(item) = view.completion.items.get(view.selected) else {
        return false;
    };
    let range = view.completion.replace;
    let name_end = range.start + item.label.chars().count();
    // A function gets its call parentheses and the caret between them, unless the name is
    // already followed by a call.
    let call = item.callable && state.source.chars().nth(range.end) != Some('(');
    let edit = Edit {
        range: range.clone(),
        replacement: if call {
            format!("{}()", item.label)
        } else {
            item.label.clone()
        },
        selection: {
            let caret = name_end + usize::from(call);
            caret..caret
        },
    };
    state.source = edit.apply(&state.source);
    cursor::place(ctx, state.id, edit.selection.start);
    true
}

/// Recomputes the suggestions after the frame's edits and draws the list under the caret.
/// Returns whether a row click changed the text.
pub(super) fn update_completion(
    ui: &mut Ui,
    state: &mut EditorState,
    look: &Appearance,
    code: &EditorFont,
    edited: bool,
) -> bool {
    refresh(ui.ctx(), state, edited);
    let (Some(view), Some(caret)) = (state.suggestions.list.as_mut(), state.placement.caret) else {
        return false;
    };
    let style = ListStyle::new(look, code);
    let clicked = draw_list(ui.ctx(), view, &style, caret, state.placement.text);
    view.scroll_to_selected = false;
    let Some(row) = clicked else {
        return false;
    };
    view.selected = row;
    accept_completion(ui.ctx(), state)
}

/// Works out which suggestions there are for the text and caret as they stand.
fn refresh(ctx: &egui::Context, state: &mut EditorState, edited: bool) {
    if !state.carets.extra.is_empty() {
        // Suggestions follow one caret.
        state.suggestions.dismiss();
        return;
    }
    let caret = cursor::bare_caret(ctx, state.id);
    let suggestions = &mut state.suggestions;
    if edited {
        suggestions.wanted = true;
    } else if caret != suggestions.last_caret && !suggestions.explicit {
        // The caret moved on its own (click, arrows): the suggestions no longer apply.
        suggestions.wanted = false;
    }
    suggestions.last_caret = caret;
    // Scrolled away: nothing to draw, and Enter or Tab must not take an invisible row.
    let usable = suggestions.wanted
        && !state.placement.caret_hidden()
        && ctx.memory(|memory| memory.has_focus(state.id));
    let explicit = suggestions.explicit;
    let next = caret.filter(|_| usable).and_then(|caret| {
        let analysis = state.analysis();
        completion::complete_with(&state.source, caret, explicit, &analysis.symbols)
    });
    match next {
        Some(next) => state.suggestions.replace(next),
        None => state.suggestions.list = None,
    }
}

/// The sizes and colours of the list's rows.
struct ListStyle<'a> {
    look: &'a Appearance,
    code: &'a EditorFont,
    scale: f32,
    row: Vec2,
}

impl<'a> ListStyle<'a> {
    fn new(look: &'a Appearance, code: &'a EditorFont) -> Self {
        let scale = code.chrome_scale();
        Self {
            look,
            code,
            scale,
            row: Vec2::new(COMPLETION_WIDTH, COMPLETION_ROW_HEIGHT) * scale,
        }
    }
}

/// Under the caret, or over it when the list would run out of the editor (onto the panel below)
/// and there is room above.
fn list_position(caret: Rect, visible: Option<Rect>, size: Vec2) -> Pos2 {
    let below = caret.bottom() + 4.0;
    let mut position = egui::pos2(caret.left(), below);
    if let Some(visible) = visible {
        let above = caret.top() - 4.0 - size.y;
        if below + size.y > visible.bottom() && above >= visible.top() {
            position.y = above;
        }
        position.x = position.x.min(visible.right() - size.x).max(visible.left());
    }
    position
}

/// Draws the list. Returns the row that was clicked.
fn draw_list(
    ctx: &egui::Context,
    view: &CompletionView,
    style: &ListStyle<'_>,
    caret: Rect,
    visible: Option<Rect>,
) -> Option<usize> {
    let height = view.completion.items.len().min(COMPLETION_ROWS) as f32 * style.row.y;
    // What the frame puts around the rows: its margin and border, both sides.
    let size = Vec2::new(style.row.x + 10.0, height + 10.0);
    let mut clicked = None;
    egui::Area::new(Id::unique("script-completion"))
        .order(egui::Order::Foreground)
        .fixed_pos(list_position(caret, visible, size))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(style.look.surface(SurfaceColor::PopupBackground))
                .stroke(Stroke::new(1.0, theme::separator()))
                .corner_radius(6.0)
                .inner_margin(Margin::same(4))
                .show(ui, |ui| {
                    ui.set_width(style.row.x);
                    egui::ScrollArea::vertical()
                        .min_scrolled_height(height)
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (index, item) in view.completion.items.iter().enumerate() {
                                let on = index == view.selected;
                                let response = draw_row(ui, item, on, style);
                                if on && view.scroll_to_selected {
                                    ui.scroll_to_rect(response.rect, None);
                                }
                                if response.clicked() {
                                    clicked = Some(index);
                                }
                            }
                        });
                });
        });
    clicked
}

/// One suggestion: its kind's letter, its name and what kind it is. `on` is the highlighted one.
fn draw_row(
    ui: &mut Ui,
    item: &completion::Item,
    on: bool,
    style: &ListStyle<'_>,
) -> egui::Response {
    let ListStyle {
        look, code, scale, ..
    } = style;
    let (rect, response) = ui.allocate_exact_size(style.row, Sense::click());
    let highlight = look.surface(SurfaceColor::PopupSelection);
    if on {
        ui.painter().rect_filled(rect, 4.0, highlight);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, theme::ink(14));
    }
    let (ink, dim) = if on {
        let strong = on_color(highlight);
        (strong, strong.gamma_multiply(0.8))
    } else {
        (
            look.role(SyntaxRole::Default),
            look.surface(SurfaceColor::LineNumber),
        )
    };
    let badge = Rect::from_center_size(
        egui::pos2(rect.min.x + 14.0, rect.center().y),
        Vec2::splat(16.0),
    );
    ui.painter()
        .rect_stroke(badge, 3.0, Stroke::new(1.0, dim), egui::StrokeKind::Inside);
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        item.kind.badge().to_ascii_uppercase(),
        code.at(ui.ctx(), 10.0 * scale),
        dim,
    );
    ui.painter().text(
        egui::pos2(rect.min.x + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        &item.label,
        code.at(ui.ctx(), 12.0 * scale),
        ink,
    );
    ui.painter().text(
        egui::pos2(rect.max.x - 8.0, rect.center().y),
        Align2::RIGHT_CENTER,
        item.kind.detail(),
        FontId::proportional(11.0),
        dim,
    );
    response
}
