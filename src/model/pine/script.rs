//! A user script as values: its id, type, compile record, draft and revisions, as the script
//! store keeps them and Pine Studio, charts, sync and MCP read them. Ported from
//! `Model/Script/*.swift`.

use crate::i18n::tr;
use degenview_pine::compiler::program::ScriptType as PineScriptType;
use degenview_pine::syntax::token::{Diagnostic, DiagnosticSeverity};
use serde::{Deserialize, Serialize};

/// A script's stable identity: 32 hex digits, minted once and kept in the file's extended
/// attribute (and `index.json`), so it survives renames and moves.
pub type ScriptId = String;

/// The language a script is written in. Current scripts default to Pine for backward-compatible
/// metadata and sync records.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptLanguage {
    #[default]
    Pine,
    #[serde(rename = "mql5")]
    Mql5,
}

impl ScriptLanguage {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pine => "pine",
            Self::Mql5 => "mq5",
        }
    }

    /// The file extension for a script of `script_type`: MQL5 libraries are `.mqh` includes.
    pub fn extension_for(self, script_type: ScriptType) -> &'static str {
        match (self, script_type) {
            (Self::Mql5, ScriptType::Library) => "mqh",
            _ => self.extension(),
        }
    }
}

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
    pub language: ScriptLanguage,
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
