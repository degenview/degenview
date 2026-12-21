//! What a host keeps about where data comes from. Secrets are not part of it: a connector that
//! needs one names it, and the host keeps it where it keeps secrets.

use crate::database::DatabaseSettings;
use crate::decode::Format;
use crate::mapping::Mapping;
use crate::metatrader::MetaTraderSettings;
use crate::rest::RestSettings;
use crate::stream::StreamSettings;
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
    /// A web API, asked again and again.
    Rest {
        request: RestSettings,
        format: Format,
    },
    /// A WebSocket, listened to. Its messages arrive as JSON Lines.
    Stream {
        /// Boxed: much the largest settings of any kind, which would make every source that size.
        stream: Box<StreamSettings>,
        format: Format,
    },
    /// A database, asked a query again and again. Its rows arrive as JSON Lines.
    Database {
        database: DatabaseSettings,
        format: Format,
    },
    /// A MetaTrader 5 terminal on this computer, asked for its bars ([`crate::metatrader`]). Like
    /// a push source it has no mapping ([`Mapping::unused`]).
    #[serde(rename = "metatrader")]
    MetaTrader { terminal: MetaTraderSettings },
    /// Programs on this computer send the data to the host's push API ([`crate::push`]). Such a
    /// source reads nothing: it has no mapping ([`Mapping::unused`]) and registers its own series.
    Push {
        /// The SHA-256 of its token in hex. The token itself is kept nowhere.
        token_sha256: String,
        /// May add series and change their descriptions.
        #[serde(default)]
        register: bool,
        /// May remove series, and remove and replace history.
        #[serde(default)]
        delete: bool,
    },
}

impl Connector {
    pub fn format(&self) -> &Format {
        match self {
            Self::File { format, .. }
            | Self::Rest { format, .. }
            | Self::Stream { format, .. }
            | Self::Database { format, .. } => format,
            Self::MetaTrader { .. } | Self::Push { .. } => &Format::Ndjson,
        }
    }

    pub fn set_format(&mut self, next: Format) {
        match self {
            Self::File { format, .. }
            | Self::Rest { format, .. }
            | Self::Stream { format, .. }
            | Self::Database { format, .. } => *format = next,
            Self::MetaTrader { .. } | Self::Push { .. } => {}
        }
    }

    /// Whether new data arrives without anyone asking for it.
    pub fn follows(&self) -> bool {
        match self {
            Self::File { watch, .. } => *watch,
            Self::Rest { .. }
            | Self::Stream { .. }
            | Self::Database { .. }
            | Self::MetaTrader { .. } => true,
            // Senders come to the host; there is nothing for it to go and read.
            Self::Push { .. } => false,
        }
    }

    /// Where the data is, for people: a path, or an address without its query.
    pub fn place(&self) -> &str {
        match self {
            Self::File { path, .. } => path,
            Self::Rest { request, .. } => without_query(&request.url),
            Self::Stream { stream, .. } => without_query(&stream.url),
            Self::Database { database, .. } => database.place(),
            Self::MetaTrader { terminal } => &terminal.terminal,
            Self::Push { .. } => "",
        }
    }

    /// Whether what was read through `self` does not belong with what `other` reads.
    pub fn reads_differently(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::File { path, format, .. },
                Self::File {
                    path: other_path,
                    format: other_format,
                    ..
                },
            ) => path != other_path || format != other_format,
            (
                Self::Rest { request, format },
                Self::Rest {
                    request: other_request,
                    format: other_format,
                },
            ) => {
                request.url != other_request.url
                    || request.method != other_request.method
                    || request.body != other_request.body
                    || format != other_format
            }
            (
                Self::Stream { stream, .. },
                Self::Stream {
                    stream: other_stream,
                    ..
                },
            ) => {
                // What is sent says what is subscribed to.
                stream.url != other_stream.url
                    || stream.send != other_stream.send
                    || stream.rows != other_stream.rows
            }
            (
                Self::Database { database, .. },
                Self::Database {
                    database: other_database,
                    ..
                },
            ) => database.engine != other_database.engine || database.query != other_database.query,
            // Another clock moves every time, another terminal is perhaps another broker. A
            // longer or shorter history only changes how much is read. No terminal named is the
            // only one running, so naming it since is not naming another; the name is only taken
            // off to leave a terminal for another.
            (
                Self::MetaTrader { terminal },
                Self::MetaTrader {
                    terminal: other_terminal,
                },
            ) => {
                terminal.clock != other_terminal.clock
                    || terminal.real_volume != other_terminal.real_volume
                    || (!other_terminal.terminal.is_empty()
                        && terminal.terminal != other_terminal.terminal)
            }
            (Self::Push { .. }, Self::Push { .. }) => false,
            _ => true,
        }
    }

    /// Whether reading it takes a secret, which the host keeps apart from the definition.
    pub fn needs_secret(&self) -> bool {
        match self {
            Self::File { .. } | Self::MetaTrader { .. } | Self::Push { .. } => false,
            Self::Rest { request, .. } => request.auth.needs_secret(),
            Self::Stream { stream, .. } => stream.auth.needs_secret(),
            Self::Database { database, .. } => database.needs_secret(),
        }
    }

    /// The server a source's secret is for, where it takes one.
    pub fn secret_origin(&self) -> Option<String> {
        let origin = match self {
            Self::File { .. } | Self::MetaTrader { .. } | Self::Push { .. } => return None,
            Self::Rest { request, .. } => request.origin(),
            Self::Stream { stream, .. } => stream.origin(),
            Self::Database { database, .. } => database.origin(),
        };
        origin.filter(|_| self.needs_secret())
    }
}

fn without_query(address: &str) -> &str {
    address.split('?').next().unwrap_or_default()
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
    /// For a web API: what is asked. An address is not of one computer; its secret is not here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RestSettings>,
    /// For a stream: what is connected to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamSettings>,
    /// For a database: what is asked, without the file's path or the account's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<DatabaseSettings>,
    pub mapping: Mapping,
    #[serde(default)]
    pub aliases: BTreeMap<String, SymbolCode>,
    pub series: Vec<SymbolDefinition>,
}

impl Setup {
    pub fn of(source: &SourceDefinition, series: &[SymbolDefinition]) -> Self {
        Self {
            version: SETUP_VERSION,
            format: source.connector.format().clone(),
            watch: source.connector.follows(),
            request: match &source.connector {
                Connector::Rest { request, .. } => Some(request.clone()),
                _ => None,
            },
            stream: match &source.connector {
                Connector::Stream { stream, .. } => Some((**stream).clone()),
                _ => None,
            },
            database: match &source.connector {
                Connector::Database { database, .. } => Some(database.to_share()),
                _ => None,
            },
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
    use crate::metatrader::ServerClock;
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

    #[test]
    fn only_what_moves_a_terminals_bars_has_them_read_again() {
        let reading = |change: fn(&mut MetaTraderSettings)| {
            let mut terminal = MetaTraderSettings {
                clock: ServerClock::UTC,
                history_bars: None,
                real_volume: false,
                terminal: String::new(),
            };
            change(&mut terminal);
            Connector::MetaTrader { terminal }
        };
        let plain = reading(|_| {});
        let named = reading(|one| one.terminal = "a".into());
        assert!(!reading(|one| one.history_bars = Some(5)).reads_differently(&plain));
        assert!(!named.reads_differently(&plain));
        assert!(plain.reads_differently(&named));
        assert!(reading(|one| one.terminal = "b".into()).reads_differently(&named));
        assert!(reading(|one| one.clock = ServerClock::EUROPE).reads_differently(&plain));
        assert!(reading(|one| one.real_volume = true).reads_differently(&plain));
    }
}
