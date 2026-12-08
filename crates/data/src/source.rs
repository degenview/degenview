//! What a host keeps about where data comes from. Secrets are not part of it: a connector that
//! needs one names it, and the host keeps it where it keeps secrets.

use crate::decode::Format;
use crate::mapping::Mapping;
use degenview_data_core::SymbolCode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How the data arrives.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Connector {
    /// A file on this computer.
    File {
        path: String,
        format: Format,
        /// Read again whenever the file changes.
        #[serde(default)]
        watch: bool,
    },
}

fn enabled() -> bool {
    true
}

/// One place data comes from. The series it feeds name it ([`SymbolDefinition::source`]).
///
/// [`SymbolDefinition::source`]: degenview_data_core::SymbolDefinition::source
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SourceDefinition {
    pub id: String,
    pub name: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
    pub connector: Connector,
    pub mapping: Mapping,
    /// What the data calls a series that is not its code: `BTC/USD` for `BTCUSD`.
    #[serde(default)]
    pub aliases: BTreeMap<String, SymbolCode>,
}
