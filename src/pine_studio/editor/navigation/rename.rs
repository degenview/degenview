//! Rename: the box under the name, and the edit it makes.

use crate::i18n::tr;
use crate::pine_studio::editor::edit_ops::Edit;
use crate::pine_studio::editor::page::Page;
use crate::pine_studio::editor::symbols::{Kind, SymbolId};
use crate::pine_studio::editor::{EditorState, apply_undoable, cursor, text_hash};
use crate::ui::{editor_appearance, kit, theme};
use eframe::egui::{self, Id, Key, Margin, Modifiers, Rect, RichText, Stroke, text::CCursor};

const RENAME_ID: &str = "script-rename-field";

/// The box a name is being changed in.
pub(in crate::pine_studio::editor) struct RenameBox {
    symbol: SymbolId,
    kind: Kind,
    original: String,
    /// Where the name starts (where the box hangs from) and where the caret was.
    at: usize,
    /// Where the box hangs, set while the text is laid out.
    anchor: Option<Rect>,
    caret: usize,
    text: String,
    /// The text the box was opened on; any other text cancels it.
    source_hash: u64,
    error: Option<String>,
    checked: Option<String>,
    needs_focus: bool,
    /// The box has been drawn once. An area's first frame only measures it and takes no focus.
    shown: bool,
    had_focus: bool,
}

impl RenameBox {
    /// Hangs the box under the name, where `page` has it this frame.
    pub(in crate::pine_studio::editor) fn hang(&mut self, page: &Page) {
        self.anchor = Some(page.caret_rect(CCursor::new(self.at)));
    }
}

impl EditorState {
    /// Opens the rename box on the name at `index`. Returns whether there was a name.
    pub(in crate::pine_studio::editor) fn begin_rename(&mut self, index: usize) -> bool {
        let analysis = self.analysis();
        let table = &analysis.symbols;
        let Some((id, range)) = table.name_at(index) else {
            return false;
        };
        let symbol = table.symbol(id);
        self.nav.rename = Some(RenameBox {
            symbol: id,
            kind: symbol.kind,
            original: symbol.name.clone(),
            at: range.start,
            anchor: None,
            caret: index,
            text: symbol.name.clone(),
            source_hash: text_hash(&self.source),
            error: None,
            checked: None,
            needs_focus: true,
            shown: false,
            had_focus: false,
        });
        true
    }

    #[cfg(test)]
    pub fn rename_error(&self) -> Option<String> {
        self.nav
            .rename
            .as_ref()
            .and_then(|rename| rename.error.clone())
    }

    #[cfg(test)]
    pub fn rename_open(&self) -> bool {
        self.nav.rename.is_some()
    }

    /// Writes `text` in the rename box.
    #[cfg(test)]
    pub fn rename_text(&mut self, text: &str) {
        if let Some(rename) = self.nav.rename.as_mut() {
            rename.text = text.to_owned();
        }
    }
}

/// The rename box, under the name being renamed. Returns whether the text changed.
pub(in crate::pine_studio::editor) fn rename_box(
    ctx: &egui::Context,
    state: &mut EditorState,
) -> bool {
    let Some(mut rename) = state.nav.rename.take() else {
        return false;
    };
    if rename.source_hash != text_hash(&state.source) {
        return false;
    }
    let Some(anchor) = rename.anchor else {
        state.nav.rename = Some(rename);
        ctx.request_repaint();
        return false;
    };
    if rename.checked.as_deref() != Some(rename.text.as_str()) {
        rename.error = if rename.text == rename.original {
            None
        } else {
            state
                .analysis()
                .symbols
                .rename(&state.source, rename.symbol, &rename.text)
                .err()
                .map(|why| why.message())
        };
        rename.checked = Some(rename.text.clone());
    }
    let field = Id::unique(RENAME_ID);
    if rename.needs_focus && rename.shown {
        cursor::select(ctx, field, 0, rename.text.chars().count());
        ctx.memory_mut(|memory| memory.request_focus(field));
        rename.needs_focus = false;
    }
    let mut accept = false;
    let mut cancel = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
    egui::Area::new(Id::unique("script-rename"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::pos2(anchor.left(), anchor.bottom() + 4.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme::chrome())
                .stroke(Stroke::new(1.0, theme::separator()))
                .corner_radius(6.0)
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(240.0);
                    ui.label(
                        RichText::new(rename_title(rename.kind, &rename.original))
                            .size(11.0)
                            .color(theme::text_secondary()),
                    );
                    let output = kit::TextEdit::singleline(&mut rename.text)
                        .id(field)
                        .font(editor_appearance::editor_font().code(ctx))
                        .desired_width(f32::INFINITY)
                        .show(ui);
                    let response = output.response;
                    rename.had_focus |= response.has_focus();
                    if response.lost_focus() {
                        let entered = ui.input(|input| input.key_pressed(Key::Enter));
                        if entered {
                            accept = true;
                        } else if rename.had_focus {
                            cancel = true;
                        }
                    }
                    if let Some(error) = &rename.error {
                        ui.label(
                            RichText::new(error)
                                .size(11.0)
                                .color(theme::syntax::string()),
                        );
                    }
                });
        });
    if !rename.shown {
        rename.shown = true;
        ctx.request_repaint();
    }
    if accept && rename.error.is_none() {
        return finish(ctx, state, &rename);
    }
    if accept {
        // Enter on a name that cannot be used: stay open, and keep the keyboard.
        ctx.memory_mut(|memory| memory.request_focus(field));
        state.nav.rename = Some(rename);
        return false;
    }
    if !cancel {
        state.nav.rename = Some(rename);
    } else {
        ctx.memory_mut(|memory| memory.request_focus(state.id));
    }
    false
}

/// The rename box's heading. One message per kind of name, so a language can word each one whole.
fn rename_title(kind: Kind, name: &str) -> String {
    match kind {
        Kind::Variable => tr!("Rename variable {name}", name = name),
        Kind::Parameter => tr!("Rename parameter {name}", name = name),
        Kind::LoopVariable => tr!("Rename loop variable {name}", name = name),
        Kind::Function => tr!("Rename function {name}", name = name),
        Kind::Method => tr!("Rename method {name}", name = name),
        Kind::Type => tr!("Rename type {name}", name = name),
        Kind::Enum => tr!("Rename enum {name}", name = name),
        Kind::ImportAlias => tr!("Rename import alias {name}", name = name),
    }
}

/// Renames, as one undo step, and puts the caret back on the name it was on.
fn finish(ctx: &egui::Context, state: &mut EditorState, rename: &RenameBox) -> bool {
    ctx.memory_mut(|memory| memory.request_focus(state.id));
    if rename.text == rename.original {
        return false;
    }
    let analysis = state.analysis();
    let Ok(edits) = analysis
        .symbols
        .rename(&state.source, rename.symbol, &rename.text)
    else {
        return false;
    };
    let mut chars: Vec<char> = state.source.chars().collect();
    for (range, text) in edits.iter().rev() {
        chars.splice(range.clone(), text.chars());
    }
    // The caret keeps its place in the name, and moves with every change before it.
    let mut shift = 0isize;
    let mut inside = None;
    for (range, text) in &edits {
        let length = text.chars().count();
        if range.end <= rename.caret {
            shift += length as isize - (range.end - range.start) as isize;
        } else {
            if range.start < rename.caret {
                let offset = (rename.caret - range.start).min(length);
                inside = Some(range.start as isize + shift + offset as isize);
            }
            break;
        }
    }
    let caret = inside.unwrap_or(rename.caret as isize + shift).max(0) as usize;
    let edit = Edit {
        range: 0..state.source.chars().count(),
        replacement: chars.into_iter().collect(),
        selection: caret..caret,
    };
    apply_undoable(ctx, state, &edit);
    state.carets.clear();
    true
}
