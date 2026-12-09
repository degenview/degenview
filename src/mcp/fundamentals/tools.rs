//! `degenview_get_fundamentals`: a company's figures, the ones the Financials window shows.
//!
//! The data is the app's own cache of SEC EDGAR and Alpaca data, filled on demand by the shared
//! service, so the tool needs no app thread: it asks, then polls on the server's own thread until
//! the datasets it needs have settled or the wait is up, like a quote. Asking is what makes the
//! app download, so the call is limited like the other provider reads.

use crate::clock::now_ms;
use crate::host::fundamentals::security;
use crate::mcp::bridge::McpError;
use crate::mcp::fundamentals::build::{build, settled};
use crate::mcp::fundamentals::{
    DEFAULT_PERIODS, FundamentalsResult, MAX_PERIODS, Period, Request, Section,
};
use crate::mcp::market::source_id;
use crate::mcp::tools::{Caller, DegenViewMcp, McpSource, failure, invalid};
use crate::model::chart::events::new_york;
use crate::model::mcp::Permission;
use crate::model::watchlist::text::market_item;
use degenview_fundamentals::Priority;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use std::time::{Duration, Instant};

pub const GET_FUNDAMENTALS: &str = "degenview_get_fundamentals";

/// How long the call waits for data that is not cached when the caller does not say. A first
/// look at a company asks the SEC for its filings, then its figures.
const DEFAULT_WAIT: Duration = Duration::from_secs(15);
const MAX_WAIT_SECS: u32 = 30;
const POLL: Duration = Duration::from_millis(200);
/// Every section once.
const MAX_SECTIONS: usize = 8;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetFundamentalsParams {
    /// The market data provider: `alpaca` for a US stock. Other providers' markets have no
    /// company data.
    pub source: McpSource,
    /// The provider's own symbol, as `degenview_search_symbols` returns it: `AAPL`, `BRK.B`.
    #[schemars(length(min = 1, max = 128))]
    pub symbol: String,
    /// What to return, each at most once. Default: `overview`.
    #[schemars(length(min = 1, max = 8))]
    pub sections: Option<Vec<Section>>,
    /// The length of the statements' periods: `quarter`, `year` or `trailing_twelve_months`.
    /// Default `year`.
    pub period: Option<Period>,
    /// How many of the newest periods a statement has, or items a list has (releases, dividends,
    /// splits, filings), 1 to 20. Default 8.
    #[schemars(range(min = 1, max = 20))]
    pub max_periods: Option<u32>,
    /// How long to wait for data that is not downloaded yet, 0 to 30 seconds. Default 15.
    #[schemars(range(min = 0, max = 30))]
    pub wait_seconds: Option<u32>,
}

/// The request, checked.
fn request(params: &GetFundamentalsParams) -> Result<Request, CallToolResult> {
    let asked = params.sections.as_deref().unwrap_or(&[Section::Overview]);
    if asked.len() > MAX_SECTIONS {
        return Err(invalid(format!("give at most {MAX_SECTIONS} sections")));
    }
    let mut sections = Vec::new();
    for &section in asked {
        if !sections.contains(&section) {
            sections.push(section);
        }
    }
    if sections.is_empty() {
        return Err(invalid("give at least one section"));
    }
    let max_periods = params
        .max_periods
        .map_or(DEFAULT_PERIODS, |most| most as usize);
    if !(1..=MAX_PERIODS).contains(&max_periods) {
        return Err(invalid(format!(
            "max_periods must be between 1 and {MAX_PERIODS}"
        )));
    }
    Ok(Request {
        sections,
        period: params.period.unwrap_or(Period::Year),
        max_periods,
    })
}

fn wait(seconds: Option<u32>) -> Result<Duration, CallToolResult> {
    match seconds {
        None => Ok(DEFAULT_WAIT),
        Some(seconds) if seconds <= MAX_WAIT_SECS => Ok(Duration::from_secs(u64::from(seconds))),
        Some(_) => Err(invalid(format!(
            "wait_seconds must be between 0 and {MAX_WAIT_SECS}"
        ))),
    }
}

#[tool_router(router = fundamentals_router, vis = "pub(in crate::mcp)")]
impl DegenViewMcp {
    #[tool(
        name = "degenview_get_fundamentals",
        description = "Read a US stock's company data, the figures the app's Financials window shows, with no chart needed. Ask for `sections`: `overview` (latest revenue, net income, diluted EPS, book value per share, margins, returns, debt to equity: each a fiscal year or the twelve months ending with a quarter, never one quarter; `fiscal_part` is set for the latter), `income`, `balance_sheet`, `cash_flow` and `ratios` (each a table: `columns` are periods, oldest first, and every row has `values` and year-on-year `growth` aligned to them, null where nothing was reported), `earnings` (each results release: when it became public, diluted EPS and revenue as that report first stated them), `dividends` (the regular dividend summed up, the dividends and the splits) and `filings` (the newest SEC filings with links). `period` is `quarter`, `year` or `trailing_twelve_months`; `max_periods` (default 8, max 20) is how many columns or list items. Money figures are in `currency`, as the company reports them, in whole units, not thousands; `percent` figures are percents (25 is a quarter), `times` plain multiples. A figure not reported is null, never zero, and a metric a company does not report is absent. The data is SEC EDGAR's filings and XBRL facts plus Alpaca's corporate actions, so it can trail a company's newest report (`behind` says so). The app downloads what is not cached: a first look at a company can take several seconds, and a section still loading after `wait_seconds` has status `loading`: ask again for it. A section that cannot be had has status `unavailable` with a `reason` and a `note` saying what to do (Alpaca keys under Settings > API Keys; an SEC contact address under Settings > SEC EDGAR). Only Alpaca (US stock) markets have company data; any other market answers UNSUPPORTED.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        )
    )]
    async fn get_fundamentals(
        &self,
        Caller(client): Caller,
        Parameters(params): Parameters<GetFundamentalsParams>,
    ) -> Result<Json<FundamentalsResult>, CallToolResult> {
        let request = request(&params)?;
        let wait = wait(params.wait_seconds)?;
        let source = params.source.data_source();
        let instrument = market_item(source, &params.symbol)
            .map_err(invalid)?
            .instrument;
        if security(&instrument).is_none() {
            return Err(failure(&McpError::Unsupported(
                "Company data is only available for US stocks: use an alpaca market".into(),
            )));
        }
        let Some(host) = self.shared.fundamentals() else {
            return Err(failure(&McpError::AppUnavailable(
                "Company data is unavailable right now".into(),
            )));
        };
        let Some(_permit) = self.shared.try_fundamentals_job() else {
            return Err(failure(&McpError::ResourceLimit(
                "Too many company data requests are waiting; try again shortly".into(),
            )));
        };
        // Ask once: the service asks the providers when data is missing or stale, and asking
        // again after a failure would only repeat it.
        let parts = request.parts();
        let unavailable = || {
            failure(&McpError::AppUnavailable(
                "Company data is unavailable right now".into(),
            ))
        };
        let mut snapshot = host
            .ask(&instrument, &parts, Priority::Visible)
            .ok_or_else(unavailable)?;
        let deadline = Instant::now() + wait;
        while !settled(&snapshot, &request) && Instant::now() < deadline {
            tokio::time::sleep(POLL).await;
            snapshot = host.peek(&instrument).ok_or_else(unavailable)?;
        }
        // Waiting took time, during which the credential may have lost its grant.
        self.still_allowed(&client, Permission::MarketsRead)?;
        Ok(Json(build(
            source_id(source).to_owned(),
            instrument.symbol,
            &snapshot,
            &request,
            new_york(now_ms()).0,
        )))
    }
}
