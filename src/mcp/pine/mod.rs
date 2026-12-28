//! Read-only views of the Pine Studio's scripts, built on the worker thread, and what the Pine
//! tools (`tools`) hand the app thread ([`PineCommand`]).
//!
//! These read through `ScriptStore` (the owner of script files) and the real Pine compiler, so
//! the saved/draft distinction, content hashes and diagnostics are exactly the app's. Nothing is
//! saved, compiled into a record, run, or sent anywhere: a compile here is a pure function of
//! the source. Paths never leave this module.
//!
//! `scripts` lists, reads and compiles; `edit` writes drafts and saves; `inputs` reads a script's
//! inputs and checks overrides; `apply` resolves what goes on a chart. This file keeps the
//! command and the lookups they share.

pub mod tools;

mod apply;
mod edit;
mod inputs;
mod scripts;
#[cfg(test)]
mod tests;

pub use apply::{ScriptToApply, instance_inputs, script_to_apply};
pub use edit::{MAX_EDIT_CHARS, create_script, is_revision, save_script, update_draft};
pub use inputs::{InputArgs, script_inputs};
pub use scripts::{compile_script, diagnostic_info, get_script, list_scripts, script_status};

use crate::mcp::bridge::McpError;
use crate::mcp::confirm::{Confirm, Gate, Operation};
use crate::mcp::tools::{
    ADD_PINE_TO_CHART, CREATE_PINE_SCRIPT, REMOVE_PINE_INSTANCE, SAVE_PINE_SCRIPT,
    UPDATE_PINE_INSTANCE, UPDATE_PINE_SCRIPT,
};
use crate::mcp::types::SourceVersion;
use crate::model::pine::script::{LocalScript, ScriptDraft, ScriptLanguage, ScriptType};
use crate::store::scripts::ScriptStore;
use crate::store::scripts::registry::LibraryRegistry;
use degenview_pine::compiler;
use degenview_pine::compiler::program::{CompiledProgram, InputSchema};
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity, Limits};

/// What the Pine tools hand the app thread, run in `host::mcp::pine`: what a chart's scripts
/// computed (private to the chart, so only the app thread can read it), and changes to the
/// scripts on a chart and to a script's text.
#[derive(Debug, Clone, PartialEq)]
pub enum PineCommand {
    ListInstances {
        workspace_id: u64,
        chart_id: u64,
    },
    GetInstance {
        workspace_id: u64,
        chart_id: u64,
        instance_id: u64,
    },
    GetStyles {
        workspace_id: u64,
        chart_id: u64,
        instance_id: u64,
    },
    GetReport {
        workspace_id: u64,
        chart_id: u64,
        instance_id: u64,
        offset: usize,
        limit: usize,
        include_equity: bool,
    },
    ListAlerts,
    /// Applies a script (its checked saved text and input overrides) to a chart.
    AddInstance {
        workspace_id: u64,
        chart_id: u64,
        script: Box<ScriptToApply>,
        visible: bool,
    },
    /// Changes an applied script's inputs (`None` clears that input) and/or visibility.
    UpdateInstance {
        workspace_id: u64,
        chart_id: u64,
        instance_id: u64,
        inputs: Option<InputArgs>,
        visible: Option<bool>,
    },
    RemoveInstance {
        workspace_id: u64,
        chart_id: u64,
        instance_id: u64,
    },
    /// Edit a script's text. `source: Some` writes it as the draft; `None` saves the current
    /// draft over the saved source. Either way `expected_revision` must match the working text.
    EditScript {
        script_id: String,
        expected_revision: String,
        source: Option<String>,
    },
    /// Adds a script to the library. `source: None` starts from the template of `kind`; with a
    /// source the script is what its own declaration says it is.
    CreateScript {
        name: String,
        kind: crate::model::pine::script::ScriptType,
        language: ScriptLanguage,
        source: Option<String>,
    },
}

impl PineCommand {
    /// See `McpCommand::shown_chart`.
    pub fn shown_chart(&self) -> Option<(u64, u64)> {
        match self {
            Self::ListInstances {
                workspace_id,
                chart_id,
            }
            | Self::GetInstance {
                workspace_id,
                chart_id,
                ..
            }
            | Self::GetStyles {
                workspace_id,
                chart_id,
                ..
            }
            | Self::GetReport {
                workspace_id,
                chart_id,
                ..
            }
            | Self::AddInstance {
                workspace_id,
                chart_id,
                ..
            }
            | Self::UpdateInstance {
                workspace_id,
                chart_id,
                ..
            }
            | Self::RemoveInstance {
                workspace_id,
                chart_id,
                ..
            } => Some((*workspace_id, *chart_id)),
            Self::ListAlerts | Self::EditScript { .. } | Self::CreateScript { .. } => None,
        }
    }
}

impl Confirm for PineCommand {
    fn gate(&self) -> Gate {
        match self {
            // Cannot be undone from here.
            Self::RemoveInstance { .. } => Gate::Ask(REMOVE_PINE_INSTANCE),
            // Overwrites the saved source. Saving is the step that counts for a local credential.
            Self::EditScript { source: None, .. } => Gate::Ask(SAVE_PINE_SCRIPT),
            // Writing a draft changes what is in the editor, and is free for a local credential.
            Self::EditScript {
                source: Some(_), ..
            } => Gate::AskRemote(UPDATE_PINE_SCRIPT),
            // A new file beside the others: nothing is overwritten, and it can be deleted.
            Self::CreateScript { .. } => Gate::AskRemote(CREATE_PINE_SCRIPT),
            // Changes, but easy to see and to undo in the app.
            Self::AddInstance { .. } => Gate::AskRemote(ADD_PINE_TO_CHART),
            Self::UpdateInstance { .. } => Gate::AskRemote(UPDATE_PINE_INSTANCE),
            // Reads.
            Self::ListInstances { .. }
            | Self::GetInstance { .. }
            | Self::GetStyles { .. }
            | Self::GetReport { .. }
            | Self::ListAlerts => Gate::Free,
        }
    }

    fn plain_summary(&self) -> Option<(Operation, String)> {
        Some(match self {
            Self::AddInstance { script, .. } => (Operation::ApplyScript, script.name.clone()),
            Self::UpdateInstance { .. } => (Operation::ChangeScript, String::new()),
            Self::EditScript {
                script_id,
                source: Some(_),
                ..
            } => (Operation::WriteScriptDraft, script_id.clone()),
            Self::CreateScript { name, .. } => (Operation::CreateScript, name.clone()),
            _ => return None,
        })
    }
}

/// Source returned or compiled is bounded: past this the script is not served.
pub const MAX_SOURCE_CHARS: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    Saved,
    Draft,
}

impl Version {
    pub fn wire(self) -> SourceVersion {
        match self {
            Self::Saved => SourceVersion::Saved,
            Self::Draft => SourceVersion::Draft,
        }
    }
}

/// What to compile: a script's saved or draft text, or source passed in (not persisted).
pub enum Target {
    Script(String, Version),
    Inline(String),
    InlineIn(String, ScriptLanguage),
}

fn store_error<E>(_: E) -> McpError {
    // The reason can name file paths; the caller only learns that the library was unreadable.
    McpError::AppUnavailable("The script library could not be read".into())
}

/// An unsaved draft that actually differs from the saved text; one that equals it is no draft.
fn real_draft(store: &mut ScriptStore, script: &LocalScript) -> Option<ScriptDraft> {
    store
        .draft(&script.id)
        .ok()
        .flatten()
        .filter(|draft| draft.source != script.source)
}

fn find_script(store: &mut ScriptStore, id: &str) -> Result<LocalScript, McpError> {
    // Scanning the library also publishes its libraries to the compiler's catalog.
    store.script(id).map_err(store_error)?.ok_or_else(|| {
        // An agent that knows a script by its name often passes the name here. Names are not
        // unique (a synced conflict copy keeps its name), so they are never accepted as ids:
        // say what an id is and where it comes from.
        McpError::NotFound(format!(
            "No script has the script_id {id}. A script_id comes from degenview_list_pine_scripts \
                 (it lists each script's script_id beside its name); a name is not an id."
        ))
    })
}

/// The chosen text of a script, never the other one in its place.
fn text_of(
    store: &mut ScriptStore,
    id: &str,
    version: Version,
) -> Result<(LocalScript, String, Option<ScriptDraft>), McpError> {
    let script = find_script(store, id)?;
    let draft = real_draft(store, &script);
    let source = match version {
        Version::Saved => script.source.clone(),
        Version::Draft => draft
            .as_ref()
            .map(|draft| draft.source.clone())
            .ok_or_else(|| McpError::NotFound("This script has no unsaved draft".into()))?,
    };
    if source.chars().count() > MAX_SOURCE_CHARS {
        return Err(McpError::ResourceLimit(format!(
            "The source is over {MAX_SOURCE_CHARS} characters"
        )));
    }
    Ok((script, source, draft))
}

fn compile_source(source: &str) -> CompiledProgram {
    compiler::compile(source, Limits::default(), &LibraryRegistry)
}

/// What one compiler run means to the MCP tools, whichever language the script is in.
pub(super) struct Compiled {
    pub diagnostics: Vec<Diagnostic>,
    pub schema: InputSchema,
    pub script_type: ScriptType,
    pub pine_version: Option<i64>,
    pub title: Option<String>,
}

impl Compiled {
    pub fn is_valid(&self) -> bool {
        !self
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
    }
}

/// Compiles text in `language` for the MCP checks. MQL compiles through the engine's own parser,
/// checker and lowering, and maps its diagnostics to the Studio's shape.
pub(super) fn compile_text(
    source: &str,
    language: ScriptLanguage,
    script_type: ScriptType,
) -> Compiled {
    match language {
        ScriptLanguage::Pine => {
            let program = compile_source(source);
            let script_type = match program.declaration.script_type {
                degenview_pine::compiler::program::ScriptType::Indicator => ScriptType::Indicator,
                degenview_pine::compiler::program::ScriptType::Strategy => ScriptType::Strategy,
                degenview_pine::compiler::program::ScriptType::Library => ScriptType::Library,
            };
            Compiled {
                diagnostics: program.diagnostics,
                schema: program.input_schema,
                script_type,
                pine_version: program.declaration.pine_version,
                title: Some(program.declaration.title),
            }
        }
        ScriptLanguage::Mql5 => {
            let (diagnostics, metadata) = crate::host::mql::compile::compile(source);
            Compiled {
                diagnostics,
                schema: crate::host::mql::inputs::schema(&metadata),
                script_type: if script_type == ScriptType::Library {
                    ScriptType::Library
                } else {
                    ScriptType::Indicator
                },
                pine_version: None,
                title: (!metadata.short_name.trim().is_empty())
                    .then(|| metadata.short_name.clone()),
            }
        }
    }
}

fn count(diagnostics: &[Diagnostic], severity: DiagnosticSeverity) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .count()
}
