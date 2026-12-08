//! A database asked with a query of the user's own, again and again. A host connects and runs it;
//! here is what is asked, and what the rows become: JSON Lines, read like any other.

mod query;

#[cfg(test)]
mod tests;

pub use query::Query;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

/// The most rows one run of a query gives. A query with `{since}` is run again for what is left.
pub const MAX_ROWS: usize = 100_000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "engine")]
pub enum Engine {
    /// A SQLite file on this computer.
    Sqlite { path: String },
    Postgres {
        host: String,
        port: u16,
        database: String,
        user: String,
        /// Signs in with a password, which the host keeps with its secrets.
        #[serde(default)]
        password: bool,
        /// Connect without encryption to a server that is not this computer.
        #[serde(default)]
        allow_plain: bool,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DatabaseSettings {
    #[serde(flatten)]
    pub engine: Engine,
    /// One `SELECT`. It may name `{since}`, `{since_ms}`, `{since_iso}` and the same for
    /// `until` (the newest time already held, and now), without quotes. The order of the rows
    /// does not matter: a result too large for one run is asked for again, sorted by its time.
    pub query: String,
    pub every_secs: u64,
    /// Where the first run starts, for `{since}`.
    #[serde(default)]
    pub from_ms: Option<i64>,
}

#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DatabaseError {
    #[error("no database file is named")]
    NoPath,
    #[error("no password is stored")]
    NoPassword,
    #[error("the server's name is missing or not one")]
    Host,
    #[error("the database or the user is missing")]
    Names,
    #[error("the query must be one SELECT")]
    NotASelect,
    #[error("the query must be a single statement")]
    SeveralStatements,
    #[error("write {0} without quotes")]
    QuotedPlaceholder(String),
    #[error("two columns are named {0}; give one another name with AS")]
    DuplicateColumn(String),
    #[error("the query gives more than {MAX_ROWS} rows; select only rows from {{since}} on")]
    TooManyRows,
    #[error("the query gives too many rows to read at once, and its times do not sort by date")]
    Unordered,
}

/// Whether `host` is this computer.
pub fn is_local(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<core::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

impl DatabaseSettings {
    pub fn validate(&self) -> Result<Query, DatabaseError> {
        match &self.engine {
            Engine::Sqlite { path } if path.trim().is_empty() => return Err(DatabaseError::NoPath),
            Engine::Sqlite { .. } => {}
            Engine::Postgres {
                host,
                database,
                user,
                ..
            } => {
                let strange = |character: char| {
                    character.is_whitespace() || matches!(character, '/' | '@' | '?' | '#')
                };
                if host.is_empty() || host.contains(strange) {
                    return Err(DatabaseError::Host);
                }
                if database.trim().is_empty() || user.trim().is_empty() {
                    return Err(DatabaseError::Names);
                }
            }
        }
        Query::parse(&self.query)
    }

    pub fn needs_secret(&self) -> bool {
        matches!(self.engine, Engine::Postgres { password: true, .. })
    }

    /// Whether the connection is to be encrypted, with the server's certificate checked.
    pub fn encrypts(&self) -> bool {
        match &self.engine {
            Engine::Sqlite { .. } => false,
            Engine::Postgres {
                host, allow_plain, ..
            } => !is_local(host) && !allow_plain,
        }
    }

    /// The server and account a password is for.
    pub fn origin(&self) -> Option<String> {
        match &self.engine {
            Engine::Sqlite { .. } => None,
            Engine::Postgres {
                host, port, user, ..
            } => Some(format!("postgres://{user}@{host}:{port}")),
        }
    }

    /// Where the data is, for people.
    pub fn place(&self) -> &str {
        match &self.engine {
            Engine::Sqlite { path } => path,
            Engine::Postgres { host, .. } => host,
        }
    }

    /// A word for what the data is, to name a series after.
    pub fn stem(&self) -> String {
        let name = match &self.engine {
            Engine::Sqlite { path } => path
                .rsplit(['/', '\\'])
                .next()
                .and_then(|file| file.split('.').next()),
            Engine::Postgres { database, .. } => Some(database.as_str()),
        };
        name.unwrap_or_default().to_owned()
    }

    /// Without what belongs to one computer or one person: a file's path, an account's name.
    pub fn to_share(&self) -> Self {
        let mut shared = self.clone();
        match &mut shared.engine {
            Engine::Sqlite { path } => path.clear(),
            Engine::Postgres { user, .. } => user.clear(),
        }
        shared
    }
}

/// Column names as they will name the values of a row.
pub fn check_columns(columns: &[String]) -> Result<(), DatabaseError> {
    for (index, column) in columns.iter().enumerate() {
        if columns[..index].contains(column) {
            return Err(DatabaseError::DuplicateColumn(column.clone()));
        }
    }
    Ok(())
}

/// Adds a row to `lines` as one line of JSON.
pub fn push_row(columns: &[String], values: Vec<Value>, lines: &mut Vec<u8>) {
    let row: Map<String, Value> = columns.iter().cloned().zip(values).collect();
    lines.extend_from_slice(Value::Object(row).to_string().as_bytes());
    lines.push(b'\n');
}
