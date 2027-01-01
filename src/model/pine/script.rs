//! A user script as values: its id, type, compile record, draft and revisions, as the script
//! store keeps them and Pine Studio, charts, sync and MCP read them. Ported from
//! `Model/Script/*.swift`.

use crate::i18n::tr;
use crate::model::encoding::sha256_hex;
use degenview_pine::compiler::program::ScriptType as PineScriptType;
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity};
use serde::{Deserialize, Serialize};

/// A stable SHA-256 hash of a script's source, shared by compile-cache and alert identity.
pub fn hash_source(source: &str) -> String {
    sha256_hex(source.as_bytes())
}

/// A script's stable identity: 32 hex digits, minted once and kept in the file's extended
/// attribute (and `index.json`), so it survives renames and moves.
pub type ScriptId = String;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptType {
    Indicator,
    Strategy,
    Library,
}

impl ScriptType {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Indicator => tr!("Indicator"),
            Self::Strategy => tr!("Strategy"),
            Self::Library => tr!("Library"),
        }
    }
}

impl From<PineScriptType> for ScriptType {
    fn from(value: PineScriptType) -> Self {
        match value {
            PineScriptType::Indicator => Self::Indicator,
            PineScriptType::Strategy => Self::Strategy,
            PineScriptType::Library => Self::Library,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CompileStatus {
    #[default]
    NotCompiled,
    Valid,
    Warning,
    Error,
}

impl CompileStatus {
    pub fn of(diagnostics: &[Diagnostic]) -> Self {
        if diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
        {
            Self::Error
        } else if diagnostics.is_empty() {
            Self::Valid
        } else {
            Self::Warning
        }
    }
}

/// What the last compile of a saved script said; reused until the source changes.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptCompileRecord {
    pub source_hash: String,
    pub compiler_version: String,
    pub pine_version: Option<i64>,
    pub status: CompileStatus,
    pub diagnostics: Vec<Diagnostic>,
    pub compiled_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocalScript {
    pub id: ScriptId,
    pub name: String,
    pub script_type: ScriptType,
    pub source: String,
    pub latest_revision_id: Option<String>,
    pub created_at_ms: i64,
    pub modified_at_ms: i64,
    pub is_favorite: bool,
    pub compile_record: Option<ScriptCompileRecord>,
}

/// Unsaved editor text, kept beside the script so a crash or quit loses nothing.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptDraft {
    pub script_id: ScriptId,
    pub source: String,
    pub modified_at_ms: i64,
    pub based_on_revision_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptVersion {
    pub id: String,
    pub script_id: ScriptId,
    pub created_at_ms: i64,
    pub source: String,
    pub compile_status: CompileStatus,
}

/// A saved script as it now stands: what a chart running it takes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedScript {
    pub id: ScriptId,
    pub name: String,
    pub source: String,
}
