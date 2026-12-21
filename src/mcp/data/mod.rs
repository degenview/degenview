//! The user's own data (`CUSTOM:` symbols) for MCP clients: its sources, symbols, observations
//! and problems, and the three changes a client may make.
//!
//! Reading runs on the tools' own threads, against the same library the charts read. A change goes
//! through the app thread like every other, so that it can be put to the user
//! (`host::mcp::data`). Nothing here can create or change a connection, and nothing returned holds
//! a password, a token, or more of an address than its server.

pub mod tools;

use crate::ingest::{self, Tally};
use crate::mcp::bridge::McpError;
use crate::mcp::confirm::{Confirm, Gate, Operation};
use crate::service::custom::{Standing, library, push_writes, supervisor};
use degenview_data::push::{self, ApiError};
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{
    ConnectionState, ObservationStore, Range, StoreError, SymbolCode, SymbolDefinition,
};
use degenview_market::ports::series::SeriesLibrary;
use degenview_market_core::calendar::iso8601;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The most observations one call adds; more belongs in the push API.
pub const MAX_ADDED: usize = 500;
pub const DEFAULT_OBSERVATIONS: usize = 100;
pub const MAX_OBSERVATIONS: usize = 1000;
pub const DEFAULT_SYMBOLS: usize = 100;
pub const MAX_SYMBOLS: usize = 500;
/// The most sources listed at once.
const MAX_SOURCES: usize = 200;

/// What the data tools ask the app thread to do.
#[derive(Debug, Clone, PartialEq)]
pub enum DataCommand {
    /// Adds a symbol to a source that is sent its data, or changes its description.
    Register {
        source_id: String,
        symbol: String,
        definition: Map<String, Value>,
    },
    Add {
        symbol: String,
        observations: Vec<Value>,
    },
    /// Asks a source to read its file, address or database now.
    Read { source_id: String },
}

impl Confirm for DataCommand {
    fn gate(&self) -> Gate {
        // Changes, but seen and undone in Settings ▸ Data Sources.
        Gate::AskRemote(match self {
            Self::Register { .. } => tools::REGISTER_DATA_SYMBOL,
            Self::Add { .. } => tools::ADD_DATA_OBSERVATIONS,
            Self::Read { .. } => tools::READ_DATA_SOURCE,
        })
    }

    fn plain_summary(&self) -> Option<(Operation, String)> {
        Some(match self {
            Self::Register { symbol, .. } => (Operation::RegisterDataSymbol, symbol.clone()),
            Self::Add { symbol, .. } => (Operation::AddDataValues, symbol.clone()),
            // The app names the source; the command only has its id.
            Self::Read { .. } => (Operation::ReadDataSource, String::new()),
        })
    }
}

/// What the data tools reach.
pub trait DataWorld: Send + Sync {
    fn sources(&self) -> Arc<[SourceDefinition]>;
    /// Every series there is.
    fn series(&self) -> Arc<[SymbolDefinition]>;
    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError>;
    /// Where `source` stands; `received_ms` is when its newest observation arrived.
    fn standing(&self, source: &SourceDefinition, received_ms: Option<i64>) -> Standing;
    /// What became of the requests sent to a push source since the app started.
    fn requests(&self, source: &str) -> Tally;
    fn record(&self, source: &str, outcome: Result<u64, &ApiError>);
    /// `false` when the source is not running.
    fn read_now(&self, source: &str) -> bool;
    /// Runs `work` while no series is being removed.
    fn undisturbed(&self, work: &mut dyn FnMut());
    /// Where a test's world keeps what the app would store.
    #[cfg(test)]
    fn keep_for_test(&self, _definition: SymbolDefinition) {}
}

/// The running app's.
pub struct AppData;

impl DataWorld for AppData {
    fn sources(&self) -> Arc<[SourceDefinition]> {
        supervisor().sources()
    }

    fn series(&self) -> Arc<[SymbolDefinition]> {
        library().definitions()
    }

    fn observations(&self) -> Result<Arc<dyn ObservationStore>, StoreError> {
        library().observations()
    }

    fn standing(&self, source: &SourceDefinition, received_ms: Option<i64>) -> Standing {
        let mut standing = supervisor().standing(&source.id);
        if matches!(source.connector, Connector::Push { .. }) {
            ingest::push_status(source.enabled, &mut standing.status, received_ms);
        }
        standing
    }

    fn requests(&self, source: &str) -> Tally {
        ingest::tally(source)
    }

    fn record(&self, source: &str, outcome: Result<u64, &ApiError>) {
        ingest::record(source, outcome);
    }

    fn read_now(&self, source: &str) -> bool {
        supervisor().read_now(source)
    }

    fn undisturbed(&self, work: &mut dyn FnMut()) {
        let _writing = push_writes()
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        work();
    }
}

/// A refusal of the data library in the words MCP uses.
pub fn refusal(error: &ApiError) -> McpError {
    let mut message = error.message.clone();
    for (index, problem) in &error.details {
        message.push_str(&format!("; observation {index}: {problem}"));
    }
    match error.status {
        404 => McpError::NotFound(message),
        // The source's own switch, apart from the client's permission.
        403 => McpError::PermissionDenied(format!(
            "{message} (the user can allow it in Settings > Data Sources)"
        )),
        409 => McpError::Conflict(message),
        503 => McpError::AppUnavailable(message),
        _ => McpError::InvalidArgument(message),
    }
}

fn unavailable(error: StoreError) -> McpError {
    McpError::AppUnavailable(format!("The data cannot be read: {error}"))
}

/// A code from `X`, `CUSTOM:X` or `CUSTOM:X.field`.
pub fn code_of(symbol: &str) -> Result<SymbolCode, McpError> {
    let text = symbol.trim();
    let bare = match text.split_once(':') {
        Some((namespace, bare)) if namespace.eq_ignore_ascii_case("custom") => bare,
        _ => text,
    };
    let bare = bare.split_once('.').map_or(bare, |(code, _)| code);
    SymbolCode::parse(bare).map_err(|error| McpError::InvalidArgument(error.to_string()))
}

pub fn source_of<'a>(
    sources: &'a [SourceDefinition],
    id: &str,
) -> Result<&'a SourceDefinition, McpError> {
    sources
        .iter()
        .find(|source| source.id == id)
        .ok_or_else(|| {
            McpError::NotFound(
                "No data source has this id; degenview_list_data_sources lists them".into(),
            )
        })
}

fn word(value: impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(word)) => word,
        _ => String::new(),
    }
}

fn kind_of(connector: &Connector) -> &'static str {
    match connector {
        Connector::File { .. } => "file",
        Connector::Rest { .. } => "web_api",
        Connector::Stream { .. } => "stream",
        Connector::Database { .. } => "database",
        Connector::MetaTrader { .. } => "metatrader",
        Connector::Push { .. } => "push",
    }
}

/// Where a source reads, without anything that could let someone else read it: a file's name, an
/// address's server. A path names the user's folders and an address may carry a key.
fn location(connector: &Connector) -> Option<String> {
    let name = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
    let server = |address: &str| {
        let parsed: http::Uri = address.parse().ok()?;
        let host = parsed.host()?;
        let port = parsed
            .port_u16()
            .map(|port| format!(":{port}"))
            .unwrap_or_default();
        // Rebuilt from its parts: an address may name a user and password before the server.
        Some(format!("{}://{host}{port}", parsed.scheme_str()?))
    };
    match connector {
        Connector::File { path, .. } => Some(name(path)),
        Connector::Rest { request, .. } => server(&request.url),
        Connector::Stream { stream, .. } => server(&stream.url),
        Connector::Database { database, .. } => Some(match &database.engine {
            degenview_data::database::Engine::Sqlite { path } => format!("sqlite {}", name(path)),
            degenview_data::database::Engine::Postgres { host, port, .. } => {
                format!("postgres {host}:{port}")
            }
        }),
        // A terminal's path names the user's folders.
        Connector::MetaTrader { .. } | Connector::Push { .. } => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SourceInfo {
    pub source_id: String,
    pub name: String,
    /// `file`, `web_api`, `stream`, `database`, `metatrader` (a MetaTrader 5 terminal) or `push`
    /// (programs send it values).
    pub kind: String,
    pub enabled: bool,
    /// `connected`, `connecting`, `stale`, `error`, `disabled` and the like. Only `connected`,
    /// `synchronizing` and `backfilling` mean the values are current.
    pub state: String,
    pub since: Option<String>,
    pub last_success: Option<String>,
    pub last_data: Option<String>,
    pub retry_at: Option<String>,
    /// What went wrong last, if anything.
    pub problem: Option<String>,
    /// A file's name or a server, never more.
    pub location: Option<String>,
    /// Its symbols, e.g. `CUSTOM:SALES`.
    pub symbols: Vec<String>,
    /// For a push source: whether degenview_register_data_symbol may add to it.
    pub registers_symbols: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SourcesResult {
    pub sources: Vec<SourceInfo>,
    pub total: usize,
}

fn at(ms: Option<i64>) -> Option<String> {
    ms.map(iso8601)
}

/// A source as listed, with the standing behind it.
fn info(
    world: &dyn DataWorld,
    source: &SourceDefinition,
    series: &[SymbolDefinition],
    store: &dyn ObservationStore,
    now_ms: i64,
) -> (SourceInfo, Standing) {
    let own: Vec<&SymbolDefinition> = series
        .iter()
        .filter(|series| series.source == source.id)
        .collect();
    let received = own
        .iter()
        .filter_map(|series| store.coverage(&series.code).ok()?)
        .map(|held| held.last_ingested_ms)
        .max();
    let standing = world.standing(source, received);
    let status = &standing.status;
    let stale_after = own
        .iter()
        .filter_map(|series| series.stale_after_secs)
        .min();
    let state = if source.enabled {
        status.state_at(now_ms, stale_after)
    } else {
        ConnectionState::Disabled
    };
    let info = SourceInfo {
        source_id: source.id.clone(),
        name: source.name.clone(),
        kind: kind_of(&source.connector).to_owned(),
        enabled: source.enabled,
        state: word(state),
        since: at(Some(status.since_ms).filter(|since| *since > 0)),
        last_success: at(status.last_success_ms),
        last_data: at(status.last_data_ms.or(received)),
        retry_at: at(status.retry_at_ms),
        problem: status.detail.clone(),
        location: location(&source.connector),
        symbols: own
            .iter()
            .map(|series| format!("CUSTOM:{}", series.code))
            .collect(),
        registers_symbols: match &source.connector {
            Connector::Push { register, .. } => Some(*register),
            _ => None,
        },
    };
    (info, standing)
}

pub fn sources_result(world: &dyn DataWorld, now_ms: i64) -> Result<SourcesResult, McpError> {
    let sources = world.sources();
    let series = world.series();
    let store = world.observations().map_err(unavailable)?;
    Ok(SourcesResult {
        total: sources.len(),
        sources: sources
            .iter()
            .take(MAX_SOURCES)
            .map(|source| info(world, source, &series, store.as_ref(), now_ms).0)
            .collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SymbolsResult {
    /// Each with the fields degenview_register_data_symbol takes, its `source_id`, and how many
    /// observations it holds from `first` to `last`.
    pub symbols: Vec<Value>,
    pub total: usize,
    pub truncated: bool,
}

pub fn symbols_result(
    world: &dyn DataWorld,
    source_id: Option<&str>,
    symbol: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<SymbolsResult, McpError> {
    if let Some(id) = source_id {
        source_of(&world.sources(), id)?;
    }
    let code = symbol.map(code_of).transpose()?;
    let series = world.series();
    let store = world.observations().map_err(unavailable)?;
    let matching: Vec<&SymbolDefinition> = series
        .iter()
        .filter(|series| source_id.is_none_or(|id| series.source == id))
        .filter(|series| code.as_ref().is_none_or(|code| series.code == *code))
        .collect();
    if code.is_some() && matching.is_empty() {
        return Err(McpError::NotFound("There is no such symbol".into()));
    }
    let total = matching.len();
    let mut symbols = Vec::new();
    for series in matching.into_iter().skip(offset).take(limit) {
        let mut described = push::describe(series);
        described["source_id"] = series.source.as_str().into();
        let held = store.coverage(&series.code).map_err(unavailable)?;
        described["count"] = held.as_ref().map_or(0, |held| held.count).into();
        if let Some(held) = held {
            described["first"] = iso8601(held.first_event_ms).into();
            described["last"] = iso8601(held.last_event_ms).into();
        }
        symbols.push(described);
    }
    Ok(SymbolsResult {
        truncated: offset.saturating_add(symbols.len()) < total,
        symbols,
        total,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ObservationsResult {
    pub symbol: String,
    /// Oldest first by when each became known. `time` is what it describes, `published` when it
    /// became known if later, `received` when it reached this computer; all in milliseconds.
    pub observations: Vec<Value>,
    /// Whether older ones in the range were left out; ask again with `until` set to the oldest
    /// one's `published`, or `time`.
    pub more: bool,
}

pub fn observations_result(
    world: &dyn DataWorld,
    symbol: &str,
    from_ms: Option<i64>,
    until_ms: Option<i64>,
    limit: usize,
) -> Result<ObservationsResult, McpError> {
    let code = code_of(symbol)?;
    if !world.series().iter().any(|series| series.code == code) {
        return Err(McpError::NotFound("There is no such symbol".into()));
    }
    let store = world.observations().map_err(unavailable)?;
    // One more than asked, to know whether there is more.
    let mut observations = store
        .read(
            &code,
            Range {
                from_ms,
                until_ms,
                newest: Some(limit + 1),
            },
        )
        .map_err(unavailable)?;
    let more = observations.len() > limit;
    if more {
        observations.remove(0);
    }
    Ok(ObservationsResult {
        symbol: format!("CUSTOM:{code}"),
        observations: observations
            .iter()
            .map(push::describe_observation)
            .collect(),
        more,
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DiagnosticsResult {
    pub source: SourceInfo,
    /// What the last finished reading made of its rows: how many were taken, refused (with the
    /// first reasons) and skipped.
    pub last_reading: Option<Value>,
    /// Where a stream was interrupted or skipped messages since the app started.
    pub gaps: Option<Value>,
    /// Why a stream's older history could not be read.
    pub history_problem: Option<String>,
    /// For a push source: requests taken and refused since the app started.
    pub requests: Option<Value>,
}

pub fn diagnostics_result(
    world: &dyn DataWorld,
    source_id: &str,
    now_ms: i64,
) -> Result<DiagnosticsResult, McpError> {
    let sources = world.sources();
    let source = source_of(&sources, source_id)?;
    let store = world.observations().map_err(unavailable)?;
    let (info, standing) = info(world, source, &world.series(), store.as_ref(), now_ms);
    let last_reading = standing.last_import.map(|imported| {
        let report = imported.report;
        json!({
            "rows": report.rows,
            "accepted": report.accepted,
            "rejected": report.rejected,
            "skipped": report.skipped,
            "new": imported.inserted,
            "corrected": imported.replaced,
            "refused": report
                .errors
                .iter()
                .map(|(row, error)| json!({ "row": row, "reason": error.to_string() }))
                .collect::<Vec<_>>(),
            "unknown_symbols": report.unknown_symbols,
        })
    });
    Ok(DiagnosticsResult {
        source: info,
        last_reading,
        gaps: standing
            .gaps
            .map(|gaps| json!({ "count": gaps.count, "last": iso8601(gaps.last_ms) })),
        history_problem: standing.history_failure.map(|failure| failure.to_string()),
        requests: matches!(source.connector, Connector::Push { .. })
            .then(|| world.requests(&source.id).report()),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RegisteredResult {
    /// `added` or `updated`.
    pub status: String,
    pub source_id: String,
    /// The symbol as it is now.
    pub symbol: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct AddedResult {
    pub symbol: String,
    pub accepted: u64,
    pub inserted: u64,
    /// Observations whose values changed: corrections.
    pub replaced: u64,
    pub unchanged: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReadResult {
    pub source_id: String,
    /// The reading was asked for; degenview_get_data_diagnostics says how it went.
    pub status: String,
}
