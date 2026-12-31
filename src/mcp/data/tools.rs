//! The data tools. The reads run on a worker of their own; the changes cross to the app thread.

use super::{
    AddedResult, DEFAULT_OBSERVATIONS, DEFAULT_SYMBOLS, DataCommand, DataWorld, DiagnosticsResult,
    MAX_ADDED, MAX_OBSERVATIONS, MAX_SYMBOLS, ObservationsResult, ReadResult, RegisteredResult,
    SourcesResult, SymbolsResult, diagnostics_result, observations_result, sources_result,
    symbols_result,
};
use crate::mcp::bridge::{McpError, McpReply, REQUEST_TIMEOUT};
use crate::mcp::chart::drawings::{TimeArg, parse_time};
use crate::mcp::state::ClientIdentity;
use crate::mcp::tools::{Caller, DegenViewMcp, failure, invalid, unexpected};
use crate::model::mcp::Permission;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::Arc;

pub const LIST_DATA_SOURCES: &str = "degenview_list_data_sources";
pub const LIST_DATA_SYMBOLS: &str = "degenview_list_data_symbols";
pub const GET_DATA_OBSERVATIONS: &str = "degenview_get_data_observations";
pub const GET_DATA_DIAGNOSTICS: &str = "degenview_get_data_diagnostics";
pub const REGISTER_DATA_SYMBOL: &str = "degenview_register_data_symbol";
pub const ADD_DATA_OBSERVATIONS: &str = "degenview_add_data_observations";
pub const READ_DATA_SOURCE: &str = "degenview_read_data_source";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListDataSymbolsParams {
    /// Only this source's symbols.
    pub source_id: Option<String>,
    /// Only this symbol, e.g. `CUSTOM:SALES`.
    pub symbol: Option<String>,
    pub offset: Option<u32>,
    /// Default 100, at most 500.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetDataObservationsParams {
    /// E.g. `CUSTOM:SALES`.
    pub symbol: String,
    /// Only what became known from this time on.
    pub from: Option<TimeArg>,
    /// Only what became known before this time.
    pub until: Option<TimeArg>,
    /// The newest this many; default 100, at most 1000.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataSourceParams {
    /// As degenview_list_data_sources gives it.
    pub source_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegisterDataSymbolParams {
    /// A source of kind `push`.
    pub source_id: String,
    /// Letters, digits and `_`, at most 32: `SALES` becomes `CUSTOM:SALES`.
    pub symbol: String,
    /// What the symbol is. A new one needs `kind`: `candles`, `trades`, `ticks`, `quotes` or
    /// `values`. Also `name`, `description`, `fields` (of a `values` symbol), `currency`, `unit`,
    /// `decimals`, `time_zone`, `resolution` (of candles), `has_volume`, `update_every_secs`,
    /// `stale_after_secs` and `retention_days`.
    pub definition: Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddDataObservationsParams {
    pub symbol: String,
    /// At most 500. Each has `time` (ISO 8601 text or milliseconds) and the values of the
    /// symbol's kind: `open`, `high`, `low`, `close`, `volume`; `price`, `size`; `price`; `bid`,
    /// `ask`; or `value`, or `values` by field name.
    pub observations: Vec<Map<String, Value>>,
}

impl DegenViewMcp {
    /// Runs a read off the async workers, and returns it only if the client may still see it.
    async fn read_data<T: Send + 'static>(
        &self,
        client: &ClientIdentity,
        read: impl FnOnce(&dyn DataWorld) -> Result<T, McpError> + Send + 'static,
    ) -> Result<Json<T>, CallToolResult> {
        let Some(permit) = self.shared.try_candle_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many data requests are running; try again shortly".into(),
            )));
        };
        let world = Arc::clone(&self.shared.data());
        let worker = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            read(world.as_ref())
        });
        let result = match tokio::time::timeout(REQUEST_TIMEOUT, worker).await {
            Ok(Ok(result)) => result.map_err(|error| failure(&error))?,
            Ok(Err(_)) => {
                return Err(failure(&McpError::AppUnavailable(
                    "The request was interrupted".into(),
                )));
            }
            Err(_) => return Err(failure(&McpError::Timeout)),
        };
        self.still_allowed(client, Permission::DataSourcesRead)?;
        Ok(Json(result))
    }

    async fn change_data(
        &self,
        client: &ClientIdentity,
        permission: Permission,
        command: DataCommand,
    ) -> Result<McpReply, CallToolResult> {
        self.bridge
            .call(client, permission, command, REQUEST_TIMEOUT)
            .await
            .map_err(|error| failure(&error))
    }
}

#[tool_router(router = data_router, vis = "pub(in crate::mcp)")]
impl DegenViewMcp {
    #[tool(
        name = "degenview_list_data_sources",
        description = "List the user's own data sources (files, web APIs, streams, databases and push sources) with their state, last problem and symbols. Passwords, tokens and full addresses are never returned, and no tool creates or changes a connection.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_data_sources(
        &self,
        Caller(client): Caller,
    ) -> Result<Json<SourcesResult>, CallToolResult> {
        self.read_data(&client, |world| {
            sources_result(world, crate::clock::now_ms())
        })
        .await
    }

    #[tool(
        name = "degenview_list_data_symbols",
        description = "List the user's own symbols (`CUSTOM:…`) with their kind, fields, units, time zone and how much history each holds. Their candles come from degenview_get_market_candles with source `custom`.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn list_data_symbols(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<ListDataSymbolsParams>,
    ) -> Result<Json<SymbolsResult>, CallToolResult> {
        let limit = params.limit.map_or(DEFAULT_SYMBOLS, |limit| limit as usize);
        if !(1..=MAX_SYMBOLS).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_SYMBOLS}"
            )));
        }
        let offset = params.offset.unwrap_or(0) as usize;
        self.read_data(&client, move |world| {
            symbols_result(
                world,
                params.source_id.as_deref(),
                params.symbol.as_deref(),
                offset,
                limit,
            )
        })
        .await
    }

    #[tool(
        name = "degenview_get_data_observations",
        description = "Read the observations stored for one of the user's own symbols as they arrived, newest `limit` of a time range: the raw values, with when each became known and when it reached this computer. For candles at a timeframe use degenview_get_market_candles with source `custom`.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_data_observations(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetDataObservationsParams>,
    ) -> Result<Json<ObservationsResult>, CallToolResult> {
        let limit = params
            .limit
            .map_or(DEFAULT_OBSERVATIONS, |limit| limit as usize);
        if !(1..=MAX_OBSERVATIONS).contains(&limit) {
            return Err(invalid(format!(
                "limit must be between 1 and {MAX_OBSERVATIONS}"
            )));
        }
        let time = |arg: Option<TimeArg>| {
            arg.as_ref()
                .map(parse_time)
                .transpose()
                .map_err(|error| failure(&error))
        };
        let (from, until) = (time(params.from)?, time(params.until)?);
        self.read_data(&client, move |world| {
            observations_result(world, &params.symbol, from, until, limit)
        })
        .await
    }

    #[tool(
        name = "degenview_get_data_diagnostics",
        description = "Find out why a data source is not working or is missing values: its state and last problem, what the last reading refused and why, stream gaps, and for a push source the refused requests.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn get_data_diagnostics(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<DataSourceParams>,
    ) -> Result<Json<DiagnosticsResult>, CallToolResult> {
        self.read_data(&client, move |world| {
            diagnostics_result(world, &params.source_id, crate::clock::now_ms())
        })
        .await
    }

    #[tool(
        name = "degenview_register_data_symbol",
        description = "Add a symbol to a push data source, or change its description. The source must allow registering (`registers_symbols`). A symbol's kind, candle length and existing fields cannot change, and no tool removes one.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn register_data_symbol(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<RegisterDataSymbolParams>,
    ) -> Result<Json<RegisteredResult>, CallToolResult> {
        let command = DataCommand::Register {
            source_id: params.source_id,
            symbol: params.symbol,
            definition: params.definition,
        };
        match self
            .change_data(&client, Permission::DataSourcesSymbolsWrite, command)
            .await?
        {
            McpReply::DataSymbolRegistered(result) => Ok(Json(*result)),
            _ => Err(unexpected()),
        }
    }

    #[tool(
        name = "degenview_add_data_observations",
        description = "Add or correct up to 500 observations of a symbol that belongs to a push data source: all of them are stored or none. Sending a time again corrects it. For continuous or bulk data use the push API (an HTTP address on this computer, shown in Settings > Custom Sources) instead of this tool.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn add_data_observations(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<AddDataObservationsParams>,
    ) -> Result<Json<AddedResult>, CallToolResult> {
        if params.observations.is_empty() || params.observations.len() > MAX_ADDED {
            return Err(invalid(format!(
                "give between 1 and {MAX_ADDED} observations"
            )));
        }
        let command = DataCommand::Add {
            symbol: params.symbol,
            observations: params.observations.into_iter().map(Value::Object).collect(),
        };
        match self
            .change_data(&client, Permission::DataSourcesIngest, command)
            .await?
        {
            McpReply::DataAdded(result) => Ok(Json(*result)),
            _ => Err(unexpected()),
        }
    }

    #[tool(
        name = "degenview_read_data_source",
        description = "Ask a file, web API, stream or database source to read now: what is missing since its last complete reading is fetched. The reading runs on; degenview_get_data_diagnostics says how it went.",
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn read_data_source(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<DataSourceParams>,
    ) -> Result<Json<ReadResult>, CallToolResult> {
        let command = DataCommand::Read {
            source_id: params.source_id,
        };
        match self
            .change_data(&client, Permission::DataSourcesSync, command)
            .await?
        {
            McpReply::DataSourceRead(result) => Ok(Json(result)),
            _ => Err(unexpected()),
        }
    }
}
