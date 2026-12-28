//! User Pine scripts are files, not rows, so they reach sync through a small sink the app
//! implements over its `ScriptStore` (`host::sync::scripts`). The sink is the only place that
//! touches script files; the apply and scan logic (`sync::engine::scripts`) stays testable with an
//! in-memory fake.
//!
//! Drafts and revisions never sync. Scripts the user never changed from the bundled examples are
//! never uploaded either, or every Mac would upload its own copy of the same nine examples.

use super::project::{Projected, ScriptSnapshot};
use crate::model::pine::script::{ScriptLanguage, ScriptType};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A script found by name, for deciding whether an incoming script may replace it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedScript {
    pub id: String,
    /// Still exactly the bundled example it was seeded as.
    pub pristine_demo: bool,
}

pub trait ScriptSink {
    /// Every script that syncs: all of them except unmodified bundled examples.
    fn all(&mut self) -> Result<Vec<ScriptSnapshot>, String>;
    fn get(&mut self, id: &str) -> Result<Option<ScriptSnapshot>, String>;
    /// A script with this name, ignoring case.
    fn find_by_name(&mut self, name: &str) -> Result<Option<NamedScript>, String>;
    /// Text the user has typed but not saved. Sync never overwrites it.
    fn has_unsaved_work(&mut self, id: &str) -> bool;
    fn adopt(
        &mut self,
        id: &str,
        name: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<(), String>;
    fn update(
        &mut self,
        id: &str,
        name: &str,
        source: &str,
        favorite: bool,
        language: ScriptLanguage,
        script_type: ScriptType,
    ) -> Result<(), String>;
    /// Moves the script to the Trash.
    fn delete(&mut self, id: &str) -> Result<(), String>;
}

/// The scripts as the sync thread may send them, refreshed by the scanner on the app thread.
pub type ScriptCache = Arc<Mutex<HashMap<String, Projected>>>;

/// For builds without a script library (tests, other platforms).
pub struct NoScripts;

impl ScriptSink for NoScripts {
    fn all(&mut self) -> Result<Vec<ScriptSnapshot>, String> {
        Ok(Vec::new())
    }
    fn get(&mut self, _: &str) -> Result<Option<ScriptSnapshot>, String> {
        Ok(None)
    }
    fn find_by_name(&mut self, _: &str) -> Result<Option<NamedScript>, String> {
        Ok(None)
    }
    fn has_unsaved_work(&mut self, _: &str) -> bool {
        false
    }
    fn adopt(
        &mut self,
        _: &str,
        _: &str,
        _: &str,
        _: bool,
        _: ScriptLanguage,
        _: ScriptType,
    ) -> Result<(), String> {
        Err("no script library".into())
    }
    fn update(
        &mut self,
        _: &str,
        _: &str,
        _: &str,
        _: bool,
        _: ScriptLanguage,
        _: ScriptType,
    ) -> Result<(), String> {
        Err("no script library".into())
    }
    fn delete(&mut self, _: &str) -> Result<(), String> {
        Err("no script library".into())
    }
}
