//! What the editor works out from its text alone: the roles that colour it, the names in it and
//! the constant colours. All three are made together, once per text, and shared by everything that
//! draws or looks something up.

use super::color_sites::{self, ColorMap};
use super::symbols::{self, SymbolTable};
use super::syntax::{self, Span};
use super::{EditorState, text_hash};
use std::sync::Arc;

pub(super) struct Analysis {
    /// Hash of the text this is of.
    key: u64,
    pub(super) spans: Vec<Span>,
    pub(super) symbols: SymbolTable,
    pub(super) colors: ColorMap,
}

impl Analysis {
    /// Analyses `text`, whose hash is `key`.
    pub(super) fn of(text: &str, key: u64) -> Self {
        let symbols = symbols::analyze(text);
        Self {
            key,
            spans: syntax::classify(text, Some(&symbols)),
            symbols,
            colors: color_sites::map(text),
        }
    }

    /// Whether this is the analysis of the text with the hash `key`.
    pub(super) fn is_of(&self, key: u64) -> bool {
        self.key == key
    }
}

impl EditorState {
    /// The analysis of the text as it stands.
    pub(super) fn analysis(&mut self) -> Arc<Analysis> {
        let key = text_hash(&self.source);
        if let Some(analysis) = self.analysis.as_ref().filter(|done| done.is_of(key)) {
            return Arc::clone(analysis);
        }
        let analysis = Arc::new(Analysis::of(&self.source, key));
        self.analysis = Some(Arc::clone(&analysis));
        analysis
    }

    /// Keeps an analysis made while the field laid out typed text, if it is of the text that
    /// resulted: the field may have laid out a half-applied edit.
    pub(super) fn keep_analysis(&mut self, analysis: Arc<Analysis>) {
        if analysis.is_of(text_hash(&self.source)) {
            self.analysis = Some(analysis);
        }
    }
}
