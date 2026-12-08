//! What a host keeps about where data comes from. Secrets are not part of it: a connector that
//! needs one names it, and the host keeps it where it keeps secrets.

use crate::decode::Format;
use crate::mapping::Mapping;
use degenview_data_core::{SymbolCode, SymbolDefinition};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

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

/// The version of [`Setup`] this build writes and the newest it reads.
const SETUP_VERSION: u32 = 1;

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum SetupError {
    #[error("not a data source setup: {0}")]
    Unreadable(String),
    #[error("written by a newer DegenView (setup version {0})")]
    Newer(u32),
}

/// A source's setup without anything of the computer it was made on: no path, no id and nothing
/// secret. What one person gives another to read the same kind of file.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Setup {
    pub version: u32,
    pub format: Format,
    pub watch: bool,
    pub mapping: Mapping,
    #[serde(default)]
    pub aliases: BTreeMap<String, SymbolCode>,
    pub series: Vec<SymbolDefinition>,
}

impl Setup {
    pub fn of(source: &SourceDefinition, series: &[SymbolDefinition]) -> Self {
        let Connector::File { format, watch, .. } = &source.connector;
        Self {
            version: SETUP_VERSION,
            format: format.clone(),
            watch: *watch,
            mapping: source.mapping.clone(),
            aliases: source.aliases.clone(),
            series: series
                .iter()
                .map(|definition| SymbolDefinition {
                    source: String::new(),
                    ..definition.clone()
                })
                .collect(),
        }
    }

    pub fn to_json(&self) -> String {
        // Nothing in a setup can fail to serialize: its map keys are strings.
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Result<Self, SetupError> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let unreadable = |error: serde_json::Error| SetupError::Unreadable(error.to_string());
        let Version { version } = serde_json::from_str(text).map_err(unreadable)?;
        if version > SETUP_VERSION {
            return Err(SetupError::Newer(version));
        }
        serde_json::from_str(text).map_err(unreadable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::ValueColumns;
    use degenview_data_core::DataKind;

    #[test]
    fn a_setup_travels_without_the_path_or_the_id() {
        let source = SourceDefinition {
            id: "file-1234".to_owned(),
            name: "private.csv".to_owned(),
            enabled: true,
            connector: Connector::File {
                path: "/Users/someone/private.csv".to_owned(),
                format: Format::Ndjson,
                watch: true,
            },
            mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
            aliases: BTreeMap::new(),
        };
        let code = SymbolCode::parse("FLOW").unwrap();
        let series = [SymbolDefinition::new(code, "file-1234", DataKind::Ticks)];
        let text = Setup::of(&source, &series).to_json();
        for private in ["someone", "private.csv", "file-1234"] {
            assert!(!text.contains(private), "{private} in {text}");
        }
        let read = Setup::parse(&text).unwrap();
        assert_eq!(read, Setup::of(&source, &series));
        assert_eq!(
            Setup::parse(&text.replace("\"version\": 1", "\"version\": 2")),
            Err(SetupError::Newer(2))
        );
        assert!(matches!(Setup::parse("{}"), Err(SetupError::Unreadable(_))));
    }
}
