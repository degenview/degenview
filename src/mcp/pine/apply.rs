//! Applying a saved script to a chart, and changing an applied script's inputs.

use super::inputs::{InputArgs, merge_input_changes, parse_input_args};
use super::{Compiled, MAX_SOURCE_CHARS, compile_text, count, find_script};
use crate::mcp::bridge::McpError;
use crate::model::pine::script::{ScriptLanguage, ScriptType};
use crate::store::scripts::ScriptStore;
use degenview_pine::compiler::program::InputValue;
use degenview_pine::syntax::token::DiagnosticSeverity;
use std::collections::HashMap;

fn compile_failure(program: &Compiled, what: &str) -> McpError {
    let errors = count(&program.diagnostics, DiagnosticSeverity::Error);
    let first = program
        .diagnostics
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Error)
        .map(|d| format!("{} at line {}: {}", d.code, d.range.start.line, d.message))
        .unwrap_or_default();
    McpError::CompilationFailed(format!(
        "{what} has {errors} error(s) (first: {first}). Compile it for the full list"
    ))
}

/// A saved script ready to be applied to a chart, with its checked input overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptToApply {
    pub script_id: String,
    pub name: String,
    pub source: String,
    pub language: ScriptLanguage,
    pub inputs: HashMap<String, InputValue>,
    /// The inputs the script marks `confirm` that the caller gave no value. The app would ask a
    /// person for these; an agent's add runs them at their defaults.
    pub unconfirmed: Vec<String>,
}

/// Resolves the script to apply: the saved text (never the draft, as "Add to Chart" does) of an
/// indicator or strategy that compiles, with `args` checked against its declared inputs.
pub fn script_to_apply(
    store: &mut ScriptStore,
    id: &str,
    args: &InputArgs,
) -> Result<ScriptToApply, McpError> {
    let script = find_script(store, id)?;
    let not_applicable = || {
        McpError::Unsupported(format!(
            "'{}' is a library: libraries are imported by other scripts, not applied to a chart",
            script.name
        ))
    };
    if script.script_type == ScriptType::Library {
        return Err(not_applicable());
    }
    if script.source.chars().count() > MAX_SOURCE_CHARS {
        return Err(McpError::ResourceLimit(format!(
            "The source is over {MAX_SOURCE_CHARS} characters"
        )));
    }
    let program = compile_text(&script.source, script.language, script.script_type);
    if !program.is_valid() {
        return Err(compile_failure(&program, &format!("'{}'", script.name)));
    }
    if program.script_type == ScriptType::Library {
        return Err(not_applicable());
    }
    let changes = parse_input_args(&program.schema, args)?;
    let unconfirmed = program
        .schema
        .inputs
        .iter()
        .filter(|input| input.confirm)
        .filter(|input| {
            !changes
                .iter()
                .any(|(id, value)| *id == input.id && value.is_some())
        })
        .map(|input| input.id.clone())
        .collect();
    let mut inputs = HashMap::new();
    merge_input_changes(&program.schema, &mut inputs, changes);
    Ok(ScriptToApply {
        script_id: script.id,
        name: script.name,
        source: script.source,
        language: script.language,
        inputs,
        unconfirmed,
    })
}

/// An applied instance's overrides after `args`, checked against the schema of its own source
/// (an instance keeps the text it was applied with).
pub fn instance_inputs(
    source: &str,
    language: ScriptLanguage,
    script_type: ScriptType,
    mut current: HashMap<String, InputValue>,
    args: &InputArgs,
) -> Result<HashMap<String, InputValue>, McpError> {
    let program = compile_text(source, language, script_type);
    if !program.is_valid() {
        return Err(compile_failure(&program, "This applied script"));
    }
    let changes = parse_input_args(&program.schema, args)?;
    merge_input_changes(&program.schema, &mut current, changes);
    Ok(current)
}
