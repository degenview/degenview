//! Going from a name to where it is declared or called, and Rename, over [`symbols`].
//!
//! The resolver is pure and its result is kept with the text's analysis; this is the egui side: the
//! keys and the ⌘-hover cue here, and the right-click menu, the list of calls and the rename box in
//! files of their own.
//!
//! [`symbols`]: super::symbols

mod call_list;
mod context_menu;
mod rename;

use super::page::Page;
use super::reveal::Flash;
use super::{EditorState, cursor, shortcut, theme};
use crate::pine_studio::editor::call_sites::{self, CallSite};
pub(super) use call_list::{call_list, call_list_keys};
pub(super) use context_menu::context_menu;
use eframe::egui::{self, Stroke, Ui, Vec2};
pub(super) use rename::rename_box;
use std::ops::Range;

#[derive(Default)]
pub(super) struct NavState {
    /// Where the context menu was opened.
    menu: Option<context_menu::Target>,
    pub(super) rename: Option<rename::RenameBox>,
    /// The lines a function is called on, listed after ⌘-clicking its declaration.
    calls: Option<call_list::CallList>,
}

impl EditorState {
    /// Selects `range`, focuses the editor and flashes the spot (which also scrolls to it).
    pub(super) fn go_to_range(&mut self, ctx: &egui::Context, range: Range<usize>) {
        self.carets.clear();
        self.nav.rename = None;
        cursor::select(ctx, self.id, range.start, range.end);
        ctx.memory_mut(|memory| memory.request_focus(self.id));
        self.reveal.flash = Some(Flash::at(range.start));
        ctx.request_repaint();
    }

    /// Jumps from the name at `index` to its declaration. Returns whether it had one.
    pub(super) fn go_to_definition(&mut self, ctx: &egui::Context, index: usize) -> bool {
        match self.analysis().symbols.definition_of(index) {
            Some(range) => {
                self.go_to_range(ctx, range);
                true
            }
            None => false,
        }
    }

    /// The function or method at `index`, with a row for each line that calls it and the function
    /// each call is in. `declaration_only`: only a click on its declaration counts (⌘-click, where a
    /// click on a call goes to the declaration instead); otherwise a call will do too (the menu).
    /// `None` when `index` is not on a function that is called.
    pub(super) fn call_sites_at(
        &mut self,
        index: usize,
        declaration_only: bool,
    ) -> Option<(String, Vec<CallSite>)> {
        let analysis = self.analysis();
        let table = &analysis.symbols;
        let name = table
            .name_at(index)
            .map(|(id, _)| table.symbol(id).name.clone())?;
        let calls = if declaration_only {
            table.calls_of(index)?
        } else {
            table.usages_of(index)?
        };
        let mut sites = call_sites::describe(&self.source, &calls);
        if sites.is_empty() {
            return None;
        }
        for site in &mut sites {
            site.context = table
                .enclosing_callable(site.range.start)
                .map(str::to_owned);
        }
        Some((name, sites))
    }

    /// "Find Usages": jumps to the one call of the function at `index`, or lists them at `at`.
    /// Returns whether there was a function with calls.
    pub(super) fn find_usages(
        &mut self,
        ctx: &egui::Context,
        index: usize,
        at: egui::Pos2,
    ) -> bool {
        match self.call_sites_at(index, false) {
            Some((name, sites)) => {
                self.open_call_list(ctx, at, name, sites);
                true
            }
            None => false,
        }
    }
}

/// F12 and F2 while the editor has the keyboard.
pub(super) fn keys(ctx: &egui::Context, state: &mut EditorState) {
    if !ctx.memory(|memory| memory.has_focus(state.id)) {
        return;
    }
    let (go, rename) = ctx.input_mut(|input| {
        (
            shortcut::GO_TO_DEFINITION.consume(input),
            shortcut::RENAME_SYMBOL.consume(input),
        )
    });
    let Some(caret) = cursor::caret(ctx, state.id) else {
        return;
    };
    if go {
        state.go_to_definition(ctx, caret);
    }
    if rename {
        state.begin_rename(caret);
    }
}

/// While ⌘ (Ctrl off the Mac) is held: underlines the name under the pointer if it has a
/// definition to jump to, and shows the hand.
pub(super) fn hover(ui: &Ui, state: &mut EditorState, response: &egui::Response, page: &Page) {
    if !ui.input(|input| input.modifiers.command) || !response.hovered() {
        return;
    }
    let Some(pointer) = ui.input(|input| input.pointer.hover_pos()) else {
        return;
    };
    let index = page.index_at(pointer);
    let analysis = state.analysis();
    let table = &analysis.symbols;
    let Some((_, range)) = table.name_at(index) else {
        return;
    };
    // A use has a declaration to jump to; a declaration may have calls to jump to.
    let has_calls = || table.calls_of(index).is_some_and(|calls| !calls.is_empty());
    if table.definition_of(index).is_none() && !has_calls() {
        return;
    }
    if let Some(rect) = page.span_rect(&range)
        && rect.expand2(Vec2::new(0.0, 1.0)).contains(pointer)
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            Stroke::new(1.0, theme::text_primary()),
        );
    }
}
