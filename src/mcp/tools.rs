//! The MCP tool surface: the tools' names and permissions, the router every domain's tools are
//! put together in, and the handler that guards them. The tools themselves live with their
//! domain (`mcp::chart::tools`, `mcp::alert::tools`, `mcp::pine::tools`, `mcp::market::tools`…).
//!
//! Tools are thin adapters. They validate their arguments, then ask the app to do the work
//! through the [`bridge`](crate::mcp::bridge); no workspace or SQLite state is touched here.
//! Authorization is enforced in `call_tool` on every call — `tools/list` merely hides what the
//! caller could not use anyway.

use crate::mcp::audit::{AuditGuard, outcome_of};
use crate::mcp::bridge::{BridgeClient, McpError};
use crate::mcp::calendar::tools::GET_ECONOMIC_EVENTS;
use crate::mcp::chart::control::{REMOVE_CHART, SET_CHART_TYPE, SET_SYMBOL, SET_TIMEFRAME};
use crate::mcp::data::tools::{
    ADD_DATA_OBSERVATIONS, GET_DATA_DIAGNOSTICS, GET_DATA_OBSERVATIONS, LIST_DATA_SOURCES,
    LIST_DATA_SYMBOLS, READ_DATA_SOURCE, REGISTER_DATA_SYMBOL,
};
use crate::mcp::fundamentals::tools::GET_FUNDAMENTALS;
use crate::mcp::indicator::tools::{GET_INDICATOR_VALUES, REMOVE_INDICATOR};
use crate::mcp::market::tools::{
    CREATE_WATCHLIST, DELETE_WATCHLIST, GET_FEAR_GREED, GET_MARKET_CANDLES, GET_QUOTES,
    GET_WATCHLIST, LIST_WATCHLISTS, SEARCH_SYMBOLS, UPDATE_WATCHLIST,
};
use crate::mcp::paper::tools::{
    CANCEL_PAPER_ORDERS, CLOSE_PAPER_POSITIONS, GET_PAPER_ACCOUNT, LIST_PAPER_ACCOUNTS,
    LIST_PAPER_FILLS, LIST_PAPER_TRADES, MODIFY_PAPER_ORDER, PLACE_PAPER_ORDER,
};
use crate::mcp::portfolio::tools::{
    GET_PORTFOLIO_HOLDINGS, LIST_PORTFOLIO_TRANSACTIONS, LIST_PORTFOLIOS,
};
use crate::mcp::replay::{CONTROL_REPLAY, GET_REPLAY};
use crate::mcp::session_stats::tools::GET_SESSION_STATS;
use crate::mcp::snapshot::GET_CHART_SNAPSHOT;
use crate::mcp::state::{ClientIdentity, McpShared};
use crate::mcp::zero::unsign_zeros;
use crate::model::BuiltIn;
use crate::model::mcp::{McpAuditOutcome, Missing, Permission, is_in_app_client};
use crate::model::pine::bundled;
use degenview_market_core::DataSource;
use rmcp::handler::server::common::{AsRequestContext, FromContextPart};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, JsonObject,
    ListToolsResult, PaginatedRequestParams, ResultType, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool_handler};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

pub const LIST_WORKSPACES: &str = "degenview_list_workspaces";
pub const LIST_CHARTS: &str = "degenview_list_charts";
pub const ADD_CHART: &str = "degenview_add_chart";
pub const LIST_INDICATORS: &str = "degenview_list_indicators";
pub const ADD_INDICATOR: &str = "degenview_add_indicator";
pub const LIST_ALERTS: &str = "degenview_list_price_alerts";
pub const CREATE_ALERT: &str = "degenview_create_price_alert";
pub const UPDATE_ALERT: &str = "degenview_update_price_alert";
pub const LIST_PINE_SCRIPTS: &str = "degenview_list_pine_scripts";
pub const GET_PINE_SCRIPT: &str = "degenview_get_pine_script";
pub const COMPILE_PINE_SCRIPT: &str = "degenview_compile_pine_script";
pub const GET_PINE_INPUTS: &str = "degenview_get_pine_inputs";
pub const UPDATE_PINE_SCRIPT: &str = "degenview_update_pine_script";
pub const CREATE_PINE_SCRIPT: &str = "degenview_create_pine_script";
pub const SAVE_PINE_SCRIPT: &str = "degenview_save_pine_script";
pub const LIST_CHART_PINE: &str = "degenview_list_chart_pine_instances";
pub const GET_PINE_INSTANCE: &str = "degenview_get_pine_instance";
pub const GET_PINE_STYLES: &str = "degenview_get_pine_styles";
pub const GET_PINE_REPORT: &str = "degenview_get_pine_report";
pub const START_BACKTEST: &str = "degenview_start_backtest";
pub const GET_BACKTEST: &str = "degenview_get_backtest";
pub const CANCEL_BACKTEST: &str = "degenview_cancel_backtest";
pub const LIST_PINE_ALERTS: &str = "degenview_list_pine_alerts";
pub const ADD_PINE_TO_CHART: &str = "degenview_add_pine_script_to_chart";
pub const UPDATE_PINE_INSTANCE: &str = "degenview_update_pine_instance";
pub const REMOVE_PINE_INSTANCE: &str = "degenview_remove_pine_instance";
pub const GET_CANDLES: &str = "degenview_get_candles";
pub const LIST_DRAWINGS: &str = "degenview_list_drawings";
pub const ADD_DRAWINGS: &str = "degenview_add_drawings";
pub const UPDATE_DRAWING: &str = "degenview_update_drawing";
pub const DELETE_DRAWINGS: &str = "degenview_delete_drawings";
pub const PAUSE_ALERT: &str = "degenview_pause_price_alert";
pub const RESUME_ALERT: &str = "degenview_resume_price_alert";
pub const DELETE_ALERT: &str = "degenview_delete_price_alert";

/// The permission a tool needs, or `None` for a name this server does not have.
pub fn required_permission(tool: &str) -> Option<Permission> {
    match tool {
        LIST_WORKSPACES | LIST_CHARTS | LIST_INDICATORS => Some(Permission::ChartsRead),
        ADD_CHART => Some(Permission::ChartsCreate),
        ADD_INDICATOR | REMOVE_INDICATOR => Some(Permission::ChartsIndicatorsWrite),
        ADD_PINE_TO_CHART | UPDATE_PINE_INSTANCE | REMOVE_PINE_INSTANCE => {
            Some(Permission::ChartsPineInstancesWrite)
        }
        GET_REPLAY => Some(Permission::ChartsRead),
        GET_CHART_SNAPSHOT => Some(Permission::ChartsSnapshotRead),
        CONTROL_REPLAY => Some(Permission::ChartsReplayWrite),
        SET_TIMEFRAME | SET_SYMBOL | SET_CHART_TYPE => Some(Permission::ChartsViewWrite),
        REMOVE_CHART => Some(Permission::ChartsDelete),
        GET_CANDLES | GET_INDICATOR_VALUES | GET_SESSION_STATS => {
            Some(Permission::ChartsCandlesRead)
        }
        LIST_DRAWINGS => Some(Permission::DrawingsRead),
        ADD_DRAWINGS | UPDATE_DRAWING => Some(Permission::DrawingsWrite),
        DELETE_DRAWINGS => Some(Permission::DrawingsDelete),
        LIST_ALERTS => Some(Permission::AlertsRead),
        CREATE_ALERT => Some(Permission::AlertsCreate),
        UPDATE_ALERT => Some(Permission::AlertsEdit),
        PAUSE_ALERT | RESUME_ALERT => Some(Permission::AlertsPause),
        DELETE_ALERT => Some(Permission::AlertsDelete),
        LIST_PINE_SCRIPTS => Some(Permission::PineScriptsList),
        GET_PINE_SCRIPT => Some(Permission::PineScriptsRead),
        UPDATE_PINE_SCRIPT => Some(Permission::PineScriptsWrite),
        CREATE_PINE_SCRIPT => Some(Permission::PineScriptsCreate),
        SAVE_PINE_SCRIPT => Some(Permission::PineScriptsSave),
        COMPILE_PINE_SCRIPT => Some(Permission::PineDiagnosticsRead),
        GET_PINE_INPUTS | GET_PINE_INSTANCE => Some(Permission::PineInputsRead),
        LIST_CHART_PINE => Some(Permission::PineScriptsList),
        GET_PINE_STYLES => Some(Permission::PineStylesRead),
        GET_PINE_REPORT => Some(Permission::PineReportsRead),
        START_BACKTEST | GET_BACKTEST | CANCEL_BACKTEST => Some(Permission::PineBacktestsRun),
        LIST_PINE_ALERTS => Some(Permission::PineAlertsRead),
        LIST_PAPER_ACCOUNTS | GET_PAPER_ACCOUNT | LIST_PAPER_FILLS | LIST_PAPER_TRADES => {
            Some(Permission::PaperRead)
        }
        PLACE_PAPER_ORDER | MODIFY_PAPER_ORDER => Some(Permission::PaperOrdersPlace),
        CANCEL_PAPER_ORDERS => Some(Permission::PaperOrdersCancel),
        CLOSE_PAPER_POSITIONS => Some(Permission::PaperPositionsClose),
        LIST_PORTFOLIOS | GET_PORTFOLIO_HOLDINGS | LIST_PORTFOLIO_TRANSACTIONS => {
            Some(Permission::PortfolioRead)
        }
        SEARCH_SYMBOLS | GET_QUOTES | GET_MARKET_CANDLES | GET_FUNDAMENTALS | GET_FEAR_GREED
        | GET_ECONOMIC_EVENTS => Some(Permission::MarketsRead),
        LIST_WATCHLISTS | GET_WATCHLIST => Some(Permission::WatchlistsRead),
        CREATE_WATCHLIST | UPDATE_WATCHLIST => Some(Permission::WatchlistsWrite),
        DELETE_WATCHLIST => Some(Permission::WatchlistsDelete),
        LIST_DATA_SOURCES | LIST_DATA_SYMBOLS | GET_DATA_OBSERVATIONS | GET_DATA_DIAGNOSTICS => {
            Some(Permission::DataSourcesRead)
        }
        REGISTER_DATA_SYMBOL => Some(Permission::DataSourcesSymbolsWrite),
        ADD_DATA_OBSERVATIONS => Some(Permission::DataSourcesIngest),
        READ_DATA_SOURCE => Some(Permission::DataSourcesSync),
        _ => None,
    }
}

/// Providers a chart can be added from by symbol alone. Prediction markets (they need an event)
/// and CoinMarketCap (indices, not markets) are not offered. The symbol of `formula` is arithmetic
/// over markets that each name their provider: `BINANCE:ETHUSDT/BINANCE:BTCUSDT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum McpSource {
    Binance,
    Coinbase,
    Okx,
    Kraken,
    Bybit,
    Bitget,
    Kucoin,
    Bingx,
    Gateio,
    Mexc,
    Bitvavo,
    Bitstamp,
    Bitpanda,
    Robinhood,
    Hyperliquid,
    Coingecko,
    Dexscreener,
    Alpaca,
    Yahoo,
    /// Shares from the user's Trader Workstation or IB Gateway. Not searched unless named: it
    /// answers only while that program runs.
    Ibkr,
    Oanda,
    Tiingo,
    TwelveData,
    Dxfeed,
    Biquote,
    Metatrader,
    Deriv,
    Vci,
    Moex,
    Cryptocap,
    Formula,
    /// The user's own data. Needs the data_sources.read permission as well.
    Custom,
}

impl McpSource {
    pub(super) fn data_source(self) -> DataSource {
        match self {
            Self::Binance => DataSource::Binance,
            Self::Coinbase => DataSource::Coinbase,
            Self::Okx => DataSource::Okx,
            Self::Kraken => DataSource::Kraken,
            Self::Bybit => DataSource::Bybit,
            Self::Bitget => DataSource::Bitget,
            Self::Kucoin => DataSource::KuCoin,
            Self::Bingx => DataSource::BingX,
            Self::Gateio => DataSource::Gate,
            Self::Mexc => DataSource::Mexc,
            Self::Bitvavo => DataSource::Bitvavo,
            Self::Bitstamp => DataSource::Bitstamp,
            Self::Bitpanda => DataSource::Bitpanda,
            Self::Robinhood => DataSource::Robinhood,
            Self::Hyperliquid => DataSource::Hyperliquid,
            Self::Coingecko => DataSource::CoinGecko,
            Self::Dexscreener => DataSource::DexScreener,
            Self::Alpaca => DataSource::Alpaca,
            Self::Yahoo => DataSource::Yahoo,
            Self::Ibkr => DataSource::Ibkr,
            Self::Oanda => DataSource::Oanda,
            Self::Tiingo => DataSource::Tiingo,
            Self::TwelveData => DataSource::TwelveData,
            Self::Dxfeed => DataSource::DxFeed,
            Self::Biquote => DataSource::Biquote,
            Self::Metatrader => DataSource::MetaTrader,
            Self::Deriv => DataSource::Deriv,
            Self::Vci => DataSource::Vci,
            Self::Moex => DataSource::Moex,
            Self::Cryptocap => DataSource::CryptoCap,
            Self::Formula => DataSource::Formula,
            Self::Custom => DataSource::Custom,
        }
    }
}

/// The built-in indicators, by the ids `degenview_list_indicators` returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum McpIndicator {
    Volume,
    Rsi,
    Ema,
    Bollinger,
    TrendFlips,
}

/// What an indicator id of the MCP tools names in the app: a built-in drawn by the chart, or an
/// indicator bundled with the app, which has a Pine pane of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndicatorTarget {
    BuiltIn(BuiltIn),
    Bundled(&'static str),
}

impl McpIndicator {
    /// The id `degenview_list_indicators` gives it.
    pub fn id(self) -> &'static str {
        match self.target() {
            IndicatorTarget::BuiltIn(kind) => kind.id(),
            IndicatorTarget::Bundled(id) => id,
        }
    }

    /// What the app calls it.
    pub fn title(self) -> &'static str {
        match self.target() {
            IndicatorTarget::BuiltIn(kind) => kind.menu_title(),
            IndicatorTarget::Bundled(id) => {
                bundled::find(id).map_or(id, |indicator| indicator.name.msgid())
            }
        }
    }

    pub fn target(self) -> IndicatorTarget {
        match self {
            Self::Volume => IndicatorTarget::BuiltIn(BuiltIn::Volume),
            Self::Rsi => IndicatorTarget::Bundled("rsi"),
            Self::Ema => IndicatorTarget::BuiltIn(BuiltIn::Ema),
            Self::Bollinger => IndicatorTarget::BuiltIn(BuiltIn::Bollinger),
            Self::TrendFlips => IndicatorTarget::BuiltIn(BuiltIn::TrendFlips),
        }
    }
}

pub(super) fn parse_chart_id(raw: &str) -> Result<u64, CallToolResult> {
    parse_id(raw, "chart_id", "degenview_list_charts")
}

pub(super) fn failure(error: &McpError) -> CallToolResult {
    let mut value = json!({
        "error": error.code(),
        "message": error.message(),
    });
    if let (Some(fields), Some(object)) = (error.details(), value.as_object_mut())
        && let Value::Object(fields) = fields
    {
        object.extend(fields);
    }
    CallToolResult::structured_error(value)
}

pub(super) fn invalid(message: impl Into<String>) -> CallToolResult {
    failure(&McpError::InvalidArgument(message.into()))
}

/// A numeric id an earlier call listed. `what` names the argument and `listed_by` the tool whose
/// result holds it, so a wrong value says where a right one comes from.
pub(super) fn parse_id(raw: &str, what: &str, listed_by: &str) -> Result<u64, CallToolResult> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| invalid(format!("{what} must be an id returned by {listed_by}")))
}

pub(super) fn parse_workspace_id(raw: &str) -> Result<u64, CallToolResult> {
    parse_id(raw, "workspace_id", "degenview_list_workspaces")
}

/// The client the HTTP guard authenticated for this request, as a tool argument: a tool names
/// `Caller(client): Caller` beside its `Parameters` and rmcp hands it over. A request with no
/// authenticated client never reaches a tool (`call_tool` refuses it first), so a missing one is a
/// protocol error here, not a tool result.
pub(super) struct Caller(pub(super) ClientIdentity);

impl<C: AsRequestContext> FromContextPart<C> for Caller {
    fn from_context_part(context: &mut C) -> Result<Self, ErrorData> {
        identity(context.as_request_context())
            .cloned()
            .map(Self)
            .ok_or_else(|| ErrorData::invalid_params("Not authenticated", None))
    }
}

/// The client the HTTP guard (`transport::auth`) attached to the request it let in.
fn identity(context: &RequestContext<RoleServer>) -> Option<&ClientIdentity> {
    // The built-in assistant's pipe puts its own (`mcp::inapp`); nothing on the HTTP side can.
    if let Some(caller) = context.extensions.get::<crate::mcp::inapp::InAppCaller>() {
        return Some(&caller.0);
    }
    context
        .extensions
        .get::<http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<ClientIdentity>())
}

pub(super) fn unexpected() -> CallToolResult {
    failure(&McpError::AppUnavailable(
        "Unexpected response from DegenView".into(),
    ))
}

#[derive(Clone)]
pub struct DegenViewMcp {
    pub(super) bridge: BridgeClient,
    pub(super) shared: Arc<McpShared>,
    tool_router: ToolRouter<Self>,
}

impl DegenViewMcp {
    /// Each domain routes its own tools; this is where they are put together.
    pub fn new(bridge: BridgeClient, shared: Arc<McpShared>) -> Self {
        Self {
            bridge,
            shared,
            tool_router: Self::chart_router()
                + Self::alert_router()
                + Self::pine_router()
                + Self::backtest_router()
                + Self::market_router()
                + Self::indicator_router()
                + Self::session_stats_router()
                + Self::calendar_router()
                + Self::fundamentals_router()
                + Self::chart_control_router()
                + Self::paper_router()
                + Self::portfolio_router()
                + Self::replay_router()
                + Self::snapshot_router()
                + Self::data_router(),
        }
    }

    /// Every tool this server routes, by name.
    #[cfg(test)]
    pub(crate) fn routed_tool_names(&self) -> Vec<String> {
        self.tool_router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect()
    }
}

/// Why a tool call ended without a result of its own.
enum Stop {
    /// A name that is not a tool here (or has no permission mapping).
    UnknownTool(String),
    /// The client hung up or cancelled it.
    Cancelled,
    /// The router refused the request itself (not a tool's own error, which is a result).
    Rpc(ErrorData),
}

impl Stop {
    fn into_error(self) -> ErrorData {
        match self {
            Self::UnknownTool(name) => {
                ErrorData::invalid_params(format!("Unknown tool: {name}"), None)
            }
            Self::Cancelled => ErrorData::internal_error("The request was cancelled", None),
            Self::Rpc(error) => error,
        }
    }

    /// How the activity log records it.
    fn audit(&self) -> (McpAuditOutcome, &'static str) {
        match self {
            Self::UnknownTool(_) => (McpAuditOutcome::Denied, "UNKNOWN_TOOL"),
            Self::Cancelled => (McpAuditOutcome::Cancelled, ""),
            Self::Rpc(_) => (McpAuditOutcome::Failed, "RPC_ERROR"),
        }
    }
}

impl DegenViewMcp {
    /// Checks a call's permission and runs it, stopping it if the client leaves or cancels.
    async fn run_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
        client: Option<&ClientIdentity>,
    ) -> Result<CallToolResponse, Stop> {
        // Fail closed: a tool with no permission mapping is never run, however its name got
        // routed. (It is not listed either.) A new tool must be added to
        // `required_permission`; `every_routed_tool_has_exactly_one_permission` enforces it.
        let Some(permission) = required_permission(&request.name) else {
            return Err(Stop::UnknownTool(request.name.to_string()));
        };
        let allowed = client.is_some_and(|client| self.shared.allows(&client.id, permission));
        if !allowed {
            let missing = client
                .map(|client| self.shared.missing_in(&client.id, permission))
                .unwrap_or_default();
            return Ok(failure(&McpError::PermissionDenied(
                if client.is_some_and(|client| is_in_app_client(&client.id)) {
                    in_app_denial_message(permission)
                } else {
                    denial_message(permission, missing)
                },
            ))
            .into());
        }
        // The user's own data needs its own permission, whichever tool names it. Calls that reach
        // it without naming it are checked where they run (`host::mcp::own_data`).
        if names_own_data(request.arguments.as_ref())
            && !client
                .is_some_and(|client| self.shared.allows(&client.id, Permission::DataSourcesRead))
        {
            let missing = client
                .map(|client| {
                    self.shared
                        .missing_in(&client.id, Permission::DataSourcesRead)
                })
                .unwrap_or_default();
            let how = if client.is_some_and(|client| is_in_app_client(&client.id)) {
                in_app_denial_message(Permission::DataSourcesRead)
            } else {
                denial_message(Permission::DataSourcesRead, missing)
            };
            return Ok(failure(&McpError::PermissionDenied(format!(
                "Your own data needs its own permission as well. {how}"
            )))
            .into());
        }
        // The call stops when the client hangs up (rmcp cancels `context.ct`, but leaves the
        // handler running) or sends `notifications/cancelled` for it. Stateless mode serves that
        // notification as a separate POST, so `honour_cancellations` reads it and cancels the
        // token this call registered under its client and request id.
        // Dropping the tool's future is what stops work that has not started: a queued bridge
        // request is cancelled by `CancelOnDrop`, a queued script job by `AbortOnDrop`. Work the
        // app has already started keeps its real outcome.
        let hung_up = context.ct.clone();
        let registered =
            client.map(|client| self.shared.calls().register(&client.id, context.id.clone()));
        let cancelled = registered
            .as_ref()
            .map_or_else(tokio_util::sync::CancellationToken::new, |call| {
                call.token()
            });
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        tokio::select! {
            result = self.tool_router.call(tcc) => result.map_err(Stop::Rpc),
            () = hung_up.cancelled() => Err(Stop::Cancelled),
            () = cancelled.cancelled() => Err(Stop::Cancelled),
        }
    }
}

/// Whether a call's arguments name the user's own data anywhere: the `custom` source as a `source`
/// or among the `sources` of a search, or a formula made with it.
fn names_own_data(arguments: Option<&JsonObject>) -> bool {
    fn is_custom(value: &Value) -> bool {
        let named = |word: &str| word.eq_ignore_ascii_case("custom");
        match value {
            Value::String(word) => named(word),
            // The decoder also takes `{"custom": null}` for the source.
            Value::Object(variant) => variant.keys().any(|key| named(key)),
            _ => false,
        }
    }
    // A formula names the series it is made of in its symbol.
    fn formula_of_own(object: &JsonObject) -> bool {
        let formula = match object.get("source") {
            Some(Value::String(word)) => word.eq_ignore_ascii_case("formula"),
            Some(Value::Object(variant)) => variant
                .keys()
                .any(|key| key.eq_ignore_ascii_case("formula")),
            _ => false,
        };
        formula
            && object
                .get("symbol")
                .and_then(Value::as_str)
                .is_some_and(|symbol| DataSource::Formula.reads_own_data(symbol))
    }
    fn walk(object: &JsonObject) -> bool {
        formula_of_own(object)
            || object.iter().any(|(key, value)| {
                (key == "source" && is_custom(value))
                    || match value {
                        Value::Object(inner) => walk(inner),
                        Value::Array(items) => items.iter().any(|item| {
                            (key == "sources" && is_custom(item))
                                || item.as_object().is_some_and(walk)
                        }),
                        _ => false,
                    }
            })
    }
    arguments.is_some_and(walk)
}

/// [`api_keys::alpaca_configured`](crate::service::keychain::api_keys::alpaca_configured), asked
/// off the async worker: its first answer is a Keychain lookup.
pub(super) async fn alpaca_configured() -> bool {
    tokio::task::spawn_blocking(crate::service::keychain::api_keys::alpaca_configured)
        .await
        .unwrap_or(false)
}

/// A call's work for a provider's lane, holding its permit, and where its answer arrives. Nothing
/// is asked for once the caller has given up (Stop, a hung-up client, the deadline); `work` is
/// told how to see that between requests.
pub(super) fn unless_abandoned<T: Send + 'static>(
    permit: tokio::sync::OwnedSemaphorePermit,
    work: impl FnOnce(&dyn Fn() -> bool) -> T + Send + 'static,
) -> (
    impl FnOnce() + Send + 'static,
    tokio::sync::oneshot::Receiver<T>,
) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let job = move || {
        let _permit = permit;
        if sender.is_closed() {
            return;
        }
        let answer = work(&|| sender.is_closed());
        let _ = sender.send(answer);
    };
    (job, receiver)
}

/// [`api_keys::tiingo_configured`](crate::service::keychain::api_keys::tiingo_configured), off the
/// server's thread: the first answer reads the Keychain.
pub(super) async fn tiingo_configured() -> bool {
    tokio::task::spawn_blocking(crate::service::keychain::api_keys::tiingo_configured)
        .await
        .unwrap_or(false)
}

/// [`api_keys::twelvedata_configured`](crate::service::keychain::api_keys::twelvedata_configured), likewise.
pub(super) async fn twelvedata_configured() -> bool {
    tokio::task::spawn_blocking(crate::service::keychain::api_keys::twelvedata_configured)
        .await
        .unwrap_or(false)
}

/// [`api_keys::oanda_configured`](crate::service::keychain::api_keys::oanda_configured), likewise.
pub(super) async fn oanda_configured() -> bool {
    tokio::task::spawn_blocking(crate::service::keychain::api_keys::oanda_configured)
        .await
        .unwrap_or(false)
}

/// Drops the `uint`, `uint8` … `uint64` formats schemars puts on unsigned integers. They are not
/// JSON Schema formats, so clients warn about each one (Claude Code prints `unknown format "uint"
/// ignored in schema`); the `minimum: 0` schemars emits beside them already says the same thing.
fn with_standard_formats(mut tool: Tool) -> Tool {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if map
                    .get("format")
                    .and_then(Value::as_str)
                    .is_some_and(|format| format.starts_with("uint"))
                {
                    map.remove("format");
                }
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    fn clean(schema: &Arc<JsonObject>) -> Arc<JsonObject> {
        let mut value = Value::Object(schema.as_ref().clone());
        strip(&mut value);
        match value {
            Value::Object(map) => Arc::new(map),
            _ => unreachable!("an object stays an object"),
        }
    }
    tool.input_schema = clean(&tool.input_schema);
    tool.output_schema = tool.output_schema.as_ref().map(clean);
    tool
}

/// What a refused call tells the client (and so the user): the permission and every place in
/// DegenView's Settings it is missing. Turning on only the client's grant when the cap forbids it
/// would leave the next call refused again, so each place is named.
pub(in crate::mcp) fn denial_message(permission: Permission, missing: Missing) -> String {
    let mut steps = Vec::new();
    if missing.client {
        steps.push("turn it on for this client");
    }
    if missing.maximum {
        steps.push("allow it under Maximum permissions");
    }
    if missing.remote_ceiling {
        steps.push("allow it under Remote ceiling");
    }
    let what = format!(
        "This credential lacks the “{}” permission ({}).",
        permission.title(),
        permission.id()
    );
    if steps.is_empty() {
        what
    } else {
        format!(
            "{what} In DegenView open Settings ▸ MCP Server and {}. It applies to the next call, \
             without reconnecting.",
            steps.join(", ")
        )
    }
}

/// What a refused call of the built-in assistant tells it (and so the user). It is not a
/// credential: the user changes what it may do in Settings ▸ AI Assistant, or by switching the
/// assistant from Ask to Act.
fn in_app_denial_message(permission: Permission) -> String {
    format!(
        "The assistant may not use the “{}” permission ({}) here. If this session is in Ask mode, \
         changes need Act mode; otherwise the assistant cannot do this. \
         Tell the user what you could not do instead of trying another way.",
        permission.title(),
        permission.id()
    )
}

/// Says which permission a tool needs: in its description (always true, so safe for a client that
/// keeps the list) and in `_meta.degenview` with whether this credential held it when the list was
/// read (which may be out of date, so a client must not skip a call because of it).
fn with_permission(mut tool: Tool, permission: Permission, granted: bool) -> Tool {
    let needs = format!("Needs the “{}” permission.", permission.title());
    tool.description = Some(match tool.description.take() {
        Some(text) => format!("{text} {needs}").into(),
        None => needs.into(),
    });
    let mut meta = tool.meta.take().unwrap_or_default();
    meta.0.insert(
        "degenview".to_owned(),
        json!({"permission": permission.id(), "granted": granted}),
    );
    tool.meta = Some(meta);
    tool
}

#[tool_handler(
    router = self.tool_router,
    name = "DegenView",
    instructions = "Inspect and change DegenView, a market dashboard, within what this credential is allowed. Charts: list workspaces first, then list or add charts and built-in indicators by workspace_id; read candles and indicator values (RSI, EMA, Bollinger, trend flips), add or remove built-in indicators, change a workspace's timeframe and a chart's type, control a workspace's replay, take a picture of a chart, remove charts, and add, edit or delete drawings. Pine scripts: list, read, compile and edit scripts (an edit is a draft until saved, and every edit needs the revision you last read), and apply a saved script to a chart. Backtests: run a Pine strategy in the background over up to 8 markets and many input sets with no chart (degenview_start_backtest), poll its table of metrics and read any row's full report (degenview_get_backtest), or cancel it. Price alerts: list, create, edit, pause and delete. Markets: search the providers for symbols, read quotes, read candles of any market, and read a US stock's company data (statements, ratios, earnings, dividends, filings). Watchlists: list and read them (optionally with quotes), create, edit and delete. Paper trading (simulated money): read accounts, positions, orders, fills and closed trades; place, change and cancel orders and close positions with their own permissions. The user's own data (`CUSTOM:` symbols, source `custom`) is listed and read with data_sources.read, which every tool that would show its values needs as well; programs' push sources also take symbols and values, each with its own permission. Some changes wait for the user's approval in DegenView: deleting alerts, charts, drawings, watchlists or script instances, saving over a script, and paper orders, changes and closes. Such a call answers CONFIRMATION_REQUIRED (with a confirmation_id and what it would do) and changes nothing; ask the user to approve it, then repeat the exact same call. CONFIRMATION_DENIED means the user said no: do not repeat it unless they ask. Every tool is listed; a call the credential may not make answers PERMISSION_DENIED and names the permission to turn on in DegenView's Settings, which applies to the next call."
)]
impl ServerHandler for DegenViewMcp {
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // Every call is recorded in the activity log, however it ends. The guard writes its row
        // when the call finishes below, or as cancelled if this future is dropped first (the
        // client hung up, or the server stopped).
        let client = identity(&context).cloned();
        let audit = client.as_ref().map(|client| {
            AuditGuard::begin(
                &self.shared,
                client,
                &request.name,
                &context.id,
                request.arguments.as_ref(),
            )
        });
        let mut result = self.run_tool(request, context, client.as_ref()).await;
        if let Ok(CallToolResponse::Complete(result)) = &mut result {
            unsign_zeros(result);
        }
        if let Some(audit) = audit {
            match &result {
                Ok(CallToolResponse::Complete(result)) => {
                    let (outcome, code) = outcome_of(result);
                    audit.finish(outcome, &code);
                }
                // This server never asks a client for more input; if that changes, so must this.
                Ok(_) => audit.finish(McpAuditOutcome::Failed, "INPUT_REQUIRED"),
                Err(stop) => {
                    let (outcome, code) = stop.audit();
                    audit.finish(outcome, code);
                }
            }
        }
        result.map_err(Stop::into_error)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        // Every tool is listed, whatever this credential may do. A client reads the list once (some
        // keep one session for days) while the user changes permissions in Settings at any time,
        // and a stateless server cannot tell it to look again: a list filtered by permission would
        // leave a client that connected before a grant without the tool it was just given. The
        // call is what is authorized, fresh each time (`run_tool`), so a tool the credential may
        // not use is listed and refused with the permission to turn on. Only a caller that is not
        // a known credential gets nothing.
        let tools = identity(&context)
            .map(|client| {
                self.tool_router
                    .list_all()
                    .into_iter()
                    .filter_map(|tool| {
                        let permission = required_permission(&tool.name)?;
                        let granted = self.shared.allows(&client.id, permission);
                        Some(with_permission(
                            with_standard_formats(tool),
                            permission,
                            granted,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools,
            meta: None,
            next_cursor: None,
            // What a client may use depends on who it is and can change at any moment.
            ttl_ms: Some(0),
            cache_scope: Some(CacheScope::Private),
        })
    }
}

#[cfg(test)]
mod own_data_tests {
    use super::*;

    #[test]
    fn a_job_nobody_waits_for_asks_nothing_and_frees_its_permit() {
        let permits = Arc::new(tokio::sync::Semaphore::new(1));
        let permit = permits.clone().try_acquire_owned().expect("a permit");
        let (job, receiver) = unless_abandoned(permit, |_| panic!("asked for"));
        drop::<tokio::sync::oneshot::Receiver<()>>(receiver);
        job();
        assert_eq!(permits.available_permits(), 1);
    }

    #[test]
    fn every_market_a_tool_names_can_be_named_back() {
        for source in DataSource::ALL {
            // Events and gauges are not asked for by symbol.
            if source.is_line_chart() {
                continue;
            }
            let written = json!(crate::mcp::market::source_id(source));
            let read: McpSource = serde_json::from_value(written)
                .unwrap_or_else(|error| panic!("{source:?}: {error}"));
            assert_eq!(read.data_source(), source);
        }
    }

    #[test]
    fn every_way_of_writing_the_source_counts() {
        let named = |arguments: &str| names_own_data(serde_json::from_str(arguments).ok().as_ref());
        for arguments in [
            r#"{"source":"custom"}"#,
            r#"{"source":{"custom":null}}"#,
            r#"{"sources":["binance",{"custom":null}]}"#,
            r#"{"items":[{"source":{"custom":null}}]}"#,
            r#"{"source":"formula","symbol":"CUSTOM:SALES/BINANCE:BTCUSDT"}"#,
            r#"{"items":[{"source":{"formula":null},"symbol":"2*custom:sales"}]}"#,
        ] {
            assert!(named(arguments), "{arguments}");
        }
        assert!(!named(r#"{"source":"binance","note":"custom"}"#));
        let markets = r#"{"source":"formula","symbol":"BINANCE:ETHUSDT/BINANCE:BTCUSDT"}"#;
        assert!(!named(markets));
    }
}
