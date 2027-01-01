//! The text field's own cursor. egui keeps it under the field's id, outside the editor's state, so
//! reading it and putting it somewhere go through here.

use eframe::egui::{
    Context, Id,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
};
use std::ops::Range;

/// The cursor the field holds; none yet in a field nobody has clicked into.
pub(super) fn stored(ctx: &Context, id: Id) -> Option<CCursorRange> {
    TextEditState::load(ctx, id)?.cursor.char_range()
}

/// The character the caret is before: the moving end of a selection.
pub(super) fn caret(ctx: &Context, id: Id) -> Option<usize> {
    stored(ctx, id).map(|range| range.primary.index.0)
}

/// The caret while nothing is selected.
pub(super) fn bare_caret(ctx: &Context, id: Id) -> Option<usize> {
    stored(ctx, id)
        .filter(|range| range.primary == range.secondary)
        .map(|range| range.primary.index.0)
}

/// The selection as an ordered range of characters; a bare caret is an empty range.
pub(super) fn selection(ctx: &Context, id: Id) -> Range<usize> {
    stored(ctx, id).map_or(0..0, |range| {
        let (a, b) = (range.primary.index.0, range.secondary.index.0);
        a.min(b)..a.max(b)
    })
}

pub(super) fn has_selection(ctx: &Context, id: Id) -> bool {
    stored(ctx, id).is_some_and(|range| range.primary != range.secondary)
}

pub(super) fn set(ctx: &Context, id: Id, cursor: CCursorRange) {
    let mut field = TextEditState::load(ctx, id).unwrap_or_default();
    field.cursor.set_char_range(Some(cursor));
    field.store(ctx, id);
}

/// Selects from `anchor` to `head`, where the caret goes.
pub(super) fn select(ctx: &Context, id: Id, anchor: usize, head: usize) {
    set(
        ctx,
        id,
        CCursorRange::two(CCursor::new(anchor), CCursor::new(head)),
    );
}

/// Puts a bare caret before character `index`.
pub(super) fn place(ctx: &Context, id: Id, index: usize) {
    select(ctx, id, index, index);
}
