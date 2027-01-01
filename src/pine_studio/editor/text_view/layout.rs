//! Laying the text out as it is typed. The field asks for a layout several times a frame, before
//! and after each edit it makes, and the text is analysed once for all of them.

use crate::model::editor_theme::SyntaxRole;
use crate::pine_studio::editor::analysis::Analysis;
use crate::pine_studio::editor::{syntax, text_hash};
use crate::ui::editor_appearance::Appearance;
use eframe::egui::{FontId, Galley, Ui};
use std::sync::Arc;

pub(super) struct TextLayout<'a> {
    pub(super) font: FontId,
    line_height: Option<f32>,
    /// The room opened in front of each colour for its swatch.
    gap: f32,
    look: &'a Appearance,
    /// Of the text as the frame found it.
    start: Arc<Analysis>,
    /// Of the last text laid out that was not that one.
    typed: Option<Arc<Analysis>>,
    /// Of the text laid out last, which is the one on screen.
    shown: Arc<Analysis>,
}

impl<'a> TextLayout<'a> {
    pub(super) fn new(
        start: Arc<Analysis>,
        font: FontId,
        line_height: Option<f32>,
        gap: f32,
        look: &'a Appearance,
    ) -> Self {
        Self {
            font,
            line_height,
            gap,
            look,
            shown: Arc::clone(&start),
            start,
            typed: None,
        }
    }

    pub(super) fn lay_out(&mut self, ui: &Ui, text: &str) -> Arc<Galley> {
        self.shown = self.analysis_of(text);
        let mut job = syntax::layout_job_with_gaps(
            text,
            &self.shown.spans,
            self.font.clone(),
            self.line_height,
            self.look,
            self.look.role(SyntaxRole::Default),
            syntax::Gaps {
                at: &self.shown.colors.bytes,
                width: self.gap,
            },
        );
        job.wrap.max_width = f32::INFINITY;
        ui.fonts_mut(|fonts| fonts.layout_job(job))
    }

    fn analysis_of(&mut self, text: &str) -> Arc<Analysis> {
        let key = text_hash(text);
        if self.start.is_of(key) {
            return Arc::clone(&self.start);
        }
        if let Some(typed) = self.typed.as_ref().filter(|typed| typed.is_of(key)) {
            return Arc::clone(typed);
        }
        let typed = Arc::new(Analysis::of(text, key));
        self.typed = Some(Arc::clone(&typed));
        typed
    }

    /// The analysis of the text on screen, and the one of what was typed this frame, if anything.
    pub(super) fn finish(self) -> (Arc<Analysis>, Option<Arc<Analysis>>) {
        (self.shown, self.typed)
    }
}
