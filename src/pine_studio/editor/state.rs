//! What the editor keeps between frames: the text against the saved text, the compile and draft
//! timers, notices, the marks a debugger or profiler sets, and where the caret and view are.

use super::diff::DiffSnapshot;
use super::find::FindState;
use super::reveal::{Flash, Reveal};
use super::{
    COMPILE_DELAY, DRAFT_DELAY, EditorState, carets, completion_view, cursor, diff, gutter,
    menu_state, navigation, swatches, text_hash,
};
use crate::model::pine::script::CompileStatus;
use crate::pine_studio::debug::marks::DebugMarks;
use crate::pine_studio::profiler::marks::ProfileColumn;
use degenview_pine::syntax::token::Diagnostic;
use eframe::egui::{self, Id, Rect};
use std::sync::Arc;
use std::time::Instant;

/// The script as it was last saved, and how the text in the editor differs from it.
pub(super) struct Saved {
    text: String,
    /// `diff::text_key` of `text`.
    key: u64,
    /// The comparison, kept while neither text has changed.
    diff: Option<((u64, u64), Arc<DiffSnapshot>)>,
}

impl Saved {
    fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            key: diff::text_key(text),
            diff: None,
        }
    }

    /// Measures against `text` from now on.
    fn set(&mut self, text: &str) {
        self.text = text.to_owned();
        self.key = diff::text_key(text);
    }

    fn compare(&mut self, source: &str) -> Arc<DiffSnapshot> {
        let key = (text_hash(source), self.key);
        if let Some((cached, snapshot)) = &self.diff
            && *cached == key
        {
            return Arc::clone(snapshot);
        }
        let snapshot = Arc::new(DiffSnapshot::compute(&self.text, source));
        self.diff = Some((key, Arc::clone(&snapshot)));
        snapshot
    }
}

/// Where the last frame drew the text and the caret, for the panels that hang from them.
#[derive(Default)]
pub(super) struct Placement {
    /// The part of the text area on screen, which the suggestion list and the signature panel stay
    /// inside.
    pub(super) text: Option<Rect>,
    pub(super) caret: Option<Rect>,
    /// The caret position last scrolled to, so only a caret move scrolls (not a mouse wheel).
    pub(super) caret_index: Option<usize>,
    /// How far down the text the editor was scrolled.
    #[cfg(test)]
    pub(super) scroll_y: f32,
}

impl Placement {
    /// The caret is scrolled out of the text area. The suggestion list and the signature panel are
    /// areas of their own, which the editor's clip does not reach, so they hide instead of drawing
    /// over whatever sits next to the editor.
    pub(super) fn caret_hidden(&self) -> bool {
        self.text
            .zip(self.caret)
            .is_some_and(|(text, caret)| !text.intersects(caret))
    }
}

/// What the debugger and the profiler show in the editor, set by the host each frame.
#[derive(Default)]
pub(super) struct HostMarks {
    pub(super) debug: DebugMarks,
    /// The profiler's column, while the profiler is on.
    pub(super) profile: Option<ProfileColumn>,
}

impl EditorState {
    pub fn new(script_id: &str, source: &str, saved_source: &str) -> Self {
        Self {
            id: Id::unique(("script-editor", script_id)),
            source: source.to_owned(),
            saved: Saved::new(saved_source),
            analysis: None,
            diagnostics: Vec::new(),
            runtime_problems: Vec::new(),
            status: CompileStatus::NotCompiled,
            sample: false,
            last_edit: None,
            compile_requested: None,
            find: FindState::default(),
            suggestions: completion_view::Suggestions::default(),
            reveal: Reveal::default(),
            placement: Placement::default(),
            marks: HostMarks::default(),
            gutter: gutter::GutterState::default(),
            carets: carets::CaretState::default(),
            nav: navigation::NavState::default(),
            menus: menu_state::EditMenus::default(),
            notice: None,
            swatches: swatches::SwatchState::default(),
        }
    }

    /// The text field's id, for whatever hands the keyboard back to it.
    pub(in crate::pine_studio) fn focus_id(&self) -> Id {
        self.id
    }

    pub fn is_dirty(&self) -> bool {
        self.source != self.saved.text
    }

    /// Says something in the status strip for a few seconds.
    pub fn set_notice(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
    }

    /// The status strip's note while it is still fresh.
    #[cfg(test)]
    pub fn notice(&self) -> Option<&str> {
        self.notice
            .as_ref()
            .filter(|(_, at)| at.elapsed() < crate::pine_studio::library::external::NOTICE_FOR)
            .map(|(text, _)| text.as_str())
    }

    /// Shows `text` as if it had been typed, for an edit made from outside (the MCP server). The
    /// caller has already written it where it belongs, so no draft write is pending; with `saved`
    /// the text is also the new saved source. Anything tied to the old text's positions (a pending
    /// jump, a suggestion list, a find selection) is dropped.
    pub fn replace_source(&mut self, text: &str, saved: bool) {
        self.source = text.to_owned();
        if saved {
            self.saved.set(text);
        }
        self.last_edit = None;
        self.reveal.drop_positions();
        self.suggestions.dismiss();
        self.carets.clear();
        self.nav.rename = None;
        self.swatches.open = None;
    }

    /// The file now holds `text` (someone else wrote it) and the person chose to keep what they
    /// typed over it: the typing stays, and `text` becomes what the editor measures changes against
    /// and what a save is checked against, so a save overwrites it on purpose.
    pub fn rebase_saved(&mut self, text: &str) {
        self.saved.set(text);
    }

    pub fn mark_saved(&mut self) {
        self.saved.set(&self.source);
        self.last_edit = None;
    }

    /// What differs from the saved script, computed once per change of either text (never while
    /// painting) and shared by the gutter, the status chip, the preview and the revert.
    pub fn changes(&mut self) -> Arc<DiffSnapshot> {
        self.saved.compare(&self.source)
    }

    pub fn saved_source(&self) -> &str {
        &self.saved.text
    }

    /// The pending draft, once typing has paused for `DRAFT_DELAY`.
    pub fn take_draft_due(&mut self, now: Instant) -> bool {
        match self.last_edit {
            Some(at) if now.duration_since(at) >= DRAFT_DELAY => {
                self.last_edit = None;
                self.is_dirty()
            }
            _ => false,
        }
    }

    pub fn has_pending_draft(&self) -> bool {
        self.last_edit.is_some()
    }

    /// Lets go of the keyboard, so a sheet drawn over the editor does not have its keys typed here.
    pub fn surrender_focus(&self, ctx: &egui::Context) {
        ctx.memory_mut(|memory| memory.surrender_focus(self.id));
    }

    /// Notes that the text changed and `diagnostics` no longer match it.
    pub fn request_compile(&mut self) {
        self.compile_requested = Some(Instant::now());
    }

    /// Whether the text has changed since it was last compiled.
    pub fn compile_pending(&self) -> bool {
        self.compile_requested.is_some()
    }

    /// Whether typing has paused for `COMPILE_DELAY` since the text last changed.
    pub fn compile_due(&self, now: Instant) -> bool {
        self.compile_requested
            .is_some_and(|at| now.duration_since(at) >= COMPILE_DELAY)
    }

    /// Records that `diagnostics` and `status` now describe `source`.
    pub fn compiled(&mut self) {
        self.compile_requested = None;
    }

    /// Moves the caret to `offset` (UTF-16 units) and flashes the spot, next frame. An offset past
    /// the end of the text lands at the end.
    pub fn reveal_offset(&mut self, offset: usize) {
        self.reveal.jump_to = Some(offset);
    }

    /// The runtime failures being shown with the compile diagnostics.
    #[cfg(test)]
    pub fn runtime_problems(&self) -> &[Diagnostic] {
        &self.runtime_problems
    }

    /// Hands the editor the runtime failures of the script to draw and count this frame.
    pub fn set_runtime_problems(&mut self, problems: Vec<Diagnostic>) {
        self.runtime_problems = problems;
    }

    /// Hands the editor the debugger's marks to draw this frame.
    pub fn set_debug_marks(&mut self, marks: DebugMarks) {
        self.marks.debug = marks;
    }

    /// Shows the profiler's column (or removes it) this frame.
    pub fn set_profile_column(&mut self, column: Option<ProfileColumn>) {
        if column.is_none() {
            self.gutter.profile_hover = None;
        }
        self.marks.profile = column;
    }

    /// The one-based line the caret is on, once the editor has shown the text.
    pub fn caret_line(&self) -> Option<usize> {
        let index = self.placement.caret_index?;
        Some(
            1 + self
                .source
                .chars()
                .take(index)
                .filter(|c| *c == '\n')
                .count(),
        )
    }

    /// Scrolls to a one-based line and flashes all of it, next frame.
    pub fn show_line(&mut self, line: usize) {
        let line = line.max(1);
        let start: usize = self
            .source
            .split_inclusive('\n')
            .take(line - 1)
            .map(|text| text.chars().count())
            .sum();
        self.reveal.line = Some(line - 1);
        self.reveal.flash = Some(Flash::line(start));
    }

    /// Brings a one-based line into view next frame, centred, unless it is already well inside the
    /// editor. Used when the debugger stops.
    pub fn reveal_stop_line(&mut self, line: usize) {
        self.reveal.stop = Some(line.max(1) - 1);
    }

    /// How far down the text the editor was scrolled when last drawn.
    #[cfg(test)]
    pub fn scroll_y(&self) -> f32 {
        self.placement.scroll_y
    }

    /// The offset the caret is waiting to be moved to.
    #[cfg(test)]
    pub fn pending_jump(&self) -> Option<usize> {
        self.reveal.jump_to
    }

    /// Marks the editor as a sample: everything of the editor, minus the colour picker, since there
    /// is no script behind it.
    pub fn sampled(mut self) -> Self {
        self.sample = true;
        self
    }

    /// Puts the caret before character `index` without taking focus, for an editor shown as a
    /// sample.
    pub fn place_caret(&self, ctx: &egui::Context, index: usize) {
        cursor::place(ctx, self.id, index);
    }

    /// Moves the caret to a diagnostic's start and flashes it, next frame.
    pub fn reveal(&mut self, diagnostic: &Diagnostic) {
        self.reveal.jump_to = Some(diagnostic.range.start.offset);
    }
}
