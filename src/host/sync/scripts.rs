//! The sync sink over the app's script files: what `sync::record::scripts` asks of the library,
//! answered from the `ScriptStore`.

use crate::model::pine::script::LocalScript;
use crate::model::pine::script_name;
use crate::pine_studio::library::demo::BUNDLED;
use crate::store::scripts::{ScriptStore, ScriptStoreError, with_trailing_newline};
use crate::sync::record::project::ScriptSnapshot;
use crate::sync::record::scripts::{NamedScript, ScriptSink, ScriptSinkError};
use std::collections::HashSet;

/// The real sink over the app's `ScriptStore`. `unsaved` holds the ids with unsaved editor text
/// or a pending draft, supplied by the Pine Studio.
pub struct StoreScriptSink<'a> {
    pub store: &'a mut ScriptStore,
    pub unsaved: HashSet<String>,
}

fn snapshot(script: &LocalScript) -> ScriptSnapshot {
    ScriptSnapshot {
        id: script.id.clone(),
        name: script.name.clone(),
        source: script.source.clone(),
        is_favorite: script.is_favorite,
    }
}

fn is_pristine_demo(name: &str, source: &str) -> bool {
    BUNDLED.iter().any(|demo| {
        demo.name.eq_ignore_ascii_case(name)
            && with_trailing_newline(demo.source) == with_trailing_newline(source)
    })
}

impl From<ScriptStoreError> for ScriptSinkError {
    fn from(error: ScriptStoreError) -> Self {
        Self::Library(Box::new(error))
    }
}

impl ScriptSink for StoreScriptSink<'_> {
    fn all(&mut self) -> Result<Vec<ScriptSnapshot>, ScriptSinkError> {
        let scripts = self.store.all_scripts()?;
        Ok(scripts
            .iter()
            .filter(|script| !is_pristine_demo(&script.name, &script.source))
            .map(snapshot)
            .collect())
    }

    fn get(&mut self, id: &str) -> Result<Option<ScriptSnapshot>, ScriptSinkError> {
        Ok(self.store.script(id)?.as_ref().map(snapshot))
    }

    fn find_by_name(&mut self, name: &str) -> Result<Option<NamedScript>, ScriptSinkError> {
        let scripts = self.store.all_scripts()?;
        // As the store would name it.
        let stored = script_name::portable(name).unwrap_or_default();
        Ok(scripts
            .iter()
            .find(|script| {
                script.name.eq_ignore_ascii_case(name.trim())
                    || script.name.eq_ignore_ascii_case(&stored)
            })
            .map(|script| NamedScript {
                id: script.id.clone(),
                pristine_demo: is_pristine_demo(&script.name, &script.source),
            }))
    }

    fn has_unsaved_work(&mut self, id: &str) -> bool {
        self.unsaved.contains(id) || self.store.draft(id).ok().flatten().is_some()
    }

    fn adopt(
        &mut self,
        id: &str,
        name: &str,
        source: &str,
        favorite: bool,
    ) -> Result<(), ScriptSinkError> {
        self.store.adopt(id, name, source, favorite)?;
        Ok(())
    }

    fn update(
        &mut self,
        id: &str,
        name: &str,
        source: &str,
        favorite: bool,
    ) -> Result<(), ScriptSinkError> {
        self.store.update_from_remote(id, name, source, favorite)?;
        Ok(())
    }

    fn delete(&mut self, id: &str) -> Result<(), ScriptSinkError> {
        self.store.delete(id)?;
        Ok(())
    }
}
