//! The script a screen runs: found by its id, compiled once, and checked for what a screen can use.

use crate::model::pine::bundled;
use crate::model::screener::Columns;
use crate::pine::compiler::program::{CompiledProgram, ScriptType};
use crate::pine::runtime::execution::compile_runnable;
use crate::pine::syntax::token::Limits;
use crate::store::scripts::ScriptStore;
use crate::store::scripts::registry::LibraryRegistry;
use std::sync::Arc;

/// Why a script cannot be screened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// The script is gone: deleted, or saved on another Mac.
    Missing,
    /// It does not compile; the first error's words.
    Compile(String),
    /// A strategy places orders: nothing to screen.
    Strategy,
    /// A library exports code and draws nothing.
    Library,
    /// It shows no plot and no alert condition.
    NoOutput,
}

/// A compiled script and what it offers.
#[derive(Clone, Debug)]
pub struct Loaded {
    pub id: String,
    pub name: String,
    pub program: Arc<CompiledProgram>,
    pub columns: Columns,
}

/// The script `id` names (`builtin:…` or a saved script's id), compiled. Blocks: reads the library
/// and compiles.
pub fn load(id: &str) -> Result<Loaded, Refusal> {
    let (name, source) = match id.strip_prefix(bundled::SCRIPT_ID_PREFIX) {
        Some(bundled_id) => {
            let indicator = bundled::find(bundled_id).ok_or(Refusal::Missing)?;
            (
                indicator.name.text().to_owned(),
                indicator.source.to_owned(),
            )
        }
        None => {
            let mut store = ScriptStore::default_location().ok_or(Refusal::Missing)?;
            // Publishes the libraries a script may import.
            store.all_scripts().map_err(|_| Refusal::Missing)?;
            let script = store
                .script(id)
                .map_err(|_| Refusal::Missing)?
                .ok_or(Refusal::Missing)?;
            (script.name, script.source)
        }
    };
    let program = compile_runnable(&source, Limits::default(), &LibraryRegistry)
        .map_err(|error| Refusal::Compile(error.message))?;
    match program.declaration.script_type {
        ScriptType::Strategy => return Err(Refusal::Strategy),
        ScriptType::Library => return Err(Refusal::Library),
        ScriptType::Indicator => {}
    }
    let columns = Columns::of(&program.output_sites);
    if columns.is_empty() {
        return Err(Refusal::NoOutput);
    }
    Ok(Loaded {
        id: id.to_owned(),
        name,
        program: Arc::new(program),
        columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bundled_indicator_loads_with_its_columns() {
        let loaded = load("builtin:rsi").expect("rsi screens");
        assert!(!loaded.columns.plots.is_empty());
    }

    #[test]
    fn a_missing_script_is_missing() {
        assert_eq!(
            load("builtin:no-such-indicator").unwrap_err(),
            Refusal::Missing
        );
    }
}
