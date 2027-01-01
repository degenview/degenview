//! The values of a stopped script's variables: after the line it is at, and over a name the pointer
//! is on.

use super::Scene;
use super::over::tooltip_at;
use crate::pine_studio::editor::EditorState;
use crate::ui::theme;
use eframe::egui::{Align2, Response, Ui, Vec2, pos2};
use std::collections::HashMap;
use std::ops::Range;

/// The value of the name under the pointer.
pub(super) fn hovered(ui: &Ui, state: &EditorState, scene: &Scene<'_>, response: &Response) {
    let values = &state.marks.debug.values;
    if values.is_empty() || !response.hovered() {
        return;
    }
    let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    let Some(word) = word_at(&state.source, scene.page.index_at(pointer)) else {
        return;
    };
    if let Some((value, type_name)) = values.get(&word.text)
        && let Some(anchor) = scene.page.span_rect(&word.range)
        && anchor.expand2(Vec2::new(0.0, 1.0)).contains(pointer)
    {
        let text = format!("{} = {value}  ({type_name})", word.text);
        tooltip_at(response, anchor, text);
    }
}

/// The values of the stopped line's names, after its text.
pub(super) fn inline(ui: &Ui, state: &EditorState, scene: &Scene<'_>) {
    let marks = &state.marks.debug;
    let Some(stop) = marks.stop else {
        return;
    };
    let line = stop.line.saturating_sub(1);
    let page = scene.page;
    let (Some(row), Some(text)) = (
        page.galley.rows.get(line),
        state.source.split('\n').nth(line),
    ) else {
        return;
    };
    let values = inline_values(text, &marks.values);
    if values.is_empty() {
        return;
    }
    ui.painter().text(
        pos2(
            page.origin.x + row.pos.x + row.row.size.x + 3.0 * page.char_width,
            page.origin.y + row.pos.y + row.row.size.y / 2.0,
        ),
        Align2::LEFT_CENTER,
        values,
        scene.code.at(ui.ctx(), scene.code.size - 1.5),
        theme::text_tertiary(),
    );
}

/// An identifier in the text, with its place as character offsets.
struct Word {
    text: String,
    range: Range<usize>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The identifier the character at `index` is part of (or ends), if any.
fn word_at(source: &str, index: usize) -> Option<Word> {
    let chars: Vec<char> = source.chars().collect();
    let at = if chars.get(index).is_some_and(|c| is_word(*c)) {
        index
    } else if index > 0 && chars.get(index - 1).is_some_and(|c| is_word(*c)) {
        index - 1
    } else {
        return None;
    };
    let mut start = at;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = at + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    let text: String = chars[start..end].iter().collect();
    // A number, or the field of a dotted name, is not a variable.
    if text.chars().next().is_some_and(|c| c.is_ascii_digit())
        || (start > 0 && chars[start - 1] == '.')
    {
        return None;
    }
    Some(Word {
        text,
        range: start..end,
    })
}

/// `name = value` for each distinct variable named on the line, in order of appearance.
fn inline_values(line: &str, values: &HashMap<String, (String, String)>) -> String {
    let code = line.split("//").next().unwrap_or(line);
    let mut seen: Vec<&str> = Vec::new();
    let mut parts = Vec::new();
    let mut start: Option<usize> = None;
    for (offset, c) in code
        .char_indices()
        .chain(std::iter::once((code.len(), ' ')))
    {
        match (start, is_word(c)) {
            (None, true) => start = Some(offset),
            (Some(begin), false) => {
                let word = &code[begin..offset];
                let field = code[..begin].ends_with('.');
                if !field
                    && !seen.contains(&word)
                    && let Some((value, _)) = values.get(word)
                {
                    seen.push(word);
                    parts.push(format!("{word} = {value}"));
                }
                start = None;
            }
            _ => {}
        }
    }
    parts.join("   ")
}
